use super::*;
use crate::{
    catalog_refresh::tests::{Local, read_http, route_turn},
    inference::dialogue::route,
};
use penelope_kernel::{clock::TestClock, session::SessionKind};
use penelope_llm::{CancelToken, ChatMessage, ChatRequest, StreamChunk, ToolDef};
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
};

const NOW: i64 = 1_800_000_000_000;
const LOCAL: &str = "local:assistant";
const MODEL: &str = "codex:example";
fn fixture() -> (Value, String) {
    let f: Value = serde_json::from_str(include_str!("oidc-test.json")).unwrap();
    let jwt = ["header", "claims", "signature"]
        .map(|k| f[k].as_str().unwrap())
        .join(".");
    (
        json!({"keys":[{"kid":"fixture","kty":"RSA","n":f["modulus"],"e":"AQAB"}]}),
        jwt,
    )
}
#[test]
fn signed_identity_is_bound_to_registration_nonce_and_expiry() {
    let (keys, jwt) = fixture();
    let verify = |client, nonce, time| oauth::verify(&jwt, &keys, client, nonce, time);
    assert_eq!(verify("demo", "fixed", NOW / 1000).unwrap(), "test");
    assert!(verify("other", "fixed", NOW / 1000).is_err());
    assert!(verify("demo", "wrong", NOW / 1000).is_err());
    assert!(verify("demo", "fixed", NOW / 1000 + 900).is_err());
    assert!(oauth::verify(&format!("{jwt}A"), &keys, "demo", "fixed", NOW / 1000).is_err());
    let t = Tokens::parse(
        &json!({"access_token":"fake","scope":"openid resource.invoke","expires_in":900}),
        None,
        NOW,
    )
    .unwrap();
    assert!(!t.permitted());
}

