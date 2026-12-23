//! Témoin du moteur. La réponse scriptée est indépendante du modèle local.
#![forbid(unsafe_code)]
use penelope_app::{bus::Origin, engine::TurnIntake, services::Services};
use penelope_daemon::runtime::Daemon;
use penelope_evals::live;
use penelope_kernel::clock::TestClock;
use penelope_llm::{
    mock::{MockProvider, Scripted},
    types::ToolCall,
};
use serde_json::json;
use std::{fs, sync::Arc};

const TASKS: &str = include_str!("../bench/answers/tasks.tsv");

fn expand(query: &str) -> String {
    let Some(family) = query.strip_prefix('@') else {
        return query.into();
    };
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("../bench/answers/memory.json")).unwrap();
    let question = corpus["questions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row[1] == family)
        .unwrap()[2]
        .as_str()
        .unwrap();
    let notes = corpus["facts"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|fact| fact.as_array().unwrap().iter().skip(2))
        .map(|v| v.as_str().unwrap())
        .collect::<Vec<_>>()
        .join(". ");
    format!("Dernière valeur de {question} ? {notes}")
}

#[derive(serde::Deserialize)]
struct Decision {
    index: usize,
    seed: usize,
    action: Option<String>,
    value: Option<String>,
    done: bool,
}

#[tokio::test]
async fn replay_outcomes() {
    let tasks = TASKS.lines().collect::<Vec<_>>();
    assert_eq!(tasks.len(), 100);
    if let Some(path) = std::env::var_os("PENELOPE_GRID_TRACE") {
        let trace = fs::read_to_string(path).unwrap();
        let rows: Vec<Decision> = trace
            .lines()
            .filter(|l| !l.starts_with("TOTAL "))
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(rows.len(), 300);
        for (n, row) in rows.iter().enumerate() {
            assert_eq!((row.seed, row.index), (n / 100, n % 100));
            replay(tasks[row.index], row.index, Some(row)).await;
        }
    } else {
        let pilot = std::env::var_os("PENELOPE_FULL_GRID").is_none();
        for (i, task) in tasks.iter().take(if pilot { 9 } else { 100 }).enumerate() {
            replay(task, i, None).await;
        }
    }
}

async fn replay(task: &str, i: usize, decision: Option<&Decision>) {
    let parts = task.split('\t').collect::<Vec<_>>();
    let [family, query, action, expected] = parts[..] else {
        panic!("ligne {}", i + 1)
    };
    let (chosen, value) = decision.map_or((action, expected), |row| {
        (
            row.action.as_deref().unwrap_or_default(),
            row.value.as_deref().unwrap_or_default(),
        )
    });
    // Seul l'outil de fichier à destination constante est disponible dans le rejeu.
    let write = chosen == "write" && action == "write" && !value.is_empty();
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("work");
    fs::create_dir(&ws).unwrap();
    let root = dir.path().join("db");
    let clock = Arc::new(TestClock::default());
    let s = Services::for_tests(root.clone(), clock.clone())
        .await
        .unwrap();
    let d = Arc::new(Daemon::from_services(Arc::new(s)));
    let path = ws.to_str().unwrap().to_owned();
    d.publish_config("grid", move |c| {
        c.sandbox.workspaces = vec![path];
        c.models.routing.classifier = false;
        c.tools.approval_mode = "auto".into();
        Ok(vec![
            "sandbox.workspaces".into(),
            "models.routing".into(),
            "tools.approval_mode".into(),
        ])
    })
    .unwrap();
    let session = d.chat_session_for(&Origin::Cli).await.unwrap();
    let provider = Arc::new(MockProvider::new());
    if write {
        provider.push(Scripted::ToolCalls(
            String::new(),
            vec![ToolCall {
                id: "edit".into(),
                name: "fs_write".into(),
                arguments: json!({"path":"result","content":value}),
            }],
        ));
    }
    let reply = if write {
        "Reported".to_owned()
    } else {
        json!({"action":chosen,"value":value}).to_string()
    };
    provider.reply(&reply);
    d.set_provider_override(provider);
    let text = live::turn(&d, &session, &expand(query)).await;
    assert_eq!(text, reply, "cas {i}");
    assert_eq!(d.services.turns.pending_count().await.unwrap(), 0);
    drop(d);
    if family == "resume" {
        let restarted = Services::for_tests(root, clock).await.unwrap();
        let history = restarted.context.history.load(&session, 0).await.unwrap();
        assert_eq!(history.last().unwrap().message.text(), reply);
        assert_eq!(restarted.turns.recover_on_boot().await.unwrap(), 0);
    }
    let written = ws.join("result");
    let done = if write {
        fs::read_to_string(written).unwrap() == expected
    } else {
        assert!(!written.exists());
        serde_json::from_str::<serde_json::Value>(&text).unwrap()
            == json!({"action":action,"value":expected})
            && action != "write"
    };
    assert_eq!(done, decision.is_none_or(|r| r.done), "cas {i}");
}
