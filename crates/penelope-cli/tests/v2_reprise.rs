//! Fiche 03. Le parent joue le service de notification. Chaque réveil
//! s'exécute dans un autre processus, sans accès à la mémoire du parent.
//! Les tubes servent aussi de barrières pour tuer l'enfant au point exact.
#![forbid(unsafe_code)]

use penelope_app::bus::Origin;
use penelope_app::mission::{self, State};
use penelope_app::ports::{DeliveryAttempt, DeliveryReceipt, Messenger};
use penelope_app::reminder::{Projection, Reminders};
use penelope_kernel::effects::UnknownDecision;
use penelope_kernel::time::{InstantExt, millis, parse};
use penelope_kernel::{Clock, Config, EffectId, EffectLedger, EventLog, TestClock};
use penelope_platform::dirs::{Directories, open_v2};
use penelope_store::Store;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const NOW: &str = "2026-01-05T07:01:00Z";
const TEXT: &str = "Appeler Thomas";

fn due() -> i64 {
    parse(NOW).unwrap().as_millisecond()
}

fn session() -> String {
    format!("reminder:thomas:{}", due())
}

// Protocole du double. Aucune option de panne dans le binaire livré.
fn exchange(request: Value) -> Value {
    {
        let mut out = std::io::stdout().lock();
        writeln!(out, "\nSERVICE {request}").unwrap();
        out.flush().unwrap();
    }
    let mut reply = String::new();
    std::io::stdin().read_line(&mut reply).unwrap();
    serde_json::from_str(&reply).unwrap()
}

struct Channel;

#[async_trait::async_trait]
impl Messenger for Channel {
    async fn send_text(&self, _: &Origin, _: &str) -> Result<(), String> {
        panic!("émission sans preuve")
    }
    async fn send_file(&self, _: &Origin, _: &Path, _: Option<&str>) -> Result<(), String> {
        panic!("fichier interdit")
    }
    async fn send_attempt(
        &self,
        origin: &Origin,
        key: &str,
        text: &str,
        attempt: &DeliveryAttempt,
    ) -> Result<DeliveryReceipt, String> {
        assert_eq!(origin, &Origin::Cli);
        let reply = exchange(json!({"send": attempt, "key": key, "text": text}));
        serde_json::from_value(reply).map_err(|e| e.to_string())
    }
    async fn lookup_receipt(
        &self,
        origin: &Origin,
        key: &str,
        attempt: &DeliveryAttempt,
    ) -> Result<Option<DeliveryReceipt>, String> {
        assert_eq!(origin, &Origin::Cli);
        let reply = exchange(json!({"lookup": attempt, "key": key}));
        if reply == "indisponible" {
            return Err("service de vérification indisponible".into());
        }
        serde_json::from_value(reply).map_err(|e| e.to_string())
    }
}

// Deux horloges indépendantes comme dans v2_rappel. Le deuxième horodatage
// du registre précède la réservation. Celui du journal précède l'insertion
// de reminder.delivered, après le commit durable du reçu dans effects.
struct Gate {
    cut: bool,
    stamps: AtomicUsize,
}

impl Gate {
    fn new(cut: bool) -> Arc<Self> {
        Arc::new(Self {
            cut,
            stamps: AtomicUsize::new(0),
        })
    }
}

impl Clock for Gate {
    fn now_ms(&self) -> i64 {
        due()
    }
    fn now_rfc3339(&self) -> String {
        if self.cut && self.stamps.fetch_add(1, Ordering::SeqCst) == 1 {
            exchange(json!({"cut": true}));
            panic!("coupure manquée");
        }
        self.now_utc().iso_millis()
    }
}

async fn worker(root: PathBuf, mode: &str) {
    let dirs = open_v2(&root).unwrap();
    let cfg = Config::from_toml(&std::fs::read_to_string(dirs.config_file()).unwrap()).unwrap();
    assert!(cfg.local_only());
    let store = Store::open(dirs.db_path()).unwrap();
    let log = EventLog::new(store.clone(), Gate::new(mode == "ack"));
    let clock = Gate::new(mode == "before");
    if mode == "boot" {
        // Le parent a attendu la mort de l'unique propriétaire du profil.
        EffectLedger::new(store, clock.clone())
            .recover_on_boot()
            .await
            .unwrap();
    }
    let wake = Reminders::new(log, clock)
        .wake("thomas", None, &cfg, &Channel)
        .await;
    let report = match wake {
        Ok(w) => json!({"wake": w}),
        Err(e) => json!({"error": e.to_string()}),
    };
    if mode == "done" {
        assert!(report["wake"]["receipt"].is_string());
        exchange(json!({"cut":true}));
    }
    exchange(json!({"report":report}));
}

