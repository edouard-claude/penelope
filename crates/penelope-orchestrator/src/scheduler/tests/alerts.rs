//! Alertes d'une planification en échec (#229) : au premier échec, au palier, au motif
//! qui change, et le rétablissement.

use super::*;

/// #229 : une planification cassée n'alerte plus à chaque exécution. Dix échecs au même
/// motif (identifiant de requête mis à part) : deux alertes, la première et le palier 5 ;
/// le succès qui suit dit « rétablie après 10 échecs ». Dans la série suivante, un motif
/// qui change alerte aussitôt, avec la longueur de la série.
#[tokio::test]
async fn a_failing_schedule_alerts_on_first_failure_new_reason_and_steps_only() {
    let (d, _clock, rec) = harness().await;
    let s = &d.services;
    let sched = s
        .schedules
        .create(
            TriggerKind::Interval,
            json!({"every_ms": 3_600_000}),
            json!({"type": "prompt", "label": "Veille du matin", "prompt": "Veille"}),
            json!({}),
        )
        .await
        .unwrap();
    let ports = d.scheduler();
    let failed = |error: String| penelope_agent::TurnOutcome::Failed { error };
    let before = rec.texts().len();
    for i in 1..=10 {
        let error = format!("fournisseur indisponible (requête gen-17590000{i:02}-a1b2c3)");
        trigger_outcome(&d, &ports, &sched.id, &failed(error)).await;
    }
    let alerts: Vec<String> = rec.texts()[before..].to_vec();
    assert_eq!(alerts.len(), 2, "{alerts:?}");
    assert!(
        alerts[0].contains("n'a pas pu s'exécuter : erreur du modèle : fournisseur"),
        "{alerts:?}"
    );
    assert!(alerts[1].contains("(5 échecs de suite)"), "{alerts:?}");
    let after = s.schedules.get(&sched.id).await.unwrap().unwrap();
    assert_eq!(after.failures_in_a_row, 10, "{after:?}");
    let doctor = penelope_ops::doctor::schedules_check(s).await;
    assert!(doctor.detail.contains("10 échecs de suite"), "{doctor:?}");

    let answered = penelope_agent::TurnOutcome::Answered {
        text: "Veille faite.".into(),
        iterations: 1,
        cost_usd: 0.0,
    };
    trigger_outcome(&d, &ports, &sched.id, &answered).await;
    let texts = rec.texts();
    assert_eq!(texts.len(), before + 3, "{texts:?}");
    assert!(
        texts
            .last()
            .unwrap()
            .contains("« Veille du matin » est rétablie après 10 échecs"),
        "{texts:?}"
    );
    let after = s.schedules.get(&sched.id).await.unwrap().unwrap();
    assert_eq!((after.failures_in_a_row, after.runs), (0, 1), "{after:?}");

    // Un succès hors série ne dit rien.
    trigger_outcome(&d, &ports, &sched.id, &answered).await;
    assert_eq!(rec.texts().len(), before + 3);

    // Nouvelle série : premier échec alerté, le même motif tait, un autre alerte.
    trigger_outcome(&d, &ports, &sched.id, &failed("quota épuisé".into())).await;
    trigger_outcome(&d, &ports, &sched.id, &failed("quota épuisé".into())).await;
    assert_eq!(rec.texts().len(), before + 4);
    trigger_outcome(&d, &ports, &sched.id, &failed("clé refusée".into())).await;
    let texts = rec.texts();
    assert_eq!(texts.len(), before + 5, "{texts:?}");
    assert!(
        texts
            .last()
            .unwrap()
            .contains("(3 échecs de suite) : erreur du modèle : clé refusée"),
        "{texts:?}"
    );
    let events = s.events.range(0, 1000).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == "schedule.failed")
            .count(),
        13,
        "chaque échec reste dans le journal, alerté ou non"
    );
}

