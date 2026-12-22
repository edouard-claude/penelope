//! Exécuteur durable de workflows (§12.7).
//!
//! Chaque run est une session `workflow_run` avec un **ledger d'opérations** (§4.2).
//! Reprise après crash : on repart de l'étape courante, les effets `completed` sont
//! rejoués depuis le ledger, une étape `agent` interrompue reprend avec son historique et
//! un nudge.

use crate::model::{BLOCKED, DONE, StepResult, Workflow};
use penelope_kernel::clock::SharedClock;
use penelope_store::{Store, rusqlite::params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    Paused,
    Blocked,
    Done,
    Failed,
    Cancelled,
}

impl RunState {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunState::Running => "running",
            RunState::Paused => "paused",
            RunState::Blocked => "blocked",
            RunState::Done => "done",
            RunState::Failed => "failed",
            RunState::Cancelled => "cancelled",
        }
    }
    pub fn parse(s: &str) -> Option<RunState> {
        Some(match s {
            "running" => RunState::Running,
            "paused" => RunState::Paused,
            "blocked" => RunState::Blocked,
            "done" => RunState::Done,
            "failed" => RunState::Failed,
            "cancelled" => RunState::Cancelled,
            _ => return None,
        })
    }
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            RunState::Done | RunState::Failed | RunState::Cancelled
        )
    }
    /// Un run peut-il avancer ?
    pub fn is_advanceable(&self) -> bool {
        matches!(self, RunState::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    #[serde(skip)]
    pub revision: i64,
    #[serde(skip)]
    pub blocked_step: Option<String>,
    #[serde(skip)]
    pub definition: Option<String>,
    pub id: String,
    pub workflow_id: String,
    pub session_id: String,
    pub params: Value,
    pub state: RunState,
    pub current_step: Option<String>,
    pub phase: Option<String>,
    pub iterations: u32,
    pub max_iterations: u32,
    pub step_outputs: Value,
    pub workdir: Option<String>,
    pub spent_usd: f64,
    pub spent_tokens: u64,
    /// Tokens servis depuis le cache, à part des tokens facturés (#337).
    #[serde(default)]
    pub spent_cached_tokens: u64,
    /// Temps passé `paused` ou `blocked`, hors attente en cours (#337).
    #[serde(default)]
    pub held_ms: i64,
    /// Début de l'arrêt en cours, s'il y en a un.
    #[serde(default)]
    pub held_since_ms: Option<i64>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub result: Option<String>,
    pub error: Option<String>,
    pub parent_run: Option<String>,
    pub depth: u32,
}

/// Opérations de contrôle (§12.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    Pause,
    Resume,
    Cancel,
    RetryStep,
    /// Approbation requise (§12.7).
    SkipStep,
    /// Réservé à l'administration.
    Goto(String),
}

impl Control {
    pub fn parse(s: &str) -> Option<Control> {
        Some(match s {
            "pause" => Control::Pause,
            "resume" => Control::Resume,
            "cancel" => Control::Cancel,
            "retry-step" | "retry_step" => Control::RetryStep,
            "skip-step" | "skip_step" => Control::SkipStep,
            other => Control::Goto(other.strip_prefix("goto:")?.to_string()),
        })
    }
    /// Les opérations qui exigent une approbation du propriétaire.
    pub fn requires_approval(&self) -> bool {
        matches!(self, Control::SkipStep | Control::Goto(_))
    }
}

#[derive(Clone)]
pub struct RunStore {
    store: Store,
    clock: SharedClock,
}

mod integrity;
pub use integrity::Visit;

impl RunStore {
    pub fn new(store: Store, clock: SharedClock) -> Self {
        RunStore { store, clock }
    }

    pub async fn create(
        &self,
        workflow: &Workflow,
        session_id: &str,
        params: Value,
        workdir: Option<&str>,
        parent: Option<&str>,
        depth: u32,
    ) -> penelope_store::Result<Run> {
        let mut run = self.prepare(workflow, session_id, params, parent, depth);
        run.workdir = workdir.map(String::from);
        self.insert(run.clone()).await?;
        Ok(run)
    }

