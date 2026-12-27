//! Flux du tour courant. Seule une catégorie fermée accompagne la sonde de présence.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::Path,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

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
    let mut input = BufReader::new(socket);
    let mut last = Phase::Thinking;
    loop {
        bytes.clear();
        (&mut input)
            .take(2_097_152)
            .read_until(b'\n', &mut bytes)
            .await?;
        ensure!(bytes.last() == Some(&b'\n'), "flux incomplet");
        let packet: Value = serde_json::from_slice(&bytes)?;
        ensure!(packet["jsonrpc"] == "2.0", "réponse RPC invalide");
        if packet["id"] == 1 {
            ensure!(packet["result"].is_object(), "tour refusé");
            return Ok(serde_json::to_vec(&packet["result"])?);
        }
        if packet["method"] == "event"
            && let Some(next) = phase(&packet["params"])
            && last != next
        {
            update(next);
            last = next;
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
