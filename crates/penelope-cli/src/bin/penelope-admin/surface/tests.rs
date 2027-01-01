use super::*;
#[test]
fn notes_leave_receipts_intact_and_replays_never_send_twice() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    fs::create_dir(root.join("data"))?;
    let source = Connection::open(root.join(DB))?;
    source.execute_batch("create table sessions(id,title,kind,state);create table messages(session_id,seq,role,content,sealed,event_id);create table events(id,payload);insert into sessions values('test','ui-main','chat','active')")?;
    let mut ledger = Ledger::open(&root)?;
    fs::write(ledger.dir.join("ui-main"), "test")?;
    let ask = json!({"op":"ask","id":thread("ask"),"session":"ui-main","text":"test"});
    assert!(ledger.accept(&source, &ask)?.is_some());
    assert!(ledger.accept(&source, &ask)?.is_none());
    for (i, role) in ["user", "assistant"].iter().enumerate() {
        source.execute(
            "insert into messages values('test',?,?,?,0,null)",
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
async fn local_timeout_survives_another_turn_and_restart_without_replay() -> Result<()> {
    let tmp = tempfile::tempdir_in("/tmp")?;
    let root = tmp.path().canonicalize()?;
    fs::create_dir(root.join("data"))?;
    let state = root.join("state");
    fs::create_dir(&state)?;
    let socket = UnixListener::bind(state.join("rpc.sock"))?;
    fs::write(state.join("rpc.token"), "test")?;
    for name in ["rpc.sock", "rpc.token"] {
        fs::set_permissions(state.join(name), fs::Permissions::from_mode(0o600))?;
    }
    let source = Connection::open(root.join(DB))?;
    source.execute_batch(
        "create table sessions(id,title,kind,state);
        create table messages(session_id,seq,role,content,sealed,event_id);
        create table events(id,payload);
        create table approval_requests(id,session_id,state);
        insert into sessions values('test','ui-main','chat','active')",
    )?;
    let mut ledger = Ledger::open(&root)?;
    fs::write(ledger.dir.join("ui-main"), "test")?;
    let ask = |id: &str| json!({"op":"ask","id":thread(id),"session":"ui-main","text":"test"});
    let append = |seq: i64, role: &str, text: &str| {
        source.execute(
            "insert into messages values('test',?,?,?,0,?)",
            params![
                seq,
                role,
                json!({"blocks":[{"type":"text","text":text}]}).to_string(),
                seq
            ],
        )
    };
    let (key, sid, text) = ledger.accept(&source, &ask("a"))?.unwrap();
    assert_eq!(ledger.projection(&source, None)?["queue"], "started");
    let host = async {
        let (peer, _) = socket.accept().await.unwrap();
        let mut reader = BufReader::new(peer);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["method"], "chat.stream");
        assert_eq!(request["params"]["companion"], false);
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(301)).await;
        tokio::time::resume();
        assert_eq!(
            reader.read_u8().await.unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    };
    let (reply, ()) = tokio::join!(penelope_sync::local_chat(&root, &sid, &text), host);
    append(1, "user", "question")?;
    append(2, "assistant", "fragment privé")?;
    ledger.finish(&key, reply)?;
    ledger.finish(&key, Ok(json!({"outcome":"answered"})))?;
    let (other, _, _) = ledger.accept(&source, &ask("b"))?.unwrap();
    append(3, "user", "suite")?;
    append(4, "assistant", "début")?;
    source.execute(
        "insert into events values(4,?)",
        [json!({"finish":"length"}).to_string()],
    )?;
    ledger.finish(&other, Ok(json!({"outcome":"answered"})))?;
    let (third, _, _) = ledger.accept(&source, &ask("c"))?.unwrap();
    append(5, "user", "accord")?;
    source.execute(
        "insert into approval_requests values('a','test','pending')",
        [],
    )?;
    ledger.finish(
        &third,
        Ok(json!({"outcome":"awaiting_approval","approval_id":"a"})),
    )?;
    assert_eq!(
        ledger.projection(&source, None)?["turns"][2]["result"]["approval_id"],
        "a"
    );
    source.execute("update approval_requests set state='approved'", [])?;
    append(6, "assistant", "après accord")?;
    drop(ledger);
    let mut ledger = Ledger::open(&root)?;
    assert!(ledger.accept(&source, &ask("a"))?.is_none());
    let state = ledger.projection(&source, None)?;
    let turns = &state["turns"];
    assert_eq!(state["queue"], "idle");
    assert!(turns[2]["result"]["approval_id"].is_null());
    assert_eq!(turns[2]["result"]["text"], "après accord");
    assert_eq!(turns[0]["result"]["state"], "uncertain");
    assert_eq!(turns[0]["result"]["timeout"], "first_progress");
    assert!(!state.to_string().contains("fragment privé"));
    assert_eq!(turns[1]["result"]["state"], "answered");
    assert!(
        turns[1]["result"]["text"]
            .as_str()
            .unwrap()
            .contains("Réponse incomplète")
    );
    Ok(())
}
