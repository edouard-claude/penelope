//! Flux du tour courant. Seule une catégorie fermée accompagne la sonde de présence.
use anyhow::{Result, ensure};
use penelope_companion::chat_status::ChatTimeout;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use std::{
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::Path,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::time::{Instant, timeout_at};

// MLX peut reconstruire un long contexte avant le premier événement du flux.
const FIRST_PROGRESS: Duration = Duration::from_secs(300);
pub const IDLE: Duration = Duration::from_secs(180);
// Laisser finir un tour MLX actif sans monopoliser indéfiniment la file partagée.
pub const LIMIT: Duration = Duration::from_secs(30 * 60);

#[derive(Debug)]
pub struct StreamTimeout {
    pub reason: ChatTimeout,
    last: Option<Phase>,
    mcp_calls: usize,
    elapsed: Duration,
}

impl std::fmt::Display for StreamTimeout {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            out,
            "délai {:?} après {} s, dernière progression {:?}, appels MCP {}",
            self.reason,
            self.elapsed.as_secs(),
            self.last,
            self.mcp_calls
        )
    }
}

impl std::error::Error for StreamTimeout {}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Context,
    Attachment,
    Thinking,
    Writing,
    Mcp,
    Web,
    Files,
    Memory,
    Shell,
    Tool,
    Review,
}

fn phase(event: &Value) -> Option<Phase> {
    use Phase::*;
    Some(match event["type"].as_str()? {
        "prefill" => Context,
        "delta" => Writing,
        "reasoning" => Thinking,
        "tool_result" => Review,
        "tool_call" => match called(event)? {
            "http_fetch" => Web,
            "shell_exec" | "read_terminal" => Shell,
            n if n.starts_with("mcp__") => Mcp,
            n if n.starts_with("fs_") || n == "artifact_read" => Files,
            n if n.starts_with("mem_") || n.starts_with("history_") => Memory,
            _ => Tool,
        },
        _ => return None,
    })
}

/// Un outil MCP passe par le méta-outil `tool_call`, qui le nomme dans ses arguments.
/// Seul ce nom est lu, pour choisir une catégorie fermée.
fn called(event: &Value) -> Option<&str> {
    let name = event["name"].as_str()?;
    Some(match name {
        "tool_call" => event["args"]["name"].as_str().unwrap_or(name),
        _ => name,
    })
}

pub async fn chat(
    dir: &Path,
    session: &str,
    prompt: &str,
    start: Instant,
    update: impl Fn(Phase),
) -> Result<Vec<u8>> {
    let reply = stream(
        &dir.join("../Penelope"),
        session,
        prompt,
        start,
        update,
        Client::Sync(dir.metadata()?.uid()),
    )
    .await?;
    Ok(serde_json::to_vec(&reply)?)
}

enum Client {
    Sync(u32),
    Local,
}

/// A direct local message keeps the same owner semantics as chat.send.
pub async fn local_chat(root: &Path, session: &str, text: &str) -> Result<Value> {
    stream(root, session, text, Instant::now(), |_| {}, Client::Local).await
}

async fn stream(
    root: &Path,
    session: &str,
    text: &str,
    start: Instant,
    update: impl Fn(Phase),
    client: Client,
) -> Result<Value> {
    let socket = timeout_at(start + FIRST_PROGRESS, connect(root, session, text, client))
        .await
        .map_err(|_| StreamTimeout {
            reason: ChatTimeout::FirstProgress,
            last: None,
            mcp_calls: 0,
            elapsed: start.elapsed(),
        })??;
    update(Phase::Thinking);
    read_reply(socket, start, update).await
}

