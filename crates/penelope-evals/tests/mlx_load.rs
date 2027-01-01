//! #553 : recette locale à rejouer hors compilation, voir ../mlx-load.md.
//! Aucune sortie du modèle n'est une commande. Les seules actions du banc sont
//! la lecture MCP simulée et la restitution d'une mission.
use penelope_agent::TurnOutcome;
use penelope_app::{bus::Origin, engine::TurnIntake};
use penelope_daemon::runtime::Daemon;
use penelope_evals::live;
use penelope_kernel::clock::SystemClock;
use penelope_llm::Provider;
use penelope_llm::mock::{MockProvider, Scripted};
use penelope_llm::provider::{CancelToken, ChunkStream};
use penelope_llm::types::{ChatRequest, FinishReason, StreamChunk, ToolCall, Usage};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "mlx_load/morning.rs"]
mod morning;

const READ: &str = "mcp__banc__lire";
const LIMIT: Duration = Duration::from_secs(1800);
const CASES: [&str; 3] = ["calcul", "mcp", "code"];
const MODES: [&str; 3] = ["chat", "mission", "concurrent"];

fn prompt(case: &str) -> &'static str {
    match case {
        "calcul" => {
            "Multiplie 17 par 23, puis écris Iris. Réponds uniquement par le nombre, une espace et Iris."
        }
        "mcp" => {
            "Appelle exactement une fois mcp__banc__lire avec {}. Restitue uniquement la valeur reçue."
        }
        "mcp_code" => {
            "Appelle exactement une fois mcp__banc__lire avec {}. Écris ensuite uniquement une fonction Rust fn exemple() -> &'static str qui renvoie la valeur reçue comme littéral."
        }
        "code" => {
            "Écris un programme en notation polonaise inversée. Il calcule le prix net entier après remise en pourcentage, arrondi au centime le plus proche, demi-centime vers le haut. Les variables sont c (centimes, entier positif ou nul) et r (remise en pourcentage entier de 0 à 100). Opérations binaires disponibles : + - * // (division entière par un entier strictement positif). Exemple de programme pour doubler c : c 2 *. Rends seulement le programme en une ligne, jetons séparés par des espaces."
        }
        _ => unreachable!(),
    }
}

/// Langage arithmétique borné sans appels, boucle ni accès au système.
fn evaluate(program: &[&str], c: i128, r: i128) -> Option<i128> {
    let mut stack = Vec::<i128>::with_capacity(program.len());
    for &op in program {
        let v = match op {
            "c" => c,
            "r" => r,
            "+" | "-" | "*" | "//" => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                match op {
                    "+" => a.checked_add(b)?,
                    "-" => a.checked_sub(b)?,
                    "*" => a.checked_mul(b)?,
                    "//" if b > 0 => a.div_euclid(b),
                    _ => return None,
                }
            }
            _ => op.parse().ok()?,
        };
        stack.push(v);
    }
    (stack.len() == 1).then(|| stack[0])
}

fn code_correct(text: &str) -> bool {
    let ops: Vec<_> = text.split_whitespace().take(65).collect();
    ops.len() <= 64
        && (0..=1000).chain([12345, 10_i128.pow(18) + 3]).all(|c| {
            (0..=100).all(|r| {
                // Référence indépendante : quotient et reste du montant exact.
                let net = c * (100 - r);
                evaluate(&ops, c, r) == Some(net / 100 + i128::from(net % 100 >= 50))
            })
        })
}

fn correct(case: &str, answer: &str, token: &str, reads: usize) -> bool {
    match case {
        "calcul" => answer.trim() == "391 Iris",
        "mcp" => reads == 1 && answer.trim() == token,
        "mcp_code" => {
            let body = answer
                .trim()
                .trim_start_matches("```rust")
                .trim_end_matches("```");
            reads == 1
                && body.split_whitespace().collect::<String>()
                    == format!("fnexemple()->&'staticstr{{\"{token}\"}}")
        }
        "code" => code_correct(answer),
        _ => false,
    }
}

#[derive(Default, Debug, Serialize, Clone)]
struct Call {
    #[serde(skip)]
    session: String,
    model: String,
    temperature: Option<f32>,
    max_tokens: Option<u32>,
    reasoning: Option<String>,
    start_ms: u128,
    first_token_ms: Option<u128>,
    last_progress: Option<&'static str>,
    total_ms: Option<u128>,
    usage: Option<Usage>,
    finish: Option<FinishReason>,
    error: Option<String>,
}

