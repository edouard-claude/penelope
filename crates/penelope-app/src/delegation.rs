//! Admission des appels. Cette projection reste indépendante du contexte de conversation.
use serde::Deserialize;

#[derive(Deserialize)]
struct Parent {
    generation: String,
    state: String,
    deadline_ms: i64,
    budget_usd: f64,
    hold: Option<serde_json::Value>,
}

pub(crate) fn public_id(session_id: &str, generation: &str) -> Option<String> {
    if generation.is_empty() {
        return None;
    }
    let input = serde_json::to_vec(&(session_id, generation)).ok()?;
    Some(format!(
        "m_{}",
        penelope_kernel::canonical::sha256_hex(&input)
    ))
}

/// Réévaluer la génération avant chaque appel, y compris dans un enfant déjà lancé.
/// Le plafond est celui du pilote de mission, commun à toute la session.
pub async fn admit(
    store: &penelope_store::Store,
    budget: &penelope_kernel::budget::BudgetLedger,
    sid: &str,
    run: Option<&str>,
    now: i64,
) -> bool {
    admit_call(store, budget, sid, run, now, false).await
}

/// Après le refus d'un hook, le tour principal peut encore expliquer son arrêt.
/// Les outils et les enfants passent toujours par admit, sans cette exception.
pub async fn admit_call(
    store: &penelope_store::Store,
    budget: &penelope_kernel::budget::BudgetLedger,
    sid: &str,
    run: Option<&str>,
    now: i64,
    main_turn: bool,
) -> bool {
    let session = sid.to_owned();
    let run = run.map(str::to_owned);
    match store
        .read(move |c| authority(c, &session, run.as_deref(), now, main_turn))
        .await
    {
        Ok(Authority::Ordinary) => true,
        Ok(Authority::Mission(limit)) => budget
            .spent_session(sid)
            .await
            .is_ok_and(|spent| spent < limit),
        _ => false,
    }
}

pub enum Authority {
    Denied,
    Ordinary,
    Mission(f64),
}

/// La même décision est relue sous verrou au départ de chaque tentative.
pub fn authority(
    c: &penelope_store::rusqlite::Connection,
    session: &str,
    run: Option<&str>,
    now: i64,
    main_turn: bool,
) -> penelope_store::Result<Authority> {
    let parent = run.filter(|id| id.starts_with("m_"));
    let stopped:bool=c.query_row(
        "SELECT EXISTS(SELECT 1 FROM autonomy_stops) AND (?1 IN stopped_background OR (?2 AND ?1 IN stopped_sessions))",
        penelope_store::rusqlite::params![session,parent.is_some()], |r|r.get(0))?;
    if stopped {
        return Ok(Authority::Denied);
    }
    let Some(id) = parent else {
        return Ok(Authority::Ordinary);
    };
    let Some(raw) = penelope_store::kv_get(c, &format!("mission.{session}"))? else {
        return Ok(Authority::Denied);
    };
    let m: Parent = serde_json::from_str(&raw)?;
    Ok(
        if (m.state == "running" || (main_turn && m.state == "blocked"))
            && public_id(session, &m.generation).as_deref() == Some(id)
            && m.deadline_ms > now
            && m.hold.is_none()
            && m.budget_usd > 0.0
        {
            Authority::Mission(m.budget_usd)
        } else {
            Authority::Denied
        },
    )
}