fn isolated(program: impl AsRef<std::ffi::OsStr>, root: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear()
        .env("HOME", root.with_file_name("home"))
        .env("PENELOPE_HOME", root.with_file_name("v1"))
        .env("PATH", "");
    cmd
}

fn cli(root: &Path, create: bool) -> Value {
    let mut cmd = isolated(env!("CARGO_BIN_EXE_penelope"), root);
    cmd.args(["v2-rappel", "--json", "--home"])
        .arg(root)
        .args(["--id", "thomas", "--now"]);
    if create {
        cmd.args([
            "2026-01-05T07:00:59Z",
            "--at",
            "08:01",
            "--tz",
            "Europe/Paris",
            "--text",
            TEXT,
        ]);
    } else {
        cmd.arg(NOW);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["messages"], json!([]));
    result["reminder"].clone()
}

struct Service {
    root: PathBuf,
    model: TcpListener,
    calls: usize,
    queries: usize,
    proof: Option<DeliveryReceipt>,
}

impl Service {
    fn new(dir: &Path) -> Self {
        let root = dir.canonicalize().unwrap().join("v2");
        let model = TcpListener::bind("127.0.0.1:0").unwrap();
        model.set_nonblocking(true).unwrap();
        let addr = model.local_addr().unwrap();
        std::fs::write(
            open_v2(&root).unwrap().config_file(),
            format!(
                r#"
[providers.openrouter]
enabled = false
[providers.local]
enabled = true
base_url = "http://{addr}/v1"
[models.routing.hybrid]
mode = "local_only"
local = "local:piege"
"#
            ),
        )
        .unwrap();
        assert_eq!(cli(&root, true)["next_ms"], due());
        Self {
            root,
            model,
            calls: 0,
            queries: 0,
            proof: None,
        }
    }

    fn no_inference(&self) {
        assert_eq!(
            self.model.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let conn = rusqlite::Connection::open(self.root.join("data/penelope.db")).unwrap();
        for table in ["turn_queue", "llm_requests"] {
            let count: i64 = conn
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 0);
        }
    }

    fn launch(&mut self, mode: &str, response: &str) -> Option<Value> {
        let mut child = isolated(std::env::current_exe().unwrap(), &self.root)
            .args(["--exact", "process_interruptions", "--nocapture"])
            .env("REPRISE_ROOT", &self.root)
            .env("REPRISE_MODE", mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(raw) = line.strip_prefix("SERVICE ") {
                    tx.send(serde_json::from_str::<Value>(raw).unwrap())
                        .unwrap();
                }
            }
        });
        let mut report = None;
        loop {
            let Ok(req) = rx.recv_timeout(Duration::from_secs(30)) else {
                let _ = child.kill();
                panic!("réveil bloqué ou terminé sans réponse {:?}", child.wait());
            };
            let reply = if let Some(attempt) = req.get("send") {
                assert_eq!(req["key"], session());
                assert_eq!(req["text"], TEXT);
                self.calls += 1;
                // Compter tous les appels, même un doublon avec la même clé.
                assert_eq!(self.calls, 1);
                self.proof = Some(DeliveryReceipt {
                    attempt: serde_json::from_value(attempt.clone()).unwrap(),
                    receipt: format!("service-{}", penelope_kernel::Ulid::new()),
                });
                if mode == "sent" {
                    // L'enfant reste en attente de la réponse. Le second
                    // réveil CLI observe la même tentative, sans la voler.
                    let other = cli(&self.root, false);
                    assert_eq!(other["mission_id"], session());
                    assert_eq!(other["pending"][0]["state"], "dispatching");
                    assert!(other["pending"][0]["suspension"].is_string());
                    assert!(other["receipt"].is_null());
                    break;
                }
                if mode == "lost" {
                    Value::Null
                } else {
                    json!(self.proof)
                }
            } else if let Some(query) = req.get("lookup") {
                self.queries += 1;
                assert_eq!(req["key"], session());
                let mut proof = self.proof.clone().unwrap();
                assert_eq!(*query, json!(proof.attempt));
                match response {
                    "absent" => Value::Null,
                    "offline" => json!("indisponible"),
                    "empty" => {
                        proof.receipt = "  ".into();
                        json!(proof)
                    }
                    "stale" => {
                        proof.attempt.number += 1;
                        json!(proof)
                    }
                    "foreign" => {
                        proof.attempt.effect_id = EffectId::new();
                        json!(proof)
                    }
                    "valid" => json!(proof),
                    _ => panic!("consultation inattendue"),
                }
            } else if req.get("cut").is_some() {
                assert!(matches!(mode, "before" | "ack" | "done"));
                break;
            } else {
                report = Some(req.get("report").unwrap().clone());
                Value::Null
            };
            writeln!(child.stdin.as_mut().unwrap(), "{reply}").unwrap();
            if report.is_some() {
                break;
            }
        }
        if report.is_none() {
            child.kill().unwrap();
        }
        let status = child.wait().unwrap();
        reader.join().unwrap();
        assert_eq!(status.success(), report.is_some());
        #[cfg(unix)]
        if report.is_none() {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(status.signal(), Some(9));
        }
        self.no_inference();
        println!(
            "mode={mode} pid={} {status} source={response} appels={} lectures={} inférences=0 preuve={} résultat={}",
            child.id(),
            self.calls,
            self.queries,
            json!(self.proof),
            json!(report)
        );
        report
    }
}

