//! Mémoire personnelle du propriétaire authentifié. Les adaptateurs ne choisissent
//! jamais le projet d'une observation à partir de son contenu.
use penelope_kernel::{
    clock::SharedClock,
    event::{EventDraft, EventLog},
    ids::Ulid,
};
use penelope_store::{
    Result, Store, StoreError, kv_get, kv_set,
    rusqlite::{Connection, OptionalExtension, Transaction, params},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

mod maintenance;
mod projects;
mod recall;
mod source;
pub use maintenance::*;
pub use projects::*;
pub use recall::*;
pub use source::Locator;

#[derive(Clone)]
pub struct Personal {
    store: Store,
    clock: SharedClock,
    events: EventLog,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    session: String,
    key: String,
    binding: Option<String>,
}
impl Scope {
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn conversation(&self) -> Self {
        Self {
            key: format!("{}/c:{}", self.key, hash(&self.session)),
            ..self.clone()
        }
    }
    pub fn validate(&self, c: &Connection) -> Result<()> {
        let scope = active(c, &self.session)?;
        ensure(
            self.binding == scope.binding
                && (self.key == scope.key || self.key == scope.conversation().key),
            "rattachement périmé",
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct Observation {
    pub source: String,
    pub account: String,
    pub conversation: String,
    pub reference: String,
    pub version: String,
    pub excerpt: String,
    pub entity: String,
    pub category: String,
    pub event_ms: Option<i64>,
    pub observed_ms: Option<i64>,
    pub valid_from: Option<i64>,
    pub valid_to: Option<i64>,
    pub confidence: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Evidence,
    /// Une correction reprend les attributs de sa cible, mais en remplace le sens.
    Lineage,
    Replaces,
    Contradicts,
    Confirms,
    Cancels,
    Related,
}
impl Link {
    fn label(self) -> &'static str {
        match self {
            Self::Evidence => "evidence",
            Self::Lineage => "lineage",
            Self::Replaces => "replaces",
            Self::Contradicts => "contradicts",
            Self::Confirms => "confirms",
            Self::Cancels => "cancels",
            Self::Related => "related",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Permit {
    scope: Scope,
    source: String,
    account: String,
    generation: i64,
}

impl Permit {
    pub fn account(&self) -> &str {
        &self.account
    }
}
fn ensure(ok: bool, why: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(StoreError::other(why))
    }
}
fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
fn clean(text: &str, max: usize) -> bool {
    static SECRET: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    !text.trim().is_empty()
        && text.len() <= max
        && !text.chars().any(char::is_control)
        && !penelope_observe::contains_secret(text)
        && !crate::quality::is_sensitive(text)
        && !SECRET
            .get_or_init(|| regex::Regex::new(r"(?i)(bearer |private key|password|api[_ -]?key|secret|token\s*[:=]|sk-[a-z0-9]|ghp_|eyJ\w+\.)").expect("motif constant"))
            .is_match(text)
}
fn event(kind: &str, scope: &Scope, id: i64) -> EventDraft {
    EventDraft::new(format!("memory.{kind}"), json!({"id":id})).session(&scope.session)
}
impl Personal {
    pub fn new(events: EventLog, clock: SharedClock) -> Self {
        Self {
            store: events.store().clone(),
            clock,
            events,
        }
    }
    pub async fn scope(&self, session: &str) -> Result<Scope> {
        let sid = session.to_owned();
        self.store.read(move |c| active(c, &sid)).await
    }

    /// Zéro interdit les lectures futures. Une révocation invalide aussi les permis en vol.
    pub async fn policy(
        &self,
        scope: &Scope,
        source: &str,
        account: &str,
        days: u32,
        readable: bool,
    ) -> Result<()> {
        ensure(
            clean(source, 128) && clean(account, 128) && source != "owner" && days <= 3650,
            "source ou durée invalide",
        )?;
        let (scope, source, account) = (scope.clone(), source.to_owned(), account.to_owned());
        self.events
            .commit_with_events(move |tx| {
                scope.validate(tx)?;
                let changed = tx.execute(
                    "INSERT INTO personal_sources VALUES(?,?,?,?,?,1)
            ON CONFLICT(scope,source,account) DO UPDATE SET days=excluded.days,readable=CASE WHEN excluded.days=0 THEN readable AND excluded.readable ELSE excluded.readable END, generation=generation+1 WHERE days<>excluded.days OR readable<>excluded.readable",
                    params![scope.key, source, account, days, readable],
                )?;
                if changed == 0 {
                    return Ok(((), Vec::new()));
                }
                bump(tx)?;
                Ok((
                    (),
                    vec![event(
                        if readable { "policy" } else { "revoked" },
                        &scope,
                        0,
                    )],
                ))
            })
            .await
            .map_err(|e| StoreError::other(e.to_string()))
    }

    pub async fn permit(
        &self,
        scope: &Scope,
        source: &str,
        account: &str,
    ) -> Result<Option<Permit>> {
        let (scope, source, account) = (scope.clone(), source.to_owned(), account.to_owned());
        self.store
            .read(move |c| {
                scope.validate(c)?;
                let generation = c
                    .query_row("SELECT generation FROM personal_sources WHERE scope=? AND source=? AND account=? AND readable AND days>0", params![scope.key, source, account], |r| r.get(0))
                    .optional()?;
                Ok(generation.map(|generation| Permit {
                    scope,
                    source,
                    account,
                    generation,
                }))
            })
            .await
    }
    pub async fn observe(
        &self,
        permit: &Permit,
        obs: Observation,
        links: Vec<(i64, Link)>,
    ) -> Result<i64> {
        ensure(
            permit.source == obs.source && permit.account == obs.account,
            "source différente",
        )?;
        self.save(permit.scope.clone(), obs, Some(permit.generation), links)
            .await
    }
    /// Entrée réservée à la commande explicite du propriétaire, jamais exposée aux outils.
    pub async fn declare(
        &self,
        scope: &Scope,
        category: &str,
        entity: &str,
        text: &str,
        links: Vec<(i64, Link)>,
    ) -> Result<i64> {
        self.save(
            scope.clone(),
            Observation {
                source: "owner".into(),
                account: "local".into(),
                conversation: scope.session.clone(),
                reference: Ulid::new().to_string(),
                version: "1".into(),
                category: category.into(),
                entity: entity.into(),
                excerpt: text.into(),
                confidence: 100,
                ..Default::default()
            },
            None,
            links,
        )
        .await
    }
    async fn save(
        &self,
        scope: Scope,
        o: Observation,
        generation: Option<i64>,
        mut links: Vec<(i64, Link)>,
    ) -> Result<i64> {
        ensure(
            clean(&o.excerpt, 768)
                && clean(&o.category, 64)
                && clean(&o.reference, 160)
                && clean(&o.version, 96)
                && clean(&o.conversation, 160)
                && (o.entity.is_empty() || clean(&o.entity, 128))
                && o.confidence <= 100
                && links.len() <= 16,
            "trace invalide ou sensible",
        )?;
        ensure(
            !matches!((o.valid_from,o.valid_to),(Some(a),Some(b)) if a>=b),
            "intervalle invalide",
        )?;
        let fingerprint = hash(
            &json!([
                scope.key,
                o.source,
                o.account,
                o.conversation,
                o.reference,
                o.version
            ])
            .to_string(),
        );
        let clock = self.clock.clone();
        self.events
            .commit_with_events(move |tx| {
                scope.validate(tx)?;
                let now = clock.now_ms();
                let expires = if let Some(g) = generation {
                    let days: i64 =
                        tx.query_row("SELECT days FROM personal_sources WHERE scope=? AND source=? AND account=? AND generation=? AND readable AND days>0", params![scope.key, o.source, o.account, g], |r| {
                            r.get(0)
                        })?;
                    Some(now.saturating_add(days * 86_400_000))
                } else {
                    None
                };
                ensure(
                    !tx.query_row("SELECT EXISTS(SELECT 1 FROM personal_tombstones WHERE fingerprint=?)", [&fingerprint], |r| r.get(0))?,
                    "trace oubliée",
                )?;
                if let Some((id, same)) = tx
                    .query_row("SELECT id,excerpt=? AND state<>'invalid' AND retired_ms IS NULL AND pending=0 AND (expires IS NULL OR expires>?) FROM observations WHERE fingerprint=?", params![o.excerpt, now, fingerprint], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?))
                    })
                    .optional()?
                {
                    ensure(same, "version divergente ou expirée")?;
                    tx.execute("UPDATE observations SET checked_ms=max(checked_ms,?) WHERE id=?", params![now, id])?;
                    return Ok((id, vec![]));
                }
                // Un identifiant événement explicite suffit pour relever deux dates
                // incompatibles. Ne jamais rapprocher d'après un nom ou du texte libre.
                if generation.is_some()
                    && o.category == "event"
                    && !o.entity.is_empty()
                    && links.is_empty()
                    && let Some(date) = o.event_ms
                {
                    let mut st = tx.prepare(&format!("SELECT o.id FROM readable_observations o
                    WHERE o.scope=?1 AND o.entity=?3 AND o.category='event' AND o.event_ms<>?4
                    AND o.retired_ms IS NULL AND {LIVE} ORDER BY o.id DESC LIMIT 17"))?;
                    let conflicts = st.query_map(params![scope.key, now, o.entity, date], |r| {
                        r.get::<_, i64>(0)
                    })?;
                    for conflict in conflicts {
                        links.push((conflict?, Link::Contradicts));
                    }
                    ensure(links.len() <= 16, "préciser l'événement")?;
                }
                for (id, relation) in &links {
                    if *relation == Link::Lineage {
                        ensure(generation.is_none() && links.iter().any(|(p,k)|p==id && *k==Link::Replaces), "filiation sans correction")?;
                    }
                    let (origin, entity): (String, String) =
                        tx.query_row(&format!("SELECT origin,entity FROM readable_observations o WHERE scope=?1 AND id=?3 AND o.retired_ms IS NULL AND {LIVE}"), params![scope.key, now, id], |r| {
                            Ok((r.get(0)?, r.get(1)?))
                        })?;
                    if !matches!(relation, Link::Evidence | Link::Related) {
                        ensure(
                            (generation.is_none() || !entity.is_empty()) && entity == o.entity,
                            "entité ambiguë, préciser le rattachement",
                        )?;
                    }
                    ensure(
                        generation.is_none()
                            || !matches!(relation, Link::Replaces | Link::Cancels | Link::Confirms)
                            || origin != "owner",
                        "déclaration protégée",
                    )?;
                }
                let shielded=penelope_observe::injection::is_suspicious(&o.excerpt);
                let owner = generation.is_none();
                let changed = owner || !links.is_empty();
                if !owner {
                    ensure(
                        !links.iter().any(|(_, kind)| *kind == Link::Confirms),
                        "confirmation réservée au propriétaire",
                    )?;
                }
                for (parent, kind) in &links {
                    if matches!(kind, Link::Replaces | Link::Cancels) {
                        ensure(
                            !tx.query_row("SELECT EXISTS(SELECT 1 FROM observation_links l JOIN observations o ON o.id=l.child WHERE l.parent=? AND l.kind IN ('replaces','cancels') AND NOT o.pending)", [parent], |r| r.get(0))?,
                            "ancienne version déjà remplacée",
                        )?;
                    }
                }
                tx.execute(
                    "INSERT INTO observations(fingerprint,scope,source,account,conversation,reference,version,origin,category,entity,event_ms,observed_ms,saved_ms,checked_ms,valid_from,valid_to,expires,confirmed_ms,confidence,excerpt,state)
                VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                    params![
                        fingerprint,
                        scope.key,
                        o.source,
                        o.account,
                        o.conversation,
                        o.reference,
                        o.version,
                        if owner { "owner" } else { "external" },
                        o.category,
                        o.entity,
                        o.event_ms,
                        o.observed_ms.unwrap_or(now),
                        now,
                        now,
                        o.valid_from,
                        o.valid_to,
                        expires,
                        owner.then_some(now),
                        o.confidence,
                        o.excerpt,
                        if owner { "confirmed" } else { "fresh" }
                    ],
                )?;
                let id = tx.last_insert_rowid();
                for (parent, kind) in links {
                    tx.execute(
                        "INSERT INTO observation_links VALUES(?,?,?)",
                        params![id, parent, kind.label()],
                    )?;
                }
                if shielded || tx.query_row("SELECT EXISTS(SELECT 1 FROM observation_links l JOIN observations a ON a.id=l.parent WHERE l.child=? AND l.kind IN ('lineage','evidence') AND a.shielded=1)",[id],|r|r.get::<_,bool>(0))? {
                    tx.execute("UPDATE observations SET shielded=1 WHERE id=?",[id])?;
                }
                if changed {
                    bump(tx)?;
                }
                Ok((
                    id,
                    vec![event(
                        if owner { "declared" } else { "observed" },
                        &scope,
                        id,
                    )],
                ))
            })
            .await
            .map_err(|e| StoreError::other(e.to_string()))
    }
}
fn bump(tx: &Transaction<'_>) -> Result<()> {
    tx.execute("INSERT INTO kv(k,v) VALUES('personal.revision','1') ON CONFLICT(k) DO UPDATE SET v=CAST(v AS INTEGER)+1", [])?;
    Ok(())
}
