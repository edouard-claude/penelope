//! SQLite is authoritative. Broadcast wakes the single scheduler, never a second consumer.
use super::*;
use penelope_kernel::event::Event;
use penelope_kernel::schedules::event_key;
use tokio::sync::broadcast::{Receiver, error::RecvError};
use tokio::time::{Instant, sleep_until};

const PAGE: u32 = 128;

pub(super) async fn dispatch(
    d: &Context,
    ports: &Ports,
    sched: &Schedule,
    window: std::ops::RangeInclusive<i64>,
    vars: &BTreeMap<String, String>,
    mut batch: Option<&mut Batch>,
) -> anyhow::Result<bool> {
    let s = &d.services;
    let key = event_key(&sched.id);
    let after = match s.kv_get(&key).await? {
        Some(raw) => raw.parse::<i64>()?,
        None => {
            // Existing rules inherit the old cursor before the first delivery attempt.
            s.kv_set(&key, &window.start().to_string()).await?;
            *window.start()
        }
    };
    let kind = sched.spec["event"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("événement absent"))?;
    let once = sched.spec["once"] == true;
    let page = s
        .events
        .matching(
            kind.into(),
            after,
            *window.end(),
            if once {
                1
            } else if vars.contains_key(quiet::HELD) {
                u32::MAX
            } else {
                PAGE
            },
        )
        .await?;
    let Some(last) = page.last() else {
        return Ok(false);
    };
    if quiet::merges(sched, vars) {
        event(d, ports, sched, &page, vars, batch).await?;
        s.kv_set(&key, &last.id.to_string()).await?;
    } else {
        for ev in &page {
            event(
                d,
                ports,
                sched,
                std::slice::from_ref(ev),
                vars,
                batch.as_deref_mut(),
            )
            .await?;
            s.kv_set(&key, &ev.id.to_string()).await?;
        }
    }
    Ok(true)
}

async fn pump(
    d: &Context,
    ports: &Ports,
    kinds: &std::collections::BTreeSet<String>,
    lagged: bool,
) -> anyhow::Result<()> {
    let s = &d.services;
    let mut report = TickReport::default();
    if penelope_app::vigilance::stopped(s).await {
        return Ok(());
    }
    let from = event_cursor(d).await?;
    let to = last_event_id(d).await?;
    let held = s.kv_get(quiet::PUSHED_FROM).await?.is_some();
    for sched in s.schedules.list().await? {
        if penelope_app::vigilance::schedule_stopped(s, &sched.target).await {
            continue;
        }
        if d.handle.is_shutting_down() {
            break;
        }
        if sched.kind != TriggerKind::Event
            || sched.state != "active"
            || sched.last_error.is_some()
            || quiet::holds(s, &sched)
            || (held && !sched.is_urgent())
        {
            continue;
        }
        let kind = sched.spec["event"].as_str().unwrap_or_default();
        // Scheduler output must not turn a self-referencing rule into a hot loop.
        if kind.starts_with("schedule.") || (!lagged && !kinds.contains(kind)) {
            continue;
        }
        let result = dispatch(d, ports, &sched, from..=to, &BTreeMap::new(), None).await;
        if !matches!(result, Ok(false)) {
            finish(d, ports, &sched, result, &mut report).await?;
        }
    }
    Ok(())
}

pub(super) async fn listen(
    d: &Context,
    ports: &Ports,
    live: &mut Receiver<Event>,
    duration: Duration,
) {
    let deadline = Instant::now() + duration;
    while !d.handle.is_shutting_down() && Instant::now() < deadline {
        let until = deadline.min(Instant::now() + Duration::from_millis(500));
        let first = tokio::select! {
            _ = sleep_until(until) => continue,
            next = live.recv() => next,
        };
        let mut kinds = std::collections::BTreeSet::new();
        let mut lagged = false;
        match first {
            Ok(ev) => {
                kinds.insert(ev.kind);
            }
            Err(RecvError::Lagged(_)) => lagged = true,
            Err(RecvError::Closed) => return,
        }
        // Coalesce bursts without extending the periodic deadline.
        sleep_until(deadline.min(Instant::now() + Duration::from_millis(50))).await;
        for _ in 0..2048 {
            match live.try_recv() {
                Ok(ev) => {
                    kinds.insert(ev.kind);
                }
                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => lagged = true,
                Err(_) => break,
            }
        }
        if let Err(error) = pump(d, ports, &kinds, lagged).await {
            tracing::warn!(%error,"réveil des règles événementielles");
        }
    }
}
