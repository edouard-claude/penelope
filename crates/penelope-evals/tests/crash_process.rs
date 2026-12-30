//! Arrêts brutaux de processus Unix. Aucune simulation de coupure électrique.
#![cfg(unix)]
#![forbid(unsafe_code)]
use penelope_app::{
    bus::Origin,
    mission::{self, continuation},
    services::Services,
};
use penelope_daemon::{compaction::mission_ports, runtime::Daemon};
use penelope_executor::jobs;
use penelope_kernel::{
    clock::TestClock,
    effects::{EffectKind, EffectLedger, EffectSpec, Planned},
    session::SessionKind,
    turn::TurnKind,
};
use serde_json::json;
use std::{
    fs,
    io::Write,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

use std::path::Path;

fn check_delivery(path: &Path, expected: usize) -> Result<(), String> {
    let contents = match fs::read_to_string(path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    if contents == "envoi\n".repeat(expected) {
        Ok(())
    } else {
        Err(format!(
            "{expected} envoi(s) attendu(s), registre {contents:?}"
        ))
    }
}

#[test]
fn duplicate_witness_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registre");
    std::fs::write(&log, "envoi\nenvoi\n").unwrap();
    assert!(check_delivery(&log, 1).is_err());
}

async fn boot(root: &Path) -> Arc<Services> {
    Arc::new(
        Services::for_tests(root.to_path_buf(), Arc::new(TestClock::default()))
            .await
            .unwrap(),
    )
}

fn spec(i: u64) -> EffectSpec {
    EffectSpec::new(EffectKind::Tool, "test_envoi", json!({"n":i})).session("essai")
}

// Le signal est publié après l'opération observée. Aucun délai ne choisit la coupure.
fn barrier(root: &Path, step: u8) {
    if std::env::var("PENELOPE_TEST_CUT").unwrap() == step.to_string() {
        fs::write(root.join("ready"), [step]).unwrap();
        loop {
            std::thread::park();
        }
    }
}

#[tokio::test]
#[ignore = "enfant piloté exclusivement par kill_at_commit_boundaries"]
async fn crash_child() {
    let Some(root) = std::env::var_os("PENELOPE_TEST_CHILD") else {
        return;
    };
    let root = Path::new(&root);
    let cut = std::env::var("PENELOPE_TEST_CUT").unwrap();
    let s = boot(root).await;
    let d = Arc::new(Daemon::from_services(s.clone()));
    let provider = Arc::new(penelope_llm::mock::MockProvider::new());
    provider
        .reply(r#"{"complexity":"low"}"#)
        .reply(if cut == "15" {
            "Fini. MISSION TERMINÉE"
        } else {
            "Je poursuis."
        });
    d.set_provider_override(provider);
    let sid = s
        .sessions
        .create(SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    fs::write(root.join("session"), &sid).unwrap();
    let (m, text) = mission::start(
        &s,
        &sid,
        mission::Request {
            goal: "calcul".into(),
            check: (cut == "15").then(|| "echo contrôle >> verification".to_owned()),
            ..Default::default()
        },
        &Origin::Cli,
    )
    .await
    .unwrap();
    s.turns
        .enqueue(
            &sid,
            TurnKind::Message,
            json!({"text":text,"origin":Origin::Cli.to_value()}),
            None,
            0,
        )
        .await
        .unwrap();
    barrier(root, 0);
    let t = s.turns.claim("enfant").await.unwrap().unwrap();
    barrier(root, 1);
    let outcome = d.run_turn(&t).await;
    assert!(
        matches!(outcome, penelope_app::outcome::TurnOutcome::Answered { .. }),
        "{outcome:?}"
    );
    barrier(root, 2);
    continuation::close(&s, &t, &outcome, Some(m.generation))
        .await
        .unwrap();
    barrier(root, 3);
    if cut == "13" {
        s.store
            .write(|tx| {
                tx.execute("UPDATE usage SET cost_usd='illisible'", [])?;
                tx.execute(
                    "INSERT INTO usage(ts,day,session_id,model,provider,cost_usd)
            SELECT 't','d',id,'m','p','invalide' FROM sessions",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        barrier(root, 13);
    }
    if cut == "15" {
        s.store
            .write(|tx| {
                tx.execute_batch(
                    "CREATE TRIGGER refuse_verdict BEFORE DELETE ON kv
              WHEN OLD.k GLOB 'turn.followup.*' BEGIN SELECT RAISE(ABORT,'test'); END;",
                )?;
                Ok(())
            })
            .await
            .unwrap();
        assert!(
            continuation::drive(&s, &mission_ports(&d), &sid)
                .await
                .is_err()
        );
        s.store
            .write(|tx| {
                tx.execute_batch("DROP TRIGGER refuse_verdict")?;
                Ok(())
            })
            .await
            .unwrap();
        barrier(root, 15);
    }
    continuation::drive(&s, &mission_ports(&d), &sid)
        .await
        .unwrap();
    barrier(root, 4);
    let Planned::Fresh(effect) = s.effects.plan(spec(0)).await.unwrap() else {
        panic!()
    };
    barrier(root, 5);
    jobs::store(&s)
        .create(jobs::NewJob {
            session_id: sid.clone(),
            run_id: None,
            turn_id: None,
            call_id: None,
            tool: "test_envoi".into(),
            request: json!({}),
            effect_id: Some(effect.to_string()),
        })
        .await
        .unwrap();
    barrier(root, 6);
    s.effects.dispatching(&effect).await.unwrap();
    barrier(root, 7);
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("registre"))
        .unwrap();
    writeln!(log, "envoi").unwrap();
    log.sync_all().unwrap();
    barrier(root, 8);
    if cut == "14" {
        d.recover().await.unwrap();
        assert_eq!(s.approvals.count_pending().await.unwrap(), 1);
        barrier(root, 14);
    }
    s.effects
        .complete(&effect, json!({"ok":true}))
        .await
        .unwrap();
    barrier(root, 9);
    let sid = s
        .sessions
        .create(SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    let (m, _) = penelope_app::mission::start(
        &s,
        &sid,
        penelope_app::mission::Request {
            goal: "ticket 4312".into(),
            ..Default::default()
        },
        &penelope_app::bus::Origin::Cli,
    )
    .await
    .unwrap();
    fs::write(root.join("mission"), m.public_id().unwrap()).unwrap();
    fs::write(root.join("session-mission"), &sid).unwrap();
    barrier(root, 10);
    penelope_app::mission::block(&s, &sid, "relecture")
        .await
        .unwrap();
    barrier(root, 11);
    let root = root.to_owned();
    s.store
        .write(move |tx| {
            penelope_store::kv_set(tx, "test.uncommitted", "invisible")?;
            barrier(&root, 12);
            Ok(())
        })
        .await
        .unwrap();
    panic!("point de coupure absent");
}

fn kill_at(root: &Path, step: u8) {
    use std::os::unix::process::ExitStatusExt;
    let mut child = Command::new(std::env::current_exe().unwrap())
        .current_dir(root)
        .args(["--ignored", "--exact", "crash_child", "--nocapture"])
        .env("PENELOPE_TEST_CHILD", root)
        .env("PENELOPE_TEST_CUT", step.to_string())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while !root.join("ready").exists() {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("arrêt prématuré {status}, point {step}")
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("point {step} non atteint");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    assert_eq!(child.wait().unwrap().signal(), Some(9));
}

async fn verify(root: &Path, step: u8) {
    let s = boot(root).await;
    let d = Daemon::from_services(s.clone());
    d.recover().await.unwrap();
    let sid = fs::read_to_string(root.join("session")).unwrap();
    let m = mission::load(&s, &sid).await.unwrap();
    if step == 15 {
        assert_eq!(m.state, mission::State::Waiting);
        assert_eq!(s.turns.queued_for(&sid).await.unwrap(), 0);
        assert_eq!(
            fs::read_to_string(root.join("verification")).unwrap(),
            "contrôle\n"
        );
        return;
    }
    let step = if step == 14 { 8 } else { step };
    assert_eq!(m.turns, u32::from(step >= 3));
    assert_eq!(
        s.turns.queued_for(&sid).await.unwrap(),
        i64::from(step != 13)
    );
    assert_eq!(
        m.state,
        if step == 13 {
            mission::State::Waiting
        } else {
            mission::State::Running
        }
    );
    assert_eq!(
        s.store
            .read(|c| Ok(c.query_row("SELECT count(*) FROM leases", [], |r| r.get::<_, i64>(0))?))
            .await
            .unwrap(),
        0
    );
    assert!(s.kv_get("test.uncommitted").await.unwrap().is_none());
    if step == 13 {
        return;
    }
    if step >= 5 {
        let plan = s.effects.plan(spec(0)).await.unwrap();
        match step {
            5 | 6 => assert!(matches!(plan, Planned::Fresh(_))),
            7 | 8 => assert!(matches!(plan, Planned::NeedsDecision(_))),
            _ => assert!(matches!(plan,Planned::Replayed(v) if v["ok"]==true)),
        }
    }
    let approvals = s.approvals.pending(10).await.unwrap();
    assert_eq!(approvals.len(), usize::from(matches!(step, 7 | 8)));
    if let Some(a) = approvals.first() {
        assert_eq!(a.kind, penelope_hitl::ApprovalKind::EffectUnknown);
    }
    if step >= 6 {
        let rows = jobs::store(&s).of_session(&sid, false).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].state.as_str(),
            if step >= 9 { "completed" } else { "failed" }
        );
    }
    if step >= 10 {
        let sid = fs::read_to_string(root.join("session-mission")).unwrap();
        let m = penelope_app::mission::read(&s, &sid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            m.public_id().unwrap(),
            fs::read_to_string(root.join("mission")).unwrap()
        );
        assert_eq!(
            m.state,
            if step == 10 {
                assert!(m.note.contains("incertaine"));
                assert_eq!(s.turns.queued_for(&sid).await.unwrap(), 0);
                penelope_app::mission::State::Waiting
            } else {
                penelope_app::mission::State::Blocked
            }
        );
        let n = s
            .store
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM events WHERE session_id=?1 AND kind='mission.finished'",
                    [sid],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(n, i64::from(step >= 11));
    }
    check_delivery(&root.join("registre"), usize::from(step >= 8)).unwrap();
}

#[tokio::test]
async fn kill_at_commit_boundaries() {
    let selected = std::env::var("PENELOPE_CRASH_POINT")
        .ok()
        .map(|s| s.parse::<u8>().unwrap());
    assert!(selected.is_none_or(|n| n <= 15));
    for step in 0..=15 {
        if selected.is_some_and(|n| n != step) {
            continue;
        }
        eprintln!("SIGKILL au point {step}");
        let dir = tempfile::tempdir().unwrap();
        kill_at(dir.path(), step);
        for _ in 0..2 {
            verify(dir.path(), step).await;
        }
    }
}

// Campagne rapide sur le vrai ledger en SQLite mémoire. Un état de référence
// indépendant détermine l'issue attendue à chaque reprise.
#[tokio::test]
async fn seeded_ledger_restarts() {
    let seed = std::env::var("PENELOPE_CRASH_SEED").map_or(503, |v| v.parse::<u64>().unwrap());
    let cases = std::env::var("PENELOPE_CRASH_CASES").map_or(48, |v| v.parse::<u64>().unwrap());
    assert!(cases > 0);
    eprintln!("{cases} simulations, graine initiale {seed}");
    let store = penelope_store::Store::open_memory().unwrap();
    let ledger = EffectLedger::new(store.clone(), Arc::new(TestClock::default()));
    for n in 0..cases {
        let case = seed.wrapping_add(n);
        let mut x = case;
        let mut draw = || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            x >> 32
        };
        store
            .write(|tx| {
                tx.execute("DELETE FROM effects", [])?;
                Ok(())
            })
            .await
            .unwrap();
        let mut history = Vec::new();
        for i in 0..1 + draw() % 5 {
            let safe = draw().is_multiple_of(2);
            let phase = draw() % 3;
            let op = spec(i).idempotent(safe);
            let Planned::Fresh(id) = ledger.plan(op.clone()).await.unwrap() else {
                panic!("graine {case}")
            };
            if phase >= 1 {
                ledger.dispatching(&id).await.unwrap();
            }
            if phase == 2 {
                ledger.complete(&id, json!(i)).await.unwrap();
            }
            history.push((op, id, phase, safe));
        }
        for _ in 0..1 + draw() % 4 {
            let unresolved = ledger.recover_on_boot().await.unwrap();
            assert_eq!(
                unresolved.len(),
                history
                    .iter()
                    .filter(|(_, _, p, safe)| *p == 1 && !safe)
                    .count(),
                "graine {case}"
            );
            for (i, (op, id, phase, safe)) in history.iter().enumerate() {
                let actual = ledger.plan(op.clone()).await.unwrap();
                let valid = match actual {
                    Planned::Fresh(other) => {
                        &other == id && (*phase == 0 || (*phase == 1 && *safe))
                    }
                    Planned::NeedsDecision(other) => &other == id && *phase == 1 && !safe,
                    Planned::Replayed(v) => *phase == 2 && v == json!(i),
                    _ => false,
                };
                assert!(valid, "graine {case}, effet {i}");
            }
        }
    }
}