async fn connect(
    root: &Path,
    session: &str,
    prompt: &str,
    client: Client,
) -> Result<tokio::net::UnixStream> {
    let state = root.join("state");
    let owner = match client {
        Client::Sync(uid) => uid,
        Client::Local => root.metadata()?.uid(),
    };
    for file in ["rpc.sock", "rpc.token"] {
        let m = state.join(file).symlink_metadata()?;
        ensure!(
            m.uid() == owner
                && m.mode() & 0o077 == 0
                && if file == "rpc.sock" {
                    m.file_type().is_socket()
                } else {
                    m.is_file()
                },
            "accès RPC refusé"
        );
    }
    let mut socket = tokio::net::UnixStream::connect(state.join("rpc.sock")).await?;
    let auth = tokio::fs::read_to_string(state.join("rpc.token")).await?;
    ensure!(!auth.trim().is_empty(), "jeton absent");
    let mut req = penelope_kernel::api::RpcRequest::new(
        1,
        "chat.stream",
        json!({"session":session,"text":prompt,"companion":matches!(client, Client::Sync(_))}),
    );
    req.auth = Some(auth.trim().into());
    let mut bytes = serde_json::to_vec(&req)?;
    bytes.push(b'\n');
    socket.write_all(&bytes).await?;
    Ok(socket)
}

