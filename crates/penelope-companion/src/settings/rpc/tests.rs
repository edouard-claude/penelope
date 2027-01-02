//! Échange du diagnostic avec le moteur : délai, phases et journal (#551).

use super::*;
use std::cell::{Cell, RefCell};
use std::io::ErrorKind;

const VALID: &[u8] = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":[]}\n";

#[test]
#[ignore = "requires a running local daemon and an explicit PENELOPE_HOME"]
fn live_doctor_from_settings() {
    assert!(std::env::var_os("PENELOPE_HOME").is_some());
    let start = Instant::now();
    let result = local(
        "ui.command",
        json!({"name":"tool","operation":"doctor","input":""}),
    );
    eprintln!("doctor duration_ms={}", start.elapsed().as_millis());
    result.expect("local diagnostic");
}

/// Un moteur qui envoie chaque fragment après son délai, 10 ms pour une seconde. Rend
/// le résultat et les lignes du journal.
fn exchange(
    parts: impl Into<Vec<(u64, &'static [u8])>>,
) -> (std::thread::JoinHandle<()>, Reply, Vec<String>) {
    let (client, mut host) = UnixStream::pair().unwrap();
    let parts = parts.into();
    let server = std::thread::spawn(move || {
        let mut request = [0; 3];
        host.read_exact(&mut request).unwrap();
        for (seconds, part) in parts {
            std::thread::sleep(Duration::from_millis(seconds * 10));
            let _ = host.write_all(part);
        }
    });
    let lines = RefCell::new(Vec::new());
    let result = send(
        client,
        &json!({}),
        read_limit("doctor") / 100,
        &Trace {
            method: "doctor",
            started: Instant::now(),
            log: &|line| lines.borrow_mut().push(line.to_owned()),
        },
    );
    (server, result, lines.into_inner())
}

#[test]
fn doctor_has_a_bounded_independent_exchange() {
    assert_eq!(read_limit("doctor"), Duration::from_secs(60));
    assert_eq!(read_limit("mem.document"), Duration::from_secs(750));
    assert_eq!(read_limit("status"), Duration::from_secs(30));
    for parts in [[(5, VALID)], [(35, VALID)]] {
        let (job, result, lines) = exchange(parts);
        assert_eq!(result.unwrap()["result"], json!([]));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("rpc doctor phase=terminée durée_ms="));
        assert!(lines[0].ends_with(" issue=réponse"), "{}", lines[0]);
        job.join().unwrap();
    }
    // L'ancien moteur peut encore émettre sa réponse alors que la connexion suivante a
    // déjà donné un résultat valide.
    let (late, failure, _) = exchange([(65, VALID)]);
    assert_eq!(failure, Err(DEADLINE));
    let (retry, result, _) = exchange([(0, VALID)]);
    assert_eq!(result.unwrap()["result"], json!([]));
    retry.join().unwrap();
    late.join().unwrap();
}

/// Chaque fragment arrive dans le délai, la réponse entière le dépasse.
#[test]
fn fragments_do_not_extend_the_deadline() {
    let (job, result, _) = exchange([
        (10, b"{\"jsonrpc\":\"2.0\",".as_slice()),
        (10, b"\"id\":1,"),
        (10, b"\"result\":[]}\n"),
    ]);
    assert_eq!(result.unwrap()["result"], json!([]));
    job.join().unwrap();
    let (job, result, lines) = exchange([
        (30, b"{\"jsonrpc\":\"2.0\",".as_slice()),
        (30, b"\"id\":1,"),
        (30, b"\"result\":[]}\n"),
    ]);
    assert_eq!(result, Err(DEADLINE));
    assert!(lines[0].contains("phase=lecture"));
    job.join().unwrap();
}

