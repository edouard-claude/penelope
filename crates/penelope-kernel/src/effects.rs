//! Ledger d'effets de bord et idempotence (§4.2).
//!
//! Tout effet non `readOnly` est **enregistré avant** d'être exécuté. Au redémarrage :
//! - `planned` : ré-exécutable tel quel ;
//! - `dispatching` : devient `unknown`, **aucun retry automatique**, une demande HITL
//!   `effect_unknown` est émise (sauf outil déclaré idempotent) ;
//! - `completed` : rejoué depuis le ledger, jamais ré-exécuté.

use crate::canonical::{canonical_json, sha256_hex};
use crate::clock::SharedClock;
use crate::error::{KernelError, Result};
use crate::ids::EffectId;
use penelope_store::Store;
use penelope_store::rusqlite::{self, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectState {
    Planned,
    Dispatching,
    Completed,
    Failed,
    Ignored,
    Unknown,
}

impl EffectState {
    pub fn as_str(&self) -> &'static str {
        match self {
            EffectState::Planned => "planned",
            EffectState::Dispatching => "dispatching",
            EffectState::Completed => "completed",
            EffectState::Failed => "failed",
            EffectState::Ignored => "ignored",
            EffectState::Unknown => "unknown",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "planned" => EffectState::Planned,
            "dispatching" => EffectState::Dispatching,
            "completed" => EffectState::Completed,
            "failed" => EffectState::Failed,
            "ignored" => EffectState::Ignored,
            "unknown" => EffectState::Unknown,
            _ => return None,
        })
    }
}

impl fmt::Display for EffectState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Nature de l'effet, utilisée pour le routage HITL et l'affichage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    Tool,
    Mcp,
    Shell,
    Telegram,
    Fs,
    Git,
    Http,
}

impl EffectKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            EffectKind::Tool => "tool",
            EffectKind::Mcp => "mcp",
            EffectKind::Shell => "shell",
            EffectKind::Telegram => "telegram",
            EffectKind::Fs => "fs",
            EffectKind::Git => "git",
            EffectKind::Http => "http",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Effect {
    pub id: EffectId,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub step_id: Option<String>,
    pub idem_key: String,
    pub kind: EffectKind,
    pub tool: Option<String>,
    pub request: Value,
    pub state: EffectState,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub attempts: i64,
    pub idempotent: bool,
}

/// Description d'un effet à planifier.
#[derive(Debug, Clone)]
pub struct EffectSpec {
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub step_id: Option<String>,
    pub kind: EffectKind,
    pub tool: Option<String>,
    pub request: Value,
    /// Tentative logique : incrémenter force une nouvelle clé d'idempotence, donc un
    /// nouvel effet (retry volontaire décidé par le harnais ou par l'humain).
    pub attempt: u32,
    /// L'outil est annoncé idempotent : un `unknown` peut être relancé sans HITL.
    pub idempotent: bool,
}

impl EffectSpec {
    pub fn new(kind: EffectKind, tool: impl Into<String>, request: Value) -> Self {
        EffectSpec {
            run_id: None,
            session_id: None,
            step_id: None,
            kind,
            tool: Some(tool.into()),
            request,
            attempt: 0,
            idempotent: false,
        }
    }
    pub fn run(mut self, id: impl Into<String>) -> Self {
        self.run_id = Some(id.into());
        self
    }
    pub fn session(mut self, id: impl Into<String>) -> Self {
        self.session_id = Some(id.into());
        self
    }
    pub fn step(mut self, id: impl Into<String>) -> Self {
        self.step_id = Some(id.into());
        self
    }
    pub fn attempt(mut self, n: u32) -> Self {
        self.attempt = n;
        self
    }
    pub fn idempotent(mut self, yes: bool) -> Self {
        self.idempotent = yes;
        self
    }

    /// `idem_key = hash(run_id, step_id, tool, args canoniques, tentative logique)`.
    pub fn idem_key(&self) -> String {
        let body = serde_json::json!({
            "run": self.run_id,
            "session": self.session_id,
            "step": self.step_id,
            "tool": self.tool,
            "kind": self.kind.as_str(),
            "args": self.request,
            "attempt": self.attempt,
        });
        sha256_hex(canonical_json(&body).as_bytes())
    }
}

