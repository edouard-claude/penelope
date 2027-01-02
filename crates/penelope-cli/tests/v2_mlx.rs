//! Opt-in MBP checks. Isolated database, synthetic MCP responses, no delivery channel.
use anyhow::{Result, ensure};
use penelope_app::{bus::Origin, elicitation::Destination, engine::TurnIntake, ports::McpGateway};
use penelope_daemon::{
    rpc::Rpc,
    runner,
    runtime::{Daemon, context_of},
};
use penelope_evals::live;
use penelope_kernel::{api::RpcRequest, clock::SystemClock, schedules::TriggerKind};
use penelope_llm::ToolDef;
use penelope_mcp::{protocol::ToolDescriptor, registry::RegisteredTool};
use penelope_orchestrator::scheduler;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::time::{Duration, Instant, timeout};

const TOOL: &str = "mcp__fixture__read";
struct Fixture(AtomicUsize);
#[async_trait::async_trait]
impl McpGateway for Fixture {
    async fn call_tool(&self, name: &str, _: &Value, _: Destination) -> Result<Value, String> {
        if name != TOOL {
            return Err("unexpected tool".into());
        }
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(json!({"content":[{"type":"text","text":"Code de contrôle 72491."}]}))
    }
    async fn server_lines(&self) -> Vec<String> {
        vec!["fixture".into()]
    }
    async fn eager_tools(&self) -> Vec<ToolDef> {
        vec![ToolDef::new(
            TOOL,
            "Lecture du code de contrôle",
            json!({"type":"object","properties":{}}),
        )]
    }
}

async fn isolated(root: &std::path::Path) -> Result<Arc<Daemon>> {
    let model = live::require_env(&["PENELOPE_LIVE_LOCAL_MODEL"]).remove(0);
    ensure!(model.starts_with("local:"));
    let d = live::local_daemon(
        root,
        Arc::new(SystemClock),
        "http://127.0.0.1:18282/v1",
        &model,
        None,
    )
    .await;
    d.publish_config("fixture", |cfg| {
        cfg.tools.approval_mode = "reads".into();
        cfg.models.routing.hybrid = Some(serde_json::from_value(json!({"mode":"local_only","local":model,"resources":{"slots":1,"backend_slots":1}})).unwrap());
        cfg.runners.count = 4;
        cfg.telegram.quiet_hours.clear();
        Ok(vec![
            "models.routing.hybrid".into(),
            "tools.approval_mode".into(),
            "runners.count".into(),
            "telegram.quiet_hours".into(),
        ])
    })?;
    d.provider_for(&model)
        .await
        .map_err(anyhow::Error::msg)?
        .fetch_models()
        .await?;
    // Share only the local GPU permit with a running instance, never its database.
    if let Some(dir) = std::env::var_os("PENELOPE_LIVE_MLX_LOCK_DIR") {
        let dir = std::path::PathBuf::from(dir);
        ensure!(dir.is_absolute() && dir.canonicalize()? == dir);
        ensure!(dir.join("mlx-0.lock").symlink_metadata()?.is_file());
        let gate = &d.services.catalog.admission;
        gate.configure(gate.resources(), Some(dir));
    }
    Ok(d)
}

#[tokio::test]
#[ignore = "requires local MLX on port 18282"]
async fn atelier_mlx_stream() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let d = isolated(dir.path()).await?;
    let fixture = Arc::new(Fixture(AtomicUsize::new(0)));
    let desc = ToolDescriptor::parse(
        &json!({"name":"read","description":"Lecture du code de contrôle","inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
    ).unwrap();
    d.services
        .mcp_tools
        .replace_server_tools(
            "fixture",
            vec![RegisteredTool::from_descriptor("fixture", &desc)],
            "2027-01-01T00:00:00Z",
        )
        .await?;
    d.slots.mcp.set(Some(fixture.clone()));
    let sid = d.chat_session_for(&Origin::Cli).await?;
    let rpc = Rpc::new(d.core.clone());
    let req = RpcRequest::new(
        1,
        "chat.stream",
        json!({"session":sid,"companion":true,
        "text":format!("Appelle une seule fois {TOOL} avec {{}} puis réponds uniquement avec le code de contrôle reçu.")}),
    );
    let (reader, mut writer) = tokio::io::duplex(65536);
    let pool = tokio::spawn(runner::run_pool(d.clone()));
    let stream = rpc.handle_streaming(req, &mut writer, std::future::pending());
    let ((), result) =
        tokio::try_join!(stream, penelope_sync::monitor_chat(reader, Instant::now()))?;
    pool.abort();
    let count = fixture.0.load(Ordering::SeqCst);
    eprintln!("fixture_calls={count}");
    ensure!(
        count == 1
            && result["outcome"] == "answered"
            && result["text"].as_str().is_some_and(|s| s.contains("72491"))
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires local MLX on port 18282"]
async fn scheduled_mlx_batch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let d = isolated(dir.path()).await?;
    let ctx = context_of(&d.core);
    let ports = d.slots.scheduler();
    let fixtures = [
        (
            "tri",
            "Tri des e-mails. Le courriel 818 est une publicité et le 329 une panne urgente. Donne le numéro urgent.",
            "329",
        ),
        (
            "tech",
            "Veille tech. Versions du paquet, 103 et 274. Donne la plus récente.",
            "274",
        ),
        (
            "veille",
            "Veille générale. Les dossiers 611 et 705 sont clos, 423 est ouvert. Donne le numéro ouvert.",
            "423",
        ),
        (
            "agenda",
            "Agendas. Réunion 214 à 10 h, 953 à 9 h. Donne le numéro de la première réunion.",
            "953",
        ),
    ];
    let pool = tokio::spawn(runner::run_pool(d.clone()));
    for group in [&fixtures[..1], &fixtures[1..2], &fixtures[2..]] {
        let start = Instant::now();
        let mut pending = Vec::new();
        for (label, prompt, answer) in group {
            let sched=d.services.schedules.create(TriggerKind::Interval,json!({"every_ms":3600000}),
                json!({"type":"prompt","prompt":format!("{prompt} Réponds uniquement par le numéro. Aucun outil."),"origin":Origin::Cli.to_value(),"livrable":"message"}),json!({})).await.map_err(anyhow::Error::msg)?;
            let report = scheduler::run_now(&ctx, &ports, &sched.id).await?;
            ensure!(report["fired"].as_array().is_some_and(|v| v.len() == 1));
            let id: String = d
                .services
                .store
                .read(|c| {
                    Ok(c.query_row(
                        "select id from turn_queue order by rowid desc limit 1",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .await?;
            pending.push((label, answer, d.bus.wait_for(&id)));
        }
        for (label, answer, done) in pending {
            let outcome = timeout(Duration::from_secs(1800), done).await??;
            let ok = matches!(outcome,penelope_agent::TurnOutcome::Answered{ref text,..} if text.contains(answer));
            eprintln!(
                "schedule={label} ok={ok} elapsed_ms={}",
                start.elapsed().as_millis()
            );
            ensure!(ok);
        }
    }
    pool.abort();
    let (requests,tools):(i64,i64)=d.services.store.read(|c|Ok(c.query_row("select (select count(*) from llm_requests),(select count(*) from events where kind='tool.result')",[],|r|Ok((r.get(0)?,r.get(1)?)))?)).await?;
    eprintln!("requests={requests} tools={tools}");
    ensure!(requests == 4 && tools == 0);
    Ok(())
}
