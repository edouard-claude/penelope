//! Synthetic scheduled runs. Only the read-only fixture can be called.
use super::*;
use penelope_kernel::{clock::TestClock, schedules::TriggerKind, turn::Turn};
use std::collections::HashMap;

const TASKS: [(&str, &str, &str); 4] = [
    (
        "mail",
        "Tri des e-mails. Quel message demande une réponse urgente ?",
        "M2",
    ),
    (
        "tech",
        "Veille tech. Quelle version corrige la panne ?",
        "V7",
    ),
    (
        "news",
        "Veille générale. Quelle ville accueille le salon ?",
        "Lyon",
    ),
    (
        "agenda",
        "Agendas. Quelle réunion chevauche le rendez-vous de 10 h à 11 h ?",
        "R3",
    ),
];

async fn run(
    d: &Arc<Daemon>,
    turn: Turn,
    name: &str,
    expected: &str,
    calls: &Mutex<Vec<Call>>,
) -> bool {
    let start = Instant::now();
    let sid = turn.session_id.clone();
    let result = tokio::time::timeout(
        LIMIT,
        penelope_daemon::runner::process(d, turn, Duration::from_secs(30)),
    )
    .await;
    let elapsed = start.elapsed().as_millis();
    let events = d.services.events.session_events(&sid, 0).await.unwrap();
    let progress = events
        .iter()
        .rev()
        .find(|e| e.kind == "schedule.progress")
        .map(|e| &e.payload["state"]);
    let reads = events
        .iter()
        .filter(|e| e.kind == "tool.result" && e.payload["tool"] == READ && e.payload["ok"] == true)
        .count();
    let list = calls.lock().unwrap();
    let requests: Vec<_> = list.iter().filter(|c| c.session == sid).collect();
    let passed = matches!(&result, Ok(TurnOutcome::Answered{text,..}) if text.trim() == expected)
        && progress.is_some_and(|s| s == "completed")
        && reads == 1
        && !requests.is_empty()
        && requests.iter().all(|c| c.complete());
    eprintln!(
        "{}",
        json!({"task":name,"progress":progress,"correct":passed,"duration_ms":elapsed,
        "mcp_reads":reads,"calls":requests,"memory":memory()})
    );
    passed
}

async fn replay(model: &str, port: u16, mock: Option<Arc<dyn Provider>>) {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(TestClock::default());
    let url = format!("http://127.0.0.1:{port}/v1");
    let d = live::local_daemon(dir.path(), clock.clone(), &url, model, None).await;
    d.publish_config("morning", |c| {
        c.telegram.quiet_hours.clear();
        c.models.routing.fallback.clear();
        c.models.routing.hybrid =
            Some(serde_json::from_value(json!({"mode":"local_only","local":model})).unwrap());
        Ok(vec!["models.routing".into(), "telegram.quiet_hours".into()])
    })
    .unwrap();
    install_mcp(&d, "M1 bulletin, M2 réponse urgente. V6 panne, V7 correctif. Salon à Lyon. R2 de 8h à 9h, R3 de 10h30 à 11h30.".into()).await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let provider = match mock {
        Some(p) => p,
        None => d.provider_for(model).await.unwrap(),
    };
    d.set_provider_override(Arc::new(Meter {
        provider,
        calls: calls.clone(),
        mission: None,
        read: true,
        started: Instant::now(),
    }));
    let mut tasks = HashMap::new();
    for (name, question, _) in TASKS {
        let prompt = format!(
            "Appelle exactement une fois {READ} avec {{}}. {question} Réponds uniquement par la valeur demandée, sans ponctuation."
        );
        let s = d.services.schedules.create(TriggerKind::Interval,json!({"every_ms":3600000}),
            json!({"type":"prompt","prompt":prompt,"origin":Origin::Cli.to_value(),"livrable":"message"}),json!({})).await.unwrap();
        tasks.insert(s.id, name);
    }
    clock.advance_ms(3600500);
    let context = penelope_daemon::runtime::context_of(&d.core);
    penelope_orchestrator::scheduler::tick(&context, &d.slots.scheduler())
        .await
        .unwrap();
    let mut turns = HashMap::new();
    for _ in TASKS {
        let turn = d
            .services
            .turns
            .claim("morning")
            .await
            .unwrap()
            .expect("scheduled turn");
        let name = tasks[turn.payload["schedule"].as_str().unwrap()];
        turns.insert(name, turn);
    }
    let mut next = |i: usize| {
        let (name, _, expected) = TASKS[i];
        run(&d, turns.remove(name).unwrap(), name, expected, &calls)
    };
    let mail = next(0).await;
    let tech = next(1).await;
    let (news, agenda) = tokio::join!(next(2), next(3));
    assert!(mail && tech && news && agenda);
}

#[tokio::test]
#[ignore = "requires a local MLX server with tool support"]
async fn live_morning() {
    let model = std::env::var("PENELOPE_LIVE_LOCAL_MODEL").unwrap();
    assert!(model.starts_with("local:"));
    let port = live::model("PENELOPE_MLX_PORT", "8080").parse().unwrap();
    replay(&model, port, None).await;
}

#[tokio::test]
async fn four_disposable_schedules_complete_after_one_read_each() {
    let p = Arc::new(MockProvider::new());
    p.set_responder(Some(Arc::new(|req| {
        if !req
            .messages
            .iter()
            .any(|m| m.role == penelope_llm::types::Role::Tool)
        {
            return Scripted::ToolCalls(
                String::new(),
                vec![ToolCall {
                    id: "c1".into(),
                    name: READ.into(),
                    arguments: json!({}),
                }],
            );
        }
        let (_, _, expected) = TASKS
            .iter()
            .find(|(_, question, _)| req.messages.iter().any(|m| m.text().contains(question)))
            .unwrap();
        Scripted::Text((*expected).into())
    })));
    replay("local:mock", 8080, Some(p)).await;
}