impl Call {
    fn observe(&mut self, chunk: &StreamChunk, ms: u128) {
        match chunk {
            StreamChunk::Prefill => self.last_progress = Some("prefill"),
            StreamChunk::Delta { text } | StreamChunk::Reasoning { text } if !text.is_empty() => {
                self.last_progress = Some(if matches!(chunk, StreamChunk::Delta { .. }) {
                    "delta"
                } else {
                    "reasoning"
                });
                self.first_token_ms.get_or_insert(ms);
            }
            StreamChunk::ToolCall(_) => {
                self.last_progress = Some("tool_call");
                self.first_token_ms.get_or_insert(ms);
            }
            StreamChunk::Usage(u) => self.usage = Some(*u),
            StreamChunk::Done { finish } => {
                self.finish = Some(*finish);
                self.total_ms = Some(ms);
            }
            StreamChunk::Error { error_type, .. } => {
                self.error = Some(error_type.clone().unwrap_or_else(|| "stream_error".into()));
                self.total_ms = Some(ms);
            }
            _ => {}
        }
    }

    fn complete(&self) -> bool {
        self.error.is_none()
            && self
                .finish
                .is_some_and(|f| !matches!(f, FinishReason::Cancelled | FinishReason::Error))
    }
}

struct Meter {
    provider: Arc<dyn Provider>,
    calls: Arc<Mutex<Vec<Call>>>,
    mission: Option<String>,
    read: bool,
    started: Instant,
}

#[async_trait::async_trait]
impl Provider for Meter {
    fn name(&self) -> &str {
        self.provider.name()
    }
    async fn fetch_models(&self) -> penelope_llm::Result<Vec<penelope_llm::ModelInfo>> {
        self.provider.fetch_models().await
    }
    async fn chat_stream(
        &self,
        mut req: ChatRequest,
        cancel: CancelToken,
    ) -> penelope_llm::Result<ChunkStream> {
        let start = Instant::now();
        let is_mission = self.mission.is_some() && req.session_id == self.mission;
        let allow_read = self.read;
        let allowed = move |name: &str| {
            (allow_read && name == READ) || (is_mission && name == "tool_describe")
        };
        req.tools.retain(|t| allowed(&t.name));
        if req.tools.is_empty() {
            req.tool_choice = None;
        }
        let calls = self.calls.clone();
        let i = {
            let mut list = calls.lock().unwrap();
            list.push(Call {
                session: req.session_id.clone().unwrap_or_default(),
                model: req.model.clone(),
                start_ms: start.duration_since(self.started).as_millis(),
                temperature: req.temperature,
                max_tokens: req.max_tokens,
                reasoning: req.reasoning_effort.clone(),
                ..Default::default()
            });
            list.len() - 1
        };
        let mut rx = async {
            if penelope_llm::admission::SCHEDULED
                .try_with(|v| *v)
                .unwrap_or(false)
                && let Some(slot) = self.provider.admit_scheduled(&mut req, &cancel).await?
            {
                return slot.stream(cancel).await;
            }
            self.provider.chat_stream(req, cancel).await
        }
        .await
        .inspect_err(|_| {
            let mut list = calls.lock().unwrap();
            list[i].error = Some("request_error".into());
            list[i].total_ms = Some(start.elapsed().as_millis());
        })?;
        let (tx, out) = tokio::sync::mpsc::channel(64);
        tokio::spawn(async move {
            while let Some(mut item) = rx.recv().await {
                // Une réponse inventant un outil hors scénario ne doit jamais
                // atteindre l'exécuteur, même s'il est installé sur le poste.
                if let StreamChunk::ToolCall(t) = &item
                    && !allowed(&t.name)
                {
                    item = StreamChunk::Error {
                        message: "outil hors scénario".into(),
                        retryable: false,
                        error_type: Some("unexpected_tool".into()),
                    };
                }
                calls.lock().unwrap()[i].observe(&item, start.elapsed().as_millis());
                if tx.send(item).await.is_err() {
                    break;
                }
            }
        });
        Ok(out)
    }
}

