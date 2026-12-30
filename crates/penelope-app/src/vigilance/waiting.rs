//! La seule délégation automatique de cette projection est de constater
//! la réception d'une référence précise. Aucun texte tiers ne devient un tour.
use super::*;
use crate::{
    bus::Origin,
    mission::{self, Hold, Mission, State},
};
use penelope_kernel::ids::Ulid;

pub(super) fn start(tx: &Transaction, w: &Watch, now: i64) -> Result<()> {
    require(
        available(tx, &w.scope)?
            && !mission::current(tx, &w.sid)?.is_some_and(|m| m.live())
            && !tx.query_row("SELECT EXISTS(SELECT 1 FROM turn_queue WHERE session_id=? AND state IN ('pending','leased'))", [&w.sid], |r| r.get::<_, bool>(0))?,
        "mission ou tour actif, ou autonomie suspendue",
    )?;
    let generation = Ulid::new().to_string();
    let mut m = Mission::running(
        &w.sid,
        generation.clone(),
        format!("Vérifier la réception pour la veille #{}", w.id),
        &Origin::Internal {
            source: "veille".into(),
        },
        now,
        w.spec.expires,
    );
    m.state = State::Waiting;
    m.note = "En attente de la référence autorisée".into();
    m.hold = Some(Hold {
        by: format!("watch:{}", w.id),
        at_ms: now,
        why: m.note.clone(),
        next: None,
    });
    mission::save_in(tx, &m)?;
    tx.execute(
        "UPDATE watches SET mission=? WHERE id=?",
        params![generation, w.id],
    )?;
    Ok(())
}
fn bound(w: &Watch, m: &Mission) -> bool {
    m.parked()
        && Some(&m.generation) == w.mission.as_ref()
        && m.hold
            .as_ref()
            .is_some_and(|h| h.by == format!("watch:{}", w.id))
}
pub(super) fn active(c: &Connection, w: &Watch) -> Result<bool> {
    Ok(mission::current(c, &w.sid)?.is_some_and(|m| bound(w, &m)))
}
pub(super) fn cancel(tx: &Transaction, w: &Watch) -> Result<()> {
    if w.mission.is_some()
        && let Some(mut m) = mission::current(tx, &w.sid)?
        && bound(w, &m)
    {
        m.hold = None;
        m.state = State::Stopped;
        m.note = "Délégation retirée".into();
        mission::save_in(tx, &m)?;
    }
    Ok(())
}
pub(super) fn complete(tx: &Transaction, w: &Watch, o: &Sample, now: i64) -> Result<bool> {
    let Some(mut m) = mission::current(tx, &w.sid)? else {
        return Ok(false);
    };
    if !bound(w, &m)
        || m.deadline_ms <= now
        || o.shielded
        || !valid(tx, &w.scope, o.id, now)?
        || !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND closed_at IS NULL)
 AND NOT EXISTS(SELECT 1 FROM effects WHERE session_id=? AND state IN ('dispatching','unknown'))",
            params![w.sid, w.sid],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok(false);
    }
    m.state = State::Done;
    m.hold = None;
    m.note = format!(
        "Réception constatée, preuve locale #{}. Contenu non validé.",
        o.id
    );
    mission::save_in(tx, &m)?;
    Ok(true)
}
