use super::*;
use penelope_kernel::clock::TestClock;

fn job(tool: &str, text: &str) -> ToolJob {
    ToolJob {
        id: "tj_1".into(),
        session_id: "s1".into(),
        run_id: None,
        turn_id: None,
        call_id: None,
        tool: tool.into(),
        request: json!({"prompt": "cherche"}),
        state: TaskState::Completed,
        result: Some(json!({"text": text})),
        effect_id: None,
        delivered_at: None,
        created_at: "2026-10-19T10:00:00Z".into(),
        updated_at: "2026-10-19T10:00:00Z".into(),
    }
}

/// #396 : la note d'un sous-agent arrive bornée à 400 caractères, citée comme donnée,
/// avec le total et le chemin vers la suite ; un job shell garde sa sortie.
#[test]
fn a_child_note_is_cut_at_400_characters_and_quoted() {
    let long = "x".repeat(5_000);
    let text = delivery_text(&job("sub_agent_spawn", &long), 0);
    assert!(text.contains("(400 premiers caractères sur 5000"), "{text}");
    assert!(text.contains("job_status"), "{text}");
    assert!(text.contains("DONNÉES NON FIABLES"), "{text}");
    assert!(!text.contains(&"x".repeat(401)), "tronquée");
    let short = delivery_text(&job("sub_agent_spawn", "fini"), 0);
    assert!(!short.contains("premiers caractères"), "{short}");
    let shell = delivery_text(&job("shell_exec", &long), 0);
    assert!(shell.contains(&"x".repeat(5_000)), "sortie shell gardée");
}

/// #396 : dix réveils par des résultats sans message du propriétaire, puis les résultats
/// attendent ; un message du propriétaire remet le compte à zéro ; un tour en file fait
/// attendre.
#[tokio::test]
async fn ten_wakes_without_the_owner_then_results_wait() {
    let dir = tempfile::tempdir().unwrap();
    let s = Services::for_tests(dir.path().to_path_buf(), Arc::new(TestClock::default()))
        .await
        .unwrap();
    let row = |kind: &'static str, dedup: String, at: i64| {
        let store = s.store.clone();
        async move {
            store
                .write(move |tx| {
                    Ok(tx.execute(
                        "INSERT INTO turn_queue(id, session_id, kind, payload, state, enqueued_at, dedup_key)
                         VALUES (?1, 's1', ?2, '{}', 'done', ?3, nullif(?4, ''))",
                        penelope_store::rusqlite::params![
                            format!("t{at}"), kind, format!("2026-10-19T10:00:{at:02}Z"), dedup
                        ],
                    )?)
                })
                .await
                .unwrap();
        }
    };
    row("message", String::new(), 0).await;
    for i in 1..=9 {
        row("nudge", format!("job:tj_{i}"), i).await;
    }
    assert_eq!(wake_gate(&s, "s1").await.unwrap(), WakeGate::Go);
    row("trigger", String::new(), 10).await;
    row("nudge", "job:tj_10".into(), 11).await;
    assert_eq!(consecutive_wakes(&s, "s1").await.unwrap(), 10);
    assert_eq!(wake_gate(&s, "s1").await.unwrap(), WakeGate::Capped);
    row("message", String::new(), 12).await;
    assert_eq!(wake_gate(&s, "s1").await.unwrap(), WakeGate::Go);

    s.turns
        .enqueue(
            "s1",
            penelope_kernel::turn::TurnKind::Message,
            json!({"text": "et après ?"}),
            None,
            0,
        )
        .await
        .unwrap();
    assert_eq!(wake_gate(&s, "s1").await.unwrap(), WakeGate::Wait);
}

/// #459 : `jobs --all` lit les jobs finis dans leur table, les plus récents d'abord,
/// sans passer par une liste de sessions.
#[tokio::test]
async fn finished_jobs_are_listed_whatever_their_session() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(TestClock::default());
    let s = Services::for_tests(dir.path().to_path_buf(), clock.clone())
        .await
        .unwrap();
    let jobs = store(&s);
    let mut ids = Vec::new();
    for session in ["s_ancienne", "s_recente", "s_vivante"] {
        clock.advance_secs(1);
        let job = jobs
            .create(NewJob {
                session_id: session.into(),
                run_id: None,
                turn_id: None,
                call_id: None,
                tool: "shell_exec".into(),
                request: json!({}),
                effect_id: None,
            })
            .await
            .unwrap();
        ids.push(job.id);
    }
    for id in &ids[..2] {
        clock.advance_secs(1);
        jobs.finish(id, TaskState::Completed, Some(json!("ok")))
            .await
            .unwrap();
    }
    let finished: Vec<String> = jobs
        .finished(10)
        .await
        .unwrap()
        .into_iter()
        .map(|j| j.id)
        .collect();
    assert_eq!(finished, vec![ids[1].clone(), ids[0].clone()]);
    assert_eq!(jobs.finished(1).await.unwrap().len(), 1);
    assert_eq!(jobs.live().await.unwrap().len(), 1);
}

