//! Client RPC : JSON-RPC 2.0 en NDJSON sur la socket locale (§2.7).

use penelope_kernel::api::{RpcRequest, RpcResponse};
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

/// Erreur de la CLI, avec code de sortie et suggestion.
#[derive(Debug)]
pub enum CliError {
    DaemonUnreachable(String),
    /// Connexion acceptée, réponse jamais venue dans le délai (issue #99).
    DaemonUnresponsive(String),
    /// Ctrl-C : le tour a été arrêté (issue #100).
    Interrupted,
    Rpc {
        code: i32,
        message: String,
    },
    Validation(String),
    Usage(String),
    Io(String),
}

impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CliError::DaemonUnreachable(m) => write!(f, "daemon injoignable : {m}"),
            CliError::DaemonUnresponsive(m) => write!(f, "daemon muet : {m}"),
            CliError::Interrupted => write!(f, "interrompu : le tour est arrêté"),
            CliError::Rpc { code, message } => write!(f, "{message} (code {code})"),
            CliError::Validation(m) => write!(f, "{m}"),
            CliError::Usage(m) => write!(f, "{m}"),
            CliError::Io(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for CliError {}

impl CliError {
    pub fn exit_code(&self) -> i32 {
        use penelope_kernel::api::exit_code as c;
        match self {
            CliError::DaemonUnreachable(_) => c::DAEMON_UNREACHABLE,
            CliError::DaemonUnresponsive(_) => c::DAEMON_UNRESPONSIVE,
            CliError::Interrupted => c::INTERRUPTED,
            CliError::Validation(_) => c::VALIDATION_FAILED,
            CliError::Usage(_) => c::USAGE,
            CliError::Rpc { code, .. } => match *code {
                penelope_kernel::api::NOT_FOUND => c::NOT_FOUND,
                penelope_kernel::api::DENIED => c::DENIED,
                penelope_kernel::api::INVALID_PARAMS => c::USAGE,
                _ => c::INTERNAL,
            },
            CliError::Io(_) => c::INTERNAL,
        }
    }

    pub fn hint(&self) -> Option<&'static str> {
        match self {
            CliError::DaemonUnreachable(_) => {
                Some("démarrer le daemon : penelope install puis penelope start")
            }
            CliError::DaemonUnresponsive(_) => Some(
                "journaux : penelope logs ; puis penelope restart (penelope stop, puis \
                 penelope start, s'il ne répond plus du tout) ; --timeout 60 pour attendre \
                 plus, --timeout 0 pour attendre sans limite",
            ),
            CliError::Rpc { code, .. } if *code == penelope_kernel::api::METHOD_NOT_FOUND => {
                Some("cette commande n'est pas encore servie par ce daemon")
            }
            _ => None,
        }
    }
}

pub type CliResult<T> = Result<T, CliError>;

/// Délai par défaut d'une réponse du daemon (issue #99).
pub const DEFAULT_TIMEOUT_SECS: u64 = 15;

/// `--timeout` : `None` tant que la CLI ne l'a pas posé.
static TIMEOUT: std::sync::Mutex<Option<u64>> = std::sync::Mutex::new(None);

/// Méthodes longues par nature (un tour, une consolidation, un envoi git…) : sans
/// `--timeout` explicite, elles attendent sans limite.
const LONG: &[&str] = &[
    "chat.send",
    "chat.stream",
    "tail",
    "session.compact",
    "mem.reindex",
    "mem.dream",
    "mem.audit",
    "mem.retry_rejected",
    "mcp.test",
    "mcp.restart",
    "mcp.auth",
    "model.auth",
    "schedule.run_now",
    "onboard.answer",
    "onboard.write",
    "import.hermes",
    "export",
    "backup",
    "restore",
    "audit.verify",
    "history.verify",
    "history.reindex",
    "store.rebuild",
    "eval.run",
    "upgrade",
    "vault.sync",
];