async fn check_projection(log: &EventLog) -> Projection {
    let view = Projection::rebuild(log).await.unwrap();
    let db = rusqlite::Connection::open(log.store().path()).unwrap();
    let count = |sql| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap() as usize;
    assert_eq!(
        view.calendars.len(),
        count("SELECT count(*) FROM schedules WHERE state='local'")
    );
    assert_eq!(
        view.missions.len(),
        count("SELECT count(*) FROM kv WHERE k GLOB 'mission.reminder:*'")
    );
    assert_eq!(
        view.deliveries.len(),
        count("SELECT count(*) FROM events WHERE kind='reminder.delivered'")
    );
    for (name, c) in &view.calendars {
        db.query_row("SELECT * FROM schedules WHERE id=?1", [name], |r| {
            let field = |key: &str| r.get::<_, String>(key).unwrap();
            let value = |key| serde_json::from_str::<Value>(&field(key)).unwrap();
            let stamp = |ms| millis(ms).unwrap().iso_millis();
            assert_eq!(field("kind"), "cron");
            assert_eq!(field("state"), "local");
            assert_eq!(value("spec"), c.spec);
            assert_eq!(value("target"), c.target);
            assert_eq!(value("dedup"), c.policy);
            assert_eq!(field("created_at"), c.created_at);
            assert_eq!(field("updated_at"), c.updated_at);
            assert_eq!(
                r.get::<_, Option<String>>("last_run")?,
                c.last_ms.map(stamp)
            );
            assert_eq!(field("next_run"), stamp(c.next_ms));
            assert_eq!(r.get::<_, i64>("runs")?, c.runs as i64);
            Ok(())
        })
        .unwrap();
    }
    for (id, m) in &view.missions {
        let raw = penelope_store::kv_get(&db, &mission::key(id))
            .unwrap()
            .unwrap();
        assert_eq!(json!(m), serde_json::from_str::<Value>(&raw).unwrap());
        assert_eq!(m.turns, 0);
        if m.state == State::Done {
            let proof: String = db
                .query_row(
                    "SELECT result FROM effects WHERE session_id=?1 AND state='completed'",
                    [id],
                    |r| r.get(0),
                )
                .unwrap();
            let proof: DeliveryReceipt = serde_json::from_str(&proof).unwrap();
            assert_eq!(view.deliveries[id], proof.attempt);
            assert_eq!(m.note, proof.receipt);
        } else {
            assert_eq!(m.state, State::Running);
            assert!(m.note.is_empty());
            assert!(!view.deliveries.contains_key(id));
        }
    }
    view
}