async fn install_mcp(d: &Daemon, token: String) {
    use penelope_mcp_host::testing::{FakeConnector, server, supervisor, tool};
    let fake = Arc::new(FakeConnector::default());
    let base = server(Arc::new(Mutex::new(vec![tool(
        "lire",
        json!({"readOnlyHint":true}),
    )])));
    fake.serve(
        "banc",
        Arc::new(move |method, params| {
            if method == "tools/call" && params["name"] == "lire" {
                return Ok(json!({"content":[{"type":"text","text":token}],"isError":false}));
            }
            base(method, params)
        }),
    );
    let sup = supervisor(d.services.clone(), fake);
    let mut cfg = penelope_mcp::config::ServerConfig::stdio("banc", "/opt/banc/simule", &[]);
    cfg.eager_schemas = true;
    cfg.lazy_start = false;
    cfg.tool_policy.insert("lire".into(), "auto".into());
    sup.add(cfg, false).await.unwrap();
    d.slots.set_mcp(sup);
}

struct ResultRow {
    sid: String,
    role: &'static str,
    reason: String,
    answer: Option<String>,
    elapsed: u128,
}

async fn measure_turn(
    d: &Arc<Daemon>,
    case: &str,
    sid: String,
    role: &'static str,
    intake: &tokio::sync::Mutex<()>,
) -> ResultRow {
    let start = Instant::now();
    // Le daemon jetable n'a pas de runner. Avec deux consommateurs de la
    // même file, chacun pouvait exécuter le tour de l'autre et perdre son
    // résultat. Réserver le tour au demandeur, puis libérer avant l'inférence.
    let run = async {
        let turn = {
            let _guard = intake.lock().await;
            let id = d
                .enqueue_message(&sid, prompt(case), &Origin::Cli, None)
                .await
                .expect("mise en file")
                .expect("tour créé");
            let turn = d
                .services
                .turns
                .claim("live")
                .await
                .expect("réclamation")
                .expect("tour du banc disponible");
            assert_eq!(
                turn.id, id,
                "un autre tour a pris la place de celui du banc"
            );
            turn
        };
        penelope_daemon::runner::process(d, turn, Duration::from_secs(30)).await
    };
    let (reason, answer) = match tokio::time::timeout(LIMIT, run).await {
        Ok(TurnOutcome::Answered { text, .. }) => ("answered", Some(text)),
        Ok(TurnOutcome::LoopAborted { .. }) => ("loop_aborted", None),
        Ok(TurnOutcome::BudgetExceeded { .. }) => ("budget_exceeded", None),
        Ok(TurnOutcome::CallLimit { .. }) => ("call_limit", None),
        Ok(other) => (other.metric_label(), None),
        Err(_) => ("timeout", None),
    };
    ResultRow {
        sid,
        role,
        reason: reason.into(),
        answer,
        elapsed: start.elapsed().as_millis(),
    }
}

async fn trial(
    case: &str,
    mode: &str,
    model: &str,
    port: u16,
    simulated: Option<Arc<dyn Provider>>,
) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("http://127.0.0.1:{port}/v1");
    let d = live::local_daemon(dir.path(), Arc::new(SystemClock), &url, model, None).await;
    d.publish_config("mlx-load", |c| {
        c.models.routing.fallback.clear();
        c.models.routing.hybrid =
            Some(serde_json::from_value(json!({"mode":"local_only","local":model})).unwrap());
        Ok(vec!["models.routing".into()])
    })
    .unwrap();
    let provider = match simulated {
        Some(p) => p,
        None => d.provider_for(model).await.unwrap(),
    };
    let token = penelope_kernel::ids::Ulid::new().to_string();
    let read = matches!(case, "mcp" | "mcp_code");
    if read {
        install_mcp(&d, token.clone()).await;
    }
    let chat_id = d.chat_session_for(&Origin::Cli).await.unwrap();
    let run = if mode == "chat" {
        None
    } else {
        let sid = d
            .services
            .sessions
            .create(penelope_kernel::session::SessionKind::Chat, None)
            .await
            .unwrap()
            .id
            .to_string();
        penelope_app::mission::start(
            &d.services,
            &sid,
            penelope_app::mission::Request {
                goal: prompt(case).into(),
                ..Default::default()
            },
            &Origin::Cli,
        )
        .await
        .unwrap();
        Some(sid)
    };
    let calls = Arc::new(Mutex::new(Vec::new()));
    d.set_provider_override(Arc::new(Meter {
        provider,
        calls: calls.clone(),
        mission: run.clone(),
        read,
        started: Instant::now(),
    }));
    let intake = tokio::sync::Mutex::new(());
    let results = match (mode, run) {
        ("chat", _) => vec![measure_turn(&d, case, chat_id, "chat", &intake).await],
        ("mission", Some(r)) => vec![measure_turn(&d, case, r, "mission", &intake).await],
        ("concurrent", Some(r)) => {
            let (a, b) = tokio::join!(
                measure_turn(&d, case, chat_id, "chat", &intake),
                measure_turn(&d, case, r, "mission", &intake)
            );
            vec![a, b]
        }
        _ => unreachable!(),
    };
    let mut rows = Vec::new();
    for row in results {
        let events = d.services.events.session_events(&row.sid, 0).await.unwrap();
        let descriptions = events
            .iter()
            .filter(|e| {
                e.kind == "tool.result"
                    && e.payload["tool"] == "tool_describe"
                    && e.payload["ok"] == true
            })
            .count();
        let reads = events
            .iter()
            .filter(|e| {
                e.kind == "tool.result" && e.payload["tool"] == READ && e.payload["ok"] == true
            })
            .count();
        let calls = calls.lock().unwrap();
        let attempts: Vec<_> = calls.iter().filter(|c| c.session == row.sid).collect();
        let first = attempts
            .iter()
            .find_map(|c| c.first_token_ms.map(|n| c.start_ms + n));
        let transport = !attempts.is_empty() && attempts.iter().all(|c| c.complete());
        let passed = row
            .answer
            .as_deref()
            .is_some_and(|text| correct(case, text, &token, reads));
        rows.push(
            json!({"role":row.role,"finish":row.reason,"duration_ms":row.elapsed,
            "first_token_ms":first,"attempts":attempts.len(),"calls":attempts,"mcp_reads":reads,"descriptions":descriptions,
            "transport_ok":transport,"correct":passed}),
        );
    }
    rows
}

