//! Projection des missions à échéance. Le curseur de la table schedules,
//! la mission et ses événements sont écrits sous le même BEGIN IMMEDIATE.
//! Les missions restent adressables par échéance après déplacement du curseur.
use super::{Mission, Origin, State, current, key, save_in};
use penelope_kernel::cron::Cron;
use penelope_kernel::time::{InstantExt, NaiveTime, Timestamp, Tz, parse};
use penelope_kernel::{EventDraft, EventLog};
use penelope_store::rusqlite::{Transaction, params};
use penelope_store::{
    Result, StoreError,
    schedules::{self, ScheduleRow},
};
use serde_json::{Value, json};

pub struct Daily {
    pub(crate) at: NaiveTime,
    pub(crate) timezone: Tz,
    pub(crate) text: String,
}

impl Daily {
    pub fn new(at: NaiveTime, timezone: Tz, text: String) -> Self {
        Self { at, timezone, text }
    }
}

pub(super) fn owns(m: &Mission) -> bool {
    m.session_id.starts_with("reminder:") && m.generation == m.session_id
}

fn definition(daily: Daily) -> (Value, Value) {
    let at = daily.at;
    let spec = json!({
        "expr": format!("{} {} * * *", at.minute(), at.hour()),
        "tz": daily.timezone.name(), "second": at.second(),
    });
    let target = json!({"type": "notify", "origin": Origin::Cli, "template": daily.text});
    (spec, target)
}

fn policy() -> Value {
    json!({"revision": 1, "catch_up": "latest", "max_deliveries": 1})
}

fn authorized(
    row: Option<&ScheduleRow>,
    daily: Option<Daily>,
    policy: &Value,
) -> Result<(Value, Value)> {
    let requested = daily.map(definition);
    let Some(row) = row else {
        return requested.ok_or_else(|| StoreError::other("rappel inconnu"));
    };
    let spec: Value = serde_json::from_str(&row.spec)?;
    let target: Value = serde_json::from_str(&row.target)?;
    if row.kind != "cron"
        || row.state != "local"
        || &serde_json::from_str::<Value>(&row.dedup)? != policy
        || target["type"] != "notify"
        || target["origin"] != Origin::Cli.to_value()
        || requested.is_some_and(|(s, t)| s != spec || t != target)
    {
        return Err(StoreError::other("rappel déjà défini autrement"));
    }
    Ok((spec, target))
}

fn stopped(tx: &Transaction<'_>) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM autonomy_stops WHERE scope='*')",
        [],
        |r| r.get(0),
    )?)
}