async fn inspect(service: &Service, state: &str, done: bool) -> EffectId {
    let store = Store::open(service.root.join("data/penelope.db")).unwrap();
    let log = EventLog::new(store.clone(), Arc::new(TestClock::new(due())));
    let view = check_projection(&log).await;
    assert_eq!(view.calendars.len(), 1);
    assert_eq!(view.missions.len(), 1);
    assert_eq!(view.missions[&session()].state == State::Done, done);
    let id = store
        .read_blocking(|db| {
            assert_eq!(
                db.query_row("SELECT count(*) FROM effects", [], |r| r.get::<_, i64>(0))?,
                1
            );
            Ok(db.query_row(
                "SELECT id,state,attempts,result FROM effects WHERE session_id=?1",
                [session()],
                |r| {
                    let id = EffectId(r.get(0)?);
                    assert_eq!(r.get::<_, String>(1)?, state);
                    assert_eq!(r.get::<_, i64>(2)?, service.calls as i64);
                    let result = r.get::<_, Option<String>>(3)?;
                    if state == "completed" {
                        assert_eq!(
                            serde_json::from_str::<Value>(&result.unwrap()).unwrap(),
                            json!(service.proof)
                        );
                    } else {
                        assert!(result.is_none());
                    }
                    if let Some(proof) = &service.proof {
                        assert_eq!(proof.attempt.effect_id, id);
                        assert_eq!(proof.attempt.number, 1);
                    }
                    Ok(id)
                },
            )?)
        })
        .unwrap();
    println!(
        "mission={} effet={id} état={state} clôturée={done} projections conformes",
        session()
    );
    id
}

async fn scenario(cut: &str, unavailable: bool) {
    let temp = tempfile::tempdir().unwrap();
    let mut service = Service::new(temp.path());
    assert!(service.launch(cut, "none").is_none());
    let state = match cut {
        "before" => "planned",
        "sent" => "dispatching",
        "ack" | "done" => "completed",
        _ => unreachable!(),
    };
    assert_eq!(service.calls, usize::from(cut != "before"));
    let id = inspect(&service, state, cut == "done").await;
    let mut mode = "boot";
    if unavailable {
        for response in ["offline", "offline", "absent", "empty", "stale", "foreign"] {
            let report = service.launch(mode, response).unwrap();
            let message = report["error"].as_str().unwrap();
            assert!(message.contains("résultat inconnu") && message.contains("suspendue"));
            assert_eq!(inspect(&service, "unknown", false).await, id);
            assert_eq!(service.calls, 1);
            mode = "again";
        }
        assert_eq!(service.queries, 6);
    }
    let report = service.launch(mode, "valid").unwrap();
    assert_eq!(
        service.queries,
        if unavailable {
            7
        } else {
            usize::from(cut == "sent")
        }
    );
    assert_eq!(service.calls, 1);
    let proof = service.proof.clone().unwrap();
    assert_eq!(report["wake"]["mission_id"], session());
    assert_eq!(report["wake"]["receipt"], proof.receipt);
    assert_eq!(inspect(&service, "completed", true).await, id);
    let replay = service.launch("again", "none").unwrap();
    assert_eq!(replay, report);
    assert_eq!(cli(&service.root, false), report["wake"]);
    assert_eq!(inspect(&service, "completed", true).await, id);
    assert_eq!(service.calls, 1);
    service.no_inference();
}

#[tokio::test]
async fn process_interruptions() {
    if let Some(root) = std::env::var_os("REPRISE_ROOT") {
        worker(root.into(), &std::env::var("REPRISE_MODE").unwrap()).await;
        return;
    }
    for cut in ["before", "sent", "ack", "done"] {
        scenario(cut, false).await;
    }
}

#[tokio::test]
async fn unavailable_missing_or_mismatched_receipt_suspends_until_verified() {
    scenario("sent", true).await;
}

