//! Bout en bout sur la vraie socket : `chat.stream` puis `chat.send`, comme la CLI.

use penelope_app::services::Services;
use penelope_daemon::runtime::Daemon;
use penelope_kernel::api::{RpcRequest, method};
use penelope_kernel::clock::SystemClock;
use penelope_llm::mock::MockProvider;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

async fn start() -> (tempfile::TempDir, Arc<Daemon>, Arc<MockProvider>) {
    // Chemin court : une socket Unix est limitée à ~104 octets.
    let dir = tempfile::Builder::new()
        .prefix("pen")
        .tempdir_in("/tmp")
        .unwrap();
    let s = Arc::new(
        Services::for_tests(dir.path().to_path_buf(), Arc::new(SystemClock))
            .await
            .unwrap(),
    );
    let d = Arc::new(Daemon::from_services(s));
    let p = Arc::new(MockProvider::new());
    d.set_provider_override(p.clone());
    tokio::spawn(penelope_daemon::runner::run_pool(d.clone()));
    tokio::spawn(penelope_daemon::rpc::serve(d.core.clone()));
    // Attendre que la socket accepte : le fichier existe entre `bind` et `listen`, une
    // connexion à ce moment-là est refusée.
    let sock = d.services.platform.dirs.socket_path();
    for _ in 0..250 {
        if penelope_platform::ipc::connect(&sock).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    (dir, d, p)
}

/// Comme la CLI : le jeton de session du daemon accompagne la requête (#91).
async fn exchange(d: &Daemon, req: RpcRequest) -> Vec<Value> {
    let sock = d.services.platform.dirs.socket_path();
    let req = req.with_auth(penelope_platform::ipc::read_token(&sock));
    exchange_raw(d, req).await
}

async fn exchange_raw(d: &Daemon, req: RpcRequest) -> Vec<Value> {
    let sock = d.services.platform.dirs.socket_path();
    let stream = penelope_platform::ipc::connect(&sock).await.unwrap();
    let (read, mut write) = stream.into_split();
    let mut body = serde_json::to_string(&req).unwrap();
    body.push('\n');
    write.write_all(body.as_bytes()).await.unwrap();
    let mut lines = BufReader::new(read).lines();
    let mut out = Vec::new();
    loop {
        let line = tokio::time::timeout(Duration::from_secs(30), lines.next_line())
            .await
            .expect("le daemon doit répondre")
            .unwrap()
            .expect("connexion fermée trop tôt");
        let v: Value = serde_json::from_str(&line).unwrap();
        let is_final = !v["id"].is_null();
        out.push(v);
        if is_final {
            return out;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chat_stream_sends_deltas_then_the_final_answer() {
    let (_dir, d, p) = start().await;
    p.reply("Bonjour depuis la socket.");

    let lines = exchange(
        &d,
        RpcRequest::new(
            7,
            method::CHAT_STREAM,
            json!({"text": "bonjour, fais le point"}),
        ),
    )
    .await;

    let deltas: String = lines
        .iter()
        .filter(|l| l["params"]["type"] == "delta")
        .filter_map(|l| l["params"]["text"].as_str())
        .collect();
    assert_eq!(deltas, "Bonjour depuis la socket.");

    let last = lines.last().unwrap();
    assert_eq!(last["id"], 7);
    assert_eq!(last["result"]["outcome"], "answered");
    assert_eq!(last["result"]["text"], "Bonjour depuis la socket.");

    // `chat.send` sur la même session courante : l'historique suit. Le premier message
    // était « simple », rien n'est collant : le second repasse par le classifieur.
    p.reply("Toujours là.");
    let lines = exchange(
        &d,
        RpcRequest::new(8, method::CHAT_SEND, json!({"text": "tu es là ?"})),
    )
    .await;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["result"]["text"], "Toujours là.");
    let seen: Vec<String> = p
        .requests()
        .last()
        .unwrap()
        .messages
        .iter()
        .map(|m| m.text())
        .collect();
    assert!(
        seen.iter()
            .any(|t| t.ends_with("\n\nbonjour, fais le point")),
        "{seen:?}"
    );

    d.handle.shutdown();
}

/// `chat.stream` ne double jamais la réponse finale d'une notification `done` : l'issue
/// du tour sautée dans la boucle l'était aussi dans la vidange qui suit la fin, selon
/// la branche que `select!` tirait (une fois sur deux environ, relevé du lot s-rpc).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chat_stream_never_sends_a_done_notification() {
    let (_dir, d, p) = start().await;
    for id in 0..16 {
        p.reply("Présent.");
        let lines = exchange(
            &d,
            RpcRequest::new(id, method::CHAT_STREAM, json!({"text": "tu es là ?"})),
        )
        .await;
        assert_eq!(lines.last().unwrap()["result"]["text"], "Présent.");
        let done: Vec<_> = lines
            .iter()
            .filter(|l| l["params"]["type"] == "done")
            .collect();
        assert!(done.is_empty(), "tour {id} : {lines:?}");
    }
    d.handle.shutdown();
}

/// #91 : sans jeton, ou avec un mauvais, la socket refuse et n'exécute rien ; le jeton
/// n'apparaît pas dans `doctor`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_without_the_session_token_is_refused() {
    let (_dir, d, _p) = start().await;
    let before = d.services.config.config().sandbox.default_profile.clone();
    let set = |auth: Option<&str>| {
        RpcRequest::new(
            3,
            method::CONFIG_SET,
            json!({"path": "sandbox.default_profile", "value": "readonly"}),
        )
        .with_auth(auth.map(String::from))
    };
    for auth in [None, Some("0000"), Some("")] {
        let lines = exchange_raw(&d, set(auth)).await;
        let err = lines[0]["error"]["message"].as_str().unwrap_or_default();
        assert!(err.starts_with("unauthorized"), "{auth:?} : {lines:?}");
    }
    assert_eq!(
        d.services.config.config().sandbox.default_profile,
        before,
        "rien n'a été écrit"
    );

    let sock = d.services.platform.dirs.socket_path();
    let token = penelope_platform::ipc::read_token(&sock).expect("jeton écrit");
    let lines = exchange(&d, RpcRequest::new(4, method::DOCTOR, json!({}))).await;
    assert!(lines[0]["result"].is_array(), "{lines:?}");
    assert!(
        !lines[0].to_string().contains(&token),
        "le jeton ne sort pas"
    );
    d.handle.shutdown();
}

/// #100 : un client de flux qui ferme sa connexion (Ctrl-C, terminal fermé, SSH coupé)
/// arrête son tour : issue `cancelled` en moins de deux secondes, plus aucun appel au
/// fournisseur ensuite.
///
/// Chaque appel au fournisseur dure 5 s. À 300 ms, le tour entier tenait en 0,9 s : sur une
/// CI chargée il finissait avant le départ du client et le test rendait `Answered` (main,
/// 12/11). La durée longue a montré le défaut que la courte cachait : le classifieur de
/// complexité, premier appel du tour, ignorait l'annulation et se laissait attendre.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_client_that_leaves_cancels_its_turn() {
    use penelope_llm::mock::Scripted;
    use penelope_llm::types::ToolCall;
    let (_dir, d, p) = start().await;
    p.slow(Duration::from_secs(5));
    p.push(Scripted::ToolCalls(
        String::new(),
        vec![ToolCall {
            id: "c1".into(),
            name: "time_now".into(),
            arguments: json!({}),
        }],
    ));
    p.reply("jamais lu");

    let sock = d.services.platform.dirs.socket_path();
    let stream = penelope_platform::ipc::connect(&sock).await.unwrap();
    let (_read, mut write) = stream.into_split();
    let req = RpcRequest::new(
        9,
        method::CHAT_STREAM,
        json!({"text": "liste tout et résume chaque fichier en détail"}),
    )
    .with_auth(penelope_platform::ipc::read_token(&sock));
    let mut body = serde_json::to_string(&req).unwrap();
    body.push('\n');
    write.write_all(body.as_bytes()).await.unwrap();
    // Le tour apparaît dans la file quand le daemon a lu la requête : attendu jusqu'à 5 s,
    // 150 ms fixes ne suffisaient pas sur la CI chargée (main, 14/10).
    let mut turn_id = None;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        turn_id = d
            .services
            .store
            .read(|c| {
                use penelope_store::rusqlite::OptionalExtension;
                Ok(c.query_row(
                    "SELECT id FROM turn_queue ORDER BY enqueued_at DESC, rowid DESC LIMIT 1",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
            })
            .await
            .unwrap();
        if turn_id.is_some() {
            break;
        }
    }
    let turn_id = turn_id.expect("tour mis en file");
    let outcome = d.bus.wait_for(&turn_id);
    let left = std::time::Instant::now();
    drop(write);
    drop(_read);

    let out = tokio::time::timeout(Duration::from_secs(5), outcome)
        .await
        .expect("le tour s'arrête")
        .unwrap();
    assert_eq!(out, penelope_agent::TurnOutcome::Cancelled);
    assert!(
        left.elapsed() < Duration::from_secs(2),
        "{:?}",
        left.elapsed()
    );
    let calls = p.call_count();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(p.call_count(), calls, "plus d'appel au fournisseur");
    d.handle.shutdown();
}

/// Client parti avant que son tour soit actif : `closed` se résout à l'instant voulu, sans
/// dépendre de la vitesse de la machine. Rend l'identifiant du tour, et le tour réclamé si
/// `claim` est vrai.
async fn leave_early(
    d: &Arc<Daemon>,
    claim: bool,
) -> (String, Option<penelope_kernel::turn::Turn>) {
    let rpc = penelope_daemon::rpc::Rpc::new(d.core.clone());
    let left = std::sync::Mutex::new((String::new(), None));
    let closed = async {
        let id: String = d
            .services
            .store
            .read(|c| Ok(c.query_row("SELECT id FROM turn_queue", [], |r| r.get(0))?))
            .await
            .unwrap();
        let turn = match claim {
            true => d.services.turns.claim("runner-test").await.unwrap(),
            false => None,
        };
        *left.lock().unwrap() = (id, turn);
    };
    let req = RpcRequest::new(1, method::CHAT_STREAM, json!({"text": "bonjour"}));
    rpc.handle_streaming(req, &mut Vec::new(), closed)
        .await
        .unwrap();
    left.into_inner().unwrap()
}

async fn idle() -> (tempfile::TempDir, Arc<Daemon>, Arc<MockProvider>) {
    let dir = tempfile::tempdir().unwrap();
    let s = Services::for_tests(dir.path().to_path_buf(), Arc::new(SystemClock))
        .await
        .unwrap();
    let d = Arc::new(Daemon::from_services(Arc::new(s)));
    let p = Arc::new(MockProvider::new());
    d.set_provider_override(p.clone());
    (dir, d, p)
}

/// CI de `main` rouge sur macOS (29/12, deux fois) : le client part entre la réclamation du
/// tour par un runner et son inscription sur le bus. L'annulation se perdait, le tour
/// tournait et facturait pour personne.
#[tokio::test]
async fn a_client_that_leaves_between_claim_and_start_cancels_its_turn() {
    let (_dir, d, p) = idle().await;
    p.reply("jamais lu");
    let (_, turn) = leave_early(&d, true).await;
    let turn = turn.expect("tour réclamé");
    let out = penelope_daemon::runner::process(&d, turn, Duration::from_secs(15)).await;
    assert_eq!(out, penelope_agent::TurnOutcome::Cancelled);
    assert_eq!(p.call_count(), 0, "aucun appel au fournisseur");
}

/// Même départ, tour encore en file : personne ne le réclamera, ceux qui attendent son issue
/// la reçoivent quand même.
#[tokio::test]
async fn a_client_that_leaves_before_the_claim_publishes_the_cancellation() {
    let (_dir, d, _p) = idle().await;
    let (id, _) = leave_early(&d, false).await;
    let out = tokio::time::timeout(Duration::from_secs(5), d.bus.wait_for(&id))
        .await
        .expect("issue publiée")
        .unwrap();
    assert_eq!(out, penelope_agent::TurnOutcome::Cancelled);
    assert!(
        d.services
            .turns
            .claim("runner-test")
            .await
            .unwrap()
            .is_none()
    );
}

/// Du commentaire SSE de MLX à la socket du worker, sans fragment de texte parasite.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mlx_prefill_reaches_the_chat_socket() {
    use penelope_llm::{Catalog, OpenAiCompatProvider};
    use tokio::io::AsyncReadExt;
    let (_dir, d, _) = start().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    d.set_provider_override(Arc::new(
        OpenAiCompatProvider::new(base, "", Catalog::new()).unwrap(),
    ));
    let server = tokio::spawn(async move {
        let mut replies = ["Bonjour"].into_iter();
        while replies.len() > 0 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut length = 0;
            let mut embedding = false;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                embedding |= line.starts_with("POST /embeddings ");
                if line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse::<usize>().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; length]).await.unwrap();
            if embedding {
                socket
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await
                    .unwrap();
                continue;
            }
            let text = replies.next().unwrap();
            let data =
                json!({"choices":[{"index":0,"delta":{"content":text},"finish_reason":"stop"}]});
            let body = format!(": keepalive 42/50\n\ndata: {data}\n\ndata: [DONE]\n\n");
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    let lines = exchange(
        &d,
        RpcRequest::new(
            7,
            method::CHAT_STREAM,
            json!({"text":"bonjour, fais le point"}),
        ),
    )
    .await;
    assert_eq!(
        lines.last().unwrap()["result"]["text"],
        "Bonjour",
        "{lines:?}"
    );
    let progress = lines
        .iter()
        .find(|l| l["params"]["type"] == "prefill")
        .unwrap();
    assert!(progress["params"]["text"].is_null());
    assert_eq!(
        progress["params"]["session_id"],
        lines.last().unwrap()["result"]["session"]
    );
    server.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn guarded_dialogue_streams_tools_history_then_returns_to_mlx() {
    use tokio::io::AsyncReadExt;
    let (_dir, d, p) = start().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let s = &d.services;
    s.publish_config("test",|cfg|{
        cfg.providers.local.enabled=true;
        cfg.providers.openrouter.base_url=base.clone();
        cfg.providers.openrouter.api_key="dummy".into();
        cfg.models.routing.hybrid=Some(serde_json::from_value(json!({
            "mode":"balanced","local":"local:assistant","cloud":"openrouter:test/model","max_usd_per_million":5.0,"export_projects":["personal"],
            "grants":[{"endpoint":base,"model":"openrouter:test/model","project":"personal","expires_ms":4102444800000_i64,"max_call_usd":0.1,"history":true,"tools":["tool_search"],"transcripts":true}]
        })).unwrap());
        Ok(vec!["models.routing.hybrid".into()])
    }).unwrap();
    let server = tokio::spawn(async move {
        let mut bodies = vec![];
        for n in 0..=4 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buffer = Vec::new();
            let body = loop {
                let n = sock.read_buf(&mut buffer).await.unwrap();
                assert!(n > 0 && buffer.len() < 65536);
                if let Some(i) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&buffer[..i]).to_ascii_lowercase();
                    let len = headers
                        .lines()
                        .find_map(|s| s.strip_prefix("content-length: "))
                        .map_or(0, |v| v.parse::<usize>().unwrap());
                    if buffer.len() >= i + 4 + len {
                        break buffer[i + 4..].to_vec();
                    }
                }
            };
            let (mime, data) = if n == 0 {
                ("application/json",json!({"data":[{"id":"test/model","context_length":32768,"supported_parameters":["tools","tool_choice"],"pricing":{"prompt":"0.000001","completion":"0.000002"}}]}).to_string())
            } else {
                bodies.push(serde_json::from_slice::<Value>(&body).unwrap());
                let (delta, finish) = if n == 1 {
                    (
                        json!({"tool_calls":[{"index":0,"id":"call1","type":"function","function":{"name":"tool_search","arguments":"{\"query\":\"agenda\"}"}}]}),
                        "tool_calls",
                    )
                } else {
                    (json!({"content":format!("Retour {n}")}), "stop")
                };
                let chunk = json!({"id":format!("gen-{n}"),"model":"test/model","choices":[{"index":0,"delta":delta,"finish_reason":finish}],"usage":{"prompt_tokens":100,"completion_tokens":5,"cost":0.001}});
                (
                    "text/event-stream",
                    format!("data: {chunk}\n\ndata: [DONE]\n\n"),
                )
            };
            sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).as_bytes()).await.unwrap();
        }
        bodies
    });
    penelope_app::catalog_refresh::manual(s).await.unwrap();
    let chat = |text: &str| {
        exchange(
            &d,
            RpcRequest::new(91, method::CHAT_STREAM, json!({"text":text})),
        )
    };
    p.reply("Donnée locale");
    chat("Ancienne demande locale").await;
    chat("Dialogue OpenRouter").await;
    for (text, reply) in [("Cherche un outil", "Retour 2"), ("Continue", "Retour 3")] {
        let lines = chat(text).await;
        assert_eq!(lines.last().unwrap()["result"]["text"], reply, "{lines:?}");
        assert!(lines.iter().any(|l| l["params"]["type"] == "delta"));
    }
    let voice = exchange(
        &d,
        RpcRequest::new(
            92,
            method::CHAT_STREAM,
            json!({"text":"Parole","voice":true,"generation":"test"}),
        ),
    )
    .await;
    assert_eq!(
        voice.last().unwrap()["result"]["text"],
        "Retour 4",
        "{voice:?}"
    );
    let posts = server.await.unwrap();
    assert_eq!(posts[0]["tools"][0]["function"]["name"], "tool_search");
    assert!(
        posts[1]
            .to_string()
            .contains("résultat conservé localement"),
        "{:?}",
        posts[1]
    );
    assert!(posts[2].to_string().contains("Retour 2"));
    assert!(posts[2].to_string().contains("Cherche un outil"));
    assert!(posts[3].to_string().contains("Parole"));
    for post in posts {
        assert_eq!(post["stream"], true);
        assert_eq!(post["provider"]["allow_fallbacks"], false);
        assert!(!post.to_string().contains("Donnée locale"));
        assert!(!post.to_string().contains("Ancienne demande"));
        assert!(post.get("session_id").is_none());
    }
    chat("Reviens en local").await;
    p.reply("Retour MLX");
    assert_eq!(
        chat("Encore").await.last().unwrap()["result"]["text"],
        "Retour MLX"
    );
}