#[test]
fn an_invalid_reply_is_told_and_the_next_attempt_succeeds() {
    for (reply, phase, reason) in [
        (b"".as_slice(), "lecture", DISCONNECTED),
        (b"{secret}\n", "décodage", INVALID),
        (b"{}\n", "enveloppe", INVALID),
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":[{\"detail\":\"secret\"}]}\n",
            "enveloppe",
            INVALID,
        ),
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":[]}\n",
            "enveloppe",
            INVALID,
        ),
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":[],\"error\":null}\n",
            "enveloppe",
            INVALID,
        ),
        (b"{\"jsonrpc\":\"2.0\",\"id\":1}\n", "enveloppe", INVALID),
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n",
            "enveloppe",
            INVALID,
        ),
    ] {
        let (job, result, lines) = exchange([(0, reply)]);
        assert_eq!(result, Err(reason));
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].contains(&format!("phase={phase} ")),
            "{}",
            lines[0]
        );
        assert!(lines[0].ends_with(&format!("erreur={reason}")));
        assert!(!lines[0].contains("secret"));
        job.join().unwrap();
        let (job, result, _) = exchange([(0, VALID)]);
        assert_eq!(result.unwrap()["result"], json!([]));
        job.join().unwrap();
    }
}

/// Horloge simulée : la borne exacte ne dépend pas de la charge de la machine.
#[test]
fn the_deadline_is_exact_and_survives_signals() {
    let run = |arrival: u64, signals: usize| {
        let now = Cell::new(Duration::ZERO);
        let left = Cell::new(signals);
        let arrival = Duration::from_millis(arrival);
        receive(
            read_limit("doctor"),
            true,
            || now.get(),
            |remaining, buf| {
                if left.get() > 0 {
                    left.set(left.get() - 1);
                    now.set(now.get() + Duration::from_secs(10));
                    return Err(ErrorKind::Interrupted.into());
                }
                if arrival > now.get() + remaining {
                    now.set(now.get() + remaining);
                    return Err(ErrorKind::WouldBlock.into());
                }
                now.set(arrival);
                buf[..VALID.len()].copy_from_slice(VALID);
                Ok(VALID.len())
            },
        )
    };
    for signals in [0, 3] {
        assert_eq!(run(59_999, signals).unwrap(), VALID[..VALID.len() - 1]);
        assert_eq!(run(60_000, signals), Err(("lecture", DEADLINE)));
        assert_eq!(run(60_001, signals), Err(("lecture", DEADLINE)));
    }
    // Des signaux répétés ne repoussent pas l'échéance.
    assert_eq!(run(0, 100), Err(("lecture", DEADLINE)));
}

#[test]
fn a_failed_check_is_a_valid_diagnostic() {
    assert!(valid_checks(
        &json!([{"id":"test","label":"Test","ok":false,
        "detail":"indisponible","severity":"warn","fix":null}])
    ));
}

#[test]
fn a_failure_before_the_connection_names_its_phase() {
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};
    let dir = PathBuf::from("/tmp").join(format!("pnl-rpc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    let owner = fs::metadata(&dir).unwrap().uid();
    let (sock, token) = (dir.join("rpc.sock"), dir.join("rpc.token"));
    let failure = || open(&dir, owner).map(|_| ()).unwrap_err();
    assert_eq!(failure(), ("préparation", OFFLINE));
    let listener = UnixListener::bind(&sock).unwrap();
    fs::write(&token, " ").unwrap();
    fs::set_permissions(&sock, fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(&token, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(failure(), ("accès", REFUSED));
    fs::set_permissions(&token, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(failure(), ("jeton", OFFLINE));
    fs::write(&token, "test").unwrap();
    assert!(open(&dir, owner).is_ok());
    drop(listener);
    assert_eq!(failure(), ("connexion", OFFLINE));
    fs::remove_dir_all(&dir).unwrap();

    // Seul le diagnostic est journalisé.
    let lines = RefCell::new(Vec::new());
    for method in ["status", "doctor"] {
        let trace = Trace {
            method,
            started: Instant::now(),
            log: &|line| lines.borrow_mut().push(line.to_owned()),
        };
        assert_eq!(trace.fault("connexion", OFFLINE), OFFLINE);
    }
    let lines = lines.into_inner();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("rpc doctor phase=connexion durée_ms="));
}

#[test]
#[ignore = "requires an active local V2 profile"]
fn live_atelier_doctor() {
    let root = PathBuf::from(std::env::var_os("PENELOPE_V2_HOME").unwrap());
    assert_eq!(
        std::env::var_os("PENELOPE_HOME").as_deref(),
        Some(root.as_os_str())
    );
    assert_eq!(fs::read(root.join(".penelope-v2")).unwrap(), b"2\n");
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(call("ui.command", json!({"name":"doctor","input":""})))
        .unwrap();
    assert!(result.as_array().is_some_and(|checks| !checks.is_empty()));
}
