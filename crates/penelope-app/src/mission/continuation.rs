//! La clôture réserve la session jusqu'au commit de la décision (#503).
//! Une vérification commencée peut avoir produit des effets hors de SQLite.
//! Son résultat perdu exige un avis humain, jamais une deuxième exécution.
use super::*;
use penelope_kernel::turn::{Closure, Turn};
use penelope_store::{kv_get, kv_set, rusqlite::Transaction};

#[derive(Serialize, Deserialize)]
struct Receipt {
    source: String,
    generation: String,
    turns: u32,
    outcome: TurnOutcome,
    checking: bool,
}

pub(super) fn slot(sid: &str) -> String {
    format!("turn.followup.{sid}")
}

fn current(tx: &Transaction<'_>, sid: &str) -> penelope_store::Result<Option<Mission>> {
    Ok(kv_get(tx, &key(sid))?
        .map(|raw| serde_json::from_str(&raw))
        .transpose()?)
}

/// Associe la génération observée avant le tour à son issue, sous le bail.
pub async fn close(
    s: &Services,
    turn: &Turn,
    outcome: &TurnOutcome,
    generation: Option<String>,
) -> penelope_kernel::error::Result<()> {
    let closure = match outcome {
        TurnOutcome::CallLimit { error } | TurnOutcome::Failed { error } => {
            Closure::Failed(error.clone())
        }
        TurnOutcome::Cancelled => Closure::Cancelled,
        _ => Closure::Done,
    };
    let sid = turn.session_id.clone();
    let source = turn.id.to_string();
    if generation.is_none() {
        return s.turns.finish_linked(turn, closure, |_| Ok(())).await;
    }
    let outcome = outcome.clone();
    s.turns
        .finish_linked(turn, closure, move |tx| {
            if let Some(generation) = generation
                && let Some(m) = current(tx, &sid)?
                && m.generation == generation
                && m.state == State::Running
                && !matches!(outcome, TurnOutcome::AwaitingApproval { .. })
            {
                let receipt = Receipt {
                    source,
                    generation,
                    turns: m.turns,
                    outcome,
                    checking: false,
                };
                kv_set(tx, &slot(&sid), &serde_json::to_string(&receipt)?)?;
            }
            Ok(())
        })
        .await
}

/// Seule la vérification externe exige une réservation avant la décision.
/// Les décisions sans effet peuvent concourir, un seul commit consomme le reçu.
pub async fn drive(s: &Services, ports: &dyn MissionPorts, sid: &str) -> anyhow::Result<()> {
    run(s, ports, sid, false).await
}

/// Un seul nouvel essai. Après vérification, seule la mise en attente
/// peut être retentée, par le détenteur de la réservation exacte.
pub async fn settle(s: &Services, ports: &dyn MissionPorts, sid: &str) -> anyhow::Result<()> {
    run(s, ports, sid, true).await
}

async fn run(s: &Services, ports: &dyn MissionPorts, sid: &str, retry: bool) -> anyhow::Result<()> {
    let mut first = true;
    loop {
        let work = match reserve(s, sid).await {
            Ok(Some(work)) => work,
            Ok(None) => return Ok(()),
            Err(error) if first && retry => {
                tracing::warn!(%error,session=sid,"réservation de la suite impossible");
                first = false;
                continue;
            }
            Err(error) => return Err(error),
        };
        let (m, r, raw, signal) = work;
        if first && !r.checking {
            let result = apply(s, ports, m, &r.outcome, r.source, raw, signal).await;
            if retry && let Err(error) = &result {
                tracing::warn!(%error,session=sid,"échec de la suite de mission");
                first = false;
                continue;
            }
            return result;
        }
        let Err(error) = apply(s, ports, m, &r.outcome, r.source, raw.clone(), signal).await else {
            return Ok(());
        };
        if retry && first {
            tracing::warn!(%error,session=sid,"résultat de vérification non publié");
            if let Err(pause) =
                pause_failed(s, ports, sid, r.generation.clone(), r.turns, raw.clone()).await
            {
                tracing::warn!(%pause,session=sid,"nouvel essai de mise en attente");
                return pause_failed(s, ports, sid, r.generation, r.turns, raw).await;
            }
            return Ok(());
        }
        pause_failed(s, ports, sid, r.generation, r.turns, raw).await?;
        return Err(error);
    }
}