// Un flux distant interrompu doit laisser la dépense rapprochable sans bloquer MLX.
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn four_threads_share_the_budget_and_preserve_a_cancelled_remote_attempt() {
    use penelope_kernel::session::SessionKind;
    use tokio::io::AsyncReadExt;
    let (_dir, d, p) = start().await;
    let s = &d.services;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    s.publish_config("test",|cfg|{
        cfg.providers.local.enabled=true;
        cfg.models.aliases.insert("autre".into(),"local:second".into());
        cfg.providers.openrouter.base_url=base.clone();
        cfg.providers.openrouter.api_key="dummy".into();
        cfg.budget.daily_usd=0.05;
        cfg.models.routing.hybrid=Some(serde_json::from_value(json!({
            "mode":"balanced","local":"local:assistant","cloud":"openrouter:test/model","max_usd_per_million":5.0,"export_projects":["personal"],
            "grants":[{"endpoint":base,"model":"openrouter:test/model","project":"personal","expires_ms":4102444800000_i64,"max_call_usd":0.05}]
        })).unwrap());
        Ok(vec!["models.routing.hybrid".into()])
    }).unwrap();
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(
            s.sessions
                .create(SessionKind::Chat, None)
                .await
                .unwrap()
                .id
                .to_string(),
        );
    }
    let serve = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        assert!(buf[..n].starts_with(b"GET /models"));
        let data=json!({"data":[{"id":"test/model","context_length":32768,"pricing":{"prompt":"0.000001","completion":"0.000002"}}]}).to_string();
        socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).as_bytes()).await.unwrap();
        drop(socket);
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req = vec![];
        while !String::from_utf8_lossy(&req).contains("texte-B") {
            assert!(socket.read_buf(&mut req).await.unwrap() > 0 && req.len() < 65536);
        }
        let raw = String::from_utf8_lossy(&req);
        for excluded in ["texte-A", "texte-C", "texte-D"] {
            assert!(!raw.contains(excluded));
        }
        let chunk =
            json!({"model":"test/model","choices":[{"index":0,"delta":{"content":"partiel"}}]});
        socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {chunk}\n\n").as_bytes()).await.unwrap();
        (socket, listener)
    });
    penelope_app::catalog_refresh::manual(s).await.unwrap();
    let cmd = |i: usize, text: &str| {
        exchange(
            &d,
            RpcRequest::new(
                1,
                method::CHAT_STREAM,
                json!({"session":ids[i],"text":text}),
            ),
        )
    };
    cmd(1, "Dialogue OpenRouter").await;
    let codex = cmd(2, "Utilise Codex pour cette demande").await;
    assert!(!codex.last().unwrap()["error"].is_null());
    cmd(2, "OpenRouter pour un tour").await;
    cmd(3, "alias:autre").await;
    let path = s.platform.dirs.socket_path();
    let mut client = penelope_platform::ipc::connect(&path).await.unwrap();
    let req = RpcRequest::new(
        2,
        method::CHAT_STREAM,
        json!({"session":ids[1],"text":"texte-B"}),
    )
    .with_auth(penelope_platform::ipc::read_token(&path));
    client
        .write_all(format!("{}\n", serde_json::to_string(&req).unwrap()).as_bytes())
        .await
        .unwrap();
    let mut lines = BufReader::new(client).lines();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let line = lines.next_line().await.unwrap().unwrap();
            if line.contains("partiel") {
                break;
            }
        }
    })
    .await
    .unwrap();
    let (_socket, listener) = serve.await.unwrap();
    assert_eq!(s.catalog.admission.status()["active"], 0);
    p.reply("local").reply("local");
    let (a, c, other) = tokio::time::timeout(Duration::from_secs(12), async {
        tokio::join!(cmd(0, "texte-A"), cmd(2, "texte-C"), cmd(3, "texte-D"))
    })
    .await
    .unwrap();
    for result in [a, other] {
        assert_eq!(result.last().unwrap()["result"]["text"], "local");
    }
    assert_ne!(c.last().unwrap()["result"]["text"], "local");
    assert_eq!(p.call_count(), 2);
    for (i, model) in [(0, "local:assistant"), (3, "local:second")] {
        assert!(
            p.requests()
                .iter()
                .any(|r| r.session_id.as_ref() == Some(&ids[i]) && r.model == model)
        );
    }
    let id=s.store.read(|conn|Ok(conn.query_row("SELECT id FROM llm_requests WHERE provider='openrouter' AND state='response_started'",[],|r|r.get::<_,String>(0))?)).await.unwrap();
    drop(lines);
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if s.llm_state.get(&id).await.unwrap().unwrap().maybe_billed
                && s.budget.spent_session(&ids[1]).await.unwrap() > 0.
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let n: i64 = s
        .store
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT count(*) FROM call_reservations r JOIN usage u ON u.id=r.usage_id WHERE r.held_usd=0 AND u.estimated=1 AND u.cost_usd>=0.032768",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(n, 1);
    assert!(
        tokio::time::timeout(Duration::from_millis(500), listener.accept())
            .await
            .is_err()
    );
    d.handle.shutdown();
}
