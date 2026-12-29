//! Preuve hors ligne du lot 02. La CLI écrit le calendrier dans la base que
//! rouvrent deux écrivains indépendants, avec la même horloge et le même canal.
#![forbid(unsafe_code)]

use penelope_app::mission::{self, State};
use penelope_app::reminder::{Daily, Reminders};
use penelope_app::services::Services;
use penelope_app::testing::RecordingMessenger;
use penelope_app::{bus::Origin, ports::Messenger};
use penelope_daemon::runtime::Daemon;
use penelope_kernel::time::{Tz, parse};
use penelope_kernel::{Config, EffectState, EventLog, TestClock};
use penelope_llm::{CancelToken, ChatRequest};
use penelope_platform::dirs::{Directories, open_v2};
use penelope_store::Store;
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn ms(utc: &str) -> i64 {
    parse(utc).unwrap().as_millisecond()
}

fn cli(root: &Path, now: &str, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_penelope"))
        .env_clear()
        .env("HOME", root.with_file_name("home"))
        .env("PENELOPE_HOME", root.with_file_name("v1"))
        .env("PATH", "")
        .args(["v2-rappel", "--json", "--home"])
        .arg(root)
        .args(["--id", "thomas", "--now", now])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

const CREATE: &[&str] = &[
    "--at",
    "08:01",
    "--tz",
    "Europe/Paris",
    "--text",
    "Appeler Thomas",
];

#[derive(Default)]
struct Connector {
    calls: AtomicUsize,
    lose_receipt: bool,
    interrupt_first: Option<tokio::sync::Notify>,
    resume_first: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl Messenger for Connector {
    async fn send_text(&self, _: &Origin, _: &str) -> Result<(), String> {
        panic!("envoi sans reçu")
    }

    async fn send_file(&self, _: &Origin, _: &Path, _: Option<&str>) -> Result<(), String> {
        panic!("fichier interdit")
    }

    async fn send_with_receipt(
        &self,
        origin: &Origin,
        key: &str,
        text: &str,
    ) -> Result<String, String> {
        assert_eq!(origin, &Origin::Cli);
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        assert_eq!(text, "Appeler Thomas");
        assert!(key.starts_with("reminder:thomas:"));
        if n == 1
            && let Some(sent) = &self.interrupt_first
        {
            sent.notify_one();
            self.resume_first.notified().await;
        }
        if self.lose_receipt {
            return Err("accusé perdu après envoi".into());
        }
        Ok(format!("reçu-{n}"))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_wakes_deliver_once_without_model() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("v2");
    let due = ms("2026-01-01T07:01:00Z");
    // Le seul fournisseur du profil lu par la CLI et les deux réveils
    // compte puis coupe chaque connexion, avant toute réponse du modèle.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let trap = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            counter.fetch_add(1, Ordering::SeqCst);
            drop(socket);
        }
    });
    let config = open_v2(&root).unwrap().config_file();
    std::fs::write(
        &config,
        format!(
            r#"
[owner]
telegram_user_id = 42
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
    let created = cli(&root, "2026-01-01T07:00:59Z", CREATE);
    assert_eq!(created["messages"], json!([]));
    assert_eq!(created["reminder"]["next_ms"], due);
    let clock = Arc::new(TestClock::new(due));
    let s = Arc::new(
        Services::for_tests(root.clone(), clock.clone())
            .await
            .unwrap(),
    );
    assert_eq!(s.config.path(), config);
    s.config.reload_from_disk().unwrap();
    let daemon = Arc::new(Daemon::from_services(s.clone()));

    let a = Reminders::new(s.events.clone(), clock.clone());
    let other = Store::open(s.store.path()).unwrap();
    let b = Reminders::new(EventLog::new(other, clock.clone()), clock.clone());
    let channel = Connector::default();
    let cfg = s.config.config();
    assert!(cfg.local_only());
    assert_eq!(s.schedules.list().await.unwrap().len(), 1);
    assert!(s.schedules.due().await.unwrap().is_empty());
    let (left, right) = tokio::join!(
        a.wake("thomas", None, &cfg, &channel),
        b.wake("thomas", None, &cfg, &channel)
    );
    let (left, right) = (left.unwrap(), right.unwrap());
    assert_eq!(left.mission_id, right.mission_id);
    assert_eq!(left.due_ms, Some(due));
    assert_eq!(right.due_ms, Some(due));
    let session = left.mission_id.unwrap();
    let stored = mission::load(&s, &session).await.unwrap();
    assert_eq!(stored.state, State::Done);
    assert_eq!(stored.note, "reçu-1");
    assert_eq!(stored.turns, 0);
    let events = s.events.range(0, 100).await.unwrap();
    let rows = |kind: &str| events.iter().filter(|e| e.kind == kind).collect::<Vec<_>>();
    let occurrences = rows("reminder.occurrence");
    assert_eq!(occurrences.len(), 1);
    assert_eq!(occurrences[0].payload["timezone"], "Europe/Paris");
    assert_eq!(occurrences[0].payload["due_ms"], due);
    assert_eq!(occurrences[0].session_id.as_deref(), Some(session.as_str()));
    let deliveries = rows("reminder.delivered");
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].payload["receipt"], "reçu-1");
    assert_eq!(
        s.effects
            .count_by_state(EffectState::Completed)
            .await
            .unwrap(),
        1
    );
    let replay = b.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_eq!(replay.receipt.as_deref(), Some("reçu-1"));
    assert_eq!(channel.calls.load(Ordering::SeqCst), 1);

    clock.advance_days(1);
    let second = a.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_ne!(second.mission_id, Some(session));
    assert_eq!(second.due_ms, Some(ms("2026-01-02T07:01:00Z")));
    assert_eq!(second.receipt.as_deref(), Some("reçu-2"));
    assert_eq!(channel.calls.load(Ordering::SeqCst), 2);
    assert!(s.events.verify().await.unwrap().ok);
    // Si le rappel a malgré tout enfilé un tour, le vrai runner rencontre
    // le fournisseur piégé. Aucun service ni boucle de fond ne démarre.
    if let Some(turn) = s.turns.claim("preuve").await.unwrap() {
        penelope_daemon::runner::process(&daemon, turn, Duration::from_secs(30)).await;
        panic!("le rappel a enfilé un tour");
    }
    let replay = cli(&root, "2026-01-02T07:01:00Z", &[]);
    assert_eq!(replay["messages"], json!([]));
    assert_eq!(s.turns.pending_count().await.unwrap(), 0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Témoin positif hors scénario. La résolution du profil doit réellement
    // atteindre le piège et échouer dès le premier appel.
    let model = cfg.models.routing.hybrid.as_ref().unwrap().local.clone();
    let provider = daemon.provider_for(&model).await.unwrap();
    let request = ChatRequest {
        model,
        ..Default::default()
    };
    assert!(
        tokio::time::timeout(
            Duration::from_secs(5),
            provider.chat_stream(request, CancelToken::new())
        )
        .await
        .unwrap()
        .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    trap.abort();
}

#[test]
fn cli_reopens_and_catches_up_only_the_latest() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("v2");
    cli(&root, "2026-01-01T07:00:00Z", CREATE);
    let now = "2026-01-03T07:01:00Z";
    let first = cli(&root, now, &[]);
    assert_eq!(first["messages"], json!(["Appeler Thomas"]));
    assert_eq!(first["reminder"]["due_ms"], ms(now));
    assert!(first["reminder"]["receipt"].is_string());
    let replay = cli(&root, now, CREATE);
    assert_eq!(replay["messages"], json!([]));
    assert_eq!(replay["reminder"], first["reminder"]);
    let db = rusqlite::Connection::open(root.join("data/penelope.db")).unwrap();
    let missed: i64 = db
        .query_row(
            "SELECT count(*) FROM events WHERE kind='reminder.missed'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(missed, 2);
}

#[tokio::test]
async fn uncertain_delivery_never_resends() {
    let clock = Arc::new(TestClock::new(ms("2026-01-01T07:01:00Z")));
    let log = EventLog::new(Store::open_memory().unwrap(), clock.clone());
    let reminders = Reminders::new(log.clone(), clock);
    let cfg = Config::from_toml("").unwrap();
    let daily = Daily::new("08:01".parse().unwrap(), Tz::PARIS, "Appeler Thomas".into());
    let channel = Connector {
        lose_receipt: true,
        ..Default::default()
    };
    for args in [Some(daily), None] {
        assert!(
            reminders
                .wake("thomas", args, &cfg, &channel)
                .await
                .is_err()
        );
    }
    assert_eq!(channel.calls.load(Ordering::SeqCst), 1);
    assert!(
        log.range(0, 10)
            .await
            .unwrap()
            .iter()
            .all(|e| e.kind != "reminder.delivered")
    );
}

#[tokio::test]
async fn paris_skips_gap_and_uses_first_fold() {
    // Garder 02:30 hors de la plage de silence pour observer la livraison au premier passage.
    let cfg = Config::from_toml(
        "[owner]\ntimezone = 'Europe/Paris'\n[telegram]\nquiet_hours = '22:00-23:00'",
    )
    .unwrap();
    for (start, due) in [
        ("2026-03-29T00:00:00Z", "2026-03-30T00:30:00Z"),
        ("2026-10-25T00:00:00Z", "2026-10-25T00:30:00Z"),
    ] {
        let clock = Arc::new(TestClock::new(ms(start)));
        let log = EventLog::new(Store::open_memory().unwrap(), clock.clone());
        let reminders = Reminders::new(log, clock.clone());
        let daily = Daily::new("02:30".parse().unwrap(), Tz::PARIS, "texte".into());
        let channel = RecordingMessenger::default();
        let initial = reminders
            .wake("dst", Some(daily), &cfg, &channel)
            .await
            .unwrap();
        assert_eq!(initial.next_ms, ms(due));
        clock.set_ms(ms(due));
        let first = reminders.wake("dst", None, &cfg, &channel).await.unwrap();
        assert_eq!(first.due_ms, Some(ms(due)));
        assert_eq!(channel.texts(), ["texte"]);
        clock.advance_hours(1);
        reminders.wake("dst", None, &cfg, &channel).await.unwrap();
        assert_eq!(channel.texts(), ["texte"]);
    }
}

#[tokio::test]
async fn completed_effect_repairs_mission_without_resending() {
    let store = Store::open_memory().unwrap();
    let clock = Arc::new(TestClock::new(ms("2026-01-01T07:01:00Z")));
    let log = EventLog::new(store.clone(), clock.clone());
    let reminders = Reminders::new(log.clone(), clock.clone());
    let cfg = Config::from_toml("").unwrap();
    let daily = Daily::new("08:01".parse().unwrap(), Tz::PARIS, "Appeler Thomas".into());
    let channel = Connector::default();
    store
        .write(|tx| {
            tx.execute_batch(
                "CREATE TEMP TRIGGER interrupt_close BEFORE INSERT ON events
             WHEN NEW.kind = 'reminder.delivered'
             BEGIN SELECT RAISE(ABORT, 'panne de clôture'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let error = reminders
        .wake("thomas", Some(daily), &cfg, &channel)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("panne de clôture"));
    assert_eq!(channel.calls.load(Ordering::SeqCst), 1);

    // Un nouvel écrivain n'a pas le déclencheur temporaire de la première connexion.
    let reopened = Store::open(store.path()).unwrap();
    let events = EventLog::new(reopened, clock.clone());
    let resumed = Reminders::new(events, clock);
    let result = resumed.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_eq!(result.receipt.as_deref(), Some("reçu-1"));
    assert_eq!(channel.calls.load(Ordering::SeqCst), 1);
    let session = result.mission_id.unwrap();
    let history = log.session_events(&session, 0).await.unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].kind, "reminder.delivered");
    assert!(log.verify().await.unwrap().ok);
}

#[tokio::test]
async fn quiet_hours_defer_only_the_authorized_text() {
    let clock = Arc::new(TestClock::new(ms("2026-01-01T07:01:00Z")));
    let log = EventLog::new(Store::open_memory().unwrap(), clock.clone());
    let reminders = Reminders::new(log, clock.clone());
    let cfg = Config::from_toml(
        "[owner]\ntimezone = 'Europe/Paris'\n[telegram]\nquiet_hours = '22:00-09:00'",
    )
    .unwrap();
    let channel = RecordingMessenger::default();
    let daily = |text: &str| Daily::new("08:01".parse().unwrap(), Tz::PARIS, text.into());
    reminders
        .wake("thomas", Some(daily("texte validé")), &cfg, &channel)
        .await
        .unwrap();
    assert!(channel.texts().is_empty());
    clock.advance_hours(1);
    assert!(
        reminders
            .wake("thomas", Some(daily("autre")), &cfg, &channel)
            .await
            .is_err()
    );
    reminders
        .wake("thomas", None, &cfg, &channel)
        .await
        .unwrap();
    assert_eq!(channel.texts(), ["texte validé"]);
}

#[tokio::test]
async fn next_due_preserves_in_flight_mission_across_restart() {
    use penelope_kernel::effects::UnknownDecision;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("v2");
    let due = ms("2026-01-01T07:01:00Z");
    let clock = Arc::new(TestClock::new(due));
    let cfg = Config::from_toml("").unwrap();
    let channel = Connector {
        interrupt_first: Some(tokio::sync::Notify::new()),
        ..Default::default()
    };
    let daily = Daily::new("08:01".parse().unwrap(), Tz::PARIS, "Appeler Thomas".into());
    let session = format!("reminder:thomas:{due}");
    {
        let s = Services::for_tests(root.clone(), clock.clone())
            .await
            .unwrap();
        let a = Reminders::new(s.events.clone(), clock.clone());
        // Abandon du futur après réception par le connecteur, avant le reçu.
        tokio::select! {
            result = a.wake("thomas", Some(daily), &cfg, &channel) => panic!("{result:?}"),
            () = channel.interrupt_first.as_ref().unwrap().notified() => {}
        }
        let m = mission::load(&s, &session).await.unwrap();
        assert_eq!(m.state, State::Running);
        assert!(m.note.is_empty());
        assert_eq!(
            s.effects
                .count_by_state(EffectState::Dispatching)
                .await
                .unwrap(),
            1
        );
    }
    let s = Services::for_tests(root, clock.clone()).await.unwrap();
    let b = Reminders::new(s.events.clone(), clock.clone());
    let first = b.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_eq!(first.mission_id.as_deref(), Some(session.as_str()));
    assert!(first.receipt.is_none());
    assert_eq!(first.pending.len(), 1);
    assert_eq!(first.pending[0].state, Some(EffectState::Dispatching));
    let effect = first.pending[0].effect_id.clone().unwrap();
    assert_eq!(channel.calls.load(Ordering::SeqCst), 1);

    clock.advance_days(1);
    let next = b.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_ne!(next.mission_id, first.mission_id);
    assert_eq!(next.receipt.as_deref(), Some("reçu-2"));
    assert_eq!(next.pending.len(), 1);
    let old = &next.pending[0];
    assert_eq!(old.mission_id, session);
    assert_eq!(old.due_ms, due);
    assert_eq!(old.state, Some(EffectState::Dispatching));
    assert_eq!(old.effect_id.as_ref(), Some(&effect));
    let m = mission::load(&s, &session).await.unwrap();
    assert_eq!(m.state, State::Running);
    assert_eq!(m.generation, session);
    assert!(m.note.is_empty());
    assert_eq!(channel.calls.load(Ordering::SeqCst), 2);

    // Seul le démarrage exclusif peut déclarer une tentative orpheline.
    // La preuve vient ici d'une décision explicite du registre existant.
    let orphans = s.effects.recover_on_boot().await.unwrap();
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0].id, effect);
    assert_eq!(orphans[0].session_id.as_deref(), Some(session.as_str()));
    assert_eq!(orphans[0].attempts, 1);
    let suspended = b.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_eq!(suspended.pending[0].state, Some(EffectState::Unknown));
    assert_eq!(suspended.pending[0].effect_id.as_ref(), Some(&effect));
    s.effects
        .resolve_unknown(
            &effect,
            UnknownDecision::MarkCompleted(json!({"receipt":"reçu-1"})),
        )
        .await
        .unwrap();
    let settled = b.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert!(settled.pending.is_empty());
    assert_eq!(settled.receipt, next.receipt);
    let m = mission::load(&s, &session).await.unwrap();
    assert_eq!(m.state, State::Done);
    assert_eq!(m.note, "reçu-1");
    assert_eq!(
        s.events
            .session_events_of_kind(&session, "reminder.delivered")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(channel.calls.load(Ordering::SeqCst), 2);
    assert!(s.events.verify().await.unwrap().ok);
}

#[test]
fn cli_preserves_seconds_and_non_integral_offset() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("v2");
    let args = [
        "--at",
        "12:01:37",
        "--tz",
        "Asia/Kathmandu",
        "--text",
        "texte",
    ];
    let created = cli(&root, "2026-09-11T06:16:36Z", &args);
    assert_eq!(created["messages"], json!([]));
    let due = "2026-09-11T06:16:37Z";
    assert_eq!(created["reminder"]["next_ms"], ms(due));
    let first = cli(&root, due, &[]);
    assert_eq!(first["messages"], json!(["texte"]));
    assert_eq!(first["reminder"]["next_ms"], ms("2026-09-12T06:16:37Z"));
    assert_eq!(cli(&root, due, &args)["messages"], json!([]));
}

#[tokio::test]
async fn missed_unplanned_mission_is_visible_without_late_dispatch() {
    let store = Store::open_memory().unwrap();
    let due = ms("2026-01-01T07:01:00Z");
    let clock = Arc::new(TestClock::new(due));
    let log = EventLog::new(store.clone(), clock.clone());
    let reminders = Reminders::new(log.clone(), clock.clone());
    let cfg = Config::from_toml("").unwrap();
    let daily = Daily::new("08:01".parse().unwrap(), Tz::PARIS, "Appeler Thomas".into());
    let channel = Connector::default();
    store
        .write(|tx| {
            tx.execute_batch(
                "CREATE TEMP TRIGGER interrupt_plan BEFORE INSERT ON effects
             BEGIN SELECT RAISE(ABORT, 'panne de planification'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let error = reminders
        .wake("thomas", Some(daily), &cfg, &channel)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("panne de planification"));
    assert_eq!(channel.calls.load(Ordering::SeqCst), 0);

    clock.advance_days(1);
    let reopened = Store::open(store.path()).unwrap();
    let effects = penelope_kernel::EffectLedger::new(reopened.clone(), clock.clone());
    let resumed = Reminders::new(EventLog::new(reopened, clock.clone()), clock);
    let next = resumed.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_eq!(next.receipt.as_deref(), Some("reçu-1"));
    assert_eq!(next.pending.len(), 1);
    let old = &next.pending[0];
    assert_eq!(old.mission_id, format!("reminder:thomas:{due}"));
    assert_eq!(old.due_ms, due);
    assert!(old.effect_id.is_none());
    assert!(old.state.is_none());
    assert_eq!(
        effects.count_by_state(EffectState::Planned).await.unwrap(),
        0
    );
    assert_eq!(
        effects
            .count_by_state(EffectState::Completed)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        log.session_events(&old.mission_id, 0).await.unwrap().len(),
        1
    );
    assert_eq!(channel.calls.load(Ordering::SeqCst), 1);
}

fn thomas() -> Daily {
    Daily::new("08:01".parse().unwrap(), Tz::PARIS, "Appeler Thomas".into())
}

fn quiet_until_nine(start: &str) -> Config {
    Config::from_toml(&format!(
        "[owner]\ntimezone = 'Europe/Paris'\n[telegram]\nquiet_hours = '{start}-09:00'"
    ))
    .unwrap()
}

// Le journal a sa propre horloge. Les deux horodatages du registre sont
// ceux de plan puis de la réservation, avant de prendre le verrou SQLite.
struct BeforeDispatch {
    clock: TestClock,
    stamps: AtomicUsize,
    planned: tokio::sync::Notify,
    barrier: std::sync::Barrier,
}

impl penelope_kernel::Clock for BeforeDispatch {
    fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    fn now_rfc3339(&self) -> String {
        if self.stamps.fetch_add(1, Ordering::SeqCst) == 1 {
            self.planned.notify_one();
            self.barrier.wait();
        }
        self.clock.now_rfc3339()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_monday_cannot_dispatch_after_tuesday() {
    paused_before_dispatch(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quiet_hours_begin_before_dispatch() {
    paused_before_dispatch(false).await;
}

async fn paused_before_dispatch(advance_cursor: bool) {
    let monday = ms("2026-01-05T07:01:00Z");
    let gate = Arc::new(BeforeDispatch {
        clock: TestClock::new(monday),
        stamps: AtomicUsize::new(0),
        planned: tokio::sync::Notify::new(),
        barrier: std::sync::Barrier::new(2),
    });
    let store = Store::open_memory().unwrap();
    let other = Store::open(store.path()).unwrap();
    let log = EventLog::new(store, Arc::new(gate.clock.clone()));
    let a = Reminders::new(log.clone(), gate.clone());
    let channel = Arc::new(Connector::default());
    let sender = channel.clone();
    let cfg = quiet_until_nine("08:02");
    let config = cfg.clone();
    let task =
        tokio::spawn(async move { a.wake("thomas", Some(thomas()), &config, &*sender).await });
    tokio::time::timeout(Duration::from_secs(10), gate.planned.notified())
        .await
        .expect("intention du lundi non planifiée");
    // L'horloge de A reste au lundi dans le cas obsolète. Seul le curseur
    // partagé permet alors de détecter que le mardi a pris la main.
    let clock = Arc::new(TestClock::new(monday));
    let b = Reminders::new(EventLog::new(other, clock.clone()), clock.clone());
    let tuesday = if advance_cursor {
        clock.advance_days(1);
        Some(b.wake("thomas", None, &cfg, &*channel).await)
    } else {
        gate.clock.advance_secs(60);
        None
    };
    gate.barrier.wait();
    let result = task.await.unwrap().unwrap();
    assert_eq!(
        channel.calls.load(Ordering::SeqCst),
        usize::from(advance_cursor)
    );
    assert!(result.receipt.is_none());
    assert_eq!(result.pending[0].state, Some(EffectState::Planned));
    if let Some(tuesday) = tuesday {
        let delivered = tuesday.unwrap();
        assert_eq!(delivered.receipt.as_deref(), Some("reçu-1"));
        assert_eq!(delivered.pending[0].due_ms, monday);
        assert_eq!(delivered.pending[0].state, Some(EffectState::Planned));
        assert_eq!(delivered.pending[0].effect_id, result.pending[0].effect_id);
        let replay = b.wake("thomas", None, &cfg, &*channel).await.unwrap();
        assert_eq!(replay.receipt, delivered.receipt);
    } else {
        assert_eq!(json!(result)["deferred"], true);
        clock.set_ms(ms("2026-01-05T08:00:00Z"));
        let sent = b.wake("thomas", None, &cfg, &*channel).await.unwrap();
        assert_eq!(sent.mission_id, result.mission_id);
        assert_eq!(sent.receipt.as_deref(), Some("reçu-1"));
    }
    assert_eq!(channel.calls.load(Ordering::SeqCst), 1);
    assert!(log.verify().await.unwrap().ok);
}

#[tokio::test]
async fn quiet_tuesday_does_not_replay_mondays_receipt() {
    let clock = Arc::new(TestClock::new(ms("2026-01-05T07:00:00Z")));
    let log = EventLog::new(Store::open_memory().unwrap(), clock.clone());
    let a = Reminders::new(log.clone(), clock.clone());
    let other = Store::open(log.store().path()).unwrap();
    let b = Reminders::new(EventLog::new(other, clock.clone()), clock.clone());
    let cfg = quiet_until_nine("22:00");
    let channel = Connector::default();
    a.wake("thomas", Some(thomas()), &cfg, &channel)
        .await
        .unwrap();
    clock.advance_hours(1);
    let monday = a.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_eq!(monday.receipt.as_deref(), Some("reçu-1"));

    let due = ms("2026-01-06T07:01:00Z");
    clock.set_ms(due);
    let quiet = b.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_eq!(quiet.receipt, None);
    assert_eq!(quiet.due_ms, Some(due));
    assert_ne!(quiet.mission_id, monday.mission_id);
    assert_eq!(json!(quiet)["deferred"], true);
    assert!(quiet.pending[0].effect_id.is_none());
    assert_eq!(channel.calls.load(Ordering::SeqCst), 1);

    clock.set_ms(ms("2026-01-06T08:00:00Z"));
    let (left, right) = tokio::join!(
        a.wake("thomas", None, &cfg, &channel),
        b.wake("thomas", None, &cfg, &channel)
    );
    for wake in [left.unwrap(), right.unwrap()] {
        assert_eq!(wake.due_ms, Some(due));
        assert_eq!(wake.mission_id, quiet.mission_id);
        assert_eq!(json!(wake)["deferred"], false);
    }
    let replay = a.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_eq!(replay.receipt.as_deref(), Some("reçu-2"));
    assert_eq!(channel.calls.load(Ordering::SeqCst), 2);
    let history = log
        .session_events(&monday.mission_id.unwrap(), 0)
        .await
        .unwrap();
    assert_eq!(history[1].payload["receipt"], "reçu-1");
    assert!(log.verify().await.unwrap().ok);
}

#[tokio::test]
async fn late_monday_receipt_survives_tuesday_dispatch() {
    let clock = Arc::new(TestClock::new(ms("2026-01-05T07:01:00Z")));
    let log = EventLog::new(Store::open_memory().unwrap(), clock.clone());
    let a = Reminders::new(log.clone(), clock.clone());
    let other = Store::open(log.store().path()).unwrap();
    let b = Reminders::new(EventLog::new(other, clock.clone()), clock.clone());
    let channel = Connector {
        interrupt_first: Some(tokio::sync::Notify::new()),
        ..Default::default()
    };
    let cfg = quiet_until_nine("08:02");
    let monday = a.wake("thomas", Some(thomas()), &cfg, &channel);
    tokio::pin!(monday);
    tokio::select! {
        result = &mut monday => panic!("{result:?}"),
        () = channel.interrupt_first.as_ref().unwrap().notified() => {}
    }
    // Pendant que le connecteur retient le reçu du lundi, l'autre
    // connexion doit pouvoir écrire et terminer la livraison du mardi.
    clock.advance_days(1);
    let tuesday = b.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert_eq!(tuesday.receipt.as_deref(), Some("reçu-2"));
    assert_eq!(tuesday.pending[0].state, Some(EffectState::Dispatching));
    channel.resume_first.notify_one();
    let late = monday.await.unwrap();
    assert_eq!(late.receipt.as_deref(), Some("reçu-1"));
    assert_eq!(
        late.mission_id.as_ref(),
        Some(&tuesday.pending[0].mission_id)
    );
    let replay = b.wake("thomas", None, &cfg, &channel).await.unwrap();
    assert!(replay.pending.is_empty());
    assert_eq!(replay.receipt, tuesday.receipt);
    assert_eq!(channel.calls.load(Ordering::SeqCst), 2);
    for wake in [late, tuesday] {
        let session = wake.mission_id.unwrap();
        let events = log
            .session_events_of_kind(&session, "reminder.delivered")
            .await
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].payload["receipt"], wake.receipt.unwrap());
    }
    assert!(log.verify().await.unwrap().ok);
}
