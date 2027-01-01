//! File de tours durable avec lease et heartbeat (§3.3).
//!
//! Chaque entrée est un enregistrement durable. Un runner **réclame** un tour (lease avec
//! expiration), le traite en envoyant des heartbeats, puis le clôt. Un tour interrompu par
//! un crash est réclamé à nouveau après expiration du lease : rien n'est perdu, rien n'est
//! exécuté deux fois (l'idempotence des effets est assurée par le ledger, §4.2).
//!
//! Le lease porte un **jeton de clôture** (issue #43) : `heartbeat` et `finish` n'écrivent
//! que si le lease appartient encore au holder qui l'a réclamé. Un runner évincé apprend
//! qu'il a perdu la main ([`crate::error::KernelError::LeaseLost`]) au lieu de clore le
//! tour d'un autre.
//!
//! ```text
//!  claim("r1") ─► leases(turn:A, holder=r1)   écrivain figé 90 s, aucun battement
//!                                │
//!    claim("r2") ────────────────┤ r1 est vivant dans ce processus : pas de reprise
//!                                │ (lease expiré = écrivain occupé, pas runner mort)
//!    r1 termine ─► finish(holder=r1) ✓
//!
//!  processus tué ─► leases(turn:A, holder=r1) expire, aucun runner vivant
//!    claim("r2") ─► reprise de A, holder=r2
//!    r1 ressuscité ─► heartbeat/finish(holder=r1) ─► LeaseLost : ne livre rien
//! ```

use crate::clock::SharedClock;
use crate::error::{KernelError, Result};
use crate::ids::TurnId;
use crate::time::InstantExt as _;
use penelope_store::Store;
use penelope_store::rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnKind {
    Message,
    Trigger,
    Resume,
    Nudge,
}

/// Seules ces trois issues clôturent une entrée de file.
pub enum Closure {
    Done,
    Failed(String),
    Cancelled,
}