/// Délai de `doctor` sans `--timeout` (#372) : une centaine de contrôles, dont des sondes
/// réseau bornées à 3 ou 5 s, prenaient 14 s sur l'instance réelle et dépassaient les
/// 15 s d'une méthode courte une fois sur trois. Une limite reste : `doctor` doit pouvoir
/// dire qu'un daemon est muet.
pub const DOCTOR_TIMEOUT_SECS: u64 = 60;

/// Pose `--timeout` (secondes ; 0 : aucune limite).
pub fn set_timeout(secs: Option<u64>) {
    if let Ok(mut g) = TIMEOUT.lock() {
        *g = secs;
    }
}

/// Délai d'une méthode : `--timeout` s'il est posé, sinon 15 s, sauf méthode longue.
pub fn timeout_for(method: &str) -> Option<std::time::Duration> {
    limit_of(TIMEOUT.lock().ok().and_then(|g| *g), method)
}

fn limit_of(explicit: Option<u64>, method: &str) -> Option<std::time::Duration> {
    let secs = match explicit {
        Some(0) => return None,
        Some(s) => s,
        None if LONG.contains(&method) => return None,
        None if method == penelope_kernel::api::method::DOCTOR => DOCTOR_TIMEOUT_SECS,
        None => DEFAULT_TIMEOUT_SECS,
    };
    Some(std::time::Duration::from_secs(secs))
}

/// Requête signée du jeton de session du daemon (issue #91).
pub fn request(socket: &Path, method: &str, params: Value) -> RpcRequest {
    RpcRequest::new(1, method, params).with_auth(penelope_platform::ipc::read_token(socket))
}

/// Appelle une méthode du daemon.
pub async fn call(socket: &Path, method: &str, params: Value) -> CliResult<Value> {
    call_limited(socket, method, params, timeout_for(method)).await
}

/// `call` avec un délai explicite (`None` : sans limite).
pub async fn call_limited(
    socket: &Path,
    method: &str,
    params: Value,
    limit: Option<std::time::Duration>,
) -> CliResult<Value> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let doctor = method == penelope_kernel::api::method::DOCTOR;
    let start = tokio::time::Instant::now();
    let fault = |phase: &'static str| {
        if doctor {
            tracing::warn!(
                phase,
                duration_ms = start.elapsed().as_millis() as u64,
                "échec RPC doctor"
            );
        }
    };
    let stream = penelope_platform::ipc::connect(socket)
        .await
        .inspect_err(|_| fault("connexion"))
        .map_err(|e| CliError::DaemonUnreachable(e.to_string()))?;
    let (read, mut write) = stream.into_split();

    let req = request(socket, method, params);
    let mut body = serde_json::to_string(&req).map_err(|e| CliError::Io(e.to_string()))?;
    body.push('\n');
    write
        .write_all(body.as_bytes())
        .await
        .inspect_err(|_| fault("écriture"))
        .map_err(|e| CliError::DaemonUnreachable(e.to_string()))?;
    write
        .flush()
        .await
        .inspect_err(|_| fault("écriture"))
        .map_err(|e| CliError::DaemonUnreachable(e.to_string()))?;

    const MAX_DIAGNOSTIC: u64 = 8 * 1024 * 1024;
    let mut input = BufReader::new(read).take(if doctor { MAX_DIAGNOSTIC + 1 } else { u64::MAX });
    let mut line = Vec::new();
    // Un daemon figé accepte la connexion (le noyau la met en file) et ne répond jamais :
    // sans délai, la commande pendait sans un mot (issue #99).
    let started = tokio::time::Instant::now();
    let next = input.read_until(b'\n', &mut line);
    let read = match limit {
        Some(limit) => match tokio::time::timeout(limit, next).await {
            Ok(result) if !doctor || started.elapsed() < limit => result,
            _ => {
                fault("expiration en lecture");
                return Err(CliError::DaemonUnresponsive(format!(
                    "délai de lecture de `{method}` dépassé après {} ms",
                    started.elapsed().as_millis()
                )));
            }
        },
        None => next.await,
    };
    let n = read
        .inspect_err(|_| fault("lecture"))
        .map_err(|e| CliError::DaemonUnreachable(e.to_string()))?;
    if doctor && n as u64 > MAX_DIAGNOSTIC && !line.ends_with(b"\n") {
        fault("taille");
        return Err(CliError::Io("diagnostic trop volumineux".into()));
    }
    if n == 0 || (doctor && !line.ends_with(b"\n")) {
        fault("rupture en lecture");
        return Err(CliError::DaemonUnreachable(
            "connexion interrompue en lecture".into(),
        ));
    }
    let reply = serde_json::from_slice(&line)
        .inspect_err(|_| fault("décodage"))
        .map_err(|e| CliError::Io(format!("réponse illisible : {e}")))?;
    settle(method, reply).inspect_err(|e| {
        fault(if matches!(e, CliError::Rpc { .. }) {
            "refus"
        } else {
            "enveloppe"
        })
    })
}

