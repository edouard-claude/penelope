//! `penelope-hitl` : politiques, demandes d'approbation, audit (§9).
//!
//! Invariants :
//! - une demande en attente **suspend uniquement le run concerné** ;
//! - la première décision gagne (compare-and-swap), l'autre canal est mis à jour ;
//! - toute autorisation « toujours » crée une règle **visible et révocable**.

#![forbid(unsafe_code)]

use penelope_kernel::time::InstantExt as _;
pub mod cmdline;
pub mod policy;
pub mod powers;
pub mod samples;

pub use policy::{PolicyEngine, PolicyRule, RuleScope};

use penelope_kernel::clock::SharedClock;
use penelope_kernel::effects::{EffectLedger, UnknownDecision};
use penelope_kernel::event::{EventDraft, EventLog};
use penelope_kernel::ids::{ApprovalId, EffectId};
use penelope_kernel::risk::{PolicyWindow, RiskClass};
use penelope_store::Store;
use penelope_store::rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Types de demandes (§9.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    ToolCall,
    McpSampling,
    McpElicitation,
    WorkflowGate,
    PlanProposal,
    EffectUnknown,
    SkillProposal,
    MemoryProposal,
    ConfigChange,
    BudgetExceeded,
    McpAdmin,
}

impl ApprovalKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ApprovalKind::ToolCall => "tool_call",
            ApprovalKind::McpSampling => "mcp_sampling",
            ApprovalKind::McpElicitation => "mcp_elicitation",
            ApprovalKind::WorkflowGate => "workflow_gate",
            ApprovalKind::PlanProposal => "plan_proposal",
            ApprovalKind::EffectUnknown => "effect_unknown",
            ApprovalKind::SkillProposal => "skill_proposal",
            ApprovalKind::MemoryProposal => "memory_proposal",
            ApprovalKind::ConfigChange => "config_change",
            ApprovalKind::BudgetExceeded => "budget_exceeded",
            ApprovalKind::McpAdmin => "mcp_admin",
        }
    }
    pub fn parse(s: &str) -> Option<ApprovalKind> {
        Some(match s {
            "tool_call" => ApprovalKind::ToolCall,
            "mcp_sampling" => ApprovalKind::McpSampling,
            "mcp_elicitation" => ApprovalKind::McpElicitation,
            "workflow_gate" => ApprovalKind::WorkflowGate,
            "plan_proposal" => ApprovalKind::PlanProposal,
            "effect_unknown" => ApprovalKind::EffectUnknown,
            "skill_proposal" => ApprovalKind::SkillProposal,
            "memory_proposal" => ApprovalKind::MemoryProposal,
            "config_change" => ApprovalKind::ConfigChange,
            "budget_exceeded" => ApprovalKind::BudgetExceeded,
            "mcp_admin" => ApprovalKind::McpAdmin,
            _ => return None,
        })
    }

    /// Template Telegram associé (§14.5).
    pub fn template(&self) -> &'static str {
        match self {
            ApprovalKind::ToolCall => "tool_approval",
            ApprovalKind::McpSampling => "sampling_request",
            ApprovalKind::McpElicitation => "form",
            ApprovalKind::WorkflowGate => "workflow_preview",
            ApprovalKind::PlanProposal => "plan_proposal",
            ApprovalKind::EffectUnknown => "effect_unknown",
            ApprovalKind::SkillProposal => "skill_proposal",
            ApprovalKind::MemoryProposal => "memory_proposal",
            ApprovalKind::ConfigChange => "tool_approval",
            ApprovalKind::BudgetExceeded => "budget_alert",
            ApprovalKind::McpAdmin => "tool_approval",
        }
    }

    /// Une demande urgente n'est jamais reportée par le mode silencieux (§9.2).
    pub fn is_urgent(&self) -> bool {
        matches!(
            self,
            ApprovalKind::EffectUnknown | ApprovalKind::BudgetExceeded
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Pending,
    Approved,
    Denied,
    Expired,
    Cancelled,
}

impl ApprovalState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ApprovalState::Pending => "pending",
            ApprovalState::Approved => "approved",
            ApprovalState::Denied => "denied",
            ApprovalState::Expired => "expired",
            ApprovalState::Cancelled => "cancelled",
        }
    }
    pub fn parse(s: &str) -> Option<ApprovalState> {
        Some(match s {
            "pending" => ApprovalState::Pending,
            "approved" => ApprovalState::Approved,
            "denied" => ApprovalState::Denied,
            "expired" => ApprovalState::Expired,
            "cancelled" => ApprovalState::Cancelled,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: ApprovalId,
    pub kind: ApprovalKind,
    pub subject: String,
    pub risk: RiskClass,
    pub payload: Value,
    pub choices: Vec<String>,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    pub state: ApprovalState,
    pub decision: Option<String>,
    pub reason: Option<String>,
    pub decided_by: Option<String>,
    pub decided_via: Option<String>,
    pub decided_at: Option<String>,
    pub rule_created: Option<String>,
}

/// Décision prise par le propriétaire.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub approved: bool,
    pub choice: String,
    pub window: PolicyWindow,
    pub reason: Option<String>,
    /// `telegram` ou `cli`.
    pub via: String,
}

impl Decision {
    pub fn approve_once(via: &str) -> Self {
        Decision {
            approved: true,
            choice: "Autoriser".into(),
            window: PolicyWindow::Once,
            reason: None,
            via: via.into(),
        }
    }
    pub fn approve_always(via: &str) -> Self {
        Decision {
            approved: true,
            choice: "Toujours".into(),
            window: PolicyWindow::Always,
            reason: None,
            via: via.into(),
        }
    }
    pub fn deny(via: &str, reason: Option<String>) -> Self {
        Decision {
            approved: false,
            choice: "Refuser".into(),
            window: PolicyWindow::Once,
            reason,
            via: via.into(),
        }
    }
}

/// Erreur de décision.
#[derive(Debug, thiserror::Error)]
pub enum HitlError {
    #[error("stockage : {0}")]
    Store(#[from] penelope_store::StoreError),
    #[error("demande {0} expirée")]
    Expired(String),
    #[error("demande {0} introuvable")]
    NotFound(String),
    #[error("demande {id} déjà tranchée : {state} par {by} à {at}")]
    AlreadyDecided {
        id: String,
        state: String,
        by: String,
        at: String,
    },
}

pub type Result<T, E = HitlError> = std::result::Result<T, E>;

#[derive(Clone)]
pub struct ApprovalStore {
    store: Store,
    clock: SharedClock,
    default_ttl_ms: i64,
    events: Option<EventLog>,
}

impl ApprovalStore {
    pub fn new(store: Store, clock: SharedClock) -> Self {
        ApprovalStore {
            store,
            clock,
            default_ttl_ms: 24 * 3_600_000,
            events: None,
        }
    }

    pub fn with_ttl_ms(mut self, ms: i64) -> Self {
        self.default_ttl_ms = ms;
        self
    }

    /// Publication des transitions HITL dans le journal runtime du daemon.
    pub fn with_events(mut self, events: EventLog) -> Self {
        self.events = Some(events);
        self
    }

    // Chaque paramètre est une colonne du ledger : les regrouper dans une structure
    // ne ferait que déplacer la liste.
    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        &self,
        kind: ApprovalKind,
        subject: &str,
        risk: RiskClass,
        payload: Value,
        choices: Vec<String>,
        session_id: Option<&str>,
        run_id: Option<&str>,
        quiet: bool,
    ) -> Result<ApprovalRequest> {
        let now_ms = self.clock.now_ms();
        let req = ApprovalRequest {
            id: ApprovalId::new(),
            kind,
            subject: subject.to_string(),
            risk,
            payload,
            choices,
            session_id: session_id.map(String::from),
            run_id: run_id.map(String::from),
            created_at: self.clock.now_rfc3339(),
            expires_at: ms_to_rfc3339(now_ms + self.default_ttl_ms),
            state: ApprovalState::Pending,
            decision: None,
            reason: None,
            decided_by: None,
            decided_via: None,
            decided_at: None,
            rule_created: None,
        };
        let row = req.clone();
        let existing=self.store
            .write(move |tx| {
                if row.kind==ApprovalKind::EffectUnknown {
                    let eid=row.payload["effect_id"].as_str().ok_or_else(||penelope_store::StoreError::other("effet absent"))?;
                    let mut query=tx.prepare(&format!("{SELECT} WHERE kind='effect_unknown' AND state='pending' AND json_extract(payload,'$.effect_id')=?1 LIMIT 1"))?;
                    if let Some(existing)=query.query([eid])?.next()? {
                        return Ok(Some(row_to_request(existing)?))
                    }
                }
                tx.execute(
                    "INSERT INTO approval_requests(id, kind, subject, risk, payload, choices,
                        session_id, run_id, created_at, expires_at, state, quiet)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'pending',?11)",
                    params![
                        row.id.as_str(),
                        row.kind.as_str(),
                        row.subject,
                        row.risk.as_str(),
                        serde_json::to_string(&row.payload).unwrap_or_default(),
                        serde_json::to_string(&row.choices).unwrap_or_default(),
                        row.session_id,
                        row.run_id,
                        row.created_at,
                        row.expires_at,
                        quiet as i64
                    ],
                )?;
                Ok(None)
            })
            .await?;
        if let Some(old) = existing {
            return Ok(old);
        }
        if let Some(events) = &self.events {
            let mut event = EventDraft::new(
                "runtime.approval.requested",
                serde_json::json!({
                    "approval_id": req.id.as_str(),
                    "kind": req.kind.as_str(),
                    "subject": req.subject,
                    "risk": req.risk.as_str(),
                }),
            );
            if let Some(session_id) = &req.session_id {
                event = event.session(session_id);
            }
            if let Some(run_id) = &req.run_id {
                event = event.run(run_id);
            }
            if let Err(error) = events.append(event).await {
                tracing::warn!(%error, "demande HITL sans événement runtime");
            }
        }
        Ok(req)
    }

    /// Tranche une demande. **La première décision gagne** : un second appel échoue avec
    /// le détail de la décision déjà enregistrée.
    /// Corrige ce que la décision a vraiment écrit (issue #150) : `decide` note la
    /// fenêtre demandée, avant de savoir si une règle est possible. Un « Toujours » sur
    /// une ligne composée n'en écrit aucune ; le ledger doit le dire, sinon
    /// `penelope approvals` compte 107 « Toujours » pour 27 règles.
    pub async fn note_rules(&self, id: &str, created: usize) -> Result<()> {
        self.note_rule_kind(id, (created > 0).then_some("always"))
            .await
    }

    /// Une règle de pouvoirs est née de cette demande (issue #203) : `rule_created`
    /// vaut `powers`, pour que `penelope approvals` et la mesure la distinguent.
    pub async fn note_powers_rule(&self, id: &str) -> Result<()> {
        self.note_rule_kind(id, Some("powers")).await
    }

    /// La demande vient d'un sous-agent en arrière-plan (#422) : la carte le dit, avec
    /// sa tâche, à la place de « Pour ta demande », qui serait celle du propriétaire.
    pub async fn note_child(&self, id: &str, kind: &str, task: &str) -> Result<()> {
        let short: String = task.split_whitespace().collect::<Vec<_>>().join(" ");
        let short = match short.chars().count() > 160 {
            true => format!("{}…", short.chars().take(159).collect::<String>()),
            false => short,
        };
        let why = format!("Un sous-agent `{kind}` le demande, pour sa tâche : « {short} »");
        let child = serde_json::json!({"kind": kind, "task": short}).to_string();
        let id = id.to_string();
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE approval_requests SET payload = json_set(payload,
                        '$.why', ?2, '$.why_from', 'enfant', '$.child', json(?3))
                     WHERE id = ?1",
                    params![id, why, child],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    async fn note_rule_kind(&self, id: &str, kind: Option<&str>) -> Result<()> {
        let (id_s, value) = (id.to_string(), kind.map(String::from));
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE approval_requests SET rule_created=?2 WHERE id=?1",
                    params![id_s, value],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn decide(&self, id: &str, d: &Decision) -> Result<ApprovalRequest> {
        self.decide_with_effect(id, d, None).await
    }

    /// Une carte et son effet doivent survivre ensemble à une coupure.
    pub async fn decide_with_effect(
        &self,
        id: &str,
        d: &Decision,
        effect: Option<(EffectId, UnknownDecision)>,
    ) -> Result<ApprovalRequest> {
        let id_s = id.to_string();
        let clock = self.clock.clone();
        let state = if d.approved {
            ApprovalState::Approved
        } else {
            ApprovalState::Denied
        };
        let (choice, reason, via, window) = (
            d.choice.clone(),
            d.reason.clone(),
            d.via.clone(),
            d.window.as_str().to_string(),
        );

        let durable = effect.is_some();
        let write = move |tx: &penelope_store::rusqlite::Transaction<'_>| {
            // Observer l'heure sous le verrou d'écriture. Le balayage reste
            // responsable de la transition expired et de la notification du run.
            let now_ms = clock.now_ms();
            let now = ms_to_rfc3339(now_ms);
            let n = tx.execute(
                "UPDATE approval_requests
                     SET state=?2, decision=?3, reason=?4, decided_by='owner', decided_via=?5,
                         decided_at=?6, rule_created=?7
                     WHERE id=?1 AND state='pending' AND expires_at>?6 AND (kind='effect_unknown')=?8",
                params![
                    id_s,
                    state.as_str(),
                    choice,
                    reason,
                    via,
                    now,
                    (window == "always").then_some(window.clone()),
                    durable
                ],
            )?;
            // L'issue de l'échantillon, s'il y en a un (#233), avec la carte.
            if n > 0 {
                if let Some((eid, decision)) = effect {
                    let linked:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM approval_requests WHERE id=?1 AND kind='effect_unknown' AND json_extract(payload,'$.effect_id')=?2)",params![id_s,eid.as_str()],|r|r.get(0))?;
                    if !linked {
                        return Err(penelope_store::StoreError::other(
                            "effet étranger à la demande",
                        ));
                    }
                    EffectLedger::resolve_in(tx, &eid, decision, &now)?;
                }
                samples::settle_in(tx, &id_s, state.as_str(), Some(&via), &now, now_ms)?;
            }
            Ok(n > 0)
        };
        let updated = if durable {
            self.store.write_durable(write).await?
        } else {
            self.store.write(write).await?
        };

        let req = self
            .get(id)
            .await?
            .ok_or_else(|| HitlError::NotFound(id.to_string()))?;
        if !updated {
            if req.state == ApprovalState::Pending && req.expires_at <= self.clock.now_rfc3339() {
                return Err(HitlError::Expired(id.into()));
            }
            return Err(HitlError::AlreadyDecided {
                id: id.to_string(),
                state: req.state.as_str().to_string(),
                by: req.decided_via.clone().unwrap_or_else(|| "?".into()),
                at: req.decided_at.clone().unwrap_or_else(|| "?".into()),
            });
        }
        if let Some(events) = &self.events {
            let mut event = EventDraft::new(
                "runtime.approval.decided",
                serde_json::json!({
                    "approval_id": req.id.as_str(),
                    "approved": d.approved,
                    "via": d.via,
                }),
            );
            if let Some(session_id) = &req.session_id {
                event = event.session(session_id);
            }
            if let Some(run_id) = &req.run_id {
                event = event.run(run_id);
            }
            if let Err(error) = events.append(event).await {
                tracing::warn!(%error, "décision HITL sans événement runtime");
            }
        }
        Ok(req)
    }

    pub async fn get(&self, id: &str) -> Result<Option<ApprovalRequest>> {
        let id = id.to_string();
        Ok(self
            .store
            .read(move |c| {
                let mut st = c.prepare(&format!("{SELECT} WHERE id = ?1"))?;
                let mut rows = st.query([&id])?;
                match rows.next()? {
                    Some(r) => Ok(Some(row_to_request(r)?)),
                    None => Ok(None),
                }
            })
            .await?)
    }

    /// Dernière demande liée à un appel d'outil précis d'une session.
    ///
    /// C'est ce qui permet de **reprendre** un tour suspendu : l'appel reste dans
    /// l'historique, et la décision est retrouvée par l'identifiant de l'appel.
    /// Un appel peut en porter plusieurs (#446 : un accord donné à d'autres arguments que
    /// ceux qui partiraient est suivi d'une carte nouvelle) ; à date égale, la dernière
    /// insérée l'emporte.
    pub async fn find_for_call(
        &self,
        session_id: &str,
        call_id: &str,
    ) -> Result<Option<ApprovalRequest>> {
        let (sid, cid) = (session_id.to_string(), call_id.to_string());
        Ok(self
            .store
            .read(move |c| {
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE session_id = ?1 AND json_extract(payload, '$.call_id') = ?2
                     ORDER BY created_at DESC, rowid DESC LIMIT 1"
                ))?;
                let mut rows = st.query(params![sid, cid])?;
                match rows.next()? {
                    Some(r) => Ok(Some(row_to_request(r)?)),
                    None => Ok(None),
                }
            })
            .await?)
    }

    /// Annule les demandes en attente d'une session qu'on ferme : sans cela, l'expiration
    /// d'une carte oubliée relance la session close (#399). Rend leur nombre.
    pub async fn cancel_for_session(&self, session_id: &str, reason: &str) -> Result<usize> {
        let (sid, reason, now) = (
            session_id.to_string(),
            reason.to_string(),
            self.clock.now_rfc3339(),
        );
        Ok(self
            .store
            .write(move |tx| {
                Ok(tx.execute(
                    "UPDATE approval_requests SET state='cancelled', reason=?2, decided_at=?3
                     WHERE session_id=?1 AND state='pending'",
                    params![sid, reason, now],
                )?)
            })
            .await?)
    }

    /// Retire une demande dont le demandeur a disparu (#464) : `expired`, avec la raison.
    /// Faux : elle n'était plus en attente.
    pub async fn withdraw(&self, id: &str, reason: &str) -> Result<bool> {
        let (id, reason) = (id.to_string(), reason.to_string());
        let (now, now_ms) = (self.clock.now_rfc3339(), self.clock.now_ms());
        Ok(self
            .store
            .write(move |tx| {
                let n = tx.execute(
                    "UPDATE approval_requests SET state='expired', reason=?2, decided_at=?3
                     WHERE id=?1 AND state='pending'",
                    params![id, reason, now],
                )?;
                if n > 0 {
                    samples::settle_in(tx, &id, "expired", Some("retrait"), &now, now_ms)?;
                }
                Ok(n > 0)
            })
            .await?)
    }

    /// Les demandes déjà expirées pour le même tour d'origine que `a`, `a` exclue : un tour
    /// qui a déjà repris une fois sur une expiration ne reprend plus (#399).
    pub async fn earlier_expiries(&self, a: &ApprovalRequest) -> Result<usize> {
        let Some(turn) = a.payload.get("turn_id").and_then(|t| t.as_str()) else {
            return Ok(0);
        };
        let (turn, id) = (turn.to_string(), a.id.as_str().to_string());
        Ok(self
            .store
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM approval_requests
                     WHERE state='expired' AND id != ?2
                       AND json_extract(payload, '$.turn_id') = ?1",
                    params![turn, id],
                    |r| r.get::<_, i64>(0),
                )? as usize)
            })
            .await?)
    }

    /// Demande `effect_unknown` encore en attente pour cet effet : une seule par effet,
    /// quel que soit le nombre de redémarrages (issue #83).
    pub async fn pending_for_effect(&self, effect_id: &str) -> Result<Option<ApprovalRequest>> {
        let eid = effect_id.to_string();
        Ok(self
            .store
            .read(move |c| {
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE state = 'pending' AND kind = 'effect_unknown'
                       AND json_extract(payload, '$.effect_id') = ?1
                     ORDER BY created_at LIMIT 1"
                ))?;
                let mut rows = st.query([eid])?;
                match rows.next()? {
                    Some(r) => Ok(Some(row_to_request(r)?)),
                    None => Ok(None),
                }
            })
            .await?)
    }

    pub async fn pending(&self, limit: i64) -> Result<Vec<ApprovalRequest>> {
        Ok(self
            .store
            .read(move |c| {
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE state='pending' ORDER BY created_at LIMIT ?1"
                ))?;
                let rows = st.query_map([limit], row_to_request)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await?)
    }

    /// Ce que garde le jeu de décisions du juge (#233) : volume, plus ancien, issues.
    pub async fn sample_stats(&self) -> Result<samples::SampleStats> {
        Ok(self.store.read(|c| Ok(samples::stats(c)?)).await?)
    }

    /// Expire les demandes dépassées. Le run correspondant passe en `blocked`, avec
    /// reprise possible par `/resume` (§9.2).
    pub async fn expire_due(&self) -> Result<Vec<ApprovalRequest>> {
        let (now, now_ms) = (self.clock.now_rfc3339(), self.clock.now_ms());
        Ok(self
            .store
            .write(move |tx| {
                let mut st = tx.prepare(&format!(
                    "{SELECT} WHERE state='pending' AND expires_at <= ?1"
                ))?;
                let rows = st.query_map([&now], row_to_request)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                drop(st);
                for r in &v {
                    tx.execute(
                        "UPDATE approval_requests SET state='expired', decided_at=?2 WHERE id=?1",
                        params![r.id.as_str(), now],
                    )?;
                    samples::settle_in(
                        tx,
                        r.id.as_str(),
                        "expired",
                        Some("expiration"),
                        &now,
                        now_ms,
                    )?;
                }
                Ok(v)
            })
            .await?)
    }

    /// Demandes à relancer (T+1 h puis T+6 h, §9.2).
    pub async fn due_reminders(&self) -> Result<Vec<(ApprovalRequest, u8)>> {
        let now_ms = self.clock.now_ms();
        let now = self.clock.now_rfc3339();
        Ok(self
            .store
            .write(move |tx| {
                let mut st = tx.prepare(
                    "SELECT id, kind, subject, risk, payload, choices, session_id, run_id,
                            created_at, expires_at, state, decision, reason, decided_by,
                            decided_via, decided_at, rule_created, reminded_at
                     FROM approval_requests WHERE state='pending'",
                )?;
                let rows = st.query_map([], |r| {
                    let req = row_to_request(r)?;
                    let reminded: Option<String> = r.get(17)?;
                    Ok((req, reminded))
                })?;
                let mut out = Vec::new();
                for r in rows {
                    let (req, reminded) = r?;
                    let created = rfc3339_to_ms(&req.created_at);
                    let age = now_ms - created;
                    let stage = if age >= 6 * 3_600_000 {
                        2u8
                    } else if age >= 3_600_000 {
                        1
                    } else {
                        0
                    };
                    if stage == 0 {
                        continue;
                    }
                    let already = reminded
                        .as_deref()
                        .map(|s| {
                            let last = rfc3339_to_ms(s);
                            if stage == 1 {
                                last >= created + 3_600_000
                            } else {
                                last >= created + 6 * 3_600_000
                            }
                        })
                        .unwrap_or(false);
                    if !already {
                        out.push((req, stage));
                    }
                }
                drop(st);
                for (r, _) in &out {
                    tx.execute(
                        "UPDATE approval_requests SET reminded_at=?2 WHERE id=?1",
                        params![r.id.as_str(), now],
                    )?;
                }
                Ok(out)
            })
            .await?)
    }

    pub async fn count_pending(&self) -> Result<i64> {
        Ok(self
            .store
            .read(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM approval_requests WHERE state='pending'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await?)
    }
}

