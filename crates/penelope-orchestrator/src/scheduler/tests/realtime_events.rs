use super::*;
use penelope_kernel::event::EventDraft;

async fn rule(d: &Context, once: bool) -> Schedule {
    d.services
        .schedules
        .create(
            TriggerKind::Event,
            json!({"event":"sensor.ready","once":once}),
            json!({"type":"notify","template":"signal {{event_id}}"}),
            json!({}),
        )
        .await
        .unwrap()
}

async fn emit(d: &Context) -> i64 {
    d.services
        .events
        .append(EventDraft::new("sensor.ready", json!({})))
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn live_dispatch_does_not_wait_for_tick_or_replay_after_it() {
    let (d, _, rec) = harness().await;
    emit(&d).await;
    rule(&d, false).await;
    let mut rx = d.services.events.subscribe();
    let a = emit(&d).await;
    let b = emit(&d).await;
    let ports = d.scheduler();
    realtime::listen(&d, &ports, &mut rx, Duration::from_millis(200)).await;
    let expected = vec![format!("signal {a}"), format!("signal {b}")];
    assert_eq!(rec.texts(), expected);
    drop(rx);
    tick(&d, &ports).await.unwrap();
    assert_eq!(rec.texts(), expected);
}

#[tokio::test]
async fn a_failed_channel_keeps_its_position_even_after_global_progress() {
    let (d, _, rec) = harness().await;
    let schedule = rule(&d, false).await;
    let id = emit(&d).await;
    let failed = tick(&d, &Ports::default()).await.unwrap();
    assert_eq!(failed.errors[0].0, schedule.id);
    let next = emit(&d).await;
    tick(&d, &d.scheduler()).await.unwrap();
    tick(&d, &d.scheduler()).await.unwrap();
    assert_eq!(
        rec.texts(),
        [format!("signal {id}"), format!("signal {next}")]
    );
}

#[tokio::test]
async fn a_once_rule_consumes_only_one_event_in_a_burst() {
    let (d, _, rec) = harness().await;
    let schedule = rule(&d, true).await;
    let id = emit(&d).await;
    emit(&d).await;
    tick(&d, &d.scheduler()).await.unwrap();
    tick(&d, &d.scheduler()).await.unwrap();
    assert_eq!(rec.texts(), [format!("signal {id}")]);
    assert_eq!(
        d.services
            .schedules
            .get(&schedule.id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "done"
    );
}

#[tokio::test]
async fn resuming_ignores_events_while_paused() {
    let (d, _, rec) = harness().await;
    let schedule = rule(&d, false).await;
    let store = &d.services.schedules;
    store.set_state(&schedule.id, "paused").await.unwrap();
    emit(&d).await;
    store.set_state(&schedule.id, "active").await.unwrap();
    let id = emit(&d).await;
    tick(&d, &d.scheduler()).await.unwrap();
    assert_eq!(rec.texts(), [format!("signal {id}")]);
}

#[tokio::test]
async fn reopening_the_database_replays_only_unacknowledged_events() {
    let (d, clock, rec) = harness().await;
    rule(&d, false).await;
    let first = emit(&d).await;
    tick(&d, &d.scheduler()).await.unwrap();
    let next = emit(&d).await;
    let Harness {
        dir,
        cx,
        provider,
        ports,
        delivery,
    } = d;
    drop((cx, provider, ports, delivery));
    let reopened = Harness::open(dir, clock).await;
    reopened.set_messenger(rec.clone());
    reopened
        .services
        .publish_config("test", |cfg| {
            cfg.telegram.quiet_hours.clear();
            Ok(vec!["telegram.quiet_hours".into()])
        })
        .unwrap();
    tick(&reopened, &reopened.scheduler()).await.unwrap();
    tick(&reopened, &reopened.scheduler()).await.unwrap();
    assert_eq!(
        rec.texts(),
        [format!("signal {first}"), format!("signal {next}")]
    );
}

#[tokio::test]
async fn two_matching_events_queue_distinct_turns() {
    let (d, _, _) = harness().await;
    d.services
        .schedules
        .create(
            TriggerKind::Event,
            json!({"event":"sensor.ready"}),
            json!({"type":"prompt","prompt":"Résume le signal {{event_id}}"}),
            json!({}),
        )
        .await
        .unwrap();
    emit(&d).await;
    emit(&d).await;
    let report = tick(&d, &d.scheduler()).await.unwrap();
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(d.services.turns.pending_count().await.unwrap(), 2);
}

#[tokio::test]
async fn lagged_receiver_recovers_even_when_last_kind_is_unrelated() {
    let (d, _, rec) = harness().await;
    rule(&d, false).await;
    let (tx, mut rx) = tokio::sync::broadcast::channel(1);
    let id = emit(&d).await;
    for kind in ["other.first", "other.last"] {
        let ev = d
            .services
            .events
            .append(EventDraft::new(kind, json!({})))
            .await
            .unwrap();
        tx.send(ev).unwrap();
    }
    realtime::listen(&d, &d.scheduler(), &mut rx, Duration::from_millis(200)).await;
    assert_eq!(rec.texts(), [format!("signal {id}")]);
}