/// Résultat d'une planification.
#[derive(Debug, Clone)]
pub enum Planned {
    /// Effet nouveau : à exécuter.
    Fresh(EffectId),
    /// Effet déjà terminé dans une vie antérieure du processus : rejoué, pas ré-exécuté.
    Replayed(Value),
    /// Effet retrouvé en `dispatching` puis passé en `unknown` : exige une décision
    /// humaine avant toute relance (§4.2).
    NeedsDecision(EffectId),
    /// Effet déjà en cours dans ce processus (double planification).
    InFlight(EffectId),
    Ignored,
}

#[derive(Clone)]
pub struct EffectLedger {
    store: Store,
    clock: SharedClock,
}

/// Intention locale à usage unique. Seul le CAS en base arbitre entre runners.
pub struct Ready<'a> {
    ledger: &'a EffectLedger,
    id: &'a EffectId,
}

/// Une seule clôture locale. SQLite vérifie aussi le rang après une reprise.
/// Les chemins historiques par identifiant restent réservés aux autres pilotes.
///
/// ```compile_fail,E0382
/// use penelope_kernel::effects::Dispatched;
/// async fn twice(d: Dispatched<'_>) {
///     d.fail("x".into()).await.unwrap();
///     d.fail("y".into()).await.unwrap();
/// }
/// ```
pub struct Dispatched<'a> {
    ready: Ready<'a>,
    attempt: i64,
}

impl<'a> Ready<'a> {
    pub async fn dispatch(self) -> Result<Dispatched<'a>> {
        self.dispatch_if(|_| Ok(true)).await
    }

    /// Vérifie la condition locale sous le même verrou que le passage à
    /// dispatching. Un refus laisse l'intention intacte. Aucun appel externe
    /// dans la condition, le droit d'envoi n'est rendu qu'après le commit.
    pub async fn dispatch_if(
        self,
        eligible: impl FnOnce(&rusqlite::Transaction<'_>) -> penelope_store::Result<bool>
        + Send
        + 'static,
    ) -> Result<Dispatched<'a>> {
        let attempt = self.ledger.begin(self.id, eligible).await?;
        Ok(Dispatched {
            ready: self,
            attempt,
        })
    }
}

impl Dispatched<'_> {
    /// Rang attribué par la réservation durable, jamais calculé par l'appelant.
    pub fn number(&self) -> i64 {
        self.attempt
    }

    pub async fn complete(self, value: Value) -> Result<()> {
        self.ready
            .ledger
            .close(
                self.ready.id,
                Some(canonical_json(&value)),
                None,
                false,
                Some(self.attempt),
            )
            .await
            .map(drop)
    }
    pub async fn fail(self, error: String) -> Result<()> {
        self.ready
            .ledger
            .close(self.ready.id, None, Some(error), false, Some(self.attempt))
            .await
            .map(drop)
    }
    pub async fn uncertain(self, error: String) -> Result<bool> {
        self.ready
            .ledger
            .close(self.ready.id, None, Some(error), true, Some(self.attempt))
            .await
    }
}

impl EffectLedger {
    pub fn prepare<'a>(&'a self, id: &'a EffectId) -> Ready<'a> {
        Ready { ledger: self, id }
    }

    pub fn new(store: Store, clock: SharedClock) -> Self {
        EffectLedger { store, clock }
    }