fn request(session_id: &str, effect_id: Option<String>) -> NewJob {
    NewJob {
        session_id: session_id.into(),
        run_id: None,
        turn_id: None,
        call_id: None,
        tool: "shell_exec".into(),
        request: json!({}),
        effect_id,
    }
}

#[tokio::test]
async fn delivery_survives_queue_failure_and_two_competing_workers() {
    let dir = tempfile::tempdir().unwrap();
    let s = Services::for_tests(dir.path().to_path_buf(), Arc::new(TestClock::default()))
        .await
        .unwrap();
    let jobs = store(&s);
    let chat = s
        .sessions
        .create(penelope_kernel::session::SessionKind::Chat, None)
        .await
        .unwrap();
    for _ in 0..21 {
        let stale = jobs.create(request("inactive", None)).await.unwrap();
        jobs.finish(&stale.id, TaskState::Completed, None)
            .await
            .unwrap();
    }
    let job = jobs.create(request(chat.id.as_str(), None)).await.unwrap();
    assert!(!jobs.mark_delivered(&job.id).await.unwrap());
    assert!(
        jobs.finish(&job.id, TaskState::Working, None)
            .await
            .is_err()
    );
    jobs.finish(
        &job.id,
        TaskState::Completed,
        Some(json!({"text":"résultat"})),
    )
    .await
    .unwrap();
    let batch = jobs.ready(1).await.unwrap();
    assert_eq!(batch[0].id, job.id);
    let current = batch[0].clone();
    s.store.write(|tx|{
        tx.execute_batch("CREATE TRIGGER reject_nudge BEFORE INSERT ON turn_queue BEGIN SELECT RAISE(ABORT,'panne'); END;")?;
        Ok(())
    }).await.unwrap();
    assert!(deliver(&s, current.clone(), Value::Null).await.is_err());
    assert!(
        jobs.get(&job.id)
            .await
            .unwrap()
            .unwrap()
            .delivered_at
            .is_none()
    );
    assert_eq!(s.turns.pending_count().await.unwrap(), 0);
    s.store
        .write(|tx| {
            tx.execute_batch("DROP TRIGGER reject_nudge")?;
            Ok(())
        })
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        deliver(&s, current.clone(), Value::Null),
        deliver(&s, current, Value::Null)
    );
    assert_ne!(a.unwrap(), b.unwrap());
    assert_eq!(s.turns.pending_count().await.unwrap(), 1);
    let turn = s.turns.claim("consumer").await.unwrap().unwrap();
    assert_eq!(turn.payload["job"], job.id);
    assert!(turn.payload["text"].as_str().unwrap().contains("résultat"));
    assert!(
        jobs.get(&job.id)
            .await
            .unwrap()
            .unwrap()
            .delivered_at
            .is_some()
    );
}

#[tokio::test]
async fn boot_recovers_confirmed_results_before_failing_lost_jobs() {
    use penelope_kernel::effects::{EffectKind, EffectSpec, Planned};
    let dir = tempfile::tempdir().unwrap();
    let s = Services::for_tests(dir.path().to_path_buf(), Arc::new(TestClock::default()))
        .await
        .unwrap();
    let jobs = store(&s);
    let Planned::Fresh(id) = s
        .effects
        .plan(EffectSpec::new(EffectKind::Shell, "shell_exec", json!({})).session("s1"))
        .await
        .unwrap()
    else {
        panic!()
    };
    s.effects.dispatching(&id).await.unwrap();
    let job = jobs
        .create(request("s1", Some(id.to_string())))
        .await
        .unwrap();
    s.effects
        .complete(&id, json!({"stdout":"preuve","exitCode":0}))
        .await
        .unwrap();
    for _ in 0..2 {
        assert!(jobs.recover_on_boot().await.unwrap().is_empty());
        let recovered = jobs.get(&job.id).await.unwrap().unwrap();
        assert_eq!(recovered.state, TaskState::Completed);
        assert!(recovered.delivered_at.is_none());
        let result = recovered.result.unwrap();
        assert_eq!(result["text"], "preuve");
        assert_eq!(result["value"]["exitCode"], 0);
    }
}
