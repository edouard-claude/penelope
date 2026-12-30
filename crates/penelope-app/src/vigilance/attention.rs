use super::*;

const LIMIT: &str = "vigilance.notifications_per_day";

pub(super) fn set_limit(tx: &Transaction, limit: i64) -> Result<()> {
    require(
        (0..=1000).contains(&limit),
        "plafond attendu entre 0 et 1000",
    )?;
    penelope_store::kv_set(tx, LIMIT, &limit.to_string())
}

// Le registre des effets fait foi, y compris après oubli d'une preuve ou
// perte du reçu. Une intention simplement planifiée ne coûte rien.
pub(super) fn budget(c: &Connection, now: i64) -> Result<(i64, i64)> {
    let limit = match penelope_store::kv_get(c, LIMIT)? {
        None => 8,
        Some(raw) => raw
            .parse()
            .map_err(|_| StoreError::other("plafond illisible"))?,
    };
    let used = c.query_row(
        "SELECT count(*) FROM effects WHERE tool='vigilance.notify' AND dispatched_ms>?",
        [now - DAY],
        |r| r.get(0),
    )?;
    Ok((used, limit))
}

pub(super) fn room(c: &Connection, now: i64) -> Result<bool> {
    let (used, limit) = budget(c, now)?;
    Ok(used < limit)
}

pub(super) struct Decision {
    pub kind: &'static str,
    pub reason: &'static str,
    pub relevant: bool,
}

pub(super) fn decide(s: &Spec, delta: Change, o: &Sample, _t: &Moment) -> Decision {
    use Change::*;
    let reason = match delta {
        First => "référence établie",
        Same => "identique",
        Noise => "hors critère",
        Relevant => "modification pertinente",
        Deleted => "suppression signalée",
        Stale => "observation périmée",
        Conflict => "versions contradictoires",
        Correction => "correction",
        Recovery => "retour à la normale",
    };
    let relevant = !matches!(delta, First | Same | Noise | Stale);
    let kind = if !relevant {
        "ignore"
    } else if s.level <= 1 {
        "remember"
    } else if o.shielded || o.confidence < 50 || delta == Conflict {
        "confirm"
    } else if s.level == 4 && delta == Relevant {
        "receive"
    } else if s.level == 3 {
        "prepare"
    } else {
        "notify"
    };
    Decision {
        kind,
        reason,
        relevant,
    }
}
pub(super) fn record(
    tx: &Transaction,
    w: &Watch,
    proof: Option<i64>,
    previous: Option<i64>,
    d: &Decision,
    t: &Moment,
) -> Result<()> {
    let until = t.now.saturating_add(w.spec.ttl_ms).min(w.spec.expires);
    tx.execute(
        "INSERT OR IGNORE INTO vigilance(watch,proof,previous,decision,reason,at_ms,visible,until_ms)
 VALUES(?,?,?,?,?,?,?,?)",
        params![w.id, proof, previous, d.kind, d.reason, t.now, t.now, until],
    )?;
    Ok(())
}

pub(super) fn outage(tx: &Transaction, w: &Watch, t: &Moment) -> Result<()> {
    record(
        tx,
        w,
        None,
        None,
        &Decision {
            kind: "outage",
            reason: "source indisponible, état inconnu",
            relevant: true,
        },
        t,
    )
}

pub(super) fn live(c: &Connection, w: &Watch, proof: Option<i64>, now: i64) -> Result<bool> {
    if let Some(anchor) = w.spec.anchor
        && !valid(c, &w.scope, anchor, now)?
    {
        return Ok(false);
    }
    if let Some(id) = proof {
        return valid(c, &w.scope, id, now);
    }
    Ok(true)
}

