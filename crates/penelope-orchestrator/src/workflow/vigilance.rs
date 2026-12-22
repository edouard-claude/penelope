//! Surveillance des seuls workflows inscrits, sur leur définition figée.
use super::*;
use penelope_workflow::runs::work_ms;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stats {
    samples: usize,
    median_ms: Option<u64>,
    alert_after_ms: u64,
}

fn threshold(floor: u64, mut times: Vec<u64>) -> Stats {
    times.sort_unstable();
    let n = times.len();
    let median_ms = (n >= 3).then(|| times[n / 2].midpoint(times[(n - 1) / 2]));
    Stats {
        samples: n,
        median_ms,
        alert_after_ms: floor.max(median_ms.unwrap_or_default().saturating_mul(2)),
    }
}

pub(super) async fn stats(s: &Services, run: &Run) -> anyhow::Result<Option<Stats>> {
    let Some(def) = run
        .definition
        .as_ref()
        .filter(|d| d.contains("\"watchAfterMs\""))
    else {
        return Ok(None);
    };
    let Some(floor) = Workflow::from_json(def)
        .map_err(anyhow::Error::msg)?
        .settings
        .watch_after_ms
        .filter(|n| *n > 0)
    else {
        return Ok(None);
    };
    let id = run.workflow_id.clone();
    let def = def.clone();
    let times = s.store.read(move |db| {
        let mut st = db.prepare("SELECT MAX(0,ROUND((julianday(finished_at)-julianday(started_at))*86400000)-held_ms)
            FROM workflow_runs WHERE workflow_id=?1 AND definition=?2 AND state='done'
            AND parent_run IS NULL AND julianday(finished_at)>=julianday(started_at)
            ORDER BY finished_at DESC LIMIT 15")?;
        let rows = st.query_map([id, def], |r| r.get::<_, f64>(0).map(|v| v as u64))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }).await?;
    Ok(Some(threshold(floor, times)))
}

pub(crate) async fn check(
    s: &Services,
    slot: &Slot<dyn penelope_executor::executor::Messenger>,
) -> anyhow::Result<()> {
    let Some(m) = slot.get() else { return Ok(()) };
    if penelope_app::quiet::is_quiet(s) {
        return Ok(());
    }
    let ids = s
        .store
        .read(|db| {
            let mut st = db.prepare(
                "SELECT id FROM workflow_runs WHERE parent_run IS NULL AND state='running'
            AND instr(definition,'\"watchAfterMs\"')>0
            AND NOT EXISTS (SELECT 1 FROM kv WHERE k='wf.alert.'||workflow_runs.id AND v='sent')",
            )?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await?;
    for id in ids {
        let Some(run) = s.runs.get(&id).await? else {
            continue;
        };
        let Some(stats) = stats(s, &run).await? else {
            continue;
        };
        let now = s.clock.now_ms();
        let elapsed = work_ms(&run, now) as u64;
        if elapsed < stats.alert_after_ms || run.state != RunState::Running {
            continue;
        }
        let origin = origin_of(s, &id).await;
        let key = format!("wf.alert.{id}");
        let k = key.clone();
        let visit = run.visit();
        // Un bail court autorise la reprise après une coupure pendant l'envoi.
        let claimed = s
            .store
            .write(move |tx| {
                visit.ensure_active(tx)?;
                if penelope_store::kv_get(tx, &k)?
                    .is_some_and(|v| v == "sent" || v.parse::<i64>().is_ok_and(|t| t > now))
                {
                    return Ok(false);
                }
                penelope_store::kv_set(tx, &k, &now.saturating_add(60000).to_string())?;
                Ok(true)
            })
            .await?;
        if !claimed {
            continue;
        }
        let message = format!(
            "Le workflow {} tourne depuis {} s (seuil {} s). Étape en cours : {}. Run {id}.",
            run.workflow_id,
            elapsed / 1000,
            stats.alert_after_ms / 1000,
            run.current_step.as_deref().unwrap_or("?")
        );
        match m.send_text(&origin, &message).await {
            Ok(_) => s.kv_set(&key, "sent").await?,
            Err(error) => tracing::warn!(%error,%id,"alerte différée"),
        }
    }
    Ok(())
}

#[test]
fn learns_only_after_three_and_respects_the_floor() {
    assert_eq!(threshold(50, vec![120, 130]).alert_after_ms, 50);
    assert_eq!(threshold(50, vec![120, 130, 10000]).alert_after_ms, 260);
    assert_eq!(
        threshold(500, vec![120, 130, 10000, 140]).alert_after_ms,
        500
    );
}
