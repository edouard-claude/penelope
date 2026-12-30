//! Veilles du propriétaire. Un battement de l'ordonnanceur traite une page
//! de preuves locales. La transaction publie ensemble décision et curseur.
use crate::services::Services;
use penelope_kernel::{canonical::canonical_json, cron::Cron, event::EventDraft};
use penelope_memory::personal::{LIVE, Scope};
use penelope_store::{
    Result, StoreError,
    rusqlite::{Connection, OptionalExtension, Transaction, params},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod attention;
mod delivery;
pub use delivery::deliver;
mod control;
mod learning;
mod local;
mod source;
pub use source::validate_read;
mod waiting;
pub use control::{command, schedule_stopped, stopped};
pub use learning::method;

const DAY: i64 = 86_400_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Spec {
    notify_owner: bool,
    destination: Value,
    source: String,
    account: String,
    goal: String,
    reference: String,
    conversation: String,
    level: u8,
    urgent: bool,
    priority: u8,
    contains: String,
    every_ms: i64,
    cron: String,
    expires: i64,
    max_checks: i64,
    per_day: i64,
    ttl_ms: i64,
    history: bool,
    anchor: Option<i64>,
    completed_value: Option<String>,
    unordered: bool,
    volatile: Vec<String>,
    poll: Option<source::Poll>,
}
impl Spec {
    fn prepare(&mut self, now: i64, tz: &str) -> Result<()> {
        if self.every_ms == 0 {
            self.every_ms = 60_000
        }
        if self.max_checks == 0 {
            self.max_checks = 100_000
        }
        if self.ttl_ms == 0 {
            self.ttl_ms = 7 * DAY
        }
        if self.per_day == 0 {
            self.per_day = 8
        }
        if self.expires == 0 {
            self.expires = now.saturating_add(90 * DAY)
        }
        require(
            (60_000..=30 * DAY).contains(&self.every_ms)
                && (1..=1_000_000).contains(&self.max_checks)
                && (1..=100).contains(&self.per_day)
                && (1..=90 * DAY).contains(&self.ttl_ms)
                && self.expires > now
                && self.expires <= now.saturating_add(365 * DAY)
                && self.level <= 4
                && self.priority <= 3
                && !self.goal.trim().is_empty()
                && self.goal.len() <= 240
                && self.volatile.len() <= 16
                && !self.source.is_empty()
                && !self.account.is_empty()
                && !penelope_observe::contains_secret(&serde_json::to_string(self)?),
            "configuration ou limites invalides",
        )?;
        if local::supported(&self.source) {
            require(
                self.account == "local"
                    && !self.reference.is_empty()
                    && self.poll.is_none()
                    && self.level != 4,
                "référence locale exacte et niveau 0 à 3 requis",
            )?;
            if self.conversation.is_empty() {
                self.conversation = "local".into();
            }
        }
        if self.completed_value.is_some() {
            require(
                self.anchor.is_some()
                    && !self.reference.is_empty()
                    && !self.conversation.is_empty()
                    && self.level < 4,
                "engagement et référence exacte requis",
            )?;
        }
        if let Some(p) = &self.poll {
            require(
                p.args.is_object()
                    && p.fingerprint.len() == 64
                    && self.source.starts_with("mcp__")
                    && self.cron.is_empty(),
                "outil MCP et empreinte requis",
            )?;
        }
        if self.level == 4 {
            require(
                !self.history
                    && self.poll.is_none()
                    && !self.reference.is_empty()
                    && !self.conversation.is_empty()
                    && self.anchor.is_none()
                    && self.contains.is_empty(),
                "réception déléguée limitée à une référence et un fil exacts",
            )?;
        }
        self.next(now, tz)?;
        Ok(())
    }
    fn next(&self, now: i64, tz: &str) -> Result<i64> {
        if self.cron.is_empty() {
            return Ok(now.saturating_add(self.every_ms));
        }
        Cron::parse(&self.cron)
            .ok()
            .and_then(|c| {
                c.next_exact_after(penelope_kernel::time::millis(now)?, tz.parse().ok()?, 0)
            })
            .map(|t| t.as_millisecond())
            .ok_or_else(|| StoreError::other("calendrier invalide"))
    }
}

fn require(ok: bool, why: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(StoreError::other(why))
    }
}