/// Résultat d'une enveloppe. Un `result` nul est une réponse, son absence non : une
/// enveloppe sans `result` ni `error` passait pour un succès (#551). `doctor` rend une
/// liste ; toute autre forme se lisait comme un diagnostic sans défaut.
fn settle(method: &str, reply: Value) -> CliResult<Value> {
    let answered = reply.get("result").is_some();
    if method == penelope_kernel::api::method::DOCTOR {
        let valid = reply["jsonrpc"] == "2.0"
            && reply["id"] == 1
            && match (reply.get("result"), reply.get("error")) {
                (Some(Value::Array(checks)), None) => checks
                    .iter()
                    .all(|check| penelope_kernel::api::DoctorCheck::deserialize(check).is_ok()),
                (None, Some(error)) => penelope_kernel::api::RpcError::deserialize(error).is_ok(),
                _ => false,
            };
        if !valid {
            return Err(CliError::Io("réponse de diagnostic invalide".into()));
        }
    }
    let resp: RpcResponse = serde_json::from_value(reply)
        .map_err(|e| CliError::Io(format!("réponse illisible : {e}")))?;
    if let Some(e) = resp.error {
        return Err(CliError::Rpc {
            code: e.code,
            message: e.message,
        });
    }
    if !answered {
        return Err(CliError::Io(
            "réponse invalide : ni résultat ni erreur".into(),
        ));
    }
    Ok(resp.result.unwrap_or(Value::Null))
}

/// Appelle une méthode en flux : chaque notification est passée à `on_event`, la
/// réponse finale est renvoyée.
pub async fn call_stream(
    socket: &Path,
    method: &str,
    params: Value,
    mut on_event: impl FnMut(&Value),
) -> CliResult<Value> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let stream = penelope_platform::ipc::connect(socket)
        .await
        .map_err(|e| CliError::DaemonUnreachable(e.to_string()))?;
    let (read, mut write) = stream.into_split();
    let req = request(socket, method, params);
    let mut body = serde_json::to_string(&req).map_err(|e| CliError::Io(e.to_string()))?;
    body.push('\n');
    write
        .write_all(body.as_bytes())
        .await
        .map_err(|e| CliError::DaemonUnreachable(e.to_string()))?;

    let mut lines = BufReader::new(read).lines();
    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| CliError::DaemonUnreachable(e.to_string()))?
    {
        let v: Value = serde_json::from_str(&line)
            .map_err(|e| CliError::Io(format!("réponse illisible : {e}")))?;
        if v.get("id").is_none() || v["id"].is_null() {
            if let Some(p) = v.get("params") {
                on_event(p);
            }
            continue;
        }
        return settle(method, v);
    }
    Err(CliError::DaemonUnreachable(
        "connexion fermée avant la réponse".into(),
    ))
}

