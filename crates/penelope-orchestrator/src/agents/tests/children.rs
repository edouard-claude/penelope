//! #395, reprise : au démarrage, un enfant noté qui a fini pendant le redémarrage voit son
//! job conclu avec son résultat ; un enfant mort sans résultat laisse un échec lisible.

use super::*;
use penelope_app::child::{FromChild, line, registry};
use penelope_executor::jobs::{NewJob, store};

async fn open_job(e: &Env) -> String {
    store(&e.d.services)
        .create(NewJob {
            session_id: "s_essai".into(),
            run_id: None,
            turn_id: None,
            call_id: Some("c1".into()),
            tool: "sub_agent_spawn".into(),
            request: json!({"kind": "explore", "background": true}),
            effect_id: None,
        })
        .await
        .unwrap()
        .id
}

fn note(e: &Env, id: &str, job: &str, pid: u32) -> std::path::PathBuf {
    let state = e.d.services.platform.dirs.state();
    registry::write(
        &state,
        &registry::Entry {
            job_id: Some(job.into()),
            extra: json!({"model": "local:essai", "kind": "explore"}),
            ..registry::Entry::of(id, pid, "s_essai", e.d.services.clock.now_ms())
        },
    )
    .unwrap();
    registry::socket(&state, id).unwrap()
}