async fn reserve(
    s: &Services,
    sid: &str,
) -> anyhow::Result<Option<(Mission, Receipt, String, Signal)>> {
    let session = sid.to_owned();
    let work = s
        .store
        .write(move |tx| {
            let k = slot(&session);
            let Some(mut raw) = kv_get(tx, &k)? else {
                return Ok(None);
            };
            let mut r: Receipt = serde_json::from_str(&raw)?;
            let Some(m) = current(tx, &session)?.filter(|m| {
                m.generation == r.generation && m.turns == r.turns && m.state == State::Running
            }) else {
                tx.execute("DELETE FROM kv WHERE k=?1", [k])?;
                return Ok(None);
            };
            if r.checking {
                return Ok(None);
            }
            let signal = Signal::read(&r.outcome);
            if m.check.is_some() && signal == Signal::Done {
                r.checking = true;
                raw = serde_json::to_string(&r)?;
                kv_set(tx, &k, &raw)?;
            }
            Ok(Some((m, r, raw, signal)))
        })
        .await?;
    Ok(work)
}

pub(super) async fn pause_failed(
    s: &Services,
    ports: &dyn MissionPorts,
    sid: &str,
    generation: String,
    turns: u32,
    raw: String,
) -> anyhow::Result<()> {
    let session = sid.to_owned();
    let waiting = s
        .store
        .write(move |tx| {
            let Some(mut m) = current(tx, &session)?.filter(|m| {
                m.state == State::Running && m.generation == generation && m.turns == turns
            }) else {
                return Ok(None);
            };
            if !isolate(tx, &slot(&session), &raw)? {
                return Ok(None);
            }
            suspend(&mut m);
            kv_set(tx, &key(&session), &serde_json::to_string(&m)?)?;
            Ok(Some(m))
        })
        .await?;
    if let Some(m) = waiting {
        ports.notify(&m.origin(), &m.note).await;
    }
    Ok(())
}

// Le déplacement conserve la valeur brute et libère la clé en une écriture.
// La comparaison protège un reçu plus récent, même pour la même session.
fn isolate(tx: &Transaction<'_>, k: &str, raw: &str) -> penelope_store::Result<bool> {
    Ok(tx.execute(
        "UPDATE kv SET k='quarantine.' || hex(randomblob(16)) || '.' || k WHERE k=?1 AND v=?2",
        [k, raw],
    )? == 1)
}

fn suspend(m: &mut Mission) {
    m.state = State::Waiting;
    m.hold = None;
    m.note =
        "Mission en attente. Suite incertaine, vérifier le dernier résultat avant de relancer."
            .into();
}

fn consume(tx: &Transaction<'_>, sid: &str, raw: String) -> penelope_store::Result<bool> {
    Ok(tx.execute("DELETE FROM kv WHERE k=?1 AND v=?2", [slot(sid), raw])? == 1)
}

async fn apply(
    s: &Services,
    ports: &dyn MissionPorts,
    mut m: Mission,
    outcome: &TurnOutcome,
    source: String,
    raw: String,
    signal: Signal,
) -> anyhow::Result<()> {
    let previous = m.turns;
    let next = match decide_with(s, &mut m, outcome, signal).await {
        // Un reçu ignoré ne doit pas réserver la session indéfiniment.
        // Ne retirer que la version lue, sans publier le compteur de decide.
        Next::Ignore => {
            s.store
                .write(move |tx| consume(tx, &m.session_id, raw))
                .await?;
            return Ok(());
        }
        Next::Continue(text) => {
            m.note = text
                .lines()
                .next()
                .unwrap_or_default()
                .trim_start_matches("[mission] ")
                .to_string();
            ports.compact(&m.session_id).await;
            let dedup = format!(
                "mission:{}:{}:{}:{source}",
                m.session_id, m.turns, m.generation
            );
            let payload = with_relay(s, &m, text.clone());
            Some((text, payload, dedup))
        }
        Next::Finish(state, report) => {
            m.state = state;
            m.note = report;
            None
        }
    };
    let queue = s.turns.clone();
    let result = s
        .store
        .write(move |tx| {
            let sid = &m.session_id;
            if !consume(tx, sid, raw)? {
                return Ok(None);
            }
            let Some(stored) = current(tx, sid)?.filter(|v| {
                v.generation == m.generation && v.turns == previous && v.state == State::Running
            }) else {
                return Ok(None);
            };
            m.hold = None;
            let mut queued = None;
            if let Some((text, payload, dedup)) = next {
                if let Some(mut hold) = stored.hold {
                    hold.next = Some(text);
                    m.note = format!("en attente : {}", hold.why);
                    m.state = State::Waiting;
                    m.hold = Some(hold);
                } else {
                    if queue
                        .message_in(tx, sid, &payload, m.origin.clone(), dedup.clone())?
                        .is_none()
                    {
                        return Err(penelope_store::StoreError::Other(
                            "suite déjà en file".into(),
                        ));
                    }
                    queued = Some((payload, dedup));
                }
            }
            kv_set(tx, &key(sid), &serde_json::to_string(&m)?)?;
            Ok(Some((m, queued)))
        })
        .await?;
    if let Some((m, queued)) = result {
        if let Some((text, dedup)) = queued {
            ports.queued(&text, dedup);
        } else if let Some(h) = &m.hold {
            event(s, &m, "mission.held").await;
            let notice = format!(
                "⏸️ Mission en attente ({}) après {} tours : elle repart à la reprise de son run.",
                h.why, m.turns
            );
            ports.notify(&m.origin(), &notice).await;
        } else {
            finished(s, &m).await;
            ports.notify(&m.origin(), &m.note).await;
        }
    }
    Ok(())
}