impl TurnKind {
    /// Personne n'attend la réponse devant son écran : une planification, la relance
    /// d'une tâche de fond. Une reprise (`Resume`) répond à un accord du propriétaire.
    pub fn unattended(self) -> bool {
        matches!(self, TurnKind::Trigger | TurnKind::Nudge)
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            TurnKind::Message => "message",
            TurnKind::Trigger => "trigger",
            TurnKind::Resume => "resume",
            TurnKind::Nudge => "nudge",
        }
    }
    pub fn parse(s: &str) -> Option<TurnKind> {
        Some(match s {
            "message" => TurnKind::Message,
            "trigger" => TurnKind::Trigger,
            "resume" => TurnKind::Resume,
            "nudge" => TurnKind::Nudge,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    pub id: TurnId,
    pub session_id: String,
    pub kind: TurnKind,
    pub payload: Value,
    pub attempts: i64,
    pub enqueued_at: String,
    /// Runner qui tient le lease : jeton de clôture de `heartbeat` et `finish` (#43).
    #[serde(default)]
    pub holder: String,
    /// Messages originaux absorbés, dans l'ordre d'arrivée. La ligne porteuse garde
    /// son propre `payload` ; chaque ligne conserve son ID et sa clé de déduplication.
    #[serde(default)]
    pub merged_messages: Vec<TurnMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnMessage {
    pub id: TurnId,
    pub payload: Value,
    pub enqueued_at: String,
}

/// Un payload de tour `message` qui ne porte rien à lire : ni texte, ni image.
fn is_empty_message(payload: &Value) -> bool {
    let text = payload.get("text").and_then(Value::as_str).unwrap_or("");
    let images = payload.get("images").and_then(Value::as_array);
    text.trim().is_empty() && images.is_none_or(|i| i.is_empty())
}

/// L'identité du canal ignore le message Telegram lui-même : deux messages du
/// même chat et du même sujet partagent un tour, mais jamais deux sujets.
fn origin_key(payload: &Value) -> Option<Value> {
    if [
        "retry",
        "approval_id",
        "schedule",
        "job",
        "voice",
        "inference",
    ]
    .iter()
    .any(|k| payload.get(k).is_some())
        || payload.get("images").is_some_and(|v| !v.is_array())
    {
        return None;
    }
    let origin = payload.get("origin")?;
    if payload.get("text")?.as_str()?.trim().is_empty() {
        return None;
    }
    if payload
        .get("images")
        .and_then(Value::as_array)
        .is_some_and(|images| !images.is_empty())
    {
        return None;
    }
    match origin.get("channel")?.as_str()? {
        "telegram" => Some(serde_json::json!({
            "channel": "telegram",
            "chat_id": origin.get("chat_id")?.as_i64()?,
            "topic_id": origin.get("topic_id").filter(|v| !v.is_null()).cloned(),
        })),
        "cli" => Some(serde_json::json!({"channel": "cli"})),
        "internal" => Some(serde_json::json!({
            "channel": "internal", "source": origin.get("source")?.as_str()?
        })),
        _ => None,
    }
}

/// Champ du payload qui range un tour dans un couloir : les tours d'un même couloir
/// tournent l'un après l'autre, chacun dans sa session. Les tours relâchés à la fin des
/// heures calmes (#318) en prennent un, pour ne pas partir tous ensemble.
pub const LANE: &str = "lane";

#[derive(Clone)]
pub struct TurnQueue {
    store: Store,
    clock: SharedClock,
    lease_ttl_ms: i64,
    /// Runners vivants de **ce** processus : holder vers le tour qu'il tient. Un lease
    /// expiré dont le holder est là n'est pas repris : l'écrivain était occupé (sauvegarde,
    /// réindexation, veille du Mac), le runner n'est pas mort (#43).
    live: Arc<Mutex<HashMap<String, String>>>,
}

impl TurnQueue {
    pub fn new(store: Store, clock: SharedClock, lease_ttl_ms: i64) -> Self {
        TurnQueue {
            store,
            clock,
            lease_ttl_ms,
            live: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn live_holders(&self) -> Vec<String> {
        lock(&self.live).keys().cloned().collect()
    }

    /// Ce runner tient ce tour dans ce processus.
    fn remember(&self, holder: &str, turn_id: &str) {
        lock(&self.live).insert(holder.to_string(), turn_id.to_string());
    }

    /// Ce runner n'a plus de tour : son lease peut être repris s'il traîne.
    fn forget(&self, holder: &str, turn_id: &str) {
        let mut g = lock(&self.live);
        if g.get(holder).map(|t| t == turn_id).unwrap_or(false) {
            g.remove(holder);
        }
    }

    /// Ajoute un tour. `dedup_key` rend l'ajout idempotent (un `update_id` Telegram
    /// rejoué ne crée pas un second tour).
    ///
    /// Un tour `message` sans texte ni image est refusé (#461) : il n'y a rien à lire,
    /// et un fournisseur rejette la requête vide. C'est à l'appelant de ne pas le
    /// produire ; la file est le dernier endroit où tous passent.
    pub async fn enqueue(
        &self,
        session_id: &str,
        kind: TurnKind,
        payload: Value,
        dedup_key: Option<String>,
        priority: i64,
    ) -> Result<Option<TurnId>> {
        self.enqueue_linked(session_id, kind, payload, dedup_key, priority, |_| Ok(()))
            .await
    }

    /// Publie le tour et sa référence métier dans la même transaction.
    pub async fn enqueue_linked<F>(
        &self,
        session_id: &str,
        kind: TurnKind,
        payload: Value,
        dedup_key: Option<String>,
        priority: i64,
        link: F,
    ) -> Result<Option<TurnId>>
    where
        F: FnOnce(&penelope_store::rusqlite::Transaction<'_>) -> penelope_store::Result<()>
            + Send
            + 'static,
    {
        if kind == TurnKind::Message && is_empty_message(&payload) {
            return Err(KernelError::other(
                "message vide : ni texte ni image, rien à mettre en file",
            ));
        }
        let sid = session_id.to_owned();
        let queue = self.clone();
        Ok(self
            .store
            .write(move |tx| {
                let inserted = queue.enqueue_in(tx, &sid, kind, payload, dedup_key, priority)?;
                if inserted.is_some() {
                    link(tx)?;
                }
                Ok(inserted)
            })
            .await?)
    }

    /// Utilisé quand la décision et la mise en file dépendent du même état SQLite.
    pub fn nudge_in(
        &self,
        tx: &penelope_store::rusqlite::Transaction<'_>,
        session: &str,
        payload: Value,
        key: String,
        priority: i64,
    ) -> penelope_store::Result<Option<TurnId>> {
        self.enqueue_in(tx, session, TurnKind::Nudge, payload, Some(key), priority)
    }

    /// Publie un message validé dans la transaction de son producteur.
    pub fn message_in(
        &self,
        tx: &penelope_store::rusqlite::Transaction<'_>,
        session: &str,
        text: &str,
        origin: Value,
        dedup: String,
    ) -> penelope_store::Result<Option<TurnId>> {
        let payload = serde_json::json!({"text": text, "origin": origin});
        if is_empty_message(&payload) {
            return Err(penelope_store::StoreError::Other("message vide".into()));
        }
        self.enqueue_in(tx, session, TurnKind::Message, payload, Some(dedup), 0)
    }

    fn enqueue_in(
        &self,
        tx: &penelope_store::rusqlite::Transaction<'_>,
        session_id: &str,
        kind: TurnKind,
        payload: Value,
        dedup_key: Option<String>,
        priority: i64,
    ) -> penelope_store::Result<Option<TurnId>> {
        let id = TurnId::new();
        let n = tx.execute(
            "INSERT INTO turn_queue(id, session_id, kind, payload, state,
                priority, enqueued_at, dedup_key)
             VALUES(?1, ?2, ?3, ?4, 'pending', ?5, ?6, ?7)
             ON CONFLICT(dedup_key) WHERE dedup_key IS NOT NULL DO NOTHING",
            params![
                id.as_str(),
                session_id,
                kind.as_str(),
                serde_json::to_string(&payload)?,
                priority,
                self.clock.now_rfc3339(),
                dedup_key
            ],
        )?;
        Ok((n > 0).then_some(id))
    }

    /// Réclame le prochain tour disponible.
    ///
    /// **Verrou de session** : une seule exécution active par session (§3.3). Un tour
    /// dont la session a déjà un lease actif n'est pas réclamé. **Couloir** ([`LANE`]) :
    /// un tour dont le payload nomme un couloir attend qu'aucun autre tour du même
    /// couloir ne tourne, quelle que soit sa session.
    pub async fn claim(&self, holder: &str) -> Result<Option<Turn>> {
        self.claim_bounded(holder, usize::MAX).await
    }

    /// Bound outstanding leases per queue in the same transaction that takes
    /// the session lease. Routing hints only affect scheduling, never consent.
    pub async fn claim_bounded(&self, holder: &str, limit: usize) -> Result<Option<Turn>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let holder = holder.to_string();
        let now_ms = self.clock.now_ms();
        let now = self.clock.now_rfc3339();
        let expires = ms_to_rfc3339(now_ms + self.lease_ttl_ms);
        let live = self.live_holders();

        let claimed = self
            .store
            .write(move |tx| {
                // 1. Libère les leases expirés : un tour dont le runner a disparu
                //    redevient `pending`, avec un compteur de tentatives incrémenté. Un
                //    holder vivant de ce processus garde le sien (#43).
                let expired: Vec<(String, String)> = {
                    let mut st =
                        tx.prepare("SELECT resource, holder FROM leases WHERE expires_at <= ?1")?;
                    let rows = st.query_map([&now], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    })?;
                    let mut v = Vec::new();
                    for r in rows {
                        v.push(r?);
                    }
                    v
                };
                for (res, owner) in &expired {
                    if live.iter().any(|h| h == owner) {
                        continue;
                    }
                    if let Some(turn_id) = res.strip_prefix("turn:") {
                        tx.execute(
                            "UPDATE turn_queue SET state='pending' WHERE id=?1 AND state='leased'",
                            [turn_id],
                        )?;
                    }
                    tx.execute("DELETE FROM leases WHERE resource=?1", [res])?;
                }

                // 2. Les tours d'une session fermée ne répondront jamais (issue #10).
                tx.execute(
                    "UPDATE turn_queue SET state = 'cancelled', finished_at = ?1,
                        last_error = 'session fermée'
                     WHERE state = 'pending' AND session_id IN
                       (SELECT id FROM sessions WHERE state IN ('closed', 'deleted'))",
                    [&now],
                )?;

                // 3. Sélectionne le prochain tour dont la session est libre.
                let (id, session_id, kind, payload_value, attempts, enqueued_at) = loop {
                    let candidate: Option<(String, String, String, String, i64, String)> = tx
                        .query_row(
                            "WITH work AS (
                               SELECT rowid AS ord,id,session_id,kind,payload,attempts,enqueued_at,state,priority,
                                 CASE WHEN kind IN ('trigger','nudge') THEN 'background'
                                   WHEN json_valid(payload) THEN CASE json_extract(payload,'$.inference.mode')
                                     WHEN 'codex' THEN 'codex' WHEN 'codex-once' THEN 'codex'
                                     WHEN 'dialogue' THEN 'openrouter' WHEN 'single' THEN 'openrouter'
                                     ELSE 'local' END
                                   ELSE 'local' END AS route
                               FROM turn_queue WHERE state IN ('pending','leased')
                             ), full_routes AS (
                               SELECT route FROM work WHERE state='leased' GROUP BY route HAVING count(*)>=?1
                             )
                             SELECT q.id, q.session_id, q.kind, q.payload, q.attempts, q.enqueued_at
                             FROM work q
                             WHERE q.state = 'pending'
                               AND q.route NOT IN (SELECT route FROM full_routes)
                               AND NOT EXISTS (SELECT 1 FROM work prev WHERE prev.session_id=q.session_id
                                   AND prev.state='pending' AND prev.kind=q.kind AND prev.ord<q.ord
                                   AND prev.priority>=q.priority AND prev.route<>q.route)
                               AND NOT (EXISTS(SELECT 1 FROM autonomy_stops) AND
                                 (q.session_id IN stopped_background OR (q.kind IN ('trigger','nudge') AND
                                  (q.session_id IN stopped_sessions OR EXISTS(SELECT 1 FROM autonomy_stops WHERE scope='*')))))
                               AND NOT EXISTS (SELECT 1 FROM kv WHERE k='turn.followup.' || q.session_id)
                               AND NOT EXISTS (SELECT 1 FROM leases l
                                               WHERE l.resource = 'session:' || q.session_id)
                               AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id = q.session_id
                                               AND s.state IN ('closed', 'deleted'))
                               AND (CASE WHEN json_valid(q.payload) THEN json_extract(q.payload, '$.lane') END IS NULL
                                    OR NOT EXISTS (SELECT 1 FROM turn_queue r
                                                   WHERE r.state = 'leased'
                                                     AND CASE WHEN json_valid(r.payload) THEN json_extract(r.payload, '$.lane') END
                                                         = json_extract(q.payload, '$.lane')))
                             ORDER BY q.priority DESC, q.enqueued_at, q.ord
                             LIMIT 1",
                            [limit],
                            |r| {
                                Ok((
                                    r.get(0)?,
                                    r.get(1)?,
                                    r.get(2)?,
                                    r.get(3)?,
                                    r.get(4)?,
                                    r.get(5)?,
                                ))
                            },
                        )
                        .optional()?;

                    let Some((id, session_id, kind, payload, attempts, enqueued_at)) = candidate else {
                        return Ok(None);
                    };

                    if let (Some(kind), Ok(value)) =
                        (TurnKind::parse(&kind), serde_json::from_str::<Value>(&payload))
                    {
                        break (id, session_id, kind, value, attempts, enqueued_at);
                    }
                    tx.execute(
                        "UPDATE turn_queue SET state='failed', finished_at=?2,
                            last_error='type ou JSON de tour invalide'
                         WHERE id=?1 OR (merged_into=?1 AND state='merged')",
                        params![id, now],
                    )?;
                };
                let mut merged_messages = Vec::new();
                if kind == TurnKind::Message
                    && let Some(key) = origin_key(&payload_value)
                {
                    let candidates: Vec<(String, String, String, bool)> = {
                        let mut st = tx.prepare(
                            "SELECT id, payload, enqueued_at, state='merged'
                             FROM turn_queue
                             WHERE session_id=?1 AND kind='message'
                               AND ((state='pending' AND id<>?2)
                                    OR (state='merged' AND merged_into=?2))
                             ORDER BY enqueued_at, rowid",
                        )?;
                        let rows = st.query_map(params![session_id, id], |r| {
                            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                        })?;
                        rows.collect::<penelope_store::rusqlite::Result<Vec<_>>>()?
                    };
                    for (message_id, body, arrived, was_merged) in candidates {
                        let message_payload: Value =
                            serde_json::from_str(&body).unwrap_or(Value::Null);
                        // Un tour vocal est une frontière, y compris entre deux textes du même fil.
                        if !was_merged && message_payload.get("voice").is_some() { break; }
                        if !was_merged && origin_key(&message_payload) != Some(key.clone()) {
                            continue;
                        }
                        if !was_merged {
                            tx.execute(
                                "UPDATE turn_queue SET state='merged', merged_into=?2
                                 WHERE id=?1 AND state='pending'",
                                params![message_id, id],
                            )?;
                        }
                        merged_messages.push(TurnMessage {
                            id: TurnId(message_id),
                            payload: message_payload,
                            enqueued_at: arrived,
                        });
                    }
                }

                tx.execute(
                    "UPDATE turn_queue SET state='leased', started_at=?2, attempts=attempts+1
                     WHERE id=?1",
                    params![id, now],
                )?;
                // Le nom du runner est réutilisé au redémarrage. Le jeton identifie
                // une seule acquisition, y compris si le même runner reprend le même tour.
                let holder=format!("{holder}:{id}:{}",attempts+1);
                for resource in [format!("turn:{id}"), format!("session:{session_id}")] {
                    tx.execute(
                        "INSERT OR REPLACE INTO leases(resource, holder, acquired_at, expires_at,
                            heartbeat_at) VALUES(?1,?2,?3,?4,?3)",
                        params![resource, holder, now, expires],
                    )?;
                }

                Ok(Some(Turn {
                    id: TurnId(id),
                    session_id,
                    kind,
                    payload: payload_value,
                    attempts: attempts + 1,
                    enqueued_at,
                    holder,
                    merged_messages,
                }))
            })
            .await?;
        if let Some(t) = &claimed {
            self.remember(&t.holder, t.id.as_str());
        }
        Ok(claimed)
    }

    /// Absorbe les nouveaux messages arrivés pendant l'exécution, sous le lease du
    /// tour porteur. Un autre runner ne peut ni les voler ni les marquer lus.
    pub async fn absorb_pending(&self, turn: &Turn) -> Result<Vec<TurnMessage>> {
        if turn.kind != TurnKind::Message {
            return Ok(Vec::new());
        }
        let Some(origin) = origin_key(&turn.payload) else {
            return Ok(Vec::new());
        };
        let (id, sid, holder) = (
            turn.id.to_string(),
            turn.session_id.clone(),
            turn.holder.clone(),
        );
        let (held, absorbed) = self
            .store
            .write(move |tx| {
                let held: i64 = tx.query_row(
                    "SELECT count(*) FROM leases WHERE resource=?1 AND holder=?2",
                    params![format!("turn:{id}"), holder],
                    |r| r.get(0),
                )?;
                if held == 0 {
                    return Ok((false, Vec::new()));
                }
                let candidates: Vec<(String, String, String)> = {
                    let mut st = tx.prepare(
                        "SELECT id, payload, enqueued_at FROM turn_queue
                         WHERE session_id=?1 AND kind='message' AND state='pending'
                         ORDER BY enqueued_at, rowid",
                    )?;
                    let rows = st.query_map([&sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                    rows.collect::<penelope_store::rusqlite::Result<Vec<_>>>()?
                };
                let mut absorbed = Vec::new();
                for (message_id, body, arrived) in candidates {
                    let payload: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    if payload.get("voice").is_some() {
                        break;
                    }
                    if origin_key(&payload) != Some(origin.clone()) {
                        continue;
                    }
                    tx.execute(
                        "UPDATE turn_queue SET state='merged', merged_into=?2
                         WHERE id=?1 AND state='pending'",
                        params![message_id, id],
                    )?;
                    absorbed.push(TurnMessage {
                        id: TurnId(message_id),
                        payload,
                        enqueued_at: arrived,
                    });
                }
                Ok((true, absorbed))
            })
            .await?;
        if !held {
            return Err(KernelError::LeaseLost(format!(
                "tour {} : absorption refusée au runner évincé",
                turn.id
            )));
        }
        Ok(absorbed)
    }

    /// Dernière origine absorbée, y compris les messages arrivés pendant le tour.
    pub async fn last_merged_payload(&self, turn_id: &str) -> Result<Option<Value>> {
        let id = turn_id.to_string();
        Ok(self
            .store
            .read(move |c| {
                let payload: Option<String> = c
                    .query_row(
                        "SELECT payload FROM turn_queue WHERE merged_into=?1 AND state='merged'
                         ORDER BY enqueued_at DESC, rowid DESC LIMIT 1",
                        [&id],
                        |r| r.get(0),
                    )
                    .ok();
                Ok(payload.and_then(|raw| serde_json::from_str(&raw).ok()))
            })
            .await?)
    }

    /// Toutes les lignes absorbées par ce porteur, dans leur ordre de réception.
    pub async fn merged_messages(&self, turn_id: &str) -> Result<Vec<TurnMessage>> {
        let id = turn_id.to_string();
        Ok(self
            .store
            .read(move |c| {
                let mut st = c.prepare(
                    "SELECT id, payload, enqueued_at FROM turn_queue
                     WHERE merged_into=?1 AND state='merged' ORDER BY enqueued_at, rowid",
                )?;
                let rows = st.query_map([id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;
                let mut messages = Vec::new();
                for row in rows {
                    let (id, payload, enqueued_at) = row?;
                    messages.push(TurnMessage {
                        id: TurnId(id),
                        payload: serde_json::from_str(&payload).unwrap_or(Value::Null),
                        enqueued_at,
                    });
                }
                Ok(messages)
            })
            .await?)
    }

    /// Prolonge le lease d'un tour en cours.
    ///
    /// Renvoie [`KernelError::LeaseLost`] si le lease appartient désormais à un autre
    /// runner : l'appelant doit abandonner le tour sans rien livrer (#43).
    pub async fn heartbeat(&self, turn: &Turn) -> Result<()> {
        let now = self.clock.now_rfc3339();
        let expires = ms_to_rfc3339(self.clock.now_ms() + self.lease_ttl_ms);
        let holder = turn.holder.clone();
        let resources = [
            format!("turn:{}", turn.id),
            format!("session:{}", turn.session_id),
        ];
        let kept = self
            .store
            .write(move |tx| {
                let mut kept = false;
                for (i, r) in resources.iter().enumerate() {
                    let n = tx.execute(
                        "UPDATE leases SET heartbeat_at=?2, expires_at=?3
                         WHERE resource=?1 AND holder=?4",
                        params![r, now, expires, holder],
                    )?;
                    if i == 0 {
                        kept = n > 0;
                    }
                }
                Ok(kept)
            })
            .await?;
        if !kept {
            self.forget(&turn.holder, turn.id.as_str());
            return Err(KernelError::LeaseLost(format!(
                "tour {} : lease repris par un autre runner",
                turn.id
            )));
        }
        Ok(())
    }

    pub async fn complete(&self, turn: &Turn) -> Result<()> {
        self.finish_linked(turn, Closure::Done, |_| Ok(())).await
    }

    pub async fn cancel_leased(&self, turn: &Turn) -> Result<()> {
        self.finish_linked(turn, Closure::Cancelled, |_| Ok(()))
            .await
    }

    pub async fn fail(&self, turn: &Turn, error: &str) -> Result<()> {
        self.finish_linked(turn, Closure::Failed(error.to_string()), |_| Ok(()))
            .await
    }

    /// Annule les tours en attente d'une session (fermée ou détachée de son chat). Renvoie
    /// leur nombre.
    pub async fn cancel_pending(&self, session_id: &str, reason: &str) -> Result<usize> {
        let (sid, reason, now) = (
            session_id.to_string(),
            reason.to_string(),
            self.clock.now_rfc3339(),
        );
        Ok(self
            .store
            .write(move |tx| Self::cancel_pending_in(tx, &sid, &now, &reason))
            .await?)
    }

    /// Une mission arrête ses tours dans la transaction qui clôt sa génération.
    pub fn cancel_pending_in(
        tx: &penelope_store::rusqlite::Transaction<'_>,
        sid: &str,
        now: &str,
        reason: &str,
    ) -> penelope_store::Result<usize> {
        Ok(tx.execute(
            "UPDATE turn_queue SET state = 'cancelled', finished_at = ?2, last_error = ?3
             WHERE session_id = ?1 AND state = 'pending'",
            params![sid, now, reason],
        )?)
    }

    /// Annule un tour s'il attend encore d'être réclamé ; un tour déjà parti reste à
    /// son runner (qui s'arrête par son jeton d'annulation). Vrai s'il a été annulé.
    pub async fn cancel_if_pending(&self, turn_id: &str) -> Result<bool> {
        let (id, now) = (turn_id.to_string(), self.clock.now_rfc3339());
        Ok(self
            .store
            .write(move |tx| {
                Ok(tx.execute(
                    "UPDATE turn_queue SET state='cancelled', finished_at=?2,
                        last_error='client parti'
                     WHERE id=?1 AND state='pending'",
                    params![id, now],
                )? > 0)
            })
            .await?)
    }

    pub async fn cancel(&self, turn_id: &str) -> Result<()> {
        let (id, now) = (turn_id.to_string(), self.clock.now_rfc3339());
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE turn_queue SET state='cancelled', finished_at=?2 WHERE id=?1",
                    params![id, now],
                )?;
                tx.execute(
                    "UPDATE turn_queue SET state='cancelled', finished_at=?2
                     WHERE merged_into=?1 AND state='merged'",
                    params![id, now],
                )?;
                tx.execute(
                    "DELETE FROM leases WHERE resource=?1",
                    [format!("turn:{id}")],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    /// Clôt un tour. N'écrit que si le lease est encore au holder : un runner évincé
    /// repart en [`KernelError::LeaseLost`] sans toucher au tour de son successeur (#43).
    /// La clôture et la suite métier partagent le contrôle de bail et le commit.
    pub async fn finish_linked<F>(&self, turn: &Turn, closure: Closure, link: F) -> Result<()>
    where
        F: FnOnce(&penelope_store::rusqlite::Transaction<'_>) -> penelope_store::Result<()>
            + Send
            + 'static,
    {
        let (state, error) = match closure {
            Closure::Done => ("done", None),
            Closure::Failed(error) => ("failed", Some(error)),
            Closure::Cancelled => ("cancelled", None),
        };
        let (id, sid, holder, now) = (
            turn.id.0.clone(),
            turn.session_id.clone(),
            turn.holder.clone(),
            self.clock.now_rfc3339(),
        );
        let held = self
            .store
            .write(move |tx| {
                let (turn_res, session_res) = (format!("turn:{id}"), format!("session:{sid}"));
                let held: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM leases WHERE resource=?1 AND holder=?2)",
                    params![turn_res, holder],
                    |r| r.get(0),
                )?;
                if !held {
                    return Ok(false);
                }
                if tx.execute(
                    "UPDATE turn_queue SET state=?2, finished_at=?3, last_error=?4
                     WHERE id=?1 AND state='leased'",
                    params![id, state, now, error],
                )? != 1
                {
                    return Ok(false);
                }
                link(tx)?;
                if state == "cancelled" {
                    tx.execute(
                        "UPDATE turn_queue SET state='cancelled', finished_at=?2
                         WHERE merged_into=?1 AND state='merged'",
                        params![id, now],
                    )?;
                }
                tx.execute(
                    "DELETE FROM leases WHERE resource IN (?1, ?2) AND holder=?3",
                    params![turn_res, session_res, holder],
                )?;
                Ok(true)
            })
            .await;
        self.forget(&turn.holder, turn.id.as_str());
        if !held? {
            return Err(KernelError::LeaseLost(format!(
                "tour {} : clôture refusée, le lease est à un autre runner",
                turn.id
            )));
        }
        Ok(())
    }

    /// Tours d'une session en file ou en cours.
    pub async fn queued_for(&self, session_id: &str) -> Result<i64> {
        let sid = session_id.to_string();
        Ok(self
            .store
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM turn_queue
                     WHERE session_id = ?1 AND state IN ('pending','leased')",
                    [&sid],
                    |r| r.get(0),
                )?)
            })
            .await?)
    }

    pub async fn pending_count(&self) -> Result<i64> {
        Ok(self
            .store
            .read(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM turn_queue WHERE state IN ('pending','leased')",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await?)
    }

    /// Au démarrage : tout lease est mort, tout tour `leased` redevient `pending`.
    pub async fn recover_on_boot(&self) -> Result<i64> {
        lock(&self.live).clear();
        Ok(self
            .store
            .write(|tx| {
                tx.execute("DELETE FROM leases", [])?;
                let n = tx.execute(
                    "UPDATE turn_queue SET state='pending' WHERE state='leased'",
                    [],
                )?;
                Ok(n as i64)
            })
            .await?)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn ms_to_rfc3339(ms: i64) -> String {
    crate::time::millis(ms).unwrap_or_default().iso_millis()
}

#[cfg(test)]
mod tests;