    /// Enregistre l'intention d'exécuter un effet, **avant** exécution.
    pub async fn plan(&self, spec: EffectSpec) -> Result<Planned> {
        let key = spec.idem_key();
        let ts = self.clock.now_rfc3339();
        let id = EffectId::new();

        self.store
            .write(move |tx| {
                let existing: Option<(String, String, Option<String>, i64)> = tx
                    .query_row(
                        "SELECT id, state, result, attempts FROM effects WHERE idem_key = ?1",
                        [&key],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;

                if let Some((eid, state, result, _attempts)) = existing {
                    let state = EffectState::parse(&state).unwrap_or(EffectState::Unknown);
                    return Ok(match state {
                        EffectState::Completed => {
                            let v = result
                                .as_deref()
                                .and_then(|s| serde_json::from_str(s).ok())
                                .unwrap_or(Value::Null);
                            Planned::Replayed(v)
                        }
                        EffectState::Unknown => Planned::NeedsDecision(EffectId(eid)),
                        EffectState::Dispatching => Planned::InFlight(EffectId(eid)),
                        EffectState::Ignored => Planned::Ignored,
                        EffectState::Planned | EffectState::Failed => {
                            if let Some(other) = unresolved(tx, &spec)? {
                                return Ok(other);
                            }
                            tx.execute(
                                "UPDATE effects SET state='planned', updated_at=?2 WHERE id=?1",
                                params![eid, ts],
                            )?;
                            Planned::Fresh(EffectId(eid))
                        }
                    });
                }

                if let Some(other) = unresolved(tx, &spec)? {
                    return Ok(other);
                }
                tx.execute(
                    "INSERT INTO effects(id, run_id, session_id, step_id, idem_key, kind, tool,
                        request, state, attempts, idempotent, created_at, updated_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'planned',0,?9,?10,?10)",
                    params![
                        id.as_str(),
                        spec.run_id,
                        spec.session_id,
                        spec.step_id,
                        key,
                        spec.kind.as_str(),
                        spec.tool,
                        canonical_json(&spec.request),
                        spec.idempotent as i64,
                        ts
                    ],
                )?;
                Ok(Planned::Fresh(id))
            })
            .await
            .map_err(KernelError::from)
    }

    /// Résultat d'un effet déjà terminé pour cette étape d'un run : la reprise le rejoue
    /// sans redemander ni autorisation ni hook, puisque rien ne repart (#545). `step_id`
    /// doit être propre à la visite.
    pub async fn completed_step(&self, run_id: &str, step_id: &str) -> Result<Option<Value>> {
        self.completed_where(
            "run_id = ?1 AND step_id = ?2 ORDER BY updated_at DESC",
            [run_id.to_string(), step_id.to_string()],
        )
        .await
    }

    /// Même lecture par la clé d'idempotence : exactement ce que [`Self::plan`] rejouerait.
    pub async fn completed(&self, spec: &EffectSpec) -> Result<Option<Value>> {
        self.completed_where(
            "idem_key = ?1 AND ?2 = ''",
            [spec.idem_key(), String::new()],
        )
        .await
    }

    async fn completed_where(
        &self,
        filter: &'static str,
        args: [String; 2],
    ) -> Result<Option<Value>> {
        let raw: Option<Option<String>> = self
            .store
            .read(move |c| {
                Ok(c.query_row(
                    &format!(
                        "SELECT result FROM effects WHERE state = 'completed' AND {filter} LIMIT 1"
                    ),
                    args,
                    |r| r.get(0),
                )
                .optional()?)
            })
            .await?;
        Ok(raw.map(|r| {
            r.and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(Value::Null)
        }))
    }

    /// Un effet idempotent peut être perdu puis rejoué sans dommage : ses transitions
    /// n'ont pas besoin d'être durables contre la machine (#75).
    async fn needs_durability(&self, id: &EffectId) -> Result<bool> {
        let id = id.0.clone();
        let idempotent: Option<i64> = self
            .store
            .read(move |c| {
                Ok(
                    c.query_row("SELECT idempotent FROM effects WHERE id=?1", [&id], |r| {
                        r.get(0)
                    })
                    .ok(),
                )
            })
            .await?;
        Ok(idempotent != Some(1))
    }