/// Avant le démarrage des runners, isoler les cas ambigus hérités de 1.0.139.
pub async fn recover(s: &Services, ports: &dyn MissionPorts) -> anyhow::Result<()> {
    let pending = s.store.write(reconcile).await?;
    for sid in pending {
        if let Err(error) = settle(s, ports, &sid).await {
            if s.kv_get(&slot(&sid)).await?.is_some() {
                return Err(error);
            }
            tracing::warn!(%error,session=sid,"suite isolée au démarrage");
        }
    }
    Ok(())
}

fn reconcile(tx: &Transaction<'_>) -> penelope_store::Result<Vec<String>> {
    let missions = tx
        .prepare("SELECT k, v FROM kv WHERE k GLOB 'mission.*'")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut ready = Vec::new();
    for (k, value) in missions {
        let sid = &k["mission.".len()..];
        let raw = kv_get(tx, &slot(sid))?;
        let mut m: Mission = match serde_json::from_str(&value) {
            Ok(m) => m,
            Err(error) => {
                tracing::error!(session=sid, %error, "mission illisible isolée");
                isolate(tx, &k, &value)?;
                if let Some(v) = raw {
                    isolate(tx, &slot(sid), &v)?;
                }
                continue;
            }
        };
        let mut uncertain = false;
        let receipt = match raw {
            Some(value) => match serde_json::from_str::<Receipt>(&value) {
                Ok(r) => Some(r),
                Err(error) => {
                    tracing::error!(session=sid,%error,"reçu illisible isolé");
                    isolate(tx, &slot(sid), &value)?;
                    uncertain = true;
                    None
                }
            },
            None => None,
        };
        if let Some(r) = receipt {
            uncertain = r.generation == m.generation && r.checking;
            if r.generation == m.generation
                && r.turns == m.turns
                && m.state == State::Running
                && !r.checking
            {
                ready.push(sid.to_string());
                continue;
            }
            tx.execute("DELETE FROM kv WHERE k=?1", [slot(sid)])?;
        }
        if m.state != State::Running {
            continue;
        }
        let active: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM turn_queue
                         WHERE session_id=?1 AND state IN ('pending','leased'))
               OR EXISTS(SELECT 1 FROM approval_requests
                         WHERE session_id=?1 AND state='pending')",
            [sid],
            |r| r.get(0),
        )?;
        if !active || uncertain {
            m.state = State::Waiting;
            if uncertain {
                m.hold = None;
            }
            m.note="Suite incertaine après interruption. Vérifier le dernier résultat avant de relancer la mission.".into();
            kv_set(tx, &k, &serde_json::to_string(&m)?)?;
        }
    }
    Ok(ready)
}

#[cfg(test)]
pub(super) async fn after_turn(
    s: &Services,
    ports: &dyn MissionPorts,
    sid: &str,
    outcome: &TurnOutcome,
) {
    let Some(m) = load(s, sid).await else { return };
    let r = Receipt {
        source: penelope_kernel::ids::TurnId::new().to_string(),
        generation: m.generation,
        turns: m.turns,
        outcome: outcome.clone(),
        checking: false,
    };
    s.kv_set(&slot(sid), &serde_json::to_string(&r).unwrap())
        .await
        .unwrap();
    drive(s, ports, sid).await.unwrap();
}