    pub fn prepare(
        &self,
        workflow: &Workflow,
        session_id: &str,
        params: Value,
        parent: Option<&str>,
        depth: u32,
    ) -> Run {
        let mut run = self.draft(
            format!("r_{}", penelope_kernel::ids::Ulid::new()),
            workflow,
            session_id,
            params,
        );
        run.parent_run = parent.map(String::from);
        run.depth = depth;
        run
    }

    /// Crée un run de premier niveau sous un identifiant choisi par l'appelant, une seule
    /// fois : si la ligne existe déjà, elle est rendue telle quelle avec `false`. Le run
    /// d'un plan approuvé (#191) tient ainsi son unicité de la clé primaire.
    pub async fn create_as(
        &self,
        id: &str,
        workflow: &Workflow,
        session_id: &str,
        params: Value,
    ) -> penelope_store::Result<(Run, bool)> {
        let run = self.draft(id.to_string(), workflow, session_id, params);
        let created = self.insert(run).await?;
        let run = self
            .get(id)
            .await?
            .ok_or_else(|| penelope_store::StoreError::other("run introuvable"))?;
        Ok((run, created))
    }

    fn draft(&self, id: String, workflow: &Workflow, session_id: &str, params: Value) -> Run {
        Run {
            revision: 0,
            blocked_step: None,
            definition: Some(workflow.to_json()),
            id,
            workflow_id: workflow.metadata.id.clone(),
            session_id: session_id.to_string(),
            params,
            state: RunState::Running,
            current_step: Some(workflow.entry_step.clone()),
            phase: workflow
                .step(&workflow.entry_step)
                .map(|s| s.phase.as_str().to_string()),
            iterations: 0,
            max_iterations: workflow.settings.max_iterations,
            step_outputs: json!({}),
            workdir: None,
            spent_usd: 0.0,
            spent_tokens: 0,
            spent_cached_tokens: 0,
            held_ms: 0,
            held_since_ms: None,
            started_at: self.clock.now_rfc3339(),
            finished_at: None,
            result: None,
            error: None,
            parent_run: None,
            depth: 0,
        }
    }

    /// Insère la ligne ; `false` si un run de même identifiant existe déjà.
    async fn insert(&self, row: Run) -> penelope_store::Result<bool> {
        self.publish(row, Vec::new(), None).await
    }

