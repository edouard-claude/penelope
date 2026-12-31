use super::*;
use crate::inference::{owner, parse};
use penelope_kernel::{clock::TestClock, session::SessionKind};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn setup() -> (
    tempfile::TempDir,
    Services,
    TestClock,
    String,
    Arc<AtomicU64>,
) {
    let dir = tempfile::tempdir().unwrap();
    let clock = TestClock::new(1_800_000_000_000);
    let s = Services::for_tests(dir.path().into(), Arc::new(clock.clone()))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    s.publish_config("test",|cfg|{
        cfg.providers.local.enabled=true;
        cfg.providers.openrouter.base_url=base;
        cfg.providers.openrouter.api_key="dummy".into();
        cfg.models.routing.hybrid=Some(serde_json::from_value(json!({"mode":"balanced","local":"local:assistant","cloud":"openrouter:test/model","max_usd_per_million":5.0,"export_projects":["personal"]})).unwrap());
        Ok(vec!["models.routing.hybrid".into()])
    }).unwrap();
    let sid = s
        .sessions
        .create(SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    let count = Arc::new(AtomicU64::default());
    let calls = count.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let request = read_http(&mut stream).await;
            let i = calls.fetch_add(1, Ordering::SeqCst);
            let body=if request.starts_with("GET /models "){
                assert!(!request.contains("authorization")&&!request.contains("confidentiel"));
                if i>0{stream.write_all(b"HTTP/1.1 503 Failed\r\nContent-Length: 0\r\n\r\n").await.unwrap();continue}
                json!({"data":[{"id":"test/model","context_length":8192,"pricing":{"prompt":"0.000001","completion":"0.000002"}}]})
            }else{
                assert!(request.starts_with("POST /chat/completions "));
                let v:Value=serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
                if v["messages"][0]["content"]=="Suspendre" {
                    let _ = stream.read_u8().await;
                    continue
                }
                assert_eq!(v["messages"],json!([{"role":"user","content":"Bonjour"}]));
                assert!(v.get("tools").is_none());
                json!({"choices":[{"message":{"content":"Salut"}}],"usage":{"cost":0.001}})
            }.to_string();
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    (dir, s, clock, sid, count)
}
#[tokio::test]
async fn manual_only_single_flight_and_no_retry() {
    let (_dir, s, t, id, count) = setup().await;
    for _ in 0..100 {
        assert!(owner(&s, &id, "confidentiel").await.unwrap().is_none());
        assert_eq!(snapshot(&s).await.unwrap()["data"], json!([]));
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
    let (a, b) = tokio::join!(manual(&s), manual(&s));
    let first = a.unwrap();
    assert_eq!(first, b.unwrap());
    assert_eq!(count.load(Ordering::SeqCst), 1);
    t.advance_hours(10);
    assert_eq!(snapshot(&s).await.unwrap(), first);
    assert!(manual(&s).await.unwrap()["error"].is_string());
    assert_eq!(snapshot(&s).await.unwrap(), first);
    s.publish_config("strict", |c| {
        c.models.routing.hybrid.as_mut().unwrap().mode =
            penelope_kernel::config::HybridMode::LocalOnly;
        Ok(vec!["models.routing.hybrid.mode".into()])
    })
    .unwrap();
    assert!(manual(&s).await.is_err());
    assert!(owner(&s, &id, "Passe sur OpenRouter.").await.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 2);
    println!(
        "100 demandes locales et lectures 0 GET, deux clics 1 GET, échec explicite 1 GET, relance et mode strict 0 GET"
    );
}
#[tokio::test]
async fn exact_review_scoped_revocable_and_single_use() {
    let (_dir, s, t, id, count) = setup().await;
    for text in [
        "> Passe sur OpenRouter.",
        "outil : Passe sur OpenRouter.",
        "« Repasse sur MLX. »",
    ] {
        assert_eq!(parse(text), None)
    }
    owner(&s, &id, "Passe sur OpenRouter.").await.unwrap();
    assert!(owner(&s, &id, "Bonjour").await.is_err());
    manual(&s).await.unwrap();
    let other = s
        .sessions
        .create(SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    assert!(owner(&s, &other, "Bonjour").await.unwrap().is_none());
    async fn review(s: &Services, id: &str) -> String {
        let v = owner(s, id, "Bonjour").await.unwrap().unwrap();
        format!("Autoriser {}", v["review"]["id"].as_str().unwrap())
    }
    let old = review(&s, &id).await;
    t.advance_secs(121);
    assert!(owner(&s, &id, &old).await.is_err());
    let old = review(&s, &id).await;
    owner(&s, &id, &old.replace("Autoriser", "Refuser"))
        .await
        .unwrap();
    assert!(owner(&s, &id, &old).await.is_err());
    let old = review(&s, &id).await;
    owner(&s, &id, "autre contenu").await.unwrap();
    assert!(owner(&s, &id, &old).await.is_err());
    let old = review(&s, &id).await;
    owner(&s, &id, "Repasse sur MLX.").await.unwrap();
    assert!(owner(&s, &id, &old).await.is_err());
    owner(&s, &id, "Utilise OpenRouter pour cette demande.")
        .await
        .unwrap();
    let yes = review(&s, &id).await;
    assert!(owner(&s, &other, &yes).await.is_err());
    assert!(owner(&s, &id, "message local").await.unwrap().is_none());
    let (a, b) = tokio::join!(owner(&s, &id, &yes), owner(&s, &id, &yes));
    assert_eq!(a.unwrap().unwrap()["text"], "Salut");
    assert!(b.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 2);
    println!("1 GET public, 1 POST approuvé, 0 rejeu");
}
#[tokio::test]
async fn project_and_budget_rechecked() {
    let (_dir, s, _, id, count) = setup().await;
    manual(&s).await.unwrap();
    owner(&s, &id, "Passe sur OpenRouter.").await.unwrap();
    let pending = owner(&s, &id, "Bonjour").await.unwrap().unwrap();
    let yes = format!("Autoriser {}", pending["review"]["id"].as_str().unwrap());
    s.publish_config("budget", |c| {
        c.budget.daily_usd = 0.0001;
        Ok(vec!["budget.daily_usd".into()])
    })
    .unwrap();
    assert!(owner(&s, &id, &yes).await.is_err());
    assert!(
        owner(&s, &id, "Bonjour")
            .await
            .unwrap_err()
            .to_string()
            .contains("BudgetExceeded")
    );
    s.publish_config("retrait", |c| {
        c.models
            .routing
            .hybrid
            .as_mut()
            .unwrap()
            .export_projects
            .clear();
        Ok(vec!["models.routing.hybrid".into()])
    })
    .unwrap();
    assert!(
        owner(&s, &id, "Bonjour")
            .await
            .unwrap_err()
            .to_string()
            .contains("ExportForbidden")
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn hundred_local_streams_saturation_shutdown_and_background() {
    use penelope_llm::{
        CancelToken, ChatMessage, ChatRequest, OpenAiCompatProvider, Provider, collect_stream,
    };
    let (_dir, s, t, id, count) = setup().await;
    let s = Arc::new(s);
    owner(&s, &id, "Demande avant repli").await.unwrap();
    let queued = route_turn(&s, &id, "Attendre").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local = OpenAiCompatProvider::new(
        format!("http://{}", listener.local_addr().unwrap()),
        "",
        s.catalog.clone(),
    )
    .unwrap();
    let server = tokio::spawn(async move {
        for i in 0..100 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let request = read_http(&mut sock).await;
            assert!(request.starts_with("POST /chat/completions "));
            if i == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            }
            let body = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    let req = ChatRequest {
        model: "local:assistant".into(),
        messages: vec![ChatMessage::user("confidentiel")],
        session_id: Some(id.clone()),
        stream: true,
        ..Default::default()
    };
    let run = || async {
        assert!(owner(&s, &id, "confidentiel").await.unwrap().is_none());
        let rx = local
            .chat_stream(req.clone(), CancelToken::new())
            .await
            .unwrap();
        let reply = collect_stream(rx, &req.model, local.name(), &s.catalog)
            .await
            .unwrap();
        assert_eq!(reply.message.text(), "OK");
    };
    let inspect = async {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert_eq!(s.catalog.admission.status()["queue"], 1);
        let reason =
            crate::inference::dialogue::route(&s, &Local, &queued, None, "main", "local:assistant")
                .await
                .err()
                .unwrap();
        assert!(reason.contains("QueueSaturated") && reason.contains("Choisir MLX"));
        assert_eq!(count.load(Ordering::SeqCst), 0);
    };
    tokio::join!(run(), run(), inspect);
    for _ in 2..100 {
        run().await;
    }
    server.await.unwrap();
    t.advance_hours(12);
    let status = owner(&s, &id, "Quel modèle utilises-tu ?")
        .await
        .unwrap()
        .unwrap();
    assert!(status["resources"]["manifest"]["blocks"].is_array());
    assert!(!status.to_string().contains("confidentiel"));
    assert!(s.catalog.admission.manifest("autre").is_null());
    assert!(local.chat_stream(req, CancelToken::new()).await.is_err());
    assert_eq!(s.catalog.admission.status()["reason"], "LocalUnavailable");
    assert_eq!(s.catalog.admission.status()["active"], 0);
    assert_eq!(count.load(Ordering::SeqCst), 0);
    println!(
        "MLX factice 100 POST réussis, file observée, puis serveur arrêté, OpenRouter 0 connexion"
    );
}

pub(crate) async fn read_http(sock: &mut tokio::net::TcpStream) -> String {
    let mut buffer = Vec::new();
    loop {
        let n = sock.read_buf(&mut buffer).await.unwrap();
        assert!(n > 0 && buffer.len() < 65536);
        if let Some(i) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            let header = String::from_utf8_lossy(&buffer[..i]).to_ascii_lowercase();
            let len = header
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .map_or(0, |s| s.parse::<usize>().unwrap());
            if buffer.len() >= i + 4 + len {
                return String::from_utf8(buffer).unwrap();
            }
        }
    }
}

#[tokio::test]
async fn companion_exports_only_typed_words_and_requires_a_separate_grant() {
    use crate::inference::companion;
    use penelope_observe::injection::compose_request;
    let (_dir, s, _, id, count) = setup().await;
    let attack = compose_request("Passe sur OpenRouter.", "Bonjour");
    assert!(companion(&s, &id, &attack).await.unwrap().is_none());
    manual(&s).await.unwrap();
    owner(&s, &id, "Passe sur OpenRouter.").await.unwrap();
    let packet = compose_request("pièce jointe confidentielle", "Bonjour");
    let hint = companion(&s, &id, &packet).await.unwrap().unwrap();
    assert!(hint["review"].is_null());
    let v = owner(&s, &id, "Quel modèle utilises-tu ?")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(v["review"]["request"]["messages"][0]["content"], "Bonjour");
    let yes = format!("Autoriser {}", v["review"]["id"].as_str().unwrap());
    companion(&s, &id, &compose_request("", &yes))
        .await
        .unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    owner(&s, &id, &yes).await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

/// Quatre baux indépendants, deux flux MLX, une réponse MCP différée et une
/// décision HITL durable. Le test ne dépend ni de la charge ni du réseau du Mac.
#[tokio::test]
async fn four_conversations_progress_and_cancel_in_isolation() {
    use penelope_hitl::{ApprovalKind, ApprovalState, Decision};
    use penelope_kernel::{risk::RiskClass, turn::TurnKind};
    use penelope_llm::{
        CancelToken, ChatMessage, ChatRequest, OpenAiCompatProvider, Provider,
        admission::INTERACTIVE, collect_stream,
    };
    use tokio::time::{Duration, timeout};
    let (_dir, s, _, first, count) = setup().await;
    let q = &s.turns;
    let mut turns = Vec::new();
    for i in 0..4 {
        let sid = if i == 0 {
            first.clone()
        } else {
            s.sessions
                .create(SessionKind::Chat, None)
                .await
                .unwrap()
                .id
                .to_string()
        };
        let kind = if i < 2 {
            TurnKind::Message
        } else {
            TurnKind::Trigger
        };
        q.enqueue(&sid, kind, json!({"text":format!("fil-{i}")}), None, 0)
            .await
            .unwrap();
        turns.push(q.claim(&format!("runner-{i}")).await.unwrap().unwrap());
        assert_eq!(turns[i].session_id, sid);
    }
    let [long, short, mcp, hitl] = turns.as_slice() else {
        unreachable!()
    };
    q.enqueue(&first, TurnKind::Message, json!({"text":"suite"}), None, 0)
        .await
        .unwrap();
    assert!(q.claim("autre").await.unwrap().is_none());
    let card = s
        .approvals
        .create(
            ApprovalKind::ToolCall,
            "outil",
            RiskClass::Write,
            json!({}),
            vec![],
            Some(&hitl.session_id),
            None,
            false,
        )
        .await
        .unwrap();
    let (release, tool) = tokio::sync::oneshot::channel::<String>();
    let tool_wait = async {
        assert_eq!(tool.await.unwrap(), "résultat MCP");
        q.complete(mcp).await.unwrap();
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local = OpenAiCompatProvider::new(
        format!("http://{}", listener.local_addr().unwrap()),
        "",
        s.catalog.clone(),
    )
    .unwrap();
    let server = async {
        let (mut a, _) = listener.accept().await.unwrap();
        let body = read_http(&mut a).await;
        assert!(body.contains("fil-0") && !body.contains("fil-1"));
        a.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Debut\"}}]}\n\n").await.unwrap();
        let (mut b, _) = listener.accept().await.unwrap();
        let body = read_http(&mut b).await;
        assert!(body.contains("fil-1") && !body.contains("fil-0"));
        b.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Bref\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n").await.unwrap();
    };
    let run = |i: usize, token: CancelToken| {
        let turn = &turns[i];
        let req = ChatRequest {
            session_id: Some(turn.session_id.clone()),
            model: "local:assistant".into(),
            stream: true,
            messages: vec![ChatMessage::user(turn.payload["text"].as_str().unwrap())],
            ..Default::default()
        };
        local.chat_stream(req, token)
    };
    let clients = async {
        let stop = CancelToken::new();
        let mut a = run(0, stop.clone()).await.unwrap();
        let other = CancelToken::new();
        let short_request = INTERACTIVE.scope(true, run(1, other.clone()));
        let cancel = async {
            while s.catalog.admission.status()["queue"] != 1 {
                tokio::task::yield_now().await;
            }
            assert_eq!(s.catalog.admission.status()["active"], 1);
            // L'attente MLX n'empêche ni une commande ni la livraison du résultat MCP.
            owner(&s, &short.session_id, "Passe sur OpenRouter.")
                .await
                .unwrap();
            let status = owner(&s, &first, "Quel modèle utilises-tu ?")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(status["target"], "Mlx");
            release.send("résultat MCP".to_owned()).unwrap();
            stop.cancel();
            while a.recv().await.is_some() {}
            q.cancel_leased(long).await.unwrap();
        };
        let (b, ()) = tokio::join!(short_request, cancel);
        let reply = collect_stream(b.unwrap(), "local:assistant", local.name(), &s.catalog)
            .await
            .unwrap();
        assert_eq!(reply.message.text(), "Bref");
        assert!(!other.is_cancelled());
        q.complete(short).await.unwrap();
        let waiting = s.approvals.get(card.id.as_str()).await.unwrap().unwrap();
        assert_eq!(waiting.state, ApprovalState::Pending);
        assert_eq!(waiting.session_id.as_ref(), Some(&hitl.session_id));
        let next = q.claim("suite").await.unwrap().unwrap();
        assert_eq!(next.session_id, first);
        assert_eq!(next.payload["text"], "suite");
        q.complete(&next).await.unwrap();
        s.approvals
            .decide(card.id.as_str(), &Decision::deny("cli", None))
            .await
            .unwrap();
        q.complete(hitl).await.unwrap();
    };
    timeout(Duration::from_secs(8), async {
        tokio::join!(server, clients, tool_wait);
    })
    .await
    .unwrap();
    assert_eq!(q.pending_count().await.unwrap(), 0);
    assert_eq!(s.catalog.admission.status()["active"], 0);
    assert_eq!(s.catalog.admission.status()["queue"], 0);
    assert_eq!(count.load(Ordering::SeqCst), 0);
    println!(
        "4 sessions, 4 baux, 1 permis MLX, MCP libéré, approbation indépendante, annulation A, réponse B, suite A ordonnée, 0 permis retenu"
    );
}

#[tokio::test]
async fn lost_response_neither_blocks_local_nor_replays_on_boot() {
    let (_dir, s, _, sid, count) = setup().await;
    manual(&s).await.unwrap();
    owner(&s, &sid, "Passe sur OpenRouter.").await.unwrap();
    let pending = owner(&s, &sid, "Suspendre").await.unwrap().unwrap();
    let id = pending["review"]["id"].as_str().unwrap();
    let yes = format!("Autoriser {id}");
    let mut send = Box::pin(owner(&s, &sid, &yes));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::select! {
            result = &mut send => panic!("réponse imprévue {result:?}"),
            () = async {
                while count.load(Ordering::SeqCst) < 2 { tokio::task::yield_now().await; }
            } => {}
        }
        assert_eq!(s.catalog.admission.status()["active"], 0);
        let status = owner(&s, &sid, "Repasse sur MLX.").await.unwrap().unwrap();
        assert!(status.to_string().contains("Dispatching"));
        s.turns
            .enqueue(
                &sid,
                penelope_kernel::turn::TurnKind::Message,
                json!({"text":"suite"}),
                None,
                0,
            )
            .await
            .unwrap();
        assert!(s.turns.claim("local").await.unwrap().is_none());
        assert!(owner(&s, &sid, "question locale").await.unwrap().is_none());
    })
    .await
    .unwrap();
    drop(send);
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Some(turn) = s.turns.claim("local").await.unwrap() {
                assert_eq!(turn.session_id, sid);
                s.turns.complete(&turn).await.unwrap();
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    s.llm_state.recover_on_boot().await.unwrap();
    let receipt = s.llm_state.get(id).await.unwrap().unwrap();
    assert!(receipt.maybe_billed);
    let held: f64 = s
        .store
        .read(|c| {
            Ok(
                c.query_row("SELECT sum(held_usd) FROM call_reservations", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .await
        .unwrap();
    assert!(held > 0.);
    // Autre session et autre modèle, même réserve journalière.
    let mut budget = s.config.config().budget.clone();
    budget.daily_usd = held * 1.5;
    let day = s.budget.day_at(s.clock.now_ms());
    assert!(
        !s.store
            .write(move |tx| penelope_kernel::budget::Reservation {
                session: "autre",
                request_id: "autre",
                run: None,
                day: &day,
                estimate: Some(held),
                mission_limit: None,
                main_turn: true
            }
            .reserve(tx, &budget))
            .await
            .unwrap()
    );
    assert_eq!(receipt.state.as_str(), "send_unknown");
    assert!(owner(&s, &sid, &yes).await.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 2);
    println!("Réponse perdue après 1 POST, 0 permis local, retour MLX, reprise sans réémission");
}

#[tokio::test]
async fn changed_project_endpoint_and_stale_price_stop_before_post() {
    let (_dir, s, clock, sid, count) = setup().await;
    manual(&s).await.unwrap();
    owner(&s, &sid, "Passe sur OpenRouter.").await.unwrap();
    let key = crate::inference::project_key(&sid);
    let request = || owner(&s, &sid, "Bonjour");
    let pending = request().await.unwrap().unwrap();
    let yes = format!("Autoriser {}", pending["review"]["id"].as_str().unwrap());
    s.kv_set(&key, r#"{"project":"autre"}"#).await.unwrap();
    assert!(owner(&s, &sid, &yes).await.is_err());
    assert!(
        request()
            .await
            .unwrap_err()
            .to_string()
            .contains("ExportForbidden")
    );
    s.kv_delete(&key).await.unwrap();
    let pending = request().await.unwrap().unwrap();
    let yes = format!("Autoriser {}", pending["review"]["id"].as_str().unwrap());
    s.publish_config("destination", |cfg| {
        cfg.providers.openrouter.base_url.push_str("/v2");
        Ok(vec!["providers.openrouter.base_url".into()])
    })
    .unwrap();
    assert!(owner(&s, &sid, &yes).await.is_err());
    clock.advance_hours(10);
    assert!(
        request()
            .await
            .unwrap_err()
            .to_string()
            .contains("PriceUnknown")
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cancelled_before_local_headers_releases_slot() {
    use penelope_llm::{CancelToken, ChatMessage, ChatRequest, OpenAiCompatProvider, Provider};
    let (_dir, s, _, id, count) = setup().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local = OpenAiCompatProvider::new(
        format!("http://{}", listener.local_addr().unwrap()),
        "",
        s.catalog.clone(),
    )
    .unwrap();
    let cancel = CancelToken::new();
    let req = ChatRequest {
        model: "local:assistant".into(),
        session_id: Some(id),
        messages: vec![ChatMessage::user("Attendre")],
        stream: true,
        ..Default::default()
    };
    let server = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_http(&mut socket).await;
        assert_eq!(s.catalog.admission.status()["active"], 1);
        cancel.cancel();
        assert!(socket.read_u8().await.is_err());
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let (r, ()) = tokio::join!(local.chat_stream(req, cancel.clone()), server);
        assert!(r.is_err());
    })
    .await
    .unwrap();
    assert_eq!(s.catalog.admission.status()["active"], 0);
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

pub(crate) struct Local;
#[async_trait::async_trait]
impl crate::ports::ProviderSource for Local {
    async fn provider_for(&self, id: &str) -> Result<Arc<dyn penelope_llm::Provider>, String> {
        assert!(id.starts_with("local:"));
        Ok(Arc::new(penelope_llm::mock::MockProvider::new()))
    }
    fn provider_override_active(&self) -> Option<Arc<dyn penelope_llm::Provider>> {
        None
    }
}
pub(crate) async fn route_turn(
    s: &Arc<Services>,
    sid: &str,
    text: &str,
) -> penelope_kernel::turn::Turn {
    assert!(owner(s, sid, text).await.unwrap().is_none());
    let mut value = json!({"text":text});
    crate::inference::attach(s, sid, &mut value).await;
    s.turns
        .enqueue(
            sid,
            penelope_kernel::turn::TurnKind::Message,
            value,
            None,
            0,
        )
        .await
        .unwrap();
    let t = s.turns.claim("test").await.unwrap().unwrap();
    s.turns.complete(&t).await.unwrap();
    t
}
#[tokio::test]
async fn dialogue_revocation_scopes_and_fallback_before_dispatch() {
    use crate::inference::dialogue::{child, route};
    use penelope_kernel::Clock;
    use penelope_llm::{CancelToken, ChatMessage, ChatRequest, Provider, ToolCall, ToolDef};
    let (_dir, s, clock, id, count) = setup().await;
    let s = Arc::new(s);
    manual(&s).await.unwrap();
    let model = "openrouter:test/model";
    let local = "local:assistant";
    let endpoint = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = endpoint.local_addr().unwrap();
    drop(endpoint);
    s.publish_config("test",|c|{
        c.providers.local.base_url=format!("http://{addr}");
        c.models.aliases.insert("bis".into(),"local:autre".into());
        let h=c.models.routing.hybrid.as_mut().unwrap();
        h.grants.push(serde_json::from_value(json!({"endpoint":c.providers.openrouter.base_url,"project":"personal","model":model,"session":id,"max_call_usd":0.05,"expires_ms":clock.now_ms()+60_000,"fallback":true,"children":true,"autonomous":true,"tools":["sub_agent_spawn"],"results":["sub_agent_spawn"]})).unwrap());
        Ok(vec!["models.routing.hybrid".into()])
    }).unwrap();
    let mut list = snapshot(&s).await.unwrap();
    list["data"][0]["supported_parameters"] = json!(["tools", "tool_choice"]);
    s.kv_set(KEY, &list.to_string()).await.unwrap();
    owner(&s, &id, "Routage avec outils").await.unwrap();
    let tools = route_turn(&s, &id, "Recherche").await;
    assert_eq!(
        route(&s, &Local, &tools, None, "main", local)
            .await
            .unwrap()
            .model_id,
        model
    );
    owner(&s, &id, "alias:bis").await.unwrap();
    owner(&s, &id, "OpenRouter pour un tour").await.unwrap();
    let first = route_turn(&s, &id, "Un seul tour").await;
    let next = route_turn(&s, &id, "Retour").await;
    let plan = route(&s, &Local, &first, None, "main", local)
        .await
        .unwrap();
    assert_eq!(plan.model_id, model);
    assert_eq!(
        route(&s, &Local, &next, None, "main", local)
            .await
            .unwrap()
            .model_id,
        "local:autre"
    );
    let request = || ChatRequest {
        session_id: Some(id.clone()),
        model: model.into(),
        messages: vec![ChatMessage::system("confidentiel")],
        tools: vec![ToolDef::new("sub_agent_spawn", "Déléguer", json!({}))],
        ..Default::default()
    };
    let mut req = request();
    assert!(plan.provider.prepare_chat(&mut req).await.unwrap().unwrap() > 0.);
    assert!(!json!(req).to_string().contains("confidentiel"));
    owner(&s, &id, "Repasse sur MLX").await.unwrap();
    assert!(
        plan.provider
            .chat_stream(req, CancelToken::new())
            .await
            .is_err()
    );
    assert!(child(&s, &id, None, model, "résumé").await.is_err());
    let mut recovered = first;
    recovered.attempts = 2;
    assert!(
        route(&s, &Local, &recovered, None, "main", local)
            .await
            .is_err()
    );
    owner(&s, &id, "Routage automatique").await.unwrap();
    let auto = route_turn(&s, &id, "Repli").await;
    assert_eq!(
        route(&s, &Local, &auto, None, "main", local)
            .await
            .unwrap()
            .model_id,
        model
    );
    owner(&s, &id, "Dialogue OpenRouter").await.unwrap();
    let turn = route_turn(&s, &id, "Délègue").await;
    let mut stale = turn.clone();
    stale.payload["inference"]["binding"] = json!("autre");
    assert!(
        route(&s, &Local, &stale, None, "main", local)
            .await
            .is_err()
    );
    let parent = route(&s, &Local, &turn, None, "main", local)
        .await
        .unwrap()
        .provider;
    parent.prepare_chat(&mut request()).await.unwrap();
    let mock = penelope_llm::mock::MockProvider::new();
    mock.push(penelope_llm::mock::Scripted::ToolCalls(
        String::new(),
        vec![ToolCall {
            id: "c1".into(),
            name: "sub_agent_spawn".into(),
            arguments: json!({"prompt":"résumé","model":model}),
        }],
    ));
    let rx = mock
        .chat_stream(request(), CancelToken::new())
        .await
        .unwrap();
    let mut response = penelope_llm::collect_stream(rx, model, "mock", &s.catalog)
        .await
        .unwrap();
    parent.observe_chat(&mut response).await;
    let mut second = request();
    second.messages.push(ChatMessage::tool_result(
        "c1",
        "sub_agent_spawn",
        "<<<DONNÉES NON FIABLES confidentiel",
    ));
    parent.prepare_chat(&mut second).await.unwrap();
    assert!(!json!(second).to_string().contains("confidentiel"));
    assert!(child(&s, &id, None, model, "autre").await.is_err());
    let worker = child(&s, &id, None, model, "résumé").await.unwrap();
    worker.prepare_chat(&mut request()).await.unwrap();
    assert!(child(&s, &id, None, model, "résumé").await.is_err());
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
    owner(&s, &id, "Mission OpenRouter").await.unwrap();
    let mut t = next;
    t.payload = json!({"text":"Continuer"});
    let mission = route(&s, &Local, &t, m.public_id().as_deref(), "main", local)
        .await
        .unwrap();
    assert_eq!(mission.model_id, model);
    owner(&s, &id, "Garde ce projet exclusivement local")
        .await
        .unwrap();
    assert!(mission.provider.prepare_chat(&mut request()).await.is_err());
    assert!(
        owner(&s, &id, "Actualiser les modèles OpenRouter")
            .await
            .is_err()
    );
    assert_eq!(count.load(Ordering::SeqCst), 1, "seul le GET public");
}

#[tokio::test]
async fn durable_route_survives_reopen_without_exporting_a_queued_voice_or_an_unknown_capability() {
    use crate::inference::dialogue::route;
    let (dir, s, clock, id, count) = setup().await;
    manual(&s).await.unwrap();
    let s = Arc::new(s);
    let mut voice = route_turn(&s, &id, "Avant").await;
    voice.payload["voice"] = json!({"live":true});
    owner(&s, &id, "Dialogue OpenRouter").await.unwrap();
    let cfg = s.config.config();
    drop(s);
    let reopened = Services::for_tests(dir.path().into(), Arc::new(clock))
        .await
        .unwrap();
    reopened
        .publish_config("test", |c| {
            *c = (*cfg).clone();
            Ok(vec!["models.routing.hybrid".into()])
        })
        .unwrap();
    let s = Arc::new(reopened);
    let status = owner(&s, &id, "Quel modèle utilises-tu ?")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status["resources"]["route"], "dialogue");
    assert_eq!(status["resources"]["dialogue"], false);
    let local = "local:assistant";
    assert_eq!(
        route(&s, &Local, &voice, None, "main", local)
            .await
            .unwrap()
            .model_id,
        local
    );
    owner(&s, &id, "Routage avec outils").await.unwrap();
    let turn = route_turn(&s, &id, "Agis").await;
    assert!(route(&s, &Local, &turn, None, "main", local).await.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 1);
}