    /// Écrit une transition, durablement si l'effet n'est pas idempotent (#75).
    async fn transition<T, F>(&self, id: &EffectId, f: F) -> Result<T>
    where
        F: FnOnce(&penelope_store::rusqlite::Transaction<'_>) -> penelope_store::Result<T>
            + Send
            + 'static,
        T: Send + 'static,
    {
        Ok(if self.needs_durability(id).await? {
            self.store.write_durable(f).await?
        } else {
            self.store.write(f).await?
        })
    }

    /// Transition `planned → dispatching` en compare-and-swap.
    ///
    /// Durable contre la machine pour un effet non idempotent (#75) : si ce commit se
    /// perdait dans une coupure après l'exécution, la ligne reviendrait en `planned` et
    /// l'effet serait rejoué sans question. Le fsync rend aussi durable l'insertion de
    /// `plan`.
    pub async fn dispatching(&self, id: &EffectId) -> Result<()> {
        self.prepare(id).dispatch().await.map(drop)
    }

    async fn begin(
        &self,
        id: &EffectId,
        eligible: impl FnOnce(&rusqlite::Transaction<'_>) -> penelope_store::Result<bool>
        + Send
        + 'static,
    ) -> Result<i64> {
        let ts = self.clock.now_rfc3339();
        let now = self.clock.now_ms();
        let id_s = id.0.clone();
        let n = self
            .transition(id, move |tx| {
                if !eligible(tx)? {
                    return Ok(None);
                }
                Ok(tx.query_row(
                    "UPDATE effects SET state='dispatching', attempts = attempts + 1, updated_at=?2, dispatched_ms=?3
                     WHERE id=?1 AND state='planned'
                       AND NOT (EXISTS(SELECT 1 FROM autonomy_stops) AND
                        (session_id IN stopped_background OR
                         ((run_id IS NOT NULL OR session_id IS NULL) AND EXISTS(SELECT 1 FROM autonomy_stops WHERE scope='*'))))
                       AND NOT EXISTS (SELECT 1 FROM effects u WHERE u.state='unknown' AND u.idempotent=0 AND u.tool IS effects.tool AND u.request=effects.request)
                     RETURNING attempts",
                    params![id_s, ts, now], |r|r.get(0),
                ).optional()?)
            })
            .await?;
        n.ok_or_else(|| KernelError::Conflict("l'effet ne peut plus être réservé".into()))
    }

    /// `→ completed`, durable pour un effet non idempotent (#75) : un résultat perdu
    /// ferait reposer la question d'un effet déjà fait.
    pub async fn complete(&self, id: &EffectId, result: Value) -> Result<()> {
        self.close(id, Some(canonical_json(&result)), None, false, None)
            .await
            .map(|_| ())
    }

    pub async fn fail(&self, id: &EffectId, error: impl Into<String>) -> Result<()> {
        self.close(id, None, Some(error.into()), false, None)
            .await
            .map(|_| ())
    }

    /// Une erreur de transport après émission ne prouve pas l'absence d'effet.
    pub async fn uncertain(&self, id: &EffectId, error: impl Into<String>) -> Result<bool> {
        self.close(id, None, Some(error.into()), true, None).await
    }

    async fn close(
        &self,
        id: &EffectId,
        result: Option<String>,
        error: Option<String>,
        ambiguous: bool,
        attempt: Option<i64>,
    ) -> Result<bool> {
        let key = id.0.clone();
        let now = self.clock.now_rfc3339();
        self.transition(id, move |tx| {
            let state: String = tx.query_row(
                "UPDATE effects SET state=CASE WHEN ?2 IS NOT NULL THEN 'completed'
                WHEN ?4 AND idempotent=0 THEN 'unknown' ELSE 'failed' END,
                result=?2,error=?3,updated_at=?5
                WHERE id=?1 AND (?6 IS NULL OR (state='dispatching' AND attempts=?6))
                AND (state='dispatching' OR (state='planned' AND ?2 IS NULL AND NOT ?4))
                RETURNING state",
                params![key, result, error, ambiguous, now, attempt],
                |r| r.get(0),
            )?;
            Ok(state == "unknown")
        })
        .await
    }

    /// Rapproche une preuve externe avec la tentative observée. La réponse
    /// peut arriver après une décision humaine ou un nouveau départ. Dans
    /// ce cas le demandeur doit relire le registre, sans écraser la décision.
    pub async fn confirm_attempt(
        &self,
        id: &EffectId,
        attempt: i64,
        result: Value,
    ) -> Result<bool> {
        let key = id.0.clone();
        let now = self.clock.now_rfc3339();
        self.transition(id, move |tx| {
            Ok(tx.execute(
                "UPDATE effects SET state='completed',result=?3,error=NULL,updated_at=?4
                 WHERE id=?1 AND attempts=?2 AND attempts>0 AND state IN ('dispatching','unknown')",
                params![key, attempt, canonical_json(&result), now],
            )? == 1)
        })
        .await
    }

    /// Au démarrage : tout `dispatching` devient `unknown`. Renvoie les effets qui
    /// exigent une décision humaine (les idempotents sont directement replanifiés).
    pub async fn recover_on_boot(&self) -> Result<Vec<Effect>> {
        let ts = self.clock.now_rfc3339();
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE effects SET state='planned', updated_at=?1
                     WHERE state='dispatching' AND idempotent=1",
                    params![ts],
                )?;
                tx.execute(
                    "UPDATE effects SET state='unknown', updated_at=?1
                     WHERE state='dispatching' AND idempotent=0",
                    params![ts],
                )?;
                let mut st = tx.prepare(
                    "SELECT id, run_id, session_id, step_id, idem_key, kind, tool, request,
                            state, result, error, attempts, idempotent
                     FROM effects WHERE state='unknown' ORDER BY updated_at",
                )?;
                let rows = st.query_map([], row_to_effect)?;
                let mut out = Vec::new();
                for r in rows {
                    out.push(r?);
                }
                Ok(out)
            })
            .await
            .map_err(KernelError::from)
    }

    /// Décision humaine sur un effet `unknown`.
    pub async fn resolve_unknown(&self, id: &EffectId, decision: UnknownDecision) -> Result<()> {
        let id = id.clone();
        let now = self.clock.now_rfc3339();
        self.store
            .write_durable(move |tx| Self::resolve_in(tx, &id, decision, &now))
            .await?;
        Ok(())
    }

    pub fn resolve_in(
        tx: &rusqlite::Transaction<'_>,
        id: &EffectId,
        decision: UnknownDecision,
        now: &str,
    ) -> penelope_store::Result<()> {
        let (state, result) = match decision {
            UnknownDecision::Retry => ("planned", None),
            UnknownDecision::Ignore => ("ignored", None),
            UnknownDecision::MarkCompleted(v) => ("completed", Some(canonical_json(&v))),
        };
        if tx.execute("UPDATE effects SET state=?2,result=?3,error=NULL,updated_at=?4 WHERE id=?1 AND state='unknown'",params![id.as_str(),state,result,now])?!=1{
            return Err(penelope_store::StoreError::other("effet absent ou déjà tranché"));
        }
        Ok(())
    }

    pub async fn get(&self, id: &EffectId) -> Result<Option<Effect>> {
        self.lookup("id", id.0.clone()).await
    }

    /// Lecture seule, même pour une intention jamais partie. Contrairement à
    /// `plan`, la consultation ne crée ni ne réarme un effet.
    pub async fn find(&self, spec: &EffectSpec) -> Result<Option<Effect>> {
        self.lookup("idem_key", spec.idem_key()).await
    }

    async fn lookup(&self, column: &'static str, value: String) -> Result<Option<Effect>> {
        Ok(self
            .store
            .read(move |c| {
                Ok(c.query_row(
                    &format!(
                        "SELECT id, run_id, session_id, step_id, idem_key, kind, tool, request,
                        state, result, error, attempts, idempotent
                     FROM effects WHERE {column} = ?1"
                    ),
                    [value],
                    row_to_effect,
                )
                .optional()?)
            })
            .await?)
    }

    pub async fn count_by_state(&self, state: EffectState) -> Result<i64> {
        let s = state.as_str();
        Ok(self
            .store
            .read(move |c| {
                Ok(
                    c.query_row("SELECT count(*) FROM effects WHERE state = ?1", [s], |r| {
                        r.get(0)
                    })?,
                )
            })
            .await?)
    }
}

