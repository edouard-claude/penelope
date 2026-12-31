//! Test de bout en bout, JetStream réel et API SSE isolée.
#![forbid(unsafe_code)]
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn client(dir: &Path, node: &str, url: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_penelope-sync"));
    let id = match node {
        "vps" | "init" | "unknown" | "gateway" => node,
        _ => "mac",
    };
    if id == "mac" {
        cmd.env("PENELOPE_MAC_SIGNING_KEY", dir.join("mac.pk8"));
    } else {
        cmd.env_remove("PENELOPE_MAC_SIGNING_KEY");
    }
    cmd.env(
        "PENELOPE_MAC_PUBLIC",
        std::fs::read_to_string(dir.join("mac.pub")).unwrap().trim(),
    )
    .env_remove("PENELOPE_SYNC_LEGACY_THROUGH")
    .env_remove("PENELOPE_COMPANION")
    .env("PENELOPE_NATS_DEVICE", id)
    .env("PENELOPE_NATS_CA", dir.join("servers.crt"))
    .env("PENELOPE_NATS_CERT", dir.join(format!("{id}.crt")))
    .env("PENELOPE_NATS_KEY", dir.join(format!("{id}.key")))
    .env(
        "PENELOPE_SYNC_KEY",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
    .env("PENELOPE_NATS_URL", url)
    .env("PENELOPE_SYNC_DB", dir.join(node))
    .env("PENELOPE_GRACE_MS", "1400")
    .env("PENELOPE_SYNC_MODEL", node)
    .env_remove("OPENROUTER_API_KEY");
    cmd
}
fn run(c: &mut Command) -> Value {
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn api(log: Arc<Mutex<Vec<Value>>>) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", server.local_addr().unwrap());
    thread::spawn(move || {
        for mut sock in server.incoming().flatten() {
            let mut bytes = vec![];
            let mut buf = [0; 4096];
            loop {
                let n = sock.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&buf[..n]);
                let Some(split) = bytes.windows(4).position(|p| p == b"\r\n\r\n") else {
                    continue;
                };
                let h = String::from_utf8_lossy(&bytes[..split]).to_lowercase();
                if h.starts_with("get /v1/models ") {
                    let data = r#"{"data":[{"id":"mac"}]}"#;
                    write!(sock,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
                    break;
                }
                let size: usize = h
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                if bytes.len() < split + 4 + size {
                    continue;
                }
                let request: Value = serde_json::from_slice(&bytes[split + 4..]).unwrap();
                let answer = format!("réponse-{}", request["model"].as_str().unwrap());
                let disconnect = request.to_string().contains("pause-test");
                log.lock().unwrap().push(request);
                if disconnect {
                    thread::sleep(Duration::from_secs(2));
                    break;
                }
                let frame = json!({"id":"t","model":"m","usage":{"prompt_tokens":17,"completion_tokens":4,"total_tokens":21},"choices":[{"index":0,"delta":{"role":"assistant","content":answer},"finish_reason":"stop"}]});
                let data = format!("data: {frame}\n\ndata: [DONE]\n\n");
                write!(sock,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
                break;
            }
        }
    });
    url
}

#[test]
#[ignore = "lancer avec nats-server installé"]
fn mac_vps_mac_once() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let url = prepare(d);
    let start = || {
        Process(
            Command::new("nats-server")
                .arg("-c")
                .arg(d.join("test.conf"))
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        )
    };
    let server = start();
    let cmd = |node: &str| client(d, node, &url);
    let log = Arc::new(Mutex::new(vec![]));
    let endpoint = api(log.clone());
    let worker = |node: &str| {
        Process(
            cmd(node)
                .env("PENELOPE_LOCAL_URL", &endpoint)
                .env("PENELOPE_SYNC_TEST_ENDPOINT", &endpoint)
                .args(["worker", node])
                .spawn()
                .unwrap(),
        )
    };
    thread::sleep(Duration::from_millis(500));
    run(cmd("init").arg("init"));
    assert_eq!(run(cmd("gateway").arg("status"))["rejected"], 0);
    for bad in [
        cmd("gateway")
            .args(["send", "--session", "test", "--id", "unsigned", "message"])
            .output(),
        cmd("vps")
            .args([
                "note",
                "--session",
                "ui-runtime-v1",
                "--id",
                "note",
                "cmd-write",
                "test",
            ])
            .output(),
        cmd("unknown").arg("status").output(),
        cmd("mac")
            .env("PENELOPE_NATS_CA", d.join("clients.crt"))
            .arg("status")
            .output(),
        cmd("mac")
            .env("PENELOPE_NATS_DEVICE", "vps")
            .arg("status")
            .output(),
        cmd("mac")
            .env("PENELOPE_NATS_URL", url.replace("tls:", "nats:"))
            .arg("status")
            .output(),
    ] {
        assert!(!bad.unwrap().status.success());
    }
    #[cfg(unix)]
    exercise_companion(d, &url, &endpoint);
    let mac = worker("mac");
    let vps = worker("vps");
    let ask =
        |id: &str| run(cmd("caller").args(["send", "--session", "test", "--id", id, "question"]));
    run(cmd("caller").args([
        "note",
        "--session",
        "test",
        "--id",
        "n1",
        "projet",
        "papyrus",
    ]));
    run(cmd("caller").args([
        "note",
        "--session",
        "private",
        "--id",
        "n2",
        "secret",
        "CONFIDENTIEL",
    ]));
    assert_eq!(ask("first")["host"], "mac");
    drop(mac);
    let standby = ask("second");
    assert_eq!(standby["host"], "vps");
    let mac = worker("mac");
    assert_eq!(standby, ask("second"));
    assert_eq!(ask("third")["host"], "mac");
    let calls = log.lock().unwrap().clone();
    assert_eq!(calls.len(), 3);
    assert!(calls[1].to_string().contains("papyrus"));
    assert!(calls[2].to_string().contains("réponse-vps"));
    assert!(!calls.iter().any(|v| v.to_string().contains("CONFIDENTIEL")));
    assert!(
        !cmd("caller")
            .args(["send", "--session", "test", "--id", "second", "autre"])
            .output()
            .unwrap()
            .status
            .success()
    );
    // Deux producteurs visent la même séquence avec le même identifiant.
    thread::scope(|scope| {
        let race =
            |db: &str| run(cmd(db).args(["send", "--session", "test", "--id", "race", "question"]));
        let other = scope.spawn(move || race("other"));
        assert_eq!(race("caller"), other.join().unwrap());
    });
    assert_eq!(log.lock().unwrap().len(), 4);
    // Mort après réception du POST mais avant la réponse du fournisseur.
    let pending = cmd("caller")
        .args(["send", "--session", "test", "--id", "lost", "pause-test"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if log.lock().unwrap().len() == 5 {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(log.lock().unwrap().len(), 5);
    drop(mac);
    let lost: Value = serde_json::from_slice(&pending.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(lost["state"], "uncertain");
    assert_eq!(lost["host"], "mac");
    assert_eq!(ask("after")["host"], "vps");
    assert_eq!(log.lock().unwrap().len(), 6);
    // Le choix ne modifie jamais la priorité du Mac et ne s’applique qu’au VPS.
    let mac = selected(cmd, worker);
    assert_eq!(log.lock().unwrap().len(), 8);
    drop((mac, vps));
    // Une entrée tronquée dans le flux de test ne doit pas empêcher la relecture.
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let client = async_nats::ConnectOptions::new()
            .require_tls(true)
            .tls_first()
            .custom_inbox_prefix("_INBOX.mac")
            .add_root_certificates(d.join("servers.crt"))
            .add_client_certificate(d.join("mac.crt"), d.join("mac.key"))
            .connect(url.clone())
            .await
            .unwrap();
        let js = async_nats::jetstream::new(client);
        js.publish("penelope.sync.v1", "trunc".into())
            .await
            .unwrap()
            .await
            .unwrap();
    });
    assert_eq!(run(cmd("caller").arg("status"))["rejected"], 1);
    assert_eq!(
        run(cmd("caller").args([
            "note",
            "--session",
            "test",
            "--id",
            "after-trunc",
            "test",
            "ok"
        ]))["state"],
        "saved"
    );
    drop(server);
    let _server = start();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        run(cmd("fresh").args(["history", "test"]))["turns"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert!(
        !cmd("wrong")
            .env(
                "PENELOPE_SYNC_KEY",
                "AQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
            )
            .arg("status")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(run(cmd("fresh").arg("status"))["rejected"], 1);
    assert_eq!(
        run(cmd("fresh").args(["history", "test"]))["notes"]["test"],
        "ok"
    );
    assert!(!String::from_utf8_lossy(&std::fs::read(d.join("fresh")).unwrap()).contains("papyrus"));
}

#[cfg(unix)]
fn exercise_companion(d: &Path, url: &str, endpoint: &str) {
    let cmd = |node: &str| client(d, node, url);
    use std::os::unix::fs::PermissionsExt;
    let home = d.join("companion");
    std::fs::create_dir(&home).unwrap();
    use base64::{Engine, engine::general_purpose::STANDARD as B64};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let device = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
    let device = Ed25519KeyPair::from_pkcs8(device.as_ref()).unwrap();
    let key = B64.encode(device.public_key().as_ref());
    std::fs::write(home.join("phone.pub"), &key).unwrap();
    // Le journal et le worker vérifient le profil voisin avant de publier la présence.
    std::fs::create_dir_all(d.join("Penelope/config")).unwrap();
    std::fs::write(
        d.join("Penelope/config/config.toml"),
        "[owner]\ntelegram_user_id = 12345\n",
    )
    .unwrap();
    std::fs::create_dir_all(d.join("Penelope/state")).unwrap();
    let _socket =
        std::os::unix::net::UnixListener::bind(d.join("Penelope/state/rpc.sock")).unwrap();
    let token = d.join("Penelope/state/rpc.token");
    std::fs::write(&token, "test").unwrap();
    for path in [token, d.join("Penelope/state/rpc.sock")] {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let daemon = thread::spawn(move || {
        use std::io::{BufRead, BufReader};
        let mut seen = 0;
        for mut sock in _socket.incoming().flatten() {
            let mut line = String::new();
            if BufReader::new(&sock).read_line(&mut line).unwrap() == 0 {
                continue;
            }
            let req: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req["auth"], "test");
            assert_eq!(req["method"], "chat.stream");
            assert_eq!(req["params"]["session"], "s_test");
            assert!(
                !req.to_string().contains("Réponse locale"),
                "historique Mac dupliqué"
            );
            writeln!(sock,"{}",json!({"jsonrpc":"2.0","method":"event","params":{"type":"tool_call","name":"mcp__private","args":{"secret":"hidden"}}})).unwrap();
            tx.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(15)).unwrap();
            writeln!(sock,"{}",json!({"jsonrpc":"2.0","id":1,"result":{"turn":"t_test","outcome":"answered","text":"Réponse locale"}})).unwrap();
            seen += 1;
            if seen == 2 {
                break;
            }
        }
    });
    let tool = home.join("penelope");
    std::fs::write(
        &tool,
        r#"#!/bin/sh
case "$2" in
 session) echo '{"id":"s_test"}' ;;
 usage) echo '[{"key":"other","promptTokens":99,"completionTokens":92},{"key":"t_test","promptTokens":10,"completionTokens":3,"cachedTokens":7}]' ;;
 *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(tool, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut local = Process(
        cmd("mac")
            .env("PENELOPE_LOCAL_URL", endpoint)
            .env("PENELOPE_COMPANION", &home)
            .args(["worker", "mac"])
            .spawn()
            .unwrap(),
    );
    let surface = |action: Value| {
        let mut child = cmd(if action["op"] == "signed" {
            "gateway"
        } else {
            "ui"
        })
        .arg("surface")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(action.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    thread::sleep(Duration::from_millis(600));
    let initial = surface(json!({"op":"poll"}));
    assert_eq!(initial["presence"]["state"], "mac");
    assert_eq!(initial["presence"]["control"], false);
    let note =
        json!({"op":"note","session":"ui-main","id":"ui-note","name":"mémo","value":"exemple"});
    assert_eq!(surface(note)["notes"][0]["name"], "mémo");
    for id in ["ui-first", "ui-next"] {
        let ask = json!({"op":"ask","session":"ui-main","id":id,"text":"bonjour"});
        let ask = if id == "ui-next" {
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let payload = B64.encode(ask.to_string());
            let signature = B64.encode(
                device
                    .sign(format!("penelope.sync.v1\n{at}\n{payload}").as_bytes())
                    .as_ref(),
            );
            json!({"op":"signed","payload":payload,"at":at,"signature":signature,"key":key})
        } else {
            ask
        };
        surface(ask.clone());
        if id == "ui-first" {
            rx.recv_timeout(Duration::from_secs(12)).unwrap();
            thread::sleep(Duration::from_millis(100));
            let running = surface(json!({"op":"poll"}));
            assert_eq!(running["presence"]["activity"], "mcp");
            assert!(!running.to_string().contains("hidden"));
        } else {
            // Un arrêt demandé pendant le tour laisse finir la prise et la publie (#548).
            rx.recv_timeout(Duration::from_secs(12)).unwrap();
            let pid = local.0.id().to_string();
            let sent = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
            assert!(sent.success());
            thread::sleep(Duration::from_millis(1500));
            assert!(local.0.try_wait().unwrap().is_none(), "tour abandonné");
        }
        release.send(()).unwrap();
        for _ in 0..50 {
            if run(cmd("ui").args(["result", id]))["state"] == "answered" {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let poll = surface(ask);
        assert!(poll["presence"]["activity"].is_null());
        let reply = &poll["turns"].as_array().unwrap().last().unwrap()["result"];
        assert_eq!(reply["text"], "Réponse locale");
        assert_eq!(
            reply["metrics"]["tokens"],
            json!({"input":10,"output":3,"cached":7})
        );
        assert!(reply["metrics"]["duration_ms"].is_u64());
    }
    assert_eq!(
        surface(json!({"op":"poll"}))["turns"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let cursor = surface(json!({"op":"poll"}))["seq"].clone();
    assert_eq!(
        surface(json!({"op":"poll","since":cursor}))["turns"],
        json!([])
    );
    daemon.join().unwrap();
    for _ in 0..50 {
        if let Some(status) = local.0.try_wait().unwrap() {
            assert!(status.success());
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    panic!("arrêt du worker expiré");
}

fn prepare(d: &Path) -> String {
    let identity = Command::new(env!("CARGO_BIN_EXE_penelope-sync"))
        .arg("identity")
        .arg(d.join("mac.pk8"))
        .output()
        .unwrap();
    assert!(identity.status.success());
    std::fs::write(d.join("mac.pub"), identity.stdout).unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("tls://127.0.0.1:{port}");
    assert!(
        Command::new("sh")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../deploy/sync/test-server.sh"
            ))
            .arg(port.to_string())
            .current_dir(d)
            .status()
            .unwrap()
            .success()
    );

    url
}
fn selected(cmd: impl Fn(&str) -> Command, worker: impl Fn(&str) -> Process) -> Process {
    let send_selected = |id: &str| {
        let mut child = cmd("ui")
            .arg("surface")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let body =
            json!({"op":"ask","session":"ui-main","id":id,"text":"test","model":"demo/selected"});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(body.to_string().as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
        for _ in 0..80 {
            let result = run(cmd("ui").args(["result", id]));
            if result["state"] == "answered" {
                assert!(result["metrics"]["duration_ms"].is_u64());
                assert_eq!(result["metrics"]["tokens"]["input"], 17);
                assert_eq!(result["metrics"]["tokens"]["output"], 4);
                return result;
            }
            thread::sleep(Duration::from_millis(100));
        }
        panic!("tour sans réponse")
    };
    assert_eq!(send_selected("ui-vps")["text"], "réponse-demo/selected");
    let mac = worker("mac");
    assert_eq!(send_selected("ui-mac")["text"], "réponse-mac");
    assert_eq!(send_selected("ui-vps")["host"], "vps");

    mac
}