pub(crate) async fn admit(
    log: &EventLog,
    id: String,
    daily: Option<Daily>,
    now: Timestamp,
) -> penelope_kernel::Result<(i64, Option<Mission>, Vec<Mission>)> {
    log.commit_with_events(move |tx| {
        if stopped(tx)? {return Err(StoreError::other("autonomie suspendue"))}
        let name = format!("reminder:{id}");
        let mut events = Vec::new();
        let policy = policy();
        let row = schedules::get(tx, &name, ScheduleRow::read)?;
        let (spec, target) = authorized(row.as_ref(), daily, &policy)?;
        let invalid = || StoreError::other("calendrier du rappel invalide");
        let text = target["template"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(invalid)?;
        let tz: Tz = spec["tz"]
            .as_str()
            .ok_or_else(invalid)?
            .parse()
            .map_err(StoreError::other)?;
        let cron =
            Cron::parse(spec["expr"].as_str().ok_or_else(invalid)?).map_err(|_| invalid())?;
        let second = serde_json::from_value(spec["second"].clone())?;
        let following = |after| cron.next_exact_after(after, tz, second).ok_or_else(invalid);
        let (mut due, mut next) = if let Some(row) = row {
            let due = row
                .last_run
                .as_deref()
                .map(parse)
                .transpose()
                .map_err(|_| invalid())?;
            let next = parse(&row.next_run.ok_or_else(invalid)?).map_err(|_| invalid())?;
            (due, next)
        } else {
            let before = now.as_second().checked_sub(1).ok_or_else(invalid)?;
            let next = following(Timestamp::new(before, 0).map_err(|_| invalid())?)?;
            // Le moteur V1 ne prend que les lignes actives. Un rappel local
            // ne doit jamais pouvoir partir aussi par son canal par défaut.
            ScheduleRow {
                id: name.clone(),
                kind: "cron".into(),
                spec: spec.to_string(),
                target: target.to_string(),
                dedup: policy.to_string(),
                state: "local".into(),
                last_run: None,
                next_run: Some(next.iso_millis()),
            }
            .insert(tx, &now.iso_millis())?;
            events.push(EventDraft::new("reminder.created", json!({
                "v": 1, "id": id, "revision": 1, "updated_at": now.iso_millis(), "schedule": spec, "next_ms": next.as_millisecond(),
                "target": target, "catch_up": "latest", "max_deliveries": 1
            })));
            (None, next)
        };
        // Même sous silence, la nouvelle échéance remplace la précédente.
        // Seule la livraison est différée.
        let opened = next <= now;
        while next <= now {
            let at = next;
            due = Some(at);
            next = following(at)?;
            if next <= now {
                events.push(EventDraft::new(
                    "reminder.missed",
                    json!({"v": 1, "id": id, "due_ms": at.as_millisecond()}),
                ));
            }
        }
        let next_ms = next.as_millisecond();
        let Some(at) = due else {
            return Ok(((next_ms, None, Vec::new()), events));
        };
        let due_ms = at.as_millisecond();
        let session = format!("{name}:{due_ms}");
        let stored = current(tx, &session)?;
        let mission = if opened {
            if stored.is_some() {
                return Err(StoreError::other("clé de mission déjà occupée"));
            }
            let m = Mission::running(
                &session,
                session.clone(),
                text.to_owned(),
                &Origin::Cli,
                due_ms,
                next_ms,
            );
            save_in(tx, &m)?;
            schedules::mark_run(
                tx,
                &name,
                &at.iso_millis(),
                Some(&next.iso_millis()),
                None,
                &now.iso_millis(),
            )?;
            let payload = json!({
                "v": 1, "id": id, "revision": 1, "updated_at": now.iso_millis(), "due_ms": due_ms, "timezone": tz.name(),
                "mission": m, "schedule": spec, "next_ms": next_ms
            });
            events.push(EventDraft::new("reminder.occurrence", payload).session(&session));
            m
        } else {
            stored.ok_or_else(|| StoreError::other("mission du rappel absente"))?
        };
        validate(&mission, &name, text, due_ms)?;
        let previous = unfinished(tx, &name, text, &session)?;
        Ok(((next_ms, Some(mission), previous), events))
    })
    .await
}

/// À lire dans la transaction de réservation, jamais pour clôturer un
/// effet déjà parti. L'horloge du réveil peut être en retard sur le curseur.
pub(crate) fn eligible(tx: &Transaction<'_>, id: &str, expected: &Mission) -> Result<bool> {
    if stopped(tx)? {
        return Ok(false);
    }
    let name = format!("reminder:{id}");
    let row = schedules::get(tx, &name, ScheduleRow::read)?;
    let (_, target) = authorized(row.as_ref(), None, &policy())?;
    let Some(last) = row.and_then(|r| r.last_run) else {
        return Ok(false);
    };
    let due = parse(&last)
        .map_err(|e| StoreError::other(e.to_string()))?
        .as_millisecond();
    if due != expected.started_ms || target["template"] != expected.goal {
        return Ok(false);
    }
    let Some(mission) = current(tx, &expected.session_id)? else {
        return Ok(false);
    };
    validate(&mission, &name, &expected.goal, due)?;
    Ok(mission.state == State::Running)
}

fn validate(m: &Mission, name: &str, text: &str, due: i64) -> Result<()> {
    if m.session_id != format!("{name}:{due}")
        || !owns(m)
        || m.started_ms != due
        || m.origin != Origin::Cli.to_value()
        || m.goal != text
    {
        return Err(StoreError::other("mission différente du rappel autorisé"));
    }
    Ok(())
}

fn unfinished(tx: &Transaction<'_>, name: &str, text: &str, session: &str) -> Result<Vec<Mission>> {
    let mut stmt = tx.prepare(
        "SELECT k,v FROM kv WHERE k GLOB ?1 AND k != ?2
        AND json_extract(v,'$.state')='running' ORDER BY k",
    )?;
    let mut rows = stmt.query(params![format!("{}:*", key(name)), key(session)])?;
    let mut previous = Vec::new();
    while let Some(row) = rows.next()? {
        let m: Mission = serde_json::from_str(&row.get::<_, String>(1)?)?;
        validate(&m, name, text, m.started_ms)?;
        if row.get::<_, String>(0)? != key(&m.session_id) {
            return Err(StoreError::other("clé de mission incohérente"));
        }
        previous.push(m);
    }
    Ok(previous)
}

pub(crate) async fn finish(
    log: &EventLog,
    mission: &Mission,
    proof: &str,
    attempt: crate::ports::DeliveryAttempt,
) -> penelope_kernel::Result<()> {
    let expected = mission.clone();
    let proof = proof.to_owned();
    log.commit_with_events(move |tx| {
        let mut m = current(tx, &expected.session_id)?
            .ok_or_else(|| StoreError::other("mission du rappel absente"))?;
        if m.generation != expected.generation
            || m.session_id != expected.session_id
            || m.origin != expected.origin
            || m.goal != expected.goal
            || m.started_ms != expected.started_ms
        {
            return Err(StoreError::other("mission modifiée pendant la livraison"));
        }
        if m.state == State::Done && m.note == proof {
            return Ok(((), vec![]));
        }
        if m.state != State::Running {
            return Err(StoreError::other(
                "mission interrompue pendant la livraison",
            ));
        }
        m.state = State::Done;
        m.note = proof;
        save_in(tx, &m)?;
        let event = EventDraft::new(
            "reminder.delivered",
            json!({"v": 1, "mission": m, "receipt": m.note, "attempt": attempt}),
        )
        .session(m.session_id);
        Ok(((), vec![event]))
    })
    .await
}