#[derive(Debug)]
struct Watch {
    id: i64,
    scope: String,
    sid: String,
    generation: i64,
    spec: Spec,
    cursor: i64,
    checks: i64,
    mission: Option<String>,
    errors: i64,
    revision: i64,
}
fn load(c: &Connection, id: i64) -> Result<Watch> {
    let (scope, sid, generation, raw, cursor, checks, mission, errors, revision) =
        c.query_row("SELECT scope,sid,generation,spec,cursor,checks,mission,errors,revision FROM watches WHERE id=?", [id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, String>(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        })?;
    Ok(Watch {
        id,
        scope,
        sid,
        generation,
        spec: serde_json::from_str(&raw)?,
        cursor,
        checks,
        mission,
        errors,
        revision,
    })
}

fn allowed(c: &Connection, w: &Watch) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_sources WHERE scope=?1 AND source=?2 AND account=?3
 AND generation=?4 AND readable AND days>0)
 AND EXISTS(SELECT 1 FROM sessions WHERE id=?5 AND closed_at IS NULL)
 AND ?1=coalesce((SELECT CASE WHEN json_extract(v,'$.how')='registre' THEN 'p:'||json_extract(v,'$.project')
 WHEN json_type(v,'$.project')='text' THEN 'legacy:'||?5 ELSE 'owner' END FROM kv WHERE k='session.project.'||?5),'owner') AND (?1 NOT LIKE 'p:%' OR EXISTS(SELECT 1 FROM personal_projects WHERE id=substr(?1,3) AND archived=0))",
        params![w.scope, w.spec.source, w.spec.account, w.generation, w.sid],
        |r| r.get(0),
    )?)
}

fn available(c: &Connection, scope: &str) -> Result<bool> {
    Ok(!c.query_row(
        "SELECT EXISTS(SELECT 1 FROM autonomy_stops WHERE scope IN ('*','watches',?))",
        [scope],
        |r| r.get::<_, bool>(0),
    )?)
}

fn valid(c: &Connection, scope: &str, id: i64, now: i64) -> Result<bool> {
    Ok(c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM readable_observations o WHERE scope=?1 AND id=?3
 AND retired_ms IS NULL AND (valid_to IS NULL OR valid_to>?2) AND (valid_from IS NULL OR valid_from<=?2) AND {LIVE})"), params![scope, now, id], |r| r.get(0))?)
}

struct Sample {
    id: i64,
    conversation: String,
    reference: String,
    excerpt: String,
    category: String,
    event: Option<i64>,
    confidence: u8,
    shielded: bool,
    observed: i64,
}
fn sample(r: &penelope_store::rusqlite::Row<'_>) -> penelope_store::rusqlite::Result<Sample> {
    Ok(Sample {
        id: r.get(0)?,
        conversation: r.get(1)?,
        reference: r.get(2)?,
        excerpt: r.get(3)?,
        category: r.get(4)?,
        event: r.get(5)?,
        confidence: r.get(6)?,
        shielded: r.get(7)?,
        observed: r.get(8)?,
    })
}
const FIELDS: &str =
    "id,conversation,reference,excerpt,category,event_ms,confidence,shielded,observed_ms";

