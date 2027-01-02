use super::*;
#[test]
fn notes_leave_receipts_intact_and_replays_never_send_twice() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    fs::create_dir(root.join("data"))?;
    let source = Connection::open(root.join(DB))?;
    source.execute_batch("create table sessions(id,title,kind,state);create table messages(session_id,seq,role,content,sealed);insert into sessions values('test','ui-main','chat','active')")?;
    let mut ledger = Ledger::open(&root)?;
    fs::write(ledger.dir.join("ui-main"), "test")?;
    let ask = json!({"op":"ask","id":thread("ask"),"session":"ui-main","text":"test"});
    assert!(ledger.accept(&source, &ask)?.is_some());
    assert!(ledger.accept(&source, &ask)?.is_none());
    for (i, role) in ["user", "assistant"].iter().enumerate() {
        source.execute(
            "insert into messages values('test',?,?,?,0)",
            params![
                i as i64 + 1,
                role,
                json!({"blocks":[{"type":"text","text":role}]}).to_string()
            ],
        )?;
    }
    drop(ledger);
    let mut ledger = Ledger::open(&root)?;
    let before = ledger.projection(&source, None)?;
    assert_eq!(before["turns"][0]["result"]["state"], "uncertain");
    let mut note = json!({"op":"note","name":"demo","id":thread("note"),"session":"ui-main","value":"Reprise"});
    ledger.accept(&source, &note)?;
    let after = ledger.projection(&source, None)?;
    assert_eq!(before["turns"], after["turns"]);
    assert_ne!(before["notes"], after["notes"]);
    note["value"] = json!("collision");
    assert!(ledger.accept(&source, &note).is_err());
    assert!(!allowed(&json!({"method":"ui.decide"}), false));
    assert!(allowed(&json!({"method":"ui.decide"}), true));
    assert!(!allowed(&json!({"method":"shell_exec"}), true));
    Ok(())
}

#[tokio::test]
async fn web_and_unix_return_the_same_projection_and_reject_cross_site_posts() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    for folder in ["web", "data", "state"] {
        fs::create_dir(root.join(folder))?
    }
    fs::write(root.join("web/index.html"), "fixture")?;
    let _rpc = UnixListener::bind(root.join("state/rpc.sock"))?;
    Connection::open(root.join(DB))?.execute_batch("create table sessions(id,title,kind,state)")?;
    let state = Arc::new(Surface {
        ledger: Arc::new(Mutex::new(Ledger::open(&root)?)),
        root: root.clone(),
        base: root.clone(),
        serial: tokio::sync::Mutex::new(()),
        senders: Arc::new(Semaphore::new(1)),
    });
    let web = TcpListener::bind("127.0.0.1:0").await?;
    let addr = web.local_addr()?;
    let local = root.join("local");
    let worker = tokio::spawn(state.clone().local(UnixListener::bind(&local)?));
    let server = tokio::spawn(loopback::serve(web, MAX, 2, move |request| {
        let state = state.clone();
        async move { state.web(request).await.unwrap() }
    }));
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()?;
    let host = "127.0.0.1:18284";
    assert_eq!(
        client
            .get(format!("http://{addr}/"))
            .header("host", host)
            .send()
            .await?
            .text()
            .await?,
        "fixture"
    );
    let post = || {
        client
            .post(format!("http://{addr}/surface"))
            .header("host", host)
            .header("x-penelope", "v2")
            .json(&json!({"op":"poll"}))
    };
    assert_eq!(
        post()
            .header("origin", "http://example.invalid")
            .send()
            .await?
            .status(),
        403
    );
    let projected: Value = post()
        .header("origin", format!("http://{host}"))
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(projected["queue"], "idle");
    let mut socket = UnixStream::connect(&local).await?;
    socket.write_all(b"{\"op\":\"poll\"}\n").await?;
    let mut body = vec![];
    timeout(Duration::from_secs(3), socket.read_to_end(&mut body)).await??;
    assert_eq!(serde_json::from_slice::<Value>(&body)?, projected);
    worker.abort();
    server.abort();
    Ok(())
}

#[tokio::test]
async fn a_timeout_survives_reopening_and_the_next_turn_without_replay() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    fs::create_dir(root.join("data"))?;
    let source = Connection::open(root.join(DB))?;
    source.execute_batch("create table sessions(id,title,kind,state);create table messages(session_id,seq,role,content,sealed);insert into sessions values('s','ui-main','chat','active')")?;
    let mut ledger = Ledger::open(&root)?;
    fs::write(ledger.dir.join("ui-main"), "s")?;
    let input =
        |n| json!({"op":"ask","id":thread(&format!("t{n}")),"session":"ui-main","text":"test"});
    for seq in 1..=2 {
        let (key, _, _) = ledger.accept(&source, &input(seq))?.unwrap();
        assert_eq!(ledger.projection(&source, None)?["queue"], "started");
        source.execute(
            "insert into messages values('s',?,'user',?,0)",
            params![
                seq,
                json!({"blocks":[{"type":"text","text":"test"}]}).to_string()
            ],
        )?;
        let reply = if seq == 1 {
            let (socket, _hold) = tokio::io::duplex(128);
            penelope_sync::monitor_chat(
                socket,
                tokio::time::Instant::now() - Duration::from_secs(301),
            )
            .await
        } else {
            Ok(json!({"outcome":"awaiting_approval","approval_id":"a"}))
        };
        ledger.finish(&key, reply)?;
    }
    drop(ledger);
    let mut ledger = Ledger::open(&root)?;
    assert!(ledger.accept(&source, &input(1))?.is_none());
    let history = ledger.projection(&source, None)?;
    let turns = &history["turns"];
    assert_eq!(turns[0]["result"]["state"], "uncertain");
    assert_eq!(turns[0]["result"]["timeout"], "first_progress");
    assert_eq!(turns[1]["result"]["approval_id"], "a");
    assert_eq!(history["queue"], "idle");
    Ok(())
}

#[tokio::test]
async fn local_chat_requests_one_companion_stream() -> Result<()> {
    let tmp = tempfile::tempdir_in("/tmp")?;
    let root = tmp.path();
    fs::create_dir(root.join("state"))?;
    fs::write(root.join("state/rpc.token"), "fixture")?;
    let listener = UnixListener::bind(root.join("state/rpc.sock"))?;
    let peer = async {
        let (mut socket, _) = listener.accept().await?;
        let mut line = String::new();
        BufReader::new(&mut socket).read_line(&mut line).await?;
        let packet: Value = serde_json::from_str(&line)?;
        assert_eq!(packet["method"], "chat.stream");
        assert_eq!(
            packet["params"],
            json!({"session":"s","text":"test","companion":true})
        );
        for frame in [
            json!({"jsonrpc":"2.0","method":"event","params":{"type":"tool_call","name":"mcp__test__list"}}),
            json!({"jsonrpc":"2.0","id":1,"result":{"outcome":"answered"}}),
        ] {
            socket.write_all(format!("{frame}\n").as_bytes()).await?;
        }
        Ok::<_, anyhow::Error>(())
    };
    let (reply, ()) = tokio::try_join!(chat(root, "s", "test"), peer)?;
    assert_eq!(reply["outcome"], "answered");
    Ok(())
}