/// Résout le chemin de la socket : `--home`, `PENELOPE_HOME`, ou le backend de l'OS.
pub fn socket_path(home: Option<std::path::PathBuf>) -> CliResult<std::path::PathBuf> {
    let dirs =
        penelope_platform::resolve_directories(home).map_err(|e| CliError::Io(e.to_string()))?;
    Ok(dirs.socket_path())
}

#[cfg(test)]
mod tests {
    use super::*;
    use penelope_kernel::api::exit_code as c;

    #[test]
    fn exit_codes_follow_the_documented_table() {
        assert_eq!(
            CliError::DaemonUnreachable("x".into()).exit_code(),
            c::DAEMON_UNREACHABLE
        );
        assert_eq!(
            CliError::Validation("x".into()).exit_code(),
            c::VALIDATION_FAILED
        );
        assert_eq!(CliError::Usage("x".into()).exit_code(), c::USAGE);
        assert_eq!(CliError::Interrupted.exit_code(), 130);
        assert_eq!(
            CliError::Rpc {
                code: penelope_kernel::api::NOT_FOUND,
                message: "x".into()
            }
            .exit_code(),
            c::NOT_FOUND
        );
        assert_eq!(
            CliError::Rpc {
                code: penelope_kernel::api::INTERNAL_ERROR,
                message: "x".into()
            }
            .exit_code(),
            c::INTERNAL
        );
    }

    /// #99 : 15 s par défaut, sans limite pour une méthode longue, `--timeout` l'emporte.
    #[test]
    fn each_method_has_its_limit() {
        use std::time::Duration;
        assert_eq!(limit_of(None, "status"), Some(Duration::from_secs(15)));
        assert_eq!(limit_of(None, "chat.send"), None);
        assert_eq!(limit_of(None, "session.compact"), None);
        // #372 : `doctor` a sa propre limite, plus large, mais une limite.
        assert_eq!(limit_of(None, "doctor"), Some(Duration::from_secs(60)));
        assert_eq!(limit_of(Some(5), "doctor"), Some(Duration::from_secs(5)));
        assert_eq!(limit_of(Some(0), "status"), None);
        assert_eq!(
            limit_of(Some(60), "chat.send"),
            Some(Duration::from_secs(60))
        );
    }