fn previous(c: &Connection, w: &Watch, o: &Sample, now: i64) -> Result<Option<Sample>> {
    let sql = format!("SELECT {FIELDS} FROM readable_observations o WHERE scope=?1 AND source=?3 AND account=?4
 AND conversation=?5 AND reference=?6 AND id<?7 AND retired_ms IS NULL AND {LIVE}
 AND (valid_to IS NULL OR valid_to>?2) AND (valid_from IS NULL OR valid_from<=?2)
 AND category NOT IN ('partial','unavailable','conflict','stale') ORDER BY event_ms DESC,id DESC LIMIT 1");
    Ok(c.prepare_cached(&sql)?
        .query_row(
            params![
                w.scope,
                now,
                w.spec.source,
                w.spec.account,
                o.conversation,
                o.reference,
                o.id
            ],
            sample,
        )
        .optional()?)
}

fn normalized(s: &Spec, text: &str) -> String {
    fn clean(v: &mut Value, s: &Spec) {
        match v {
            Value::Object(map) => {
                map.retain(|k, _| !s.volatile.contains(k));
                for x in map.values_mut() {
                    clean(x, s)
                }
            }
            Value::Array(a) => {
                for x in a.iter_mut() {
                    clean(x, s)
                }
                if s.unordered {
                    a.sort_by_cached_key(canonical_json);
                    a.dedup()
                }
            }
            _ => {}
        }
    }
    if let Ok(mut v) = serde_json::from_str::<Value>(text) {
        clean(&mut v, s);
        canonical_json(&v)
    } else {
        text.trim().replace("\r\n", "\n")
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Change {
    First,
    Same,
    Relevant,
    Noise,
    Deleted,
    Stale,
    Conflict,
    Correction,
    Recovery,
}
fn compare(w: &Watch, old: Option<&Sample>, new: &Sample, now: i64) -> Change {
    let s = &w.spec;
    if new.observed > now
        || new.event.is_some_and(|v| v > now)
        || now.saturating_sub(new.observed) >= s.ttl_ms
        || new.category == "stale"
    {
        return Change::Stale;
    }
    if new.category == "conflict" {
        return Change::Conflict;
    }
    if let Some(old) = old {
        if matches!((old.event,new.event),(Some(a),Some(b)) if a>b) {
            return Change::Stale;
        }
        if old.category == new.category
            && normalized(s, &old.excerpt) == normalized(s, &new.excerpt)
        {
            return Change::Same;
        }
        if old.category == "deleted" && new.category != "deleted" {
            return Change::Recovery;
        }
    } else if w.cursor == 0 && !s.history && s.anchor.is_none() && s.level < 4 {
        return Change::First;
    }
    match new.category.as_str() {
        "deleted" => Change::Deleted,
        "correction" => Change::Correction,
        "recovery" => Change::Recovery,
        _ if !s.contains.is_empty() && !new.excerpt.contains(&s.contains) => {
            if old.is_some_and(|p| p.excerpt.contains(&s.contains)) {
                Change::Recovery
            } else {
                Change::Noise
            }
        }
        _ => Change::Relevant,
    }
}

struct Moment {
    now: i64,
    quiet: bool,
    destination: Value,
    tz: String,
}
impl Moment {
    fn get(s: &Services) -> Self {
        let cfg = s.config.config();
        let now = s.clock.now_ms();
        Self {
            now,
            quiet: cfg.quiet_at(now),
            destination: crate::helpers::owner_origin_of(s).to_value(),
            tz: cfg.owner.timezone.clone(),
        }
    }
}

fn pause(tx: &Transaction, w: &Watch, why: &str, now: i64) -> Result<Vec<EventDraft>> {
    if w.mission.is_some() && why != "panne persistante" {
        waiting::cancel(tx, w)?;
    }
    tx.execute(
        "UPDATE watches SET state='paused',checked=?,result=? WHERE id=?",
        params![now, why, w.id],
    )?;
    Ok(vec![
        EventDraft::new("watch.paused", json!({"watch":w.id,"reason":why})).session(&w.sid),
    ])
}

fn check(tx: &Transaction, w: &Watch, t: &Moment) -> Result<Vec<EventDraft>> {
    let s = &w.spec;
    let now = t.now;
    if !available(tx, &w.scope)? {
        return Ok(vec![]);
    }
    if w.mission.is_some() && !waiting::active(tx, w)? {
        return pause(tx, w, "mission arrêtée ou remplacée", now);
    }
    if !allowed(tx, w)? {
        return pause(tx, w, "autorisation retirée", now);
    }
    if now >= s.expires {
        return pause(tx, w, "échéance atteinte", now);
    }
    if w.checks >= s.max_checks {
        return pause(tx, w, "budget épuisé", now);
    }
    if let Some(id) = s.anchor
        && !valid(tx, &w.scope, id, now)?
    {
        return pause(tx, w, "preuve retirée", now);
    }
    let sql = format!(
        "SELECT {FIELDS} FROM readable_observations o WHERE scope=?1 AND source=?3 AND account=?4
 AND id>?5 AND (?6='' OR reference=?6) AND (?7='' OR conversation=?7) AND retired_ms IS NULL
 AND (valid_to IS NULL OR valid_to>?2) AND {LIVE} ORDER BY id LIMIT 64"
    );
    let mut st = tx.prepare_cached(&sql)?;
    let rows = st.query_map(
        params![
            w.scope,
            now,
            s.source,
            s.account,
            w.cursor,
            s.reference,
            s.conversation
        ],
        sample,
    )?;
    let mut cursor = w.cursor;
    let mut events = vec![];
    let mut result = if w.errors > 0 {
        "source rétablie"
    } else {
        "aucune nouvelle preuve"
    };
    let mut changed = None;
    let mut state = "active";
    let mut n = 0;
    for row in rows {
        let o = row?;
        let from: Option<i64> = tx.query_row(
            "SELECT valid_from FROM observations WHERE id=?",
            [o.id],
            |r| r.get(0),
        )?;
        if from.is_some_and(|f| f > now) {
            result = "observation future";
            break;
        }
        n += 1;
        let prev = previous(tx, w, &o, now)?;
        let delta = compare(w, prev.as_ref(), &o, now);
        cursor = o.id;
        let mut decision = attention::decide(s, delta, &o, t);
        if let Some(value) = &s.completed_value
            && decision.relevant
            && o.confidence >= 80
            && !o.shielded
            && o.category == "observation"
            && o.excerpt == *value
        {
            decision.kind = "remember";
            decision.reason = "engagement accompli selon la preuve";
            tx.execute(
                "UPDATE vigilance SET seen=? WHERE watch=? AND seen IS NULL",
                params![now, w.id],
            )?;
            state = "done";
        }
        result = decision.reason;
        if !decision.relevant {
            continue;
        }
        changed = Some(now);
        let previous = prev.as_ref().map(|p| p.id).or(s.anchor);
        if decision.kind == "receive" {
            if !waiting::complete(tx, w, &o, now)? {
                return Err(StoreError::other(
                    "réception refusée, mission remplacée ou suspendue",
                ));
            }
            state = "done";
            events.push(
                EventDraft::new(
                    "mission.completed",
                    json!({"generation":w.mission,"proof":o.id}),
                )
                .session(&w.sid),
            );
        }
        attention::record(tx, w, Some(o.id), previous, &decision, t)?;
        events.push(
            EventDraft::new(
                "watch.decision",
                json!({"watch":w.id,"proof":o.id,"decision":decision.kind}),
            )
            .session(&w.sid),
        );
        if state == "done" {
            break;
        }
    }
    let due = if n == 64 {
        now.saturating_add(10_000)
    } else {
        s.next(now, &t.tz)?
    };
    tx.execute(
        "UPDATE watches SET cursor=?,checks=checks+1,checked=?,due=?,changed=coalesce(?,changed),result=?,state=? WHERE id=?",
        params![cursor, now, due, changed, result, state, w.id],
    )?;
    Ok(events)
}

/// Un seul écrivain. Deux battements concurrents revérifient l'échéance sous transaction.
pub async fn tick(s: &Services) -> anyhow::Result<usize> {
    tick_with(s, None).await
}
pub async fn tick_with(
    s: &Services,
    gateway: Option<&dyn crate::ports::McpGateway>,
) -> anyhow::Result<usize> {
    let now = s.clock.now_ms();
    let ids = s
        .store
        .read(move |c| {
            let mut st = c.prepare("SELECT id,json_type(spec,'$.poll')='object' OR source IN ('local.file','local.directory','local.git','local.schedule','local.mission') FROM watches WHERE state='active' AND due<=? AND NOT EXISTS(
 SELECT 1 FROM autonomy_stops WHERE scope IN ('*','watches',watches.scope)) ORDER BY due,id LIMIT 128")?;
            Ok(st
                .query_map([now], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await?;
    let mut count = 0;
    let mut polled = false;
    for (id, poll) in ids {
        if poll {
            if polled {
                continue;
            }
            if source::poll(s, gateway, id).await? {
                polled = true;
                count += 1;
                continue;
            }
        }
        let t = Moment::get(s);
        let checked = s
            .events
            .commit_with_events(move |tx| {
                if !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM watches WHERE id=? AND state='active' AND due<=?)",
                    params![id, t.now],
                    |r| r.get::<_, bool>(0),
                )? {
                    return Ok((false, vec![]));
                }
                let w = load(tx, id)?;
                Ok((true, check(tx, &w, &t)?))
            })
            .await;
        match checked {
            Ok(true) => count += 1,
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(%e,id,"vérification impossible");
                failure(s, id, 0).await?;
            }
        }
    }
    attention::release(s).await?;
    Ok(count)
}

async fn failure(s: &Services, id: i64, retry_ms: i64) -> anyhow::Result<()> {
    let t = Moment::get(s);
    s.events
        .commit_with_events(move |tx| {
            let w = load(tx, id)?;
            if !available(tx, &w.scope)? || !allowed(tx, &w)? {
                return Ok(((), vec![]));
            }
            let failures = w.errors + 1;
            let due = t
                .now
                .saturating_add(retry_ms.max(60_000 << failures.min(8)));
            tx.execute("UPDATE watches SET errors=?,due=?,checked=?,result='source inconnue' WHERE id=? AND state='active'", params![failures, due, t.now, id])?;
            if failures == 3 && w.spec.level >= 2 {
                attention::outage(tx, &w, &t)?;
            }
            Ok((
                (),
                if failures >= 6 {
                    pause(tx, &w, "panne persistante", t.now)?
                } else {
                    vec![]
                },
            ))
        })
        .await?;
    Ok(())
}

pub async fn discover(s: &Services, scope: &Scope) -> Result<()> {
    let scope = scope.clone();
    let now = s.clock.now_ms();
    s.store
        .write(move |tx| {
            scope.validate(tx)?;
            learning::discover(tx, scope.key(), now)
        })
        .await
}