const SELECT: &str = "SELECT id, kind, subject, risk, payload, choices, session_id, run_id,
     created_at, expires_at, state, decision, reason, decided_by, decided_via, decided_at,
     rule_created FROM approval_requests";

/// N’inclut jamais le texte brut de la colonne dans l’erreur de lecture.
fn invalid_field(index: usize, field: &'static str) -> penelope_store::rusqlite::Error {
    use penelope_store::rusqlite::{Error, types::Type};
    Error::FromSqlConversionFailure(
        index,
        Type::Text,
        format!("champ d’autorisation illisible : {field}").into(),
    )
}

fn row_to_request(
    r: &penelope_store::rusqlite::Row<'_>,
) -> penelope_store::rusqlite::Result<ApprovalRequest> {
    let kind: String = r.get(1)?;
    let risk: String = r.get(3)?;
    let payload: String = r.get(4)?;
    let choices: String = r.get(5)?;
    let state: String = r.get(10)?;
    Ok(ApprovalRequest {
        id: ApprovalId(r.get(0)?),
        kind: ApprovalKind::parse(&kind).ok_or_else(|| invalid_field(1, "kind"))?,
        subject: r.get(2)?,
        risk: RiskClass::parse(&risk).ok_or_else(|| invalid_field(3, "risk"))?,
        payload: serde_json::from_str(&payload).map_err(|_| invalid_field(4, "payload"))?,
        choices: serde_json::from_str(&choices).map_err(|_| invalid_field(5, "choices"))?,
        session_id: r.get(6)?,
        run_id: r.get(7)?,
        created_at: r.get(8)?,
        expires_at: r.get(9)?,
        state: ApprovalState::parse(&state).ok_or_else(|| invalid_field(10, "state"))?,
        decision: r.get(11)?,
        reason: r.get(12)?,
        decided_by: r.get(13)?,
        decided_via: r.get(14)?,
        decided_at: r.get(15)?,
        rule_created: r.get(16)?,
    })
}

fn ms_to_rfc3339(ms: i64) -> String {
    penelope_kernel::time::millis(ms)
        .unwrap_or_default()
        .iso_millis()
}

fn rfc3339_to_ms(s: &str) -> i64 {
    penelope_kernel::time::parse(s)
        .map(|d| d.as_millisecond())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