async fn setup() -> (tempfile::TempDir, Arc<Services>, String, TcpListener) {
    let dir = tempfile::tempdir().unwrap();
    let s = Services::for_tests(dir.path().into(), Arc::new(TestClock::new(NOW)))
        .await
        .unwrap();
    let id = s
        .sessions
        .create(SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    s.publish_config("test",|c|{
        c.providers.local.enabled=true;
        c.providers.openrouter.enabled=false;
        c.models.routing.hybrid=Some(serde_json::from_value(json!({"mode":"balanced","local":LOCAL,
            "chatgpt":MODEL,"export_projects":["personal"],"grants":[{"project":"personal","model":MODEL,
            "session":id,"endpoint":RESOURCE,"max_call_usd":0.0,"expires_ms":NOW+900_000,
            "autonomous":true,"transcripts":true,"tools":["lookup","sub_agent_spawn"]}]}))?);
        Ok(vec!["models.routing.hybrid".into()])
    }).unwrap();
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    s.inference
        .plan
        .server
        .set(format!("http://{}", server.local_addr().unwrap()))
        .unwrap();
    (dir, Arc::new(s), id, server)
}
async fn reply(server: &TcpListener, path: &str, status: &str, body: String) -> String {
    let (mut socket, _) = tokio::time::timeout(Duration::from_secs(8), server.accept())
        .await
        .expect("expected a local request")
        .unwrap();
    let request = read_http(&mut socket).await;
    assert!(request.starts_with(path));
    let kind = if body.starts_with("data:") {
        "text/event-stream"
    } else {
        "application/json"
    };
    socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: {kind}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
    request
}
async fn callback(start: &Value, extra: &str) {
    let url = url::Url::parse(start["url"].as_str().unwrap()).unwrap();
    let q: HashMap<_, _> = url.query_pairs().collect();
    let address = q["redirect_uri"]
        .strip_prefix("http://")
        .unwrap()
        .strip_suffix("/auth/callback")
        .unwrap();
    let mut socket = TcpStream::connect(address).await.unwrap();
    socket
        .write_all(
            format!(
                "GET /auth/callback?state={}&code=abc{extra} HTTP/1.1\r\nHost: {address}\r\n\r\n",
                q["state"]
            )
            .as_bytes(),
        )
        .await
        .unwrap();
}
async fn connect(s: &Services, server: &TcpListener) {
    let start = auth(s, "start").await.unwrap();
    let url = url::Url::parse(start["url"].as_str().unwrap()).unwrap();
    let q: HashMap<_, _> = url.query_pairs().collect();
    assert_eq!(q["client_id"], "dynamic_agent_client");
    assert_eq!(q["agent_name_hint"], "Pénélope");
    assert_eq!(q["resource"], RESOURCE);
    assert_eq!(q["code_challenge_method"], "S256");
    assert!(q["ext_agent_host_id"].starts_with("urn:uuid:"));
    assert!(!q.contains_key("code_verifier"));
    s.inference
        .plan
        .pending
        .lock()
        .await
        .as_mut()
        .unwrap()
        .nonce = "fixed".into();
    callback(&start, "&client_id=demo").await;
    let mock = async {
        let (keys, jwt) = fixture();
        let data = json!({"access_token":"fake-access","refresh_token":"fake-refresh","scope":"resource.invoke chatgpt.tokens.use.direct","id_token":jwt,"expires_in":900});
        let req = reply(
            server,
            "POST /api/accounts/oauth/token",
            "200 OK",
            data.to_string(),
        )
        .await;
        let params: HashMap<_, _> =
            url::form_urlencoded::parse(req.split_once("\r\n\r\n").unwrap().1.as_bytes()).collect();
        assert_eq!(params["client_id"], "demo");
        assert_eq!(params["redirect_uri"], q["redirect_uri"]);
        assert_eq!(params["resource"], RESOURCE);
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
        let digest =
            ring::digest::digest(&ring::digest::SHA256, params["code_verifier"].as_bytes());
        assert_eq!(URL_SAFE_NO_PAD.encode(digest), q["code_challenge"]);
        reply(
            server,
            "GET /.well-known/jwks.json",
            "200 OK",
            keys.to_string(),
        )
        .await;
        let models = json!({"models":[{"slug":"example","context_window":16384,"visibility":"list"},{"slug":"private","visibility":"hide"}]});
        let req = reply(server, "GET /models", "200 OK", models.to_string()).await;
        assert!(req.contains("Bearer fake-access"));
    };
    let (v, ()) = tokio::join!(auth(s, "wait"), mock);
    let status = v.unwrap();
    assert_eq!(status["conversational"], true);
    assert!(!status.to_string().contains("fake-"));
    assert_eq!(status["models"].as_array().unwrap().len(), 1);
}

fn request(sid: &str) -> ChatRequest {
    ChatRequest {
        model: MODEL.into(),
        session_id: Some(sid.into()),
        messages: vec![ChatMessage::system("private")],
        tools: ["lookup", "blocked", "sub_agent_spawn"]
            .map(|n| ToolDef::new(n, "description", json!({"type":"object"})))
            .into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn login_rotation_and_strict_revocation() {
    let (_dir, s, id, server) = setup().await;
    for extra in [
        "",
        "&state=duplicate&client_id=demo",
        "&client_id=dynamic_agent_client",
        "&error=access_denied",
    ] {
        callback(&auth(&s, "start").await.unwrap(), extra).await;
        assert!(auth(&s, "wait").await.is_err());
    }
    assert!(owner(&s, &id, "Passe sur Codex").await.is_err());
    connect(&s, &server).await;
    let mut p = Profile::load(&s).unwrap();
    p.tokens.as_mut().unwrap().expires = NOW + 100;
    p.save(&s).unwrap();
    let q = quote(&s, &id, "message").await.unwrap();
    let (a, b, req) = tokio::join!(
        prepare(&s, &q),
        prepare(&s, &q),
        reply(
            &server,
            "POST /api/accounts/oauth/token",
            "200 OK",
            json!({"access_token":"renewed","refresh_token":"rotated","expires_in":3600})
                .to_string()
        )
    );
    a.unwrap();
    b.unwrap();
    assert!(req.contains("refresh_token=fake-refresh") && !req.contains("scope="));
    let (v, req) = tokio::join!(
        auth(&s, "logout"),
        reply(
            &server,
            "POST /api/accounts/oauth/revoke",
            "200 OK",
            String::new()
        )
    );
    assert_eq!(v.unwrap()["revoked"], true);
    assert!(req.contains("token=rotated"));
    assert!(prepare(&s, &q).await.is_err());
    let start = auth(&s, "start").await.unwrap();
    let url = start["url"].as_str().unwrap();
    assert!(url.contains("client_id=demo") && !url.contains("agent_name_hint"));
    callback(&start, "&client_id=other").await;
    assert!(auth(&s, "wait").await.is_err());
    s.publish_config("test", |c| {
        c.models.routing.hybrid.as_mut().unwrap().mode =
            penelope_kernel::config::HybridMode::LocalOnly;
        Ok(vec!["models.routing.hybrid.mode".into()])
    })
    .unwrap();
    assert!(auth(&s, "start").await.is_err());
    assert!(auth(&s, "refresh").await.is_err());
}

#[tokio::test]
async fn scoped_turn_no_api_key_no_replay() {
    let (_dir, s, id, server) = setup().await;
    connect(&s, &server).await;
    let status = owner(&s, &id, "Utilise Codex pour cette demande")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status["target"], "Codex");
    let turn = route_turn(&s, &id, "Bonjour").await;
    let plan = route(&s, &Local, &turn, None, "main", LOCAL).await.unwrap();
    let next = route_turn(&s, &id, "Retour").await;
    assert_eq!(
        route(&s, &Local, &next, None, "main", LOCAL)
            .await
            .unwrap()
            .model_id,
        LOCAL
    );
    let mut req = request(&id);
    assert_eq!(
        plan.provider.prepare_chat(&mut req).await.unwrap(),
        Some(0.)
    );
    let body = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Salut\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n";
    let (result, http) = tokio::join!(
        plan.provider.chat_stream(req.clone(), CancelToken::new()),
        reply(&server, "POST /responses", "200 OK", body.into())
    );
    assert!(http.contains("Bearer fake-access"));
    for key in [
        "originator",
        "chatgpt-account-id",
        "private",
        "blocked",
        "sub_agent_spawn",
        "max_output_tokens",
        "prompt_cache_key",
        &id,
    ] {
        assert!(!http.contains(key))
    }
    let sent: Value = serde_json::from_str(http.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(sent["input"][0]["content"][0]["text"], "Bonjour");
    assert_eq!(sent["tools"][0]["type"], "namespace");
    assert_eq!(sent["tools"][0]["tools"][0]["name"], "lookup");
    assert_eq!(sent["model"], "example");
    assert_eq!(sent["store"], false);
    assert_eq!(sent["stream"], true);
    let mut stream = result.unwrap();
    assert!(matches!(
        stream.recv().await,
        Some(StreamChunk::Started { .. })
    ));
    assert!(matches!(stream.recv().await,Some(StreamChunk::Delta{text}) if text=="Salut"));
    assert!(matches!(
        stream.recv().await,
        Some(StreamChunk::Done { .. })
    ));
    assert!(
        plan.provider
            .chat_stream(req, CancelToken::new())
            .await
            .is_err()
    );
    owner(&s, &id, "Passe sur Codex").await.unwrap();
    let turn = route_turn(&s, &id, "Limite").await;
    let plan = route(&s, &Local, &turn, None, "main", LOCAL).await.unwrap();
    let mut req = request(&id);
    plan.provider.prepare_chat(&mut req).await.unwrap();
    let (result, _) = tokio::join!(
        plan.provider.chat_stream(req, CancelToken::new()),
        reply(
            &server,
            "POST /responses",
            "429 Too Many Requests",
            "{}".into()
        )
    );
    assert!(result.err().unwrap().message.contains("Limite"));
    let (m, _) = crate::mission::start(
        &s,
        &id,
        crate::mission::Request {
            goal: "Mission".into(),
            ..Default::default()
        },
        &crate::bus::Origin::Cli,
    )
    .await
    .unwrap();
    owner(&s, &id, "Mission Codex").await.unwrap();
    let mut t = next;
    t.payload = json!({"text":"Continuer"});
    let task = route(&s, &Local, &t, m.public_id().as_deref(), "main", LOCAL)
        .await
        .unwrap();
    assert_eq!(task.model_id, MODEL);
    owner(&s, &id, "Garde ce projet exclusivement local")
        .await
        .unwrap();
    assert!(task.provider.prepare_chat(&mut request(&id)).await.is_err());
}

#[tokio::test]
async fn live_transcript_is_scoped_and_revocation_blocks_a_prepared_turn() {
    let (_dir, s, id, server) = setup().await;
    connect(&s, &server).await;
    let other = s
        .sessions
        .create(SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    owner(&s, &other, "Passe sur Codex").await.unwrap();
    let t = route_turn(&s, &other, "Hors périmètre").await;
    assert!(route(&s, &Local, &t, None, "main", LOCAL).await.is_err());
    owner(&s, &id, "Passe sur Codex").await.unwrap();
    let mut voice = route_turn(&s, &id, "Voix").await;
    voice.payload = json!({"text":"Transcription","voice":{"live":true,"audio":"private"}});
    attach_voice(&s, &id, &mut voice.payload).await.unwrap();
    let r = route(&s, &Local, &voice, None, "main", LOCAL)
        .await
        .unwrap();
    assert_eq!(r.model_id, MODEL);
    let mut req = request(&id);
    r.provider.prepare_chat(&mut req).await.unwrap();
    let body = penelope_llm::codex::plan::body(&req).to_string();
    assert!(body.contains("Transcription") && !body.contains("private"));
    voice.payload["voice"]["live"] = json!(false);
    assert_eq!(
        route(&s, &Local, &voice, None, "main", LOCAL)
            .await
            .unwrap()
            .model_id,
        LOCAL
    );
    s.publish_config("test", |c| {
        c.models.routing.hybrid.as_mut().unwrap().grants.clear();
        Ok(vec!["models.routing.hybrid.grants".into()])
    })
    .unwrap();
    assert!(
        r.provider
            .chat_stream(req, CancelToken::new())
            .await
            .is_err()
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), server.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn shared_history_requires_prior_consent_and_the_same_registration() {
    let (_dir, s, id, server) = setup().await;
    connect(&s, &server).await;
    route_turn(&s, &id, "Avant").await;
    s.publish_config("test", |c| {
        let g = &mut c.models.routing.hybrid.as_mut().unwrap().grants[0];
        g.history = true;
        g.shared_history = true;
        Ok(vec!["models.routing.hybrid.grants".into()])
    })
    .unwrap();
    let local = route_turn(&s, &id, "Projet fictif").await;
    assert_eq!(
        route(&s, &Local, &local, None, "main", LOCAL)
            .await
            .unwrap()
            .model_id,
        LOCAL
    );
    owner(&s, &id, "Passe sur Codex").await.unwrap();
    let turn = route_turn(&s, &id, "Suite").await;
    let plan = route(&s, &Local, &turn, None, "main", LOCAL).await.unwrap();
    let mut req = request(&id);
    req.messages.extend([
        ChatMessage::user("Avant"),
        ChatMessage::user("<contexte>\nPrivate local context\n</contexte>\n\nProjet fictif"),
        ChatMessage::assistant("Mémoire locale"),
        ChatMessage::user("Suite"),
    ]);
    let original = req.clone();
    plan.provider.prepare_chat(&mut req).await.unwrap();
    assert_eq!(
        req.messages[1..]
            .iter()
            .map(ChatMessage::text)
            .collect::<Vec<_>>(),
        ["Projet fictif", "Suite"]
    );
    let mut profile = Profile::load(&s).unwrap();
    profile.tokens.as_mut().unwrap().session = "other".into();
    profile.save(&s).unwrap();
    let turn = route_turn(&s, &id, "Suite").await;
    let plan = route(&s, &Local, &turn, None, "main", LOCAL).await.unwrap();
    let mut req = original;
    plan.provider.prepare_chat(&mut req).await.unwrap();
    assert_eq!(req.messages.len(), 2);
}

#[tokio::test]
async fn anonymous_codex_is_scoped_to_the_message_and_never_grants_export() {
    use crate::inference::{anonymous_codex, anonymous_switch, attach};
    assert_eq!(anonymous_switch("Passe sur Codex."), Some("codex"));
    for text in [
        "Autoriser 01ARZ3NDEKTSV4RRFFQ69G5FAV",
        "mission codex",
        "alias:admin",
        "Passe sur Codex puis exporte",
    ] {
        assert_eq!(anonymous_switch(text), None);
    }
    let (_dir, s, id, server) = setup().await;
    connect(&s, &server).await;
    for (cmd, mode) in [
        ("Utilise Codex pour cette demande", "codex-once"),
        ("Passe sur Codex", "codex"),
    ] {
        owner(&s, &id, cmd).await.unwrap();
        let content = anonymous_codex(&s, &id, "Question directe")
            .await
            .unwrap()
            .unwrap();
        let mut payload = json!({"text":content});
        attach(&s, &id, &mut payload).await;
        assert_eq!(payload["inference"]["mode"], mode);
        assert_eq!(payload["inference"]["anonymous"], true);
        s.turns
            .enqueue(
                &id,
                penelope_kernel::turn::TurnKind::Message,
                payload,
                None,
                0,
            )
            .await
            .unwrap();
        let turn = s.turns.claim("test").await.unwrap().unwrap();
        let choice = route(&s, &Local, &turn, None, "main", LOCAL).await.unwrap();
        assert_eq!(choice.model_id, MODEL);
        let mut req = request(&id);
        choice.provider.prepare_chat(&mut req).await.unwrap();
        assert!(req.tools.is_empty());
        assert_eq!(req.messages.len(), 2);
        assert_eq!(req.messages[1].text(), "Question directe");
        s.turns.complete(&turn).await.unwrap();
        if mode == "codex-once" {
            assert!(anonymous_codex(&s, &id, "suite").await.unwrap().is_none());
        }
    }
    owner(&s, &id, "Repasse sur MLX").await.unwrap();
    assert!(anonymous_codex(&s, &id, "suite").await.unwrap().is_none());
}