/// #458 : une planification active sans prochain tir ne partait plus jamais, en silence.
/// Le passage la recalcule ; celle dont le calcul échoue prévient le propriétaire une
/// fois, et le dit au doctor.
#[tokio::test]
async fn a_tick_rearms_a_schedule_without_next_run_and_alerts_once_when_it_cannot() {
    let (d, _clock, rec) = harness().await;
    let s = &d.services;
    let prompt = |label: &str| json!({"type": "prompt", "label": label, "prompt": "Veille"});
    let lost = s
        .schedules
        .create(
            TriggerKind::Cron,
            json!({"expr": "0 8 * * *", "tz": "Europe/Paris"}),
            prompt("Veille du matin"),
            json!({}),
        )
        .await
        .unwrap();
    let never = s
        .schedules
        .create(
            TriggerKind::Cron,
            json!({"expr": "0 0 30 2 *"}),
            prompt("Trente février"),
            json!({}),
        )
        .await
        .unwrap();
    s.store
        .write(|tx| {
            tx.execute("UPDATE schedules SET next_run = NULL", [])?;
            Ok(())
        })
        .await
        .unwrap();
    let ports = d.scheduler();
    let before = rec.texts().len();
    for _ in 0..3 {
        let report = tick(&d, &ports).await.unwrap();
        assert!(report.fired.is_empty(), "{report:?}");
    }
    let found = s.schedules.get(&lost.id).await.unwrap().unwrap();
    assert!(found.next_run.is_some(), "{found:?}");
    let alerts: Vec<String> = rec.texts()[before..].to_vec();
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(
        alerts[0].contains("« Trente février »") && alerts[0].contains("aucun prochain tir"),
        "{alerts:?}"
    );
    let stuck = s.schedules.get(&never.id).await.unwrap().unwrap();
    assert_eq!(
        stuck.last_error.as_deref(),
        Some(penelope_kernel::schedules::NO_NEXT_RUN)
    );
    let doctor = penelope_ops::doctor::schedules_check(s).await;
    assert!(doctor.detail.contains(&never.id), "{doctor:?}");
    let events = s.events.range(0, 1000).await.unwrap();
    let rearmed = events.iter().filter(|e| e.kind == "schedule.rearmed");
    assert_eq!(rearmed.count(), 1);
}

/// #466 : un serveur MCP hors d'usage tient sa ligne au digest du matin tant que ça dure,
/// et la perd quand il revient.
#[tokio::test]
async fn the_morning_digest_reminds_of_mcp_servers_out_of_use() {
    let (d, clock, _rec) = harness().await;
    let s = &d.services;
    let status = |state: &str| -> penelope_mcp::ServerStatus {
        serde_json::from_value(json!({
            "name": "agenda", "state": state, "transport": "stdio", "protocol": null,
            "tool_count": 12, "failures": 1, "last_error": "jeton révoqué", "last_ok": null,
            "p50_ms": 0.0, "p95_ms": 0.0, "calls": 0, "errors": 0, "running": false,
            "lazy": true
        }))
        .unwrap()
    };
    penelope_app::mcp_watch::tick(s, &[status("auth_required")], None).await;
    clock.advance_days(3);
    let digest = penelope_dream::digest_text(&d.dream(), digest_inputs(s).await, None)
        .await
        .unwrap();
    assert!(
        digest.contains(
            "Serveurs MCP : ❌ `agenda` (autorisation requise depuis 3 j, `/mcp auth agenda`)"
        ),
        "{digest}"
    );

    penelope_app::mcp_watch::tick(s, &[status("ready")], None).await;
    let digest = penelope_dream::digest_text(&d.dream(), digest_inputs(s).await, None)
        .await
        .unwrap();
    assert!(!digest.contains("Serveurs MCP"), "{digest}");
}

#[tokio::test]
async fn two_broken_calendars_stop_at_twenty() {
    let (d, _, rec) = harness().await;
    let ports = d.scheduler();
    for i in 0..2 {
        let sched = d
            .services
            .schedules
            .create(
                TriggerKind::Interval,
                json!({"every_ms":3600000}),
                json!({"type":"prompt","label":format!("fixture {i}"),"prompt":"Veille"}),
                json!({}),
            )
            .await
            .unwrap();
        let error = penelope_agent::TurnOutcome::Failed {
            error: "source absente".into(),
        };
        let before = rec.texts().len();
        for _ in 0..20 {
            trigger_outcome(&d, &ports, &sched.id, &error).await;
        }
        let after = d.services.schedules.get(&sched.id).await.unwrap().unwrap();
        assert_eq!(after.state, "paused");
        assert_eq!(after.failures_in_a_row, 20);
        assert_eq!(rec.texts().len(), before + 3);
        assert!(rec.texts().last().unwrap().contains("suspendue"));
    }
}