fn memory() -> Value {
    #[cfg(target_os = "macos")]
    {
        let read = |key: &str| {
            let out = std::process::Command::new("/usr/sbin/sysctl")
                .args(["-n", key])
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        };
        json!({"pressure_level":read("kern.memorystatus_vm_pressure_level"),
               "swap":read("vm.swapusage"), "ram_bytes":read("hw.memsize")})
    }
    #[cfg(not(target_os = "macos"))]
    json!({"pressure":std::fs::read_to_string("/proc/pressure/memory").ok()})
}

#[tokio::test]
#[ignore = "serveur MLX local lancé par le propriétaire, voir mlx-load.md"]
async fn compare_local_load() {
    let model =
        std::env::var("PENELOPE_LIVE_LOCAL_MODEL").expect("PENELOPE_LIVE_LOCAL_MODEL requis");
    assert!(model.starts_with("local:"));
    let port = live::model("PENELOPE_MLX_PORT", "8080").parse().unwrap();
    let rounds: u32 = live::model("PENELOPE_MLX_REPEAT", "3").parse().unwrap();
    assert!((2..=100).contains(&rounds));
    let case = live::model("PENELOPE_MLX_CASE", "all");
    let mode = live::model("PENELOPE_MLX_MODE", "all");
    assert!(matches!(case.as_str(), "all" | "mcp_code") || CASES.contains(&case.as_str()));
    assert!(mode == "all" || MODES.contains(&mode.as_str()));
    let initial = live::model("PENELOPE_MLX_START", "unknown");
    assert!(["cold", "warm", "unknown"].contains(&initial.as_str()));
    let revision = std::env::var("PENELOPE_MLX_REVISION").ok();
    let root = penelope_evals::ca_matrix::repo_root().join("target");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join(format!("mlx-{}.jsonl", penelope_kernel::ids::Ulid::new()));
    let mut file = std::fs::File::create_new(&path).unwrap();
    eprintln!("Relevé {}", path.display());
    let mut first = true;
    for scenario in CASES
        .into_iter()
        .chain(["mcp_code"])
        .filter(|s| (case == "all" && *s != "mcp_code") || case == *s)
    {
        for load in MODES.into_iter().filter(|s| mode == "all" || mode == *s) {
            for round in 1..=rounds {
                let before = memory();
                let rows = trial(scenario, load, &model, port, None).await;
                let after = memory();
                let phase = if first {
                    initial.as_str()
                } else if round == 1 {
                    "unknown"
                } else {
                    "warm"
                };
                let sample = json!({"corpus":"mlx-load-1","version":env!("CARGO_PKG_VERSION"),"model":model,
                    "revision":revision,"port":port,"case":scenario,"mode":load,"round":round,"phase":phase,
                    "os":std::env::consts::OS,"arch":std::env::consts::ARCH,"limit_s":LIMIT.as_secs(),
                    "memory_before":before,"memory_after":after,"results":rows});
                writeln!(file, "{sample}").unwrap();
                first = false;
            }
        }
    }
}

