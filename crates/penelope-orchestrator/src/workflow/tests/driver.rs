//! Pilote : admission des runs en file, relances d'une étape en échec.

use super::*;
use penelope_workflow::Control;

fn waiting(id: &str, admission: &str) -> Value {
    let mut raw = wf(
        id,
        "choisir",
        json!([
            {"id": "choisir", "name": "On y va ?", "type": "user",
             "template": "question", "choices": ["Oui"],
             "transitions": [{"goto": "$done"}]}
        ]),
    );
    raw["settings"]["concurrency"] = json!({"maxConcurrent": 1, "admission": admission});
    raw
}

/// `hold` : le second run attend en pause ; le premier annulé, un passage du pilote
/// l'admet et le fait tourner.
#[tokio::test]
async fn a_held_run_is_admitted_once_a_place_frees_up() {
    let e = env().await;
    let s = &e.d.services;
    install(&e.d, waiting("file", "hold")).await;
    let first = start_run(&e.d, "file", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    let second = start_run(&e.d, "file", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    assert_eq!(second.state, RunState::Paused);

    drive_all(&e.d).await.unwrap();
    let state = |id: String| async move { s.runs.get(&id).await.unwrap().unwrap().state };
    assert_eq!(
        state(second.id.clone()).await,
        RunState::Paused,
        "la place est prise"
    );

    control(&e.d, &first.id, &Control::Cancel).await.unwrap();
    drive_all(&e.d).await.unwrap();
    assert_eq!(state(second.id.clone()).await, RunState::Running);
    assert!(
        s.kv_get(&format!("wf.held.{}", second.id))
            .await
            .unwrap()
            .is_none(),
        "la marque de file tombe à l'admission"
    );

    // Une pause du propriétaire n'est pas une file : le pilote ne la relance pas.
    control(&e.d, &second.id, &Control::Pause).await.unwrap();
    drive_all(&e.d).await.unwrap();
    assert_eq!(state(second.id.clone()).await, RunState::Paused);
}

/// `coalesce` rend le run déjà actif, `drop` refuse la demande.
#[tokio::test]
async fn coalesce_reuses_the_active_run_and_drop_refuses() {
    let e = env().await;
    install(&e.d, waiting("fusion", "coalesce")).await;
    install(&e.d, waiting("unique", "drop")).await;
    let a = start_run(&e.d, "fusion", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    let b = start_run(&e.d, "fusion", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    assert_eq!(a.id, b.id);

    start_run(&e.d, "unique", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    let err = start_run(&e.d, "unique", json!({}), &owner(), None, 0)
        .await
        .unwrap_err();
    assert!(err.contains("admission `drop`"), "{err}");
    let err = start_run(&e.d, "fusion", json!(3), &owner(), None, 0)
        .await
        .unwrap_err();
    assert!(err.contains("attendus en objet"), "{err}");
}

/// `retry` relance une étape en échec, tentative comptée, avant que l'échec ne choisisse
/// la transition.
#[tokio::test]
async fn a_failing_step_is_retried_before_its_failure_counts() {
    let e = env().await;
    install(
        &e.d,
        wf(
            "relance",
            "essayer",
            json!([
                {"id": "essayer", "type": "shell", "command": "echo essai >> essais.txt; exit 3",
                 "retry": {"max": 2, "backoffMs": 1},
                 "transitions": [
                    {"goto": "$done", "condition": {"type": "step_result", "result": "success"}},
                    {"goto": "$blocked"}
                 ]}
            ]),
        ),
    )
    .await;
    let run = start_run(&e.d, "relance", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Blocked);
    let done = e.d.services.runs.get(&run.id).await.unwrap().unwrap();
    let tries = std::fs::read_to_string(
        std::path::Path::new(done.workdir.as_deref().unwrap()).join("essais.txt"),
    )
    .unwrap();
    assert_eq!(tries.lines().count(), 3, "un essai et deux relances");
    assert_eq!(done.step_outputs["essayer"]["exitCode"], 3);
    // #220 : la raison du blocage est aussi celle du run, pas seulement de l'événement.
    let why = done.error.clone().unwrap_or_default();
    assert!(why.contains("au résultat `failure`"), "{why}");
    let finished =
        e.d.services
            .events
            .range(0, 1000)
            .await
            .unwrap()
            .into_iter()
            .find(|ev| ev.kind == "workflow.finished")
            .unwrap();
    assert_eq!(finished.payload["state"], "blocked");
    assert!(
        finished.payload["reason"]
            .as_str()
            .unwrap()
            .contains("au résultat `failure`"),
        "{}",
        finished.payload
    );
}

/// #228 : un run piloté tient l'assertion anti-veille pendant ses étapes et la relâche
/// quand il finit, bloqué compris.
#[tokio::test]
async fn a_driven_run_keeps_the_machine_awake_until_it_stops() {
    let e = env().await;
    install(
        &e.d,
        wf(
            "eveil",
            "analyser",
            json!([
                {"id": "analyser", "type": "agent", "prompt": "Analyse.",
                 "transitions": [{"goto": "echouer"}]},
                {"id": "echouer", "type": "shell", "command": "exit 3",
                 "transitions": [
                    {"goto": "$done", "condition": {"type": "step_result", "result": "success"}},
                    {"goto": "$blocked"}
                 ]}
            ]),
        ),
    )
    .await;
    let power = e.d.services.platform.clone();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (during, log) = (power.clone(), seen.clone());
    e.p.set_responder(Some(Arc::new(move |_| {
        log.lock().unwrap().push(during.power.active());
        Scripted::ToolCalls(
            String::new(),
            vec![ToolCall {
                id: "c1".into(),
                name: "step_done".into(),
                arguments: json!({}),
            }],
        )
    })));
    let run = start_run(&e.d, "eveil", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Blocked);
    assert_eq!(
        seen.lock().unwrap().first(),
        Some(&1),
        "l'étape travaille sous l'assertion"
    );
    assert_eq!(power.power.active(), 0, "relâchée quand le run s'arrête");
}

/// La borne de durée mesure le travail du run, pas l'attente du propriétaire (#193) : une
/// question laissée deux heures ne bloque rien ; le temps qui suit la réponse compte.
#[tokio::test]
async fn the_wall_clock_bound_does_not_count_the_owner_wait() {
    let e = env().await;
    let mut raw = wf(
        "patient",
        "choisir",
        json!([
            {"id": "choisir", "name": "On y va ?", "type": "user",
             "template": "question", "choices": ["Oui"],
             "transitions": [{"goto": "attendre"}]},
            {"id": "attendre", "type": "wait", "on": {"event": "jamais.vu"},
             "transitions": [{"goto": "$done"}]}
        ]),
    );
    raw["settings"]["budget"]["maxWallMs"] = json!(600_000);
    install(&e.d, raw).await;
    let run = start_run(&e.d, "patient", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Running);
    e.clock.advance_ms(2 * 3_600_000);
    assert_eq!(
        drive(&e.d, &run.id).await.unwrap(),
        RunState::Running,
        "deux heures de réflexion ne sont pas du travail"
    );
    let r = e.d.services.runs.get(&run.id).await.unwrap().unwrap();
    let visit = format!("choisir.{}", r.iterations);
    answer(&e.d, &run.id, &visit, "Oui", None).await.unwrap();
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Running);
    e.clock.advance_ms(5 * 60_000);
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Running);
    e.clock.advance_ms(6 * 60_000);
    assert_eq!(
        drive(&e.d, &run.id).await.unwrap(),
        RunState::Blocked,
        "onze minutes d'attente d'un événement dépassent la borne de dix"
    );
    let r = e.d.services.runs.get(&run.id).await.unwrap().unwrap();
    assert!(
        r.error
            .unwrap_or_default()
            .contains("durée maximale atteinte"),
        "la borne tient toujours pour le travail"
    );
}

#[tokio::test]
async fn simultaneous_starts_respect_one_slot() {
    let e = env().await;
    install(&e.d, waiting("single", "hold")).await;
    let sender = owner();
    let launch = || start_run(&e.d, "single", json!({}), &sender, None, 0);
    let (a, b) = tokio::join!(launch(), launch());
    let states = [a.unwrap().state, b.unwrap().state];
    assert!(states.contains(&RunState::Running));
    assert!(states.contains(&RunState::Paused));
}

#[tokio::test]
async fn a_checkpoint_skips_the_action_and_is_consumed_with_the_transition() {
    let e = env().await;
    install(&e.d, waiting("reprise", "hold")).await;
    let run = start_run(&e.d, "reprise", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    let key = format!("wf.checkpoint.{}", run.id);
    e.d.services
        .kv_set(
            &key,
            &json!({"Result":{"result":{"choice":"Oui"},"output":{"choice":"Oui"}}}).to_string(),
        )
        .await
        .unwrap();
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Done);
    assert!(e.d.services.kv_get(&key).await.unwrap().is_none());
    let saved = e.d.services.runs.get(&run.id).await.unwrap().unwrap();
    assert_eq!(saved.step_outputs["choisir"]["choice"], "Oui");
    assert_eq!(saved.iterations, 1);
}

#[tokio::test]
async fn a_deferred_retry_does_not_run_early_or_lose_its_attempt() {
    let e = env().await;
    install(
        &e.d,
        wf(
            "backoff",
            "try",
            json!([{"id":"try","type":"shell","command":"echo try >> attempts; exit 3",
        "retry":{"max":1,"backoffMs":60000},"transitions":[{"goto":"$done","condition":{"type":"step_result","result":"success"}},{"goto":"$blocked"}]}]),
        ),
    )
    .await;
    let run = start_run(&e.d, "backoff", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    let path = std::path::Path::new(run.workdir.as_ref().unwrap()).join("attempts");
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Running);
    e.d.ports.orchestrator.set(None);
    let Harness { dir, cx, .. } = e.d;
    drop(cx);
    let restarted = Harness::open(dir, Arc::new(e.clock.clone())).await;
    e.clock.advance_ms(59_999);
    assert_eq!(drive(&restarted, &run.id).await.unwrap(), RunState::Running);
    assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
    e.clock.advance_ms(1);
    assert_eq!(drive(&restarted, &run.id).await.unwrap(), RunState::Blocked);
    assert_eq!(std::fs::read_to_string(path).unwrap().lines().count(), 2);
}

#[tokio::test]
async fn one_alert_per_overdue_run() {
    let e = env().await;
    e.clock.advance_ms(8 * 3600 * 1000);
    let mut raw = waiting("lent", "hold");
    raw["settings"]["watchAfterMs"] = json!(10000);
    install(&e.d, raw).await;
    let run = start_run(&e.d, "lent", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    let s = &e.d.services;
    let initial = e.r.texts().len();
    let slot = &e.d.ports.messenger;
    vigilance::check(s, slot).await.unwrap();
    assert_eq!(initial, e.r.texts().len());
    e.clock.advance_ms(10001);
    vigilance::check(s, slot).await.unwrap();
    vigilance::check(s, slot).await.unwrap();
    assert_eq!(initial + 1, e.r.texts().len());
    assert!(e.r.texts().last().unwrap().contains(&run.id));
}

#[tokio::test]
async fn successful_runs_calibrate_only_the_same_definition() {
    let e = env().await;
    let mut raw = waiting("calibre", "hold");
    raw["settings"]["watchAfterMs"] = json!(1000);
    install(&e.d, raw.clone()).await;
    for ms in [10000, 20000, 200000] {
        let run = start_run(&e.d, "calibre", json!({}), &owner(), None, 0)
            .await
            .unwrap();
        e.clock.advance_ms(ms);
        e.d.services
            .runs
            .advance(
                &run.id,
                "choisir",
                &StepResult::Success,
                json!({}),
                DONE,
                None,
            )
            .await
            .unwrap();
    }
    let run = start_run(&e.d, "calibre", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    let status = run_status(&e.d.services, &run.id).await.unwrap();
    assert_eq!(status["watch"]["samples"], 3);
    assert_eq!(status["watch"]["alertAfterMs"], 40000);
    raw["settings"]["watchAfterMs"] = json!(2000);
    let mut changed = run;
    changed.definition = Some(Workflow::from_json(&raw.to_string()).unwrap().to_json());
    let stats =
        serde_json::to_value(vigilance::stats(&e.d.services, &changed).await.unwrap()).unwrap();
    assert_eq!(stats["samples"], 0);
    assert_eq!(stats["alertAfterMs"], 2000);
}