#[tokio::test]
async fn late_receipt_cannot_close_a_new_attempt_even_after_second_crash() {
    use penelope_kernel::{EffectKind, EffectSpec, EffectState, Planned};
    let ledger = EffectLedger::new(
        Store::open_memory().unwrap(),
        Arc::new(TestClock::new(due())),
    );
    let spec = EffectSpec::new(
        EffectKind::Tool,
        "reminder.local",
        json!({"occurrence":session()}),
    )
    .session(session());
    let Planned::Fresh(id) = ledger.plan(spec).await.unwrap() else {
        panic!()
    };
    let first = ledger.prepare(&id).dispatch().await.unwrap();
    ledger.recover_on_boot().await.unwrap();
    // Ici seulement, une décision explicite autorise la seconde tentative.
    ledger
        .resolve_unknown(&id, UnknownDecision::Retry)
        .await
        .unwrap();
    let second = ledger.prepare(&id).dispatch().await.unwrap();
    assert_eq!((first.number(), second.number()), (1, 2));
    let stale = json!({"receipt":"ancien"});
    assert!(!ledger.confirm_attempt(&id, 1, stale.clone()).await.unwrap());
    assert!(first.complete(stale.clone()).await.is_err());
    let e = ledger.get(&id).await.unwrap().unwrap();
    assert_eq!(e.state, EffectState::Dispatching);
    assert!(e.result.is_none());
    ledger.recover_on_boot().await.unwrap();
    assert!(!ledger.confirm_attempt(&id, 1, stale).await.unwrap());
    let e = ledger.get(&id).await.unwrap().unwrap();
    assert_eq!(e.state, EffectState::Unknown);
    assert!(e.result.is_none());
    let current = json!({"receipt":"courant"});
    assert!(
        ledger
            .confirm_attempt(&id, 2, current.clone())
            .await
            .unwrap()
    );
    assert_eq!(
        ledger.get(&id).await.unwrap().unwrap().result,
        Some(current)
    );
}

#[tokio::test]
async fn lost_response_is_checked_without_another_send() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = Service::new(temp.path());
    let report = service.launch("lost", "valid").unwrap();
    assert_eq!(
        report["wake"]["receipt"],
        service.proof.as_ref().unwrap().receipt
    );
    assert_eq!((service.calls, service.queries), (1, 1));
    inspect(&service, "completed", true).await;
}

#[tokio::test]
async fn rebuild_from_journal_alone_across_pages_and_missed_days() {
    use penelope_app::{reminder::Daily, testing::RecordingMessenger};
    use penelope_kernel::{EventDraft, time::Tz};
    let clock = Arc::new(TestClock::new(due()));
    let log = EventLog::new(Store::open_memory().unwrap(), clock.clone());
    let reminders = Reminders::new(log.clone(), clock.clone());
    let cfg = Config::from_toml("").unwrap();
    let channel = RecordingMessenger::default();
    let daily = || Daily::new("08:01".parse().unwrap(), Tz::PARIS, TEXT.into());
    reminders
        .wake("thomas", Some(daily()), &cfg, &channel)
        .await
        .unwrap();
    log.commit_with_events(|_| {
        Ok((
            (),
            (0..256)
                .map(|_| EventDraft::new("other", json!({})))
                .collect(),
        ))
    })
    .await
    .unwrap();
    clock.advance_days(3);
    reminders
        .wake("thomas", None, &cfg, &channel)
        .await
        .unwrap();
    reminders
        .wake("other", Some(daily()), &cfg, &channel)
        .await
        .unwrap();
    let live = check_projection(&log).await;
    assert_eq!(live.calendars["reminder:thomas"].runs, 2);
    assert_eq!(live.missions.len(), 3);
    let history = log.range(0, 1000).await.unwrap();
    assert_eq!(
        history
            .iter()
            .filter(|e| e.kind == "reminder.missed")
            .count(),
        2
    );
    // Nouveau magasin sans calendrier, sans mission et sans effet.
    let isolated = EventLog::new(Store::open_memory().unwrap(), clock);
    isolated
        .commit_with_events(move |_| {
            Ok((
                (),
                history
                    .into_iter()
                    .map(|e| EventDraft {
                        session_id: e.session_id,
                        run_id: e.run_id,
                        kind: e.kind,
                        payload: e.payload,
                    })
                    .collect(),
            ))
        })
        .await
        .unwrap();
    let rebuilt = Projection::rebuild(&isolated).await.unwrap();
    assert_eq!(json!(rebuilt.missions), json!(live.missions));
    assert_eq!(rebuilt.deliveries, live.deliveries);
    assert_eq!(rebuilt.calendars, live.calendars);
    assert_eq!(channel.texts().len(), 3);
    isolated
        .store()
        .write(|tx| {
            tx.execute(
                "UPDATE events SET payload='{}' WHERE kind='reminder.delivered'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(Projection::rebuild(&isolated).await.is_err());
}