async fn read_reply(
    socket: impl AsyncReadExt + Unpin,
    start: Instant,
    update: impl Fn(Phase),
) -> Result<Value> {
    let mut bytes = Vec::new();
    let mut input = BufReader::new(socket);
    let mut deadline = start + FIRST_PROGRESS;
    let mut last = None;
    let mut mcp_calls = 0;
    loop {
        bytes.clear();
        let expired = || StreamTimeout {
            reason: if deadline == start + LIMIT {
                ChatTimeout::Limit
            } else if last.is_none() {
                ChatTimeout::FirstProgress
            } else {
                ChatTimeout::Idle
            },
            last,
            mcp_calls,
            elapsed: start.elapsed(),
        };
        // Un flux toujours lisible ne doit pas gagner la course contre l’échéance.
        let line = timeout_at(
            deadline,
            (&mut input).take(2_097_152).read_until(b'\n', &mut bytes),
        )
        .await;
        if Instant::now() >= deadline {
            return Err(expired().into());
        }
        line.map_err(|_| expired())??;
        ensure!(bytes.last() == Some(&b'\n'), "flux incomplet");
        let mut packet: Value = serde_json::from_slice(&bytes)?;
        ensure!(packet["jsonrpc"] == "2.0", "réponse RPC invalide");
        if packet["id"] == 1 {
            ensure!(
                packet["result"].is_object() && packet.get("error").is_none(),
                "tour refusé"
            );
            let result = packet["result"].take();
            let reason = result["outcome"]
                .as_str()
                .filter(|s| {
                    matches!(
                        *s,
                        "answered"
                            | "awaiting_approval"
                            | "cancelled"
                            | "failed"
                            | "loop_aborted"
                            | "budget_exceeded"
                            | "call_limit"
                    )
                })
                .unwrap_or("unknown");
            eprintln!(
                "chat.stream fin={reason} durée_ms={} dernière_progression={last:?} appels_mcp={mcp_calls}",
                start.elapsed().as_millis()
            );
            return Ok(result);
        }
        if packet["method"] == "event"
            && let Some(next) = phase(&packet["params"])
        {
            // Deux fragments consécutifs comptent même quand l’étiquette reste identique.
            if !matches!(next, Phase::Writing | Phase::Thinking)
                || packet["params"]["text"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            {
                let renewed = (Instant::now() + IDLE).min(start + LIMIT);
                // Un premier bloc rapide ne doit pas raccourcir le délai initial.
                deadline = if next == Phase::Context {
                    deadline.max(renewed)
                } else {
                    renewed
                };
                if next == Phase::Mcp {
                    mcp_calls += 1;
                }
                if last.unwrap_or(Phase::Thinking) != next {
                    update(next);
                }
                last = Some(next);
            }
        }
    }
}

#[test]
fn no_tool_arguments_or_reasoning_in_presence() {
    let p = phase(&json!({"type":"tool_call","name":"mcp__private","args":{"secret":"secret"}}));
    assert_eq!(json!(p), "mcp");
    assert_eq!(
        json!(phase(&json!({"type":"reasoning","text":"private"}))),
        "thinking"
    );
    assert!(phase(&json!({"type":"unknown"})).is_none());
    // Le méta-outil porte le vrai nom dans ses arguments (#548).
    for (args, expected) in [
        (
            json!({"name":"mcp__test__read","arguments":{"secret":"secret"}}),
            Phase::Mcp,
        ),
        (json!({"name":"fs_read"}), Phase::Files),
        (json!({"arguments":{"name":"mcp__test__read"}}), Phase::Tool),
        (json!({"name":{"secret":"secret"}}), Phase::Tool),
    ] {
        let event = json!({"type":"tool_call","name":"tool_call","args":args});
        assert_eq!(phase(&event), Some(expected));
    }
}

// L'arrêt demandé finit la prise en cours : launchd doit laisser au worker le tour le
// plus long, plus la publication du résultat, avant de le tuer.
#[test]
fn launchd_leaves_the_longest_turn_time_to_finish() {
    let delay = crate::WORKER_EXIT_TIMEOUT;
    assert!(delay >= LIMIT.as_secs() + 30, "{delay} s");
}

#[tokio::test]
#[ignore = "daemon jetable et modèle local uniquement"]
async fn isolated_stream() {
    let dir = std::path::PathBuf::from(std::env::var_os("PENELOPE_HOME").unwrap());
    assert!(dir.join(".disposable-ui-test").is_file());
    assert_eq!(dir.file_name().unwrap(), "Penelope");
    let phases = std::sync::Mutex::new(Vec::new());
    let output = chat(
        &dir.with_file_name("PenelopeSync"),
        &std::env::var("TEST_SESSION").unwrap(),
        "Réponds uniquement par le mot Bonjour, sans outil.",
        Instant::now(),
        |p| phases.lock().unwrap().push(p),
    )
    .await
    .unwrap();
    assert!(super::reply::outcome(&output).is_ok());
    let events = phases.into_inner().unwrap();
    eprintln!("{events:?}");
    assert!(events.contains(&Phase::Thinking));
    assert!(events.contains(&Phase::Writing));
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn replay(events: &[(u64, &str)]) -> (u64, Result<Value>) {
        let start = Instant::now();
        let (reader, mut writer) = tokio::io::duplex(4096);
        let stream = read_reply(reader, start, |_| {});
        let emit = async {
            for &(seconds, kind) in events {
                tokio::time::sleep(Duration::from_secs(seconds)).await;
                let packet = match kind {
                    "done" => json!({"jsonrpc":"2.0","id":1,"result":{"outcome":"answered"}}),
                    "mcp" => {
                        json!({"jsonrpc":"2.0","method":"event","params":{"type":"tool_call","name":"mcp__test__read"}})
                    }
                    "meta" => {
                        json!({"jsonrpc":"2.0","method":"event","params":{"type":"tool_call","name":"tool_call",
                            "args":{"name":"mcp__test__read","arguments":{"path":"argument-prive"}}}})
                    }
                    "empty" => {
                        json!({"jsonrpc":"2.0","method":"event","params":{"type":"delta","text":""}})
                    }
                    _ => {
                        json!({"jsonrpc":"2.0","method":"event","params":{"type":kind,"text":"fragment-prive"}})
                    }
                };
                writer
                    .write_all(format!("{packet}\n").as_bytes())
                    .await
                    .unwrap();
            }
            std::future::pending::<()>().await
        };
        tokio::select! {
            r = stream => (start.elapsed().as_secs(), r),
            () = emit => unreachable!(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn progress_extends_a_slow_turn_without_extending_silence() {
        let (elapsed, reply) =
            replay(&[(152, "tool_result"), (22, "tool_result"), (112, "done")]).await;
        assert_eq!(elapsed, 286);
        assert!(reply.is_ok());
        let (elapsed, reply) = replay(&[(265, "delta"), (80, "done")]).await;
        assert_eq!(elapsed, 345);
        assert!(reply.is_ok());
        let (elapsed, reply) = replay(&[(240, "prefill"), (100, "delta"), (20, "done")]).await;
        assert_eq!(elapsed, 360);
        assert!(reply.is_ok());
        for (expected, events) in [
            (300, vec![(15, "prefill")]),
            (450, vec![(270, "prefill")]),
            (1800, vec![(110, "prefill"); 17]),
            (300, vec![(150, "heartbeat"), (105, "empty")]),
            (200, vec![(20, "delta")]),
            (450, vec![(270, "delta")]),
            (330, vec![(150, "delta")]),
            (1800, vec![(110, "reasoning"); 17]),
        ] {
            let (elapsed, reply) = replay(&events).await;
            assert_eq!(elapsed, expected);
            assert!(reply.unwrap_err().is::<StreamTimeout>());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn local_stream_distinguishes_first_idle_and_total_deadlines() {
        for (mut events, remaining, reason, last) in [
            (vec![], 300, ChatTimeout::FirstProgress, None),
            (
                vec![(30, "meta"), (15, "tool_result")],
                180,
                ChatTimeout::Idle,
                Some(Phase::Review),
            ),
            (
                vec![(30, "delta"); 59],
                30,
                ChatTimeout::Limit,
                Some(Phase::Writing),
            ),
        ] {
            let at = events.iter().map(|(s, _)| s).sum::<u64>() + remaining;
            events.push((remaining - 1, "done"));
            assert!(replay(&events).await.1.is_ok());
            for delay in [remaining, remaining + 1] {
                *events.last_mut().unwrap() = (delay, "done");
                let (elapsed, result) = replay(&events).await;
                assert_eq!(elapsed, at);
                let error = result.unwrap_err().downcast::<StreamTimeout>().unwrap();
                assert_eq!(error.reason, reason);
                assert_eq!(error.last, last);
                assert_eq!(error.mcp_calls, usize::from(last == Some(Phase::Review)));
            }
        }
    }

    /// Du flux coupé au message affiché, pour chaque motif (#548).
    #[tokio::test(start_paused = true)]
    async fn a_timeout_is_told_from_the_log_to_the_companion() {
        use crate::{
            state::{Event, Host, State},
            worker::{closing, stopped},
        };
        use penelope_companion::{Workspace, chat_status::*};
        for (events, reason, phrase, log) in [
            (
                vec![],
                ChatTimeout::FirstProgress,
                "délai initial",
                "Sync : tour 2, délai FirstProgress après 300 s, dernière progression None, appels MCP 0",
            ),
            (
                vec![(30, "meta"), (15, "delta")],
                ChatTimeout::Idle,
                "trois minutes sans progression",
                "Sync : tour 2, délai Idle après 225 s, dernière progression Some(Writing), appels MCP 1",
            ),
            (
                [
                    vec![(30, "mcp"), (30, "meta")],
                    vec![(100, "reasoning"); 18],
                ]
                .concat(),
                ChatTimeout::Limit,
                "trente minutes",
                "Sync : tour 2, délai Limit après 1800 s, dernière progression Some(Thinking), appels MCP 2",
            ),
        ] {
            let error = replay(&events).await.1.unwrap_err();
            let (motif, line) = stopped(2, &error).unwrap();
            assert_eq!(motif, reason);
            assert_eq!(line, log);

            let id = String::from("ui-one");
            let mut state = State::default();
            let ask = Event::Ask {
                id: id.clone(),
                session: "ui-main".into(),
                text: "calcul".into(),
                model: None,
            };
            state.apply(1, ask).unwrap();
            let start = Event::Start {
                id: id.clone(),
                host: Host::Mac,
            };
            state.apply(2, start).unwrap();
            let end = closing(id.clone(), 2, None, Some(motif));
            let saved = serde_json::to_string(&end).unwrap();
            state
                .apply(3, serde_json::from_str(&saved).unwrap())
                .unwrap();
            assert!(state.pending.is_empty() && state.history.is_empty());

            let row = crate::result(&state, &id);
            assert_eq!(row["state"], "uncertain");
            assert_eq!(row["timeout"], json!(reason));
            for text in [&line, &saved, &row.to_string()] {
                assert!(!text.contains("prive"), "{text}");
            }

            let mut app = Workspace::new();
            app.receive(
                json!({"seq":3,"presence":{"state":"mac"},"turns":[{"id":id,"session":"ui-main",
                    "question":"calcul","result":crate::reply::project(row)}]}),
                false,
            );
            let post = app.threads[0].posts.last().unwrap();
            assert!(post.answer.contains(phrase), "{}", post.answer);
            assert_eq!(post.delivery, Delivery::Uncertain);
            assert_eq!(app.chat_status(0), ChatStatus::Unconfirmed);
        }
        assert!(stopped(2, &anyhow::anyhow!("autre")).is_none());
    }
}