    /// Ne rendre la nouvelle exécution visible qu'avec sa provenance et son contexte.
    pub async fn publish(
        &self,
        row: Run,
        metadata: Vec<(String, String)>,
        item: Option<crate::foreach::Item>,
    ) -> penelope_store::Result<bool> {
        self.store
            .write(move |tx| {
                if let Some(parent) = &row.parent_run {
                    let allowed: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM workflow_runs
                         WHERE id=?1 AND state='running')",
                        [parent], |r|r.get(0),
                    )?;
                    if !allowed {
                        return Err(penelope_store::StoreError::other("parent inactif"));
                    }
                }
                let n = tx.execute(
                    "INSERT INTO workflow_runs(id, workflow_id, session_id, params, state,
                        current_step, phase, iterations, max_iterations, step_outputs, workdir,
                        started_at, updated_at, parent_run, depth, definition, error,finished_at,held_since_ms)
                     VALUES(?1,?2,?3,?4,?12,?5,?6,0,?7,'{}',?8,?9,?9,?10,?11,?13,?14,
                         CASE WHEN ?12='failed' THEN ?9 END,?15)
                     ON CONFLICT(id) DO NOTHING",
                    params![
                        row.id,
                        row.workflow_id,
                        row.session_id,
                        row.params.to_string(),
                        row.current_step,
                        row.phase,
                        row.max_iterations as i64,
                        row.workdir,
                        row.started_at,
                        row.parent_run,
                        row.depth as i64,
                        row.state.as_str(),
                        row.definition,
                        row.error,
                        row.held_since_ms
                    ],
                )?;
                if n == 1 {
                    if let Some(item) = item {
                        let linked = tx.execute(
                            "UPDATE workflow_items SET state='running', child_run=?5,
                                attempts=attempts+(child_run IS NOT NULL),
                                started_at=COALESCE(started_at,?6),error=NULL
                             WHERE run_id=?1 AND step_id=?2 AND visit=?3 AND idx=?4
                               AND child_run IS ?7 AND state IN ('todo','running')",
                            params![
                                item.run_id, item.step_id, item.visit, item.idx as i64,
                                row.id, row.started_at, item.child_run,
                            ],
                        )?;
                        if linked != 1 {
                            return Err(penelope_store::StoreError::other("élément déjà attribué"));
                        }
                    }
                    for (key, value) in metadata {
                        penelope_store::kv_set(tx, &key, &value)?;
                    }
                }
                Ok(n == 1)
            })
            .await
    }

    pub async fn get(&self, run_id: &str) -> penelope_store::Result<Option<Run>> {
        let id = run_id.to_string();
        self.store
            .read(move |c| {
                let mut st = c.prepare(&format!("{SELECT} WHERE id = ?1"))?;
                let mut rows = st.query([&id])?;
                match rows.next()? {
                    Some(r) => Ok(Some(row_to_run(r)?)),
                    None => Ok(None),
                }
            })
            .await
    }

    pub async fn list(
        &self,
        state: Option<RunState>,
        limit: i64,
    ) -> penelope_store::Result<Vec<Run>> {
        let s = state.map(|s| s.as_str().to_string());
        self.store
            .read(move |c| {
                let sql = format!(
                    "{SELECT} WHERE (?1 IS NULL OR state = ?1) ORDER BY started_at DESC LIMIT ?2"
                );
                let mut st = c.prepare(&sql)?;
                let rows = st.query_map(params![s, limit], row_to_run)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await
    }

    /// Enregistre le résultat d'une étape et avance vers la suivante.
    ///
    /// L'incrément d'itérations et la transition sont dans la **même transaction** :
    /// un crash ne peut pas compter une itération sans avancer, ni l'inverse.
    pub async fn advance(
        &self,
        run_id: &str,
        step_id: &str,
        result: &StepResult,
        output: Value,
        next_step: &str,
        next_phase: Option<&str>,
    ) -> penelope_store::Result<Run> {
        let current = self
            .get(run_id)
            .await?
            .ok_or_else(|| penelope_store::StoreError::other("run absent"))?;
        self.advance_visit(&current, step_id, result, output, next_step, next_phase)
            .await
    }

    pub async fn advance_visit(
        &self,
        expected: &Run,
        step_id: &str,
        result: &StepResult,
        output: Value,
        next_step: &str,
        next_phase: Option<&str>,
    ) -> penelope_store::Result<Run> {
        self.commit_visit(
            expected,
            step_id,
            (result, output),
            next_step,
            next_phase,
            false,
        )
        .await
    }
    pub async fn skip_visit(
        &self,
        expected: &Run,
        step_id: &str,
        next_step: &str,
        next_phase: Option<&str>,
    ) -> penelope_store::Result<Run> {
        self.commit_visit(
            expected,
            step_id,
            (
                &StepResult::Choice("skipped".into()),
                serde_json::json!({"skipped":true}),
            ),
            next_step,
            next_phase,
            true,
        )
        .await
    }
    async fn commit_visit(
        &self,
        expected: &Run,
        step_id: &str,
        (result, output): (&StepResult, Value),
        next_step: &str,
        next_phase: Option<&str>,
        skip: bool,
    ) -> penelope_store::Result<Run> {
        let run_id = &expected.id;
        let visit = expected.visit();
        let retryable = !matches!(result, StepResult::Choice(_));
        let (id, step, res, next, phase, now) = (
            run_id.to_string(),
            step_id.to_string(),
            result.as_str().to_string(),
            next_step.to_string(),
            next_phase.map(String::from),
            self.clock.now_rfc3339(),
        );
        let now_ms = self.clock.now_ms();
        self.store
            .write(move |tx| {
                visit.ensure_visit(tx,skip)?;
                tx.execute("DELETE FROM kv WHERE k='wf.checkpoint.'||?1", [&id])?;
                let raw: String = tx.query_row(
                    "SELECT step_outputs FROM workflow_runs WHERE id=?1 AND current_step=?2",
                    params![id, step],
                    |r| r.get(0),
                )?;
                let mut outputs: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
                if let Some(o) = outputs.as_object_mut() {
                    o.insert(step.clone(), output.clone());
                    o.insert("__last".into(), output);
                }

                tx.execute(
                    "INSERT INTO workflow_step_log(run_id, step_id, started_at, ended_at, result,
                        output)
                     VALUES(?1,?2,?3,?3,?4,?5)",
                    params![id, step, now, res, outputs[&step].to_string()],
                )?;

                let terminal = next == DONE || next == BLOCKED;
                let state = if next == DONE {
                    "done"
                } else if next == BLOCKED {
                    "blocked"
                } else {
                    "running"
                };
                tx.execute(
                    "UPDATE workflow_runs SET revision=revision+1,
                        blocked_step=CASE WHEN ?5='blocked' AND ?9 THEN current_step END,
                        current_step = ?2, phase = ?3,
                        iterations = iterations + 1, step_outputs = ?4, state = ?5,
                        updated_at = ?6, finished_at = CASE WHEN ?7 = 1 AND ?5 = 'done'
                            THEN ?6 ELSE finished_at END,
                        held_since_ms = CASE WHEN ?5 = 'blocked'
                            THEN COALESCE(held_since_ms, ?8) END,
                        held_ms=held_ms+CASE WHEN ?5='blocked' THEN 0 ELSE MAX(?8-COALESCE(held_since_ms,?8),0) END, error=NULL
                     WHERE id = ?1",
                    params![
                        id,
                        if terminal { None } else { Some(next.clone()) },
                        phase,
                        outputs.to_string(),
                        state,
                        now,
                        terminal as i64,
                        now_ms,
                        retryable
                    ],
                )?;

                let mut st = tx.prepare(&format!("{SELECT} WHERE id = ?1"))?;
                let mut rows = st.query([&id])?;
                let r = rows
                    .next()?
                    .ok_or_else(|| penelope_store::StoreError::other("run introuvable"))?;
                row_to_run(r).map_err(penelope_store::StoreError::from)
            })
            .await
    }

    /// Répertoire de travail du run, connu une fois le run créé.
    pub async fn set_workdir(&self, run_id: &str, workdir: &str) -> penelope_store::Result<()> {
        let (id, w) = (run_id.to_string(), workdir.to_string());
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE workflow_runs SET workdir = ?2 WHERE id = ?1",
                    params![id, w],
                )?;
                Ok(())
            })
            .await
    }

    /// Oublie le répertoire de travail d'un run, une fois nettoyé.
    pub async fn forget_workdir(&self, run_id: &str) -> penelope_store::Result<()> {
        let id = run_id.to_string();
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE workflow_runs SET workdir = NULL WHERE id = ?1",
                    params![id],
                )?;
                Ok(())
            })
            .await
    }

    /// Dépense du run, recalculée depuis le ledger d'usage : tokens facturés et tokens
    /// servis depuis le cache, à part (#337).
    pub async fn set_spent(
        &self,
        run_id: &str,
        usd: f64,
        tokens: u64,
        cached: u64,
    ) -> penelope_store::Result<()> {
        let id = run_id.to_string();
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE workflow_runs SET spent_usd = ?2, spent_tokens = ?3,
                        spent_cached_tokens = ?4 WHERE id = ?1",
                    params![id, usd, tokens as i64, cached as i64],
                )?;
                Ok(())
            })
            .await
    }

    /// Relève le plafond d'itérations d'un run, pour lui seul (#337).
    pub async fn set_max_iterations(&self, run_id: &str, max: u32) -> penelope_store::Result<()> {
        let id = run_id.to_string();
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE workflow_runs SET max_iterations = ?2 WHERE id = ?1",
                    params![id, max as i64],
                )?;
                Ok(())
            })
            .await
    }

    /// Pose l'état d'un run. Le temps passé `paused` ou `blocked` est compté à l'entrée
    /// et versé à `held_ms` à la sortie : la durée maximale ne mesure que le travail
    /// (#337). SQLite lit l'ancienne ligne dans tout le `SET`.
    pub async fn set_state(
        &self,
        run_id: &str,
        state: RunState,
        error: Option<&str>,
    ) -> penelope_store::Result<()> {
        let run = self
            .get(run_id)
            .await?
            .ok_or_else(|| penelope_store::StoreError::other("run absent"))?;
        self.transition(&run, state, error).await
    }
    pub async fn transition(
        &self,
        run: &Run,
        state: RunState,
        error: Option<&str>,
    ) -> penelope_store::Result<()> {
        if state == RunState::Cancelled {
            return self.cancel_tree(run).await;
        }
        let revision = run.revision;
        let run_id = &run.id;
        let (id, s, e, now, now_ms) = (
            run_id.to_string(),
            state.as_str().to_string(),
            error.map(String::from),
            self.clock.now_rfc3339(),
            self.clock.now_ms(),
        );
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE workflow_runs SET revision=revision+1, state = ?2,
                        error = CASE WHEN ?2='running' THEN ?3 ELSE COALESCE(?3, error) END,
                        updated_at = ?4,
                        finished_at = CASE WHEN ?2 IN ('done','failed','cancelled') THEN ?4
                                           ELSE finished_at END,
                        held_ms = held_ms + CASE
                            WHEN ?2 NOT IN ('paused','blocked') AND held_since_ms IS NOT NULL
                            THEN MAX(?5 - held_since_ms, 0) ELSE 0 END,
                        held_since_ms = CASE WHEN ?2 IN ('paused','blocked')
                            THEN COALESCE(held_since_ms, ?5) ELSE NULL END
                     WHERE id = ?1 AND revision=?6 AND state IN ('running','paused','blocked')
                       AND (?2 NOT IN ('done','failed') OR state='running')
                       AND (?2!='running' OR (state IN ('paused','blocked') AND current_step IS NOT NULL
                         AND NOT EXISTS(SELECT 1 FROM kv WHERE k='wf.held.'||?1)))",
                    params![id, s, e, now, now_ms,revision],
                )?;
                if tx.changes() == 0 {
                    return Err(penelope_store::StoreError::other(
                        "transition refusée : état final ou étape absente",
                    ));
                }
                Ok(())
            })
            .await
    }

    /// Applique une opération de contrôle.
    pub async fn control(&self, run_id: &str, op: &Control) -> penelope_store::Result<RunState> {
        let run = self
            .get(run_id)
            .await?
            .ok_or_else(|| penelope_store::StoreError::other("run absent"))?;
        self.control_visit(&run, op).await
    }
    pub async fn control_visit(&self, run: &Run, op: &Control) -> penelope_store::Result<RunState> {
        let state = match op {
            Control::Pause => RunState::Paused,
            Control::Resume => RunState::Running,
            Control::Cancel => RunState::Cancelled,
            Control::RetryStep | Control::SkipStep | Control::Goto(_) => RunState::Running,
        };
        match op {
            Control::SkipStep => {
                return Err(penelope_store::StoreError::other(
                    "transition de saut requise",
                ));
            }
            Control::Goto(step) => self.redirect(run, Some(step.clone())).await?,
            Control::RetryStep => self.redirect(run, None).await?,
            _ => self.transition(run, state, None).await?,
        }
        Ok(state)
    }

    /// Reprise après crash : tout run `running` redevient candidat, à son étape courante.
    pub async fn recover_on_boot(&self) -> penelope_store::Result<Vec<Run>> {
        self.store
            .read(|c| {
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE state IN ('running','blocked') ORDER BY started_at"
                ))?;
                let rows = st.query_map([], row_to_run)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await
    }

    /// Journal d'un run (`penelope wf trace`).
    pub async fn trace(&self, run_id: &str) -> penelope_store::Result<Vec<Value>> {
        let id = run_id.to_string();
        self.store
            .read(move |c| {
                let mut st = c.prepare(
                    "SELECT step_id, attempt, started_at, ended_at, result, output, error
                     FROM workflow_step_log WHERE run_id = ?1 ORDER BY id",
                )?;
                let rows = st.query_map([&id], |r| {
                    Ok(json!({
                        "step": r.get::<_, String>(0)?,
                        "attempt": r.get::<_, i64>(1)?,
                        "startedAt": r.get::<_, String>(2)?,
                        "endedAt": r.get::<_, Option<String>>(3)?,
                        "result": r.get::<_, Option<String>>(4)?,
                        "output": r.get::<_, Option<String>>(5)?
                            .and_then(|s| serde_json::from_str::<Value>(&s).ok()),
                        "error": r.get::<_, Option<String>>(6)?,
                    }))
                })?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await
    }

    /// Nettoyage des workspaces éphémères (§12.7 : 7 jours après `$done`).
    pub async fn expired_workspaces(
        &self,
        retention_days: i64,
    ) -> penelope_store::Result<Vec<(String, String)>> {
        let cutoff = (self.clock.now_utc() - chrono::Duration::days(retention_days))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        self.store
            .read(move |c| {
                let mut st = c.prepare(
                    "SELECT id, workdir FROM workflow_runs
                     WHERE workdir IS NOT NULL AND finished_at IS NOT NULL AND finished_at < ?1",
                )?;
                let rows = st.query_map([cutoff], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await
    }

    /// Workspaces des runs encore vivants, y compris ceux en pause : ils ne
    /// relèvent pas de la rétention des runs terminés (issue #177).
    pub async fn active_workspaces(
        &self,
    ) -> penelope_store::Result<Vec<(String, RunState, String)>> {
        self.store
            .read(|c| {
                let mut st = c.prepare(
                    "SELECT id, state, workdir FROM workflow_runs
                     WHERE workdir IS NOT NULL AND state IN ('running','paused','blocked')",
                )?;
                let rows = st.query_map([], |r| {
                    let state: String = r.get(1)?;
                    Ok((
                        r.get::<_, String>(0)?,
                        RunState::parse(&state).expect("état filtré par la requête"),
                        r.get::<_, String>(2)?,
                    ))
                })?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row?);
                }
                Ok(out)
            })
            .await
    }

    /// Admission d'un nouveau run selon la politique de concurrence (§12.2).
    pub async fn admit(
        &self,
        workflow_id: &str,
        max_concurrent: u32,
        admission: &str,
    ) -> penelope_store::Result<Admission> {
        let id = workflow_id.to_string();
        let active: i64 = self
            .store
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM workflow_runs
                     WHERE workflow_id = ?1 AND state IN ('running','paused','blocked')",
                    [id],
                    |r| r.get(0),
                )?)
            })
            .await?;
        if (active as u32) < max_concurrent.max(1) {
            return Ok(Admission::Start);
        }
        Ok(match admission {
            "parallel" => Admission::Start,
            "drop" => Admission::Drop,
            "coalesce" => Admission::Coalesce,
            _ => Admission::Hold,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Start,
    Hold,
    Coalesce,
    Drop,
}

const SELECT: &str = "SELECT id, workflow_id, session_id, params, state, current_step, phase,
     iterations, max_iterations, step_outputs, workdir, spent_usd, spent_tokens, started_at,
     finished_at, result, error, parent_run, depth, spent_cached_tokens, held_ms, held_since_ms, revision, blocked_step, definition
     FROM workflow_runs";

fn row_to_run(r: &penelope_store::rusqlite::Row<'_>) -> penelope_store::rusqlite::Result<Run> {
    let params_s: String = r.get(3)?;
    let state: String = r.get(4)?;
    let outputs: String = r.get(9)?;
    Ok(Run {
        id: r.get(0)?,
        workflow_id: r.get(1)?,
        session_id: r.get(2)?,
        params: serde_json::from_str(&params_s).unwrap_or(json!({})),
        state: RunState::parse(&state).unwrap_or(RunState::Failed),
        current_step: r.get(5)?,
        phase: r.get(6)?,
        iterations: r.get::<_, i64>(7)? as u32,
        max_iterations: r.get::<_, i64>(8)? as u32,
        step_outputs: serde_json::from_str(&outputs).unwrap_or(json!({})),
        workdir: r.get(10)?,
        spent_usd: r.get(11)?,
        spent_tokens: r.get::<_, i64>(12)? as u64,
        started_at: r.get(13)?,
        finished_at: r.get(14)?,
        result: r.get(15)?,
        error: r.get(16)?,
        parent_run: r.get(17)?,
        depth: r.get::<_, i64>(18)? as u32,
        spent_cached_tokens: r.get::<_, i64>(19)? as u64,
        held_ms: r.get(20)?,
        held_since_ms: r.get(21)?,
        revision: r.get(22)?,
        blocked_step: r.get(23)?,
        definition: r.get(24)?,
    })
}

/// Vérifie les bornes d'un run avant de continuer (§12.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Limit {
    Ok,
    IterationsExhausted,
    BudgetUsd,
    BudgetTokens,
    BudgetCachedTokens,
    WallClock,
}