async fn settled(e: &Env, job: &str) -> penelope_executor::jobs::ToolJob {
    for _ in 0..100 {
        let j = store(&e.d.services).get(job).await.unwrap().unwrap();
        if j.state.is_terminal() {
            return j;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("job {job} toujours ouvert");
}

#[tokio::test]
async fn a_child_that_finished_during_the_restart_concludes_its_job() {
    let e = env().await;
    let job = open_job(&e).await;
    // Un pid qui n'existe plus : l'enfant a fini et laissé son résultat.
    let sock = note(&e, "c_fini", &job, 999_999);
    let done = FromChild::Done {
        result: json!({"text": "Rapport rendu après le redémarrage."}),
    };
    std::fs::write(penelope_app::child::result_path(&sock), line(&done)).unwrap();
    assert_eq!(
        penelope_app::child::registry::live_jobs(&e.d.services.platform.dirs.state()),
        std::slice::from_ref(&job),
        "la reprise des jobs le laisse ouvert"
    );
    crate::agents::child::reattach_all(&e.d).await;
    let j = settled(&e, &job).await;
    assert_eq!(j.state.as_str(), "completed");
    let r = j.result.unwrap();
    assert_eq!(r["text"], "Rapport rendu après le redémarrage.");
    assert_eq!(r["value"]["kind"], "explore");
    assert!(
        registry::list(&e.d.services.platform.dirs.state()).is_empty(),
        "fiche effacée"
    );
}

#[tokio::test]
async fn a_child_that_died_during_the_restart_fails_its_job_readably() {
    let e = env().await;
    let job = open_job(&e).await;
    note(&e, "c_mort", &job, 999_998);
    crate::agents::child::reattach_all(&e.d).await;
    let j = settled(&e, &job).await;
    assert_eq!(j.state.as_str(), "failed");
    let text = j.result.unwrap()["text"].as_str().unwrap().to_string();
    assert!(text.contains("redémarrage du daemon"), "{text}");
}

/// #454 : une fiche sans job fait arrêter son enfant au démarrage. Si le pid a été redonné
/// à un autre processus depuis, c'est lui qui recevait le signal.
#[tokio::test]
async fn a_pid_given_to_another_process_is_not_stopped() {
    let e = env().await;
    let state = e.d.services.platform.dirs.state();
    // Chef de son groupe, comme un enfant lancé par le daemon : c'est le groupe qu'on tue.
    let sleeper = || {
        use std::os::unix::process::CommandExt;
        std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap()
    };
    let (mut other, mut ours) = (sleeper(), sleeper());
    let reused = registry::Entry {
        pid_started: Some("Thu Jan 1 00:00:00 1970".into()),
        ..registry::Entry::of("c_repris", other.id(), "s_essai", 1)
    };
    registry::write(&state, &reused).unwrap();
    registry::write(
        &state,
        &registry::Entry::of("c_enfant", ours.id(), "s_essai", 1),
    )
    .unwrap();

    crate::agents::child::reattach_all(&e.d).await;
    assert!(registry::list(&state).is_empty(), "fiches effacées");
    assert!(ours.wait().unwrap().code().is_none(), "l'enfant est arrêté");
    assert!(
        other.try_wait().unwrap().is_none(),
        "le processus d'un autre a été arrêté"
    );
    other.kill().unwrap();
    other.wait().unwrap();
}

#[tokio::test]
async fn l_three_children_share_cost_and_keep_evidence() {
    use penelope_app::{delegation::admit, mission};
    use penelope_kernel::{budget::UsageRecord, session::SessionKind};
    use penelope_mcp::tasks::TaskState;
    let clock = Arc::new(TestClock::default());
    let d = Harness::new(clock.clone()).await;
    let s = &d.services;
    let sid = s
        .sessions
        .create(SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    let (parent, _) = mission::start(
        s,
        &sid,
        mission::Request {
            goal: "Analyser trois lots".into(),
            budget_usd: Some(0.75),
            ..Default::default()
        },
        &Origin::Cli,
    )
    .await
    .unwrap();
    let id = parent.public_id().unwrap();
    let jobs = store(s);
    let token = CancelToken::new();
    for i in 0..3 {
        assert!(admit(&s.store, &s.budget, &sid, Some(&id), s.clock.now_ms()).await);
        let job = jobs
            .create(NewJob {
                session_id: sid.clone(),
                run_id: Some(id.clone()),
                turn_id: None,
                call_id: Some(format!("lot-{i}")),
                tool: "sub_agent_spawn".into(),
                request: json!({"kind":"explore","background":true,"lot":i}),
                effect_id: None,
            })
            .await
            .unwrap();
        s.budget
            .record(UsageRecord {
                session_id: Some(sid.clone()),
                run_id: Some(id.clone()),
                provider: "mock".into(),
                model: "test".into(),
                cost_usd: 0.25,
                ..Default::default()
            })
            .await
            .unwrap();
        if i == 1 {
            assert!(jobs.set_waiting(&job.id, true).await.unwrap());
            s.jobs.insert(&job.id, &sid, token.clone());
        } else {
            let state = if i == 0 {
                TaskState::Failed
            } else {
                TaskState::Completed
            };
            assert!(
                jobs.finish(&job.id, state, Some(json!({"proof":i})))
                    .await
                    .unwrap()
            );
        }
    }
    assert!(!admit(&s.store, &s.budget, &sid, Some(&id), s.clock.now_ms()).await);
    assert!(!admit(&s.store, &s.budget, &sid, Some("m_autre"), s.clock.now_ms()).await);
    mission::stop_expected(s, &sid, Some(&id)).await.unwrap();
    assert!(token.is_cancelled());
    drop(jobs);
    let Harness { dir, cx, .. } = d;
    drop(cx);
    let reopened = Harness::open(dir, clock).await;
    let s = &reopened.services;
    let rows = store(s).of_session(&sid, false).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.run_id.as_ref() == Some(&id)));
    assert!(rows.iter().any(|r| r.state == TaskState::InputRequired));
    for (state, proof) in [(TaskState::Failed, 0), (TaskState::Completed, 2)] {
        assert!(
            rows.iter()
                .any(|r| r.state == state && r.result == Some(json!({"proof":proof})))
        );
    }
    assert_eq!(s.budget.spent_run(&id).await.unwrap(), 0.75);
    assert_eq!(s.budget.spent_session(&sid).await.unwrap(), 0.75);
    assert_eq!(
        mission::load(s, &sid).await.unwrap().state,
        mission::State::Stopped
    );
}