/// Une seule projection par groupe. Les preuves restent séparées, même
/// lorsque deux messages différents ont exactement le même contenu.
pub(super) fn publish(tx: &Transaction, w: &Watch, t: &Moment) -> Result<()> {
    if t.quiet && !w.spec.urgent
        || !available(tx, &w.scope)?
        || !allowed(tx, w)?
        || w.spec.level < 2
        || t.now >= w.spec.expires
    {
        return Ok(());
    }
    let (count, last): (i64, Option<i64>) = tx.query_row(
        "SELECT count(DISTINCT batch),max(visible) FROM vigilance
 WHERE watch=? AND batch IS NOT NULL AND visible>?",
        params![w.id, t.now - DAY],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if count >= w.spec.per_day || last.is_some_and(|v| v > t.now - 60_000) {
        return Ok(());
    }
    let mut st = tx.prepare_cached(
        "SELECT id,proof FROM vigilance WHERE watch=?1 AND visible<=?2 AND until_ms>?2
 AND seen IS NULL AND batch IS NULL AND decision<>'remember' ORDER BY id LIMIT 128",
    )?;
    // Pendant une attente de quota, regrouper les changements de la même
    // veille tant que le groupe n'a jamais été émis.
    let mut batch: Option<i64> = if w.spec.notify_owner {
        tx.query_row(
            "SELECT min(batch) FROM vigilance v WHERE watch=? AND seen IS NULL
            AND until_ms>? AND batch IS NOT NULL AND NOT EXISTS
            (SELECT 1 FROM effects WHERE tool='vigilance.notify' AND step_id='watch:'||v.batch
             AND (state<>'planned' OR attempts>0))",
            params![w.id, t.now],
            |r| r.get(0),
        )?
    } else {
        None
    };
    for item in st.query_map(params![w.id, t.now], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
    })? {
        let (id, proof) = item?;
        if !live(tx, w, proof, t.now)? {
            tx.execute("DELETE FROM vigilance WHERE id=?", [id])?;
            continue;
        }
        let duplicate = if let Some(p) = proof {
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM vigilance WHERE proof=? AND batch IS NOT NULL)",
                [p],
                |r| r.get(0),
            )?
        } else {
            false
        };
        if duplicate {
            tx.execute(
                "UPDATE vigilance SET decision='remember',reason='déjà signalé' WHERE id=?",
                [id],
            )?;
        } else {
            tx.execute(
                "UPDATE vigilance SET batch=?,visible=? WHERE id=?",
                params![*batch.get_or_insert(id), t.now, id],
            )?;
        }
    }
    Ok(())
}

pub(super) async fn release(s: &Services) -> Result<()> {
    let t = Moment::get(s);
    const READY: &str = "SELECT DISTINCT w.id FROM watches w JOIN vigilance v ON w.id=v.watch WHERE
        (w.state IN ('active','done') OR (w.state='paused' AND v.decision='outage' AND w.result='panne persistante'))
        AND v.batch IS NULL AND v.seen IS NULL AND v.visible<=?1 AND v.until_ms>?1 AND v.decision<>'remember'
        AND NOT EXISTS(SELECT 1 FROM autonomy_stops WHERE scope IN ('*','watches',w.scope))
        AND (?2=0 OR json_extract(w.spec,'$.urgent'))
        AND NOT EXISTS(SELECT 1 FROM vigilance a WHERE a.watch=w.id AND a.batch IS NOT NULL AND a.visible>?3)
        AND (SELECT count(DISTINCT a.batch) FROM vigilance a WHERE a.watch=w.id AND a.batch IS NOT NULL AND a.visible>?4)
            < json_extract(w.spec,'$.per_day')
        ORDER BY json_extract(w.spec,'$.priority') DESC,w.id LIMIT 64";
    s.store
        .write(move |tx| {
            let mut st = tx.prepare_cached(READY)?;
            let ids = st
                .query_map(params![t.now, t.quiet, t.now - 60_000, t.now - DAY], |r| {
                    r.get::<_, i64>(0)
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for id in ids {
                publish(tx, &load(tx, id)?, &t)?
            }
            Ok(())
        })
        .await
}