    /// #99 : une socket qui accepte et ne répond jamais fait sortir la commande dans le
    /// délai, avec son propre code de sortie.
    #[tokio::test]
    async fn a_mute_daemon_is_reported_not_waited_for() {
        let dir = tempfile::Builder::new()
            .prefix("pnl")
            .tempdir_in("/tmp")
            .unwrap();
        let sock = dir.path().join("rpc.sock");
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        // Accepte et garde la connexion ouverte, sans jamais répondre.
        let hold = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((s, _)) = listener.accept().await {
                held.push(s);
            }
        });
        let t = std::time::Instant::now();
        let e = call_limited(
            &sock,
            "status",
            serde_json::json!({}),
            Some(std::time::Duration::from_secs(1)),
        )
        .await
        .unwrap_err();
        assert!(t.elapsed() < std::time::Duration::from_secs(3));
        assert!(matches!(e, CliError::DaemonUnresponsive(_)), "{e}");
        assert_eq!(e.exit_code(), c::DAEMON_UNRESPONSIVE);
        assert!(e.hint().unwrap().contains("--timeout"));
        hold.abort();
    }

    /// #551. Mêmes cas que le compagnon, 10 ms par seconde. Après chaque erreur, un
    /// nouvel essai aboutit.
    #[tokio::test]
    async fn doctor_deadline_and_bad_responses() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let sock = dir.path().join("rpc.sock");
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        let limit = limit_of(None, "doctor").unwrap() / 100;
        let valid = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":[]}\n";
        let head = "{\"jsonrpc\":\"2.0\",\"id\":1,";
        type Check = fn(&CliResult<Value>) -> bool;
        let ok: Check = |r| matches!(r, Ok(v) if *v == serde_json::json!([]));
        let late: Check = |r| matches!(r, Err(CliError::DaemonUnresponsive(_)));
        let closed: Check = |r| matches!(r, Err(CliError::DaemonUnreachable(_)));
        let invalid: Check = |r| matches!(r, Err(CliError::Io(_)));
        let cases: [(&[(u64, &str)], Check); 14] = [
            (&[(5, valid)], ok),
            (&[(35, valid)], ok),
            (&[(65, valid)], late),
            (&[(30, head), (30, "\"result\":"), (30, "[]}\n")], late),
            (&[(0, "")], closed),
            (
                &[(0, "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":[]}")],
                closed,
            ),
            (
                &[(0, "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":[]}\n")],
                invalid,
            ),
            (
                &[(0, "{\"jsonrpc\":\"1.0\",\"id\":1,\"result\":[]}\n")],
                invalid,
            ),
            (
                &[(
                    0,
                    "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":[],\"error\":null}\n",
                )],
                invalid,
            ),
            (
                &[(
                    0,
                    "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":[{\"detail\":\"secret\"}]}\n",
                )],
                invalid,
            ),
            (&[(0, "{secret}\n")], invalid),
            (&[(0, "{}\n")], invalid),
            (&[(0, "{\"jsonrpc\":\"2.0\",\"id\":1}\n")], invalid),
            (
                &[(0, "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n")],
                invalid,
            ),
        ];
        for (parts, expected) in cases {
            for (parts, expected) in [(parts, expected), (&[(0, valid)][..], ok)] {
                let host = async {
                    let (mut peer, _) = listener.accept().await.unwrap();
                    BufReader::new(&mut peer)
                        .read_line(&mut String::new())
                        .await
                        .unwrap();
                    for (seconds, part) in parts {
                        tokio::time::sleep(std::time::Duration::from_millis(seconds * 10)).await;
                        let _ = peer.write_all(part.as_bytes()).await;
                    }
                };
                let probe = call_limited(&sock, "doctor", serde_json::json!({}), Some(limit));
                let (result, ()) = tokio::join!(probe, host);
                assert!(!format!("{result:?}").contains("secret"));
                assert!(expected(&result), "{parts:?} : {result:?}");
            }
        }
    }

    /// Un résultat nul reste une réponse ; seule son absence est refusée.
    #[test]
    fn a_null_result_is_not_a_missing_one() {
        let packet = |extra: Value| {
            let mut v = serde_json::json!({"jsonrpc":"2.0","id":1});
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            v
        };
        let null = packet(serde_json::json!({"result":null}));
        assert_eq!(settle("status", null).unwrap(), Value::Null);
        for empty in [serde_json::json!({}), serde_json::json!({"error":null})] {
            assert!(matches!(
                settle("status", packet(empty)),
                Err(CliError::Io(_))
            ));
        }
        let refused = packet(serde_json::json!({"error":{"code":-32000,"message":"refus"}}));
        assert!(matches!(
            settle("status", refused),
            Err(CliError::Rpc { code: -32000, .. })
        ));
    }

    #[test]
    fn unreachable_daemon_suggests_how_to_start_it() {
        let h = CliError::DaemonUnreachable("pas de socket".into())
            .hint()
            .unwrap();
        assert!(h.contains("penelope start"));
    }

    #[tokio::test]
    async fn calling_an_absent_daemon_is_a_clean_error() {
        let dir = tempfile::tempdir().unwrap();
        let e = call(
            &dir.path().join("rpc.sock"),
            "status",
            serde_json::json!({}),
        )
        .await
        .unwrap_err();
        assert_eq!(e.exit_code(), c::DAEMON_UNREACHABLE);
    }

    #[test]
    fn socket_path_follows_home() {
        let p = socket_path(Some(std::path::PathBuf::from("/srv/pen"))).unwrap();
        assert_eq!(p, std::path::PathBuf::from("/srv/pen/state/rpc.sock"));
    }
}