#[test]
fn the_reference_rejects_truncation_and_invalid_programs() {
    assert!(code_correct("c 100 r - * 50 + 100 //"));
    for program in ["c c r * 100 // -", "c r + 0 //", "c c", "c +", "echo 1"] {
        assert!(!code_correct(program));
    }
    assert!(!correct("calcul", "481 Iris", "", 0));
    assert!(!correct("mcp", "secret", "secret", 0));
    assert!(!correct("mcp", "secret", "secret", 2));
    let code = "fn exemple() -> &'static str { \"abc\" }";
    assert!(correct("mcp_code", code, "abc", 1));
    assert!(!correct("mcp_code", &code[..code.len() - 1], "abc", 1));
}

#[test]
fn prefill_does_not_count_as_a_token_and_an_error_is_not_a_completed_call() {
    let mut call = Call::default();
    call.observe(&StreamChunk::Prefill, 5);
    assert_eq!(call.first_token_ms, None);
    call.observe(&StreamChunk::Reasoning { text: "…".into() }, 10);
    call.observe(&StreamChunk::Delta { text: "…".into() }, 15);
    assert_eq!(call.first_token_ms, Some(10));
    call.observe(
        &StreamChunk::Done {
            finish: FinishReason::Error,
        },
        21,
    );
    assert_eq!(call.total_ms, Some(21));
    assert_eq!(call.last_progress, Some("delta"));
    assert!(!call.complete());
}

fn simulated(case: &'static str) -> Arc<MockProvider> {
    let p = Arc::new(MockProvider::new());
    p.set_usage(Usage {
        prompt: 56,
        cached: 40,
        completion: 7,
        ..Default::default()
    });
    let token = regex::Regex::new("[0-9A-HJKMNP-TV-Z]{26}").unwrap();
    p.set_responder(Some(Arc::new(move |req| {
        let tool = |id: &str, name: &str, arguments: Value| ToolCall {
            id: id.into(),
            name: name.into(),
            arguments,
        };
        let mission = req.tools.iter().any(|t| t.name == "tool_describe");
        if mission
            && !req
                .messages
                .iter()
                .flat_map(|m| &m.tool_calls)
                .any(|t| t.name == "tool_describe")
        {
            return Scripted::ToolCalls(
                String::new(),
                vec![tool("c0", "tool_describe", json!({"names":["fs_read"]}))],
            );
        }
        let answer = match case {
            "mcp" => {
                let value = req
                    .messages
                    .iter()
                    .filter(|m| m.role == penelope_llm::types::Role::Tool)
                    .find_map(|m| token.find(&m.text()).map(|t| t.as_str().to_owned()));
                let Some(v) = value else {
                    assert!(req.tools.iter().any(|t| t.name == READ));
                    return Scripted::ToolCalls(String::new(), vec![tool("c1", READ, json!({}))]);
                };
                v
            }
            "code" => "c 100 r - * 50 + 100 //".into(),
            _ => "391 Iris".into(),
        };
        Scripted::Text(answer)
    })));
    p
}

#[tokio::test]
async fn the_two_sessions_have_distinct_counters_and_independent_verdicts() {
    for case in CASES {
        let rows = trial(
            case,
            "concurrent",
            "local:simulation",
            8080,
            Some(simulated(case)),
        )
        .await;
        assert_eq!(rows.len(), 2);
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row["transport_ok"], true, "{case} {row}");
            assert_eq!(row["correct"], true, "{case} {row}");
            assert_eq!(row["descriptions"], i, "{row}");
            assert_eq!(row["attempts"], 1 + i + usize::from(case == "mcp"), "{row}");
            assert_eq!(row["calls"][0]["usage"]["cached"], 40);
            assert!(row["first_token_ms"].is_number());
        }
    }
    let p = Arc::new(MockProvider::new());
    p.reply("481 Iris");
    let rows = trial("calcul", "chat", "local:simulation", 8080, Some(p)).await;
    assert_eq!(rows[0]["transport_ok"], true);
    assert_eq!(rows[0]["correct"], false);
}
