//! Avis facultatif vers la destination épinglée. Seul le numéro du groupe
//! quitte le profil. L'Inbox est consultable même sans canal configuré.
use super::*;
use crate::{
    helpers::owner_origin_of,
    ports::{DeliveryAttempt, Messenger},
};
use penelope_kernel::{
    EffectKind, EffectSpec, EffectState, Planned,
    risk::{PolicyDecision, RiskClass},
};
use std::time::Duration;

const TOOL: &str = "vigilance.notify";

fn eligible(c: &Connection, w: &Watch, batch: i64, t: &Moment) -> Result<bool> {
    if !available(c, &w.scope)?
        || !allowed(c, w)?
        || t.now >= w.spec.expires
        || t.quiet && !w.spec.urgent
    {
        return Ok(false);
    }
    let mut st = c.prepare_cached("SELECT proof FROM vigilance v JOIN watches w ON w.id=v.watch WHERE v.batch=?1 AND v.watch=?2 AND v.seen IS NULL AND v.until_ms>?3
 AND (w.state IN ('active','done') OR (w.state='paused' AND v.decision='outage' AND w.result='panne persistante'))")?;
    for row in st.query_map(params![batch, w.id, t.now], |r| r.get::<_, Option<i64>>(0))? {
        if attention::live(c, w, row?, t.now)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub async fn deliver(s: &Services, channel: &dyn Messenger) -> anyhow::Result<()> {
    let origin = owner_origin_of(s);
    if !origin.is_channel() {
        return Ok(());
    }
    // Parcours par clé stable, sans OFFSET sur une file qui change. Si quatre
    // pages sont bloquées, le prochain battement reprend après le dernier
    // candidat examiné. Une livraison ramène aux priorités les plus hautes.
    const CURSOR: &str = "vigilance.delivery.cursor";
    let start = s.store.read(|c| penelope_store::kv_get(c, CURSOR)).await?;
    let mut after = start
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or((4_i64, 0_i64));
    'pages: for _ in 0..4 {
        let t = Moment::get(s);
        let (groups, next) = s.store.read(move |c| page(c, &t, after)).await?;
        for (w, batch) in groups {
            if try_group(s, channel, &origin, w, batch).await? {
                after = (4, 0);
                break 'pages;
            }
        }
        let Some(next) = next else {
            after = (4, 0);
            break;
        };
        after = next;
    }
    if after != (4, 0) || start.is_some() {
        s.store
            .write(move |tx| {
                if after == (4, 0) {
                    tx.execute("DELETE FROM kv WHERE k=?", [CURSOR])?;
                } else {
                    penelope_store::kv_set(tx, CURSOR, &serde_json::to_string(&after)?)?;
                }
                Ok(())
            })
            .await?;
    }
    Ok(())
}

type Cursor = (i64, i64);
type Page = (Vec<(Watch, i64)>, Option<Cursor>);

fn page(c: &Connection, t: &Moment, after: Cursor) -> Result<Page> {
    let mut st = c.prepare_cached("SELECT DISTINCT v.watch,v.batch,json_extract(w.spec,'$.priority') AS priority
 FROM vigilance v JOIN watches w ON w.id=v.watch
 LEFT JOIN effects e ON e.tool='vigilance.notify' AND e.step_id='watch:'||v.batch
 WHERE v.batch IS NOT NULL AND v.seen IS NULL AND v.until_ms>?1 AND json_extract(w.spec,'$.notify_owner')
 AND (w.state IN ('active','done') OR (w.state='paused' AND v.decision='outage' AND w.result='panne persistante'))
 AND (?4 OR e.state='unknown')
 AND (priority<?2 OR (priority=?2 AND v.batch>?3))
 AND (e.id IS NULL OR e.state IN ('planned','unknown'))
 ORDER BY priority DESC,v.batch LIMIT 33")?;
    let mut rows = st.query(params![t.now, after.0, after.1, attention::room(c, t.now)?])?;
    let mut out = vec![];
    let mut last = None;
    for _ in 0..32 {
        let Some(r) = rows.next()? else {
            return Ok((out, None));
        };
        let batch = r.get(1)?;
        last = Some((r.get(2)?, batch));
        let w = load(c, r.get(0)?)?;
        if w.spec.destination == t.destination && eligible(c, &w, batch, t)? {
            out.push((w, batch));
        }
    }
    Ok((out, if rows.next()?.is_some() { last } else { None }))
}

async fn try_group(
    s: &Services,
    channel: &dyn Messenger,
    origin: &crate::bus::Origin,
    w: Watch,
    batch: i64,
) -> anyhow::Result<bool> {
    let target = origin.to_value();
    if w.spec.destination != target {
        return Ok(false);
    }
    let key = format!("watch:{batch}");
    let args = json!({"watch":w.id,"batch":batch,"target":target,"version":1});
    let spec = EffectSpec::new(EffectKind::Tool, TOOL, args.clone())
        .session(&w.sid)
        .step(&key);
    if let Some(e) = s.effects.find(&spec).await? {
        if e.state == EffectState::Unknown {
            let attempt = DeliveryAttempt {
                effect_id: e.id.clone(),
                number: e.attempts,
            };
            if let Ok(Ok(Some(proof))) = tokio::time::timeout(
                Duration::from_secs(2),
                channel.lookup_receipt(origin, &key, &attempt),
            )
            .await
                && crate::reminder::valid(&proof, &attempt)
            {
                s.effects
                    .confirm_attempt(&e.id, e.attempts, json!(proof))
                    .await?;
            }
            return Ok(false);
        }
        if e.state != EffectState::Planned {
            return Ok(false);
        }
    }
    let watch = w.id;
    let now = s.clock.now_ms();
    if s.store
        .read(move |c| Ok(pending(c, watch)? || !attention::room(c, now)?))
        .await?
    {
        return Ok(false);
    }
    let cfg = s.config.config();
    let policy = s
        .policies
        .evaluate(
            &cfg.mcp.policy,
            TOOL,
            None,
            &args,
            RiskClass::External,
            None,
            Some(&w.sid),
        )
        .await?;
    if policy.decision != PolicyDecision::Auto {
        return Ok(false);
    }
    let Planned::Fresh(id) = s.effects.plan(spec).await? else {
        return Ok(false);
    };
    let t = Moment::get(s);
    if owner_origin_of(s).to_value() != target {
        return Ok(false);
    }
    let Ok(sent) = s
        .effects
        .prepare(&id)
        .dispatch_if(move |tx| {
            let fresh = load(tx, watch)?;
            Ok(fresh.revision == w.revision
                && eligible(tx, &fresh, batch, &t)?
                && !pending(tx, watch)?
                && attention::room(tx, t.now)?)
        })
        .await
    else {
        return Ok(false);
    };
    let attempt = DeliveryAttempt {
        effect_id: id.clone(),
        number: sent.number(),
    };
    let text = format!("Veille #{watch} · changement à vérifier dans l’Inbox, groupe #{batch}.");
    match tokio::time::timeout(
        Duration::from_secs(5),
        channel.send_attempt(origin, &key, &text, &attempt),
    )
    .await
    {
        Ok(Ok(proof)) if crate::reminder::valid(&proof, &attempt) => {
            s.effects
                .confirm_attempt(&id, attempt.number, json!(proof))
                .await?;
        }
        _ => {
            sent.uncertain("avis sans reçu vérifiable".into()).await?;
        }
    }
    Ok(true)
}
fn pending(c: &Connection, watch: i64) -> Result<bool> {
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM effects WHERE tool=? AND state IN ('unknown','dispatching') AND json_extract(request,'$.watch')=?)", params![TOOL, watch], |r| r.get(0))?)
}