/// Temps de travail d'un run à `now_ms` : depuis son départ, moins le temps passé
/// `paused` ou `blocked`, attente en cours comprise (#337).
pub fn work_ms(run: &Run, now_ms: i64) -> i64 {
    let started = chrono::DateTime::parse_from_rfc3339(&run.started_at)
        .map(|d| d.timestamp_millis())
        .unwrap_or(now_ms);
    let holding = run.held_since_ms.map_or(0, |h| (now_ms - h).max(0));
    (now_ms - started - run.held_ms - holding).max(0)
}

pub fn check_limits(run: &Run, budget: &crate::model::Budget, now_ms: i64) -> Limit {
    if run.iterations >= run.max_iterations {
        return Limit::IterationsExhausted;
    }
    if budget.max_usd > 0.0 && run.spent_usd >= budget.max_usd {
        return Limit::BudgetUsd;
    }
    if budget.max_tokens > 0 && run.spent_tokens >= budget.max_tokens {
        return Limit::BudgetTokens;
    }
    if budget.max_cached_tokens > 0 && run.spent_cached_tokens >= budget.max_cached_tokens {
        return Limit::BudgetCachedTokens;
    }
    if budget.max_wall_ms > 0 && work_ms(run, now_ms) >= budget.max_wall_ms as i64 {
        return Limit::WallClock;
    }
    Limit::Ok
}