#[derive(Debug, Clone)]
pub enum UnknownDecision {
    /// « Relancer » : l'humain a vérifié que l'effet n'a pas eu lieu.
    Retry,
    /// « Ignorer » : on n'en parle plus, l'étape échoue.
    Ignore,
    /// « Vérifier » a montré que l'effet a bien eu lieu : on enregistre son résultat.
    MarkCompleted(Value),
}

// Une nouvelle identité de tour ou de tentative ne lève pas le doute.
fn unresolved(
    tx: &rusqlite::Transaction<'_>,
    spec: &EffectSpec,
) -> penelope_store::Result<Option<Planned>> {
    let id:Option<String>=tx.query_row("SELECT id FROM effects WHERE state='unknown' AND idempotent=0 AND tool IS ?1 AND request=?2 LIMIT 1",
        params![spec.tool, canonical_json(&spec.request)],|r|r.get(0)).optional()?;
    Ok(id.map(|id| Planned::NeedsDecision(EffectId(id))))
}

fn row_to_effect(r: &rusqlite::Row<'_>) -> rusqlite::Result<Effect> {
    let kind: String = r.get(5)?;
    let request: String = r.get(7)?;
    let state: String = r.get(8)?;
    let result: Option<String> = r.get(9)?;
    Ok(Effect {
        id: EffectId(r.get(0)?),
        run_id: r.get(1)?,
        session_id: r.get(2)?,
        step_id: r.get(3)?,
        idem_key: r.get(4)?,
        kind: match kind.as_str() {
            "mcp" => EffectKind::Mcp,
            "shell" => EffectKind::Shell,
            "telegram" => EffectKind::Telegram,
            "fs" => EffectKind::Fs,
            "git" => EffectKind::Git,
            "http" => EffectKind::Http,
            _ => EffectKind::Tool,
        },
        tool: r.get(6)?,
        request: serde_json::from_str(&request).unwrap_or(Value::Null),
        state: EffectState::parse(&state).unwrap_or(EffectState::Unknown),
        result: result.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
        error: r.get(10)?,
        attempts: r.get(11)?,
        idempotent: r.get::<_, i64>(12)? != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::TestClock;
    use serde_json::json;
    use std::sync::Arc;

    fn ledger(store: Store) -> EffectLedger {
        EffectLedger::new(store, Arc::new(TestClock::default()))
    }

    fn spec() -> EffectSpec {
        EffectSpec::new(
            EffectKind::Mcp,
            "mcp__forge__create_pr",
            json!({"title":"fix"}),
        )
        .run("r1")
        .step("open_pr")
    }

    fn fresh(plan: Planned) -> Option<EffectId> {
        match plan {
            Planned::Fresh(id) => Some(id),
            _ => None,
        }
    }

    #[tokio::test]
    async fn lookup_neither_plans_nor_rearms() {
        let ledger = ledger(Store::open_memory().unwrap());
        assert!(ledger.find(&spec()).await.unwrap().is_none());
        assert_eq!(
            ledger.count_by_state(EffectState::Planned).await.unwrap(),
            0
        );
        let id = fresh(ledger.plan(spec()).await.unwrap()).unwrap();
        ledger
            .prepare(&id)
            .dispatch()
            .await
            .unwrap()
            .fail("échec".into())
            .await
            .unwrap();
        let found = ledger.find(&spec()).await.unwrap().unwrap();
        assert_eq!(found.id, id);
        assert_eq!(found.state, EffectState::Failed);
        assert_eq!(
            ledger.get(&id).await.unwrap().unwrap().state,
            EffectState::Failed
        );
    }

    #[tokio::test]
    async fn old_attempt_cannot_complete_a_recovered_dispatch() {
        let store = Store::open_memory().unwrap();
        let a = ledger(store.clone());
        let b = ledger(store);
        let plan = spec().idempotent(true);
        let id = fresh(a.plan(plan.clone()).await.unwrap()).expect("effet à émettre");
        let old = a.prepare(&id).dispatch().await.unwrap();
        assert!(fresh(b.plan(plan.clone()).await.unwrap()).is_none());
        b.recover_on_boot().await.unwrap();
        let fresh = b.prepare(&id).dispatch().await.unwrap();
        assert!(old.complete(json!(1)).await.is_err());
        fresh.complete(json!(2)).await.unwrap();
        assert!(matches!(a.plan(plan).await.unwrap(),Planned::Replayed(v) if v==json!(2)));
    }

    #[tokio::test]
    async fn concurrent_dispatch_has_one_owner_and_one_uncertain_result() {
        let store = Store::open_memory().unwrap();
        let a = ledger(store.clone());
        let b = ledger(store);
        let id = fresh(a.plan(spec()).await.unwrap()).expect("effet à émettre");
        let (x, y) = tokio::join!(a.prepare(&id).dispatch(), b.prepare(&id).dispatch());
        assert_ne!(x.is_ok(), y.is_ok());
        assert!(x.or(y).unwrap().uncertain("timeout".into()).await.unwrap());
        assert!(matches!(
            b.plan(spec()).await.unwrap(),
            Planned::NeedsDecision(_)
        ));
        let id = fresh(
            b.plan(EffectSpec::new(EffectKind::Tool, "read", json!({})).idempotent(true))
                .await
                .unwrap(),
        )
        .expect("effet à émettre");
        b.prepare(&id)
            .dispatch()
            .await
            .unwrap()
            .fail("refus".into())
            .await
            .unwrap();
    }

    #[test]
    fn idem_key_is_argument_order_independent() {
        let a = EffectSpec::new(EffectKind::Tool, "t", json!({"a":1,"b":2}));
        let b = EffectSpec::new(EffectKind::Tool, "t", json!({"b":2,"a":1}));
        assert_eq!(a.idem_key(), b.idem_key());
        let c = EffectSpec::new(EffectKind::Tool, "t", json!({"a":1,"b":3}));
        assert_ne!(a.idem_key(), c.idem_key());
    }

    #[test]
    fn logical_attempt_changes_the_key() {
        let a = spec();
        let b = spec().attempt(1);
        assert_ne!(a.idem_key(), b.idem_key());
    }

    #[tokio::test]
    async fn completed_effect_is_replayed_not_reexecuted() {
        let l = ledger(Store::open_memory().unwrap());
        let id = match l.plan(spec()).await.unwrap() {
            Planned::Fresh(id) => id,
            other => panic!("attendu Fresh, obtenu {other:?}"),
        };
        l.dispatching(&id).await.unwrap();
        l.complete(&id, json!({"pr": 42})).await.unwrap();

        match l.plan(spec()).await.unwrap() {
            Planned::Replayed(v) => assert_eq!(v, json!({"pr": 42})),
            other => panic!("attendu Replayed, obtenu {other:?}"),
        }
    }

    /// CA 4 : un `kill -9` pendant un effet `dispatching` produit une demande HITL et
    /// aucune ré-exécution.
    #[tokio::test]
    async fn ca_4_2_dispatching_becomes_unknown_without_retry() {
        let store = Store::open_memory().unwrap();
        let l = ledger(store.clone());
        let id = match l.plan(spec()).await.unwrap() {
            Planned::Fresh(id) => id,
            o => panic!("{o:?}"),
        };
        l.dispatching(&id).await.unwrap();
        // « kill -9 » : on repart d'un ledger neuf sur la même base.
        let l2 = ledger(store);
        let pending = l2.recover_on_boot().await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].state, EffectState::Unknown);

        // Une replanification ne relance PAS : elle exige une décision.
        match l2.plan(spec()).await.unwrap() {
            Planned::NeedsDecision(eid) => assert_eq!(eid, id),
            o => panic!("attendu NeedsDecision, obtenu {o:?}"),
        }
    }

    #[tokio::test]
    async fn idempotent_effects_are_replanned_without_hitl() {
        let store = Store::open_memory().unwrap();
        let l = ledger(store.clone());
        let s = spec().idempotent(true);
        let id = match l.plan(s.clone()).await.unwrap() {
            Planned::Fresh(id) => id,
            o => panic!("{o:?}"),
        };
        l.dispatching(&id).await.unwrap();

        let l2 = ledger(store);
        let pending = l2.recover_on_boot().await.unwrap();
        assert!(pending.is_empty(), "un effet idempotent ne demande rien");
        match l2.plan(s).await.unwrap() {
            Planned::Fresh(_) => {}
            o => panic!("attendu Fresh, obtenu {o:?}"),
        }
    }

    /// #75 : `dispatching` et `complete` d'un effet non idempotent passent par le chemin
    /// durable ; `plan`, et les transitions d'un effet idempotent, non.
    #[tokio::test]
    async fn dispatch_and_completion_are_durable_planning_is_not() {
        let store = Store::open_memory().unwrap();
        let l = ledger(store.clone());
        let id = match l.plan(spec()).await.unwrap() {
            Planned::Fresh(id) => id,
            o => panic!("{o:?}"),
        };
        assert_eq!(store.durable_commits(), 0, "plan n'a pas besoin de fsync");
        l.dispatching(&id).await.unwrap();
        assert_eq!(store.durable_commits(), 1);
        l.complete(&id, json!({"ok": true})).await.unwrap();
        assert_eq!(store.durable_commits(), 2);

        let lecture = spec().idempotent(true).step("autre");
        let id = match l.plan(lecture).await.unwrap() {
            Planned::Fresh(id) => id,
            o => panic!("{o:?}"),
        };
        l.dispatching(&id).await.unwrap();
        l.complete(&id, json!({"lu": true})).await.unwrap();
        assert_eq!(
            store.durable_commits(),
            2,
            "un effet idempotent se rejoue sans dommage"
        );
    }

    #[tokio::test]
    async fn dispatching_twice_is_a_conflict() {
        let l = ledger(Store::open_memory().unwrap());
        let id = match l.plan(spec()).await.unwrap() {
            Planned::Fresh(id) => id,
            o => panic!("{o:?}"),
        };
        l.dispatching(&id).await.unwrap();
        assert!(l.dispatching(&id).await.is_err());
    }

    #[tokio::test]
    async fn unknown_resolution_paths() {
        let store = Store::open_memory().unwrap();
        let l = ledger(store.clone());
        let id = match l.plan(spec()).await.unwrap() {
            Planned::Fresh(id) => id,
            o => panic!("{o:?}"),
        };
        l.dispatching(&id).await.unwrap();
        ledger(store.clone()).recover_on_boot().await.unwrap();

        l.resolve_unknown(&id, UnknownDecision::MarkCompleted(json!({"pr": 7})))
            .await
            .unwrap();
        match l.plan(spec()).await.unwrap() {
            Planned::Replayed(v) => assert_eq!(v, json!({"pr": 7})),
            o => panic!("{o:?}"),
        }
    }

    #[tokio::test]
    async fn a_lost_reply_stays_uncertain_across_calls_and_restarts() {
        let store = Store::open_memory().unwrap();
        let l = ledger(store.clone());
        let Planned::Fresh(id) = l.plan(spec()).await.unwrap() else {
            panic!()
        };
        l.dispatching(&id).await.unwrap();
        assert!(l.uncertain(&id, "réponse perdue").await.unwrap());
        assert!(l.fail(&id, "tardif").await.is_err());
        assert!(l.complete(&id, json!({})).await.is_err());
        let l = ledger(store);
        assert_eq!(l.recover_on_boot().await.unwrap().len(), 1);
        assert!(
            matches!(l.plan(spec().step("autre").attempt(2)).await.unwrap(),Planned::NeedsDecision(k) if k==id)
        );
        l.resolve_unknown(&id, UnknownDecision::Ignore)
            .await
            .unwrap();
        assert!(
            l.resolve_unknown(&id, UnknownDecision::Retry)
                .await
                .is_err()
        );
        assert!(matches!(l.plan(spec()).await.unwrap(), Planned::Ignored));
    }
    #[tokio::test]
    async fn a_lost_read_can_be_retried() {
        let l = ledger(Store::open_memory().unwrap());
        let Planned::Fresh(id) = l.plan(spec().idempotent(true)).await.unwrap() else {
            panic!()
        };
        l.dispatching(&id).await.unwrap();
        assert!(!l.uncertain(&id, "lecture interrompue").await.unwrap());
        assert!(matches!(
            l.plan(spec().idempotent(true)).await.unwrap(),
            Planned::Fresh(_)
        ));
    }
}
