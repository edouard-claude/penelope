//! Flux du tour courant. Seule une catégorie fermée accompagne la sonde de présence.
use anyhow::{Result, ensure};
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
pub const LIMIT: Duration = Duration::from_secs(600);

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
    Workflow,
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
        "tool_call" => match event["name"].as_str()? {
            "http_fetch" => Web,
            "shell_exec" | "read_terminal" => Shell,
            n if n.starts_with("mcp__") => Mcp,
            n if n.starts_with("fs_") || n == "artifact_read" => Files,
            n if n.starts_with("mem_") || n.starts_with("history_") => Memory,
            n if n.starts_with("workflow_") => Workflow,
            _ => Tool,
        },
        _ => return None,
    })
}

pub async fn chat(
    dir: &Path,
    session: &str,
    prompt: &str,
    start: Instant,
    update: impl Fn(Phase),
) -> Result<Vec<u8>> {
    let state = dir.join("../Penelope/state");
    let owner = dir.metadata()?.uid();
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
        json!({"session":session,"text":prompt}),
    );
    req.auth = Some(auth.trim().into());
    let mut bytes = serde_json::to_vec(&req)?;
    bytes.push(b'\n');
    socket.write_all(&bytes).await?;
    update(Phase::Thinking);
    read_reply(socket, start, update).await
}

async fn read_reply(
    socket: impl AsyncReadExt + Unpin,
    start: Instant,
    update: impl Fn(Phase),
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut input = BufReader::new(socket);
    let mut deadline = start + FIRST_PROGRESS;
    let mut last = Phase::Thinking;
    loop {
        bytes.clear();
        timeout_at(
            deadline,
            (&mut input).take(2_097_152).read_until(b'\n', &mut bytes),
        )
        .await??;
        ensure!(bytes.last() == Some(&b'\n'), "flux incomplet");
        let packet: Value = serde_json::from_slice(&bytes)?;
        ensure!(packet["jsonrpc"] == "2.0", "réponse RPC invalide");
        if packet["id"] == 1 {
            ensure!(packet["result"].is_object(), "tour refusé");
            return Ok(serde_json::to_vec(&packet["result"])?);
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
            }
            if last != next {
                update(next);
                last = next;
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

    async fn replay(events: &[(u64, &str)]) -> (u64, Result<Vec<u8>>) {
        let start = Instant::now();
        let (reader, mut writer) = tokio::io::duplex(4096);
        let stream = read_reply(reader, start, |_| {});
        let emit = async {
            for &(seconds, kind) in events {
                tokio::time::sleep(Duration::from_secs(seconds)).await;
                let packet = match kind {
                    "done" => json!({"jsonrpc":"2.0","id":1,"result":{"outcome":"answered"}}),
                    "empty" => {
                        json!({"jsonrpc":"2.0","method":"event","params":{"type":"delta","text":""}})
                    }
                    _ => {
                        json!({"jsonrpc":"2.0","method":"event","params":{"type":kind,"text":"x"}})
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
            (600, vec![(110, "prefill"); 6]),
            (300, vec![(150, "heartbeat"), (105, "empty")]),
            (200, vec![(20, "delta")]),
            (450, vec![(270, "delta")]),
            (330, vec![(150, "delta")]),
            (600, vec![(110, "reasoning"); 6]),
        ] {
            let (elapsed, reply) = replay(&events).await;
            assert_eq!(elapsed, expected);
            assert!(reply.unwrap_err().is::<tokio::time::error::Elapsed>());
        }
    }
}