/// Consommation d'un run face à chacun de ses plafonds, en une ligne (#337) :
/// `durée 12/120 min · tokens 31 k/2 M · cache 1,2 M · coût 0,40/5,00 $ · itérations 7/40`.
/// `waited_ms` : l'attente du propriétaire, déjà retirée de la durée par le pilote.
pub fn budget_line(run: &Run, b: &crate::model::Budget, now_ms: i64, waited_ms: i64) -> String {
    let minutes = (work_ms(run, now_ms) - waited_ms).max(0) / 60_000;
    let cap = |max: String, unlimited: bool| {
        if unlimited {
            String::new()
        } else {
            format!("/{max}")
        }
    };
    let mut parts = vec![
        format!(
            "durée {minutes}{} min",
            cap((b.max_wall_ms / 60_000).to_string(), b.max_wall_ms == 0)
        ),
        format!(
            "tokens {}{}",
            tokens_short(run.spent_tokens),
            cap(tokens_short(b.max_tokens), b.max_tokens == 0)
        ),
    ];
    if run.spent_cached_tokens > 0 || b.max_cached_tokens > 0 {
        parts.push(format!(
            "cache {}{}",
            tokens_short(run.spent_cached_tokens),
            cap(tokens_short(b.max_cached_tokens), b.max_cached_tokens == 0)
        ));
    }
    parts.push(format!(
        "coût {:.2}{} $",
        run.spent_usd,
        cap(format!("{:.2}", b.max_usd), b.max_usd <= 0.0)
    ));
    parts.push(format!(
        "itérations {}/{}",
        run.iterations, run.max_iterations
    ));
    parts.join(" · ")
}

/// `950`, `31 k`, `1,2 M` : un nombre de tokens qui se lit d'un coup d'œil.
pub fn tokens_short(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{} k", n / 1_000),
        _ => {
            let tenths = n / 100_000;
            if tenths.is_multiple_of(10) {
                format!("{} M", tenths / 10)
            } else {
                format!("{},{} M", tenths / 10, tenths % 10)
            }
        }
    }
}

#[cfg(test)]
mod tests;
