//! Transitions durables qui portent sur plusieurs lignes.
use super::*;
use penelope_store::{Result, StoreError};

/// Identité d'une visite en cours, transportable dans une transaction différée.
pub struct Visit {
    id: String,
    revision: i64,
}

impl Run {
    pub fn visit(&self) -> Visit {
        Visit {
            id: self.id.clone(),
            revision: self.revision,
        }
    }
}

impl Visit {
    pub fn ensure_active(&self, tx: &penelope_store::rusqlite::Transaction<'_>) -> Result<()> {
        self.ensure_visit(tx, false)
    }
    pub(super) fn ensure_visit(
        &self,
        tx: &penelope_store::rusqlite::Transaction<'_>,
        skip: bool,
    ) -> Result<()> {
        let active: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM workflow_runs
             WHERE id=?1 AND revision=?2 AND (state='running' OR (?3 AND state IN ('paused','blocked'))) AND current_step IS NOT NULL
             AND NOT EXISTS(SELECT 1 FROM kv WHERE k='wf.held.'||?1))",
            params![self.id, self.revision,skip],
            |row| row.get(0),
        )?;
        if active {
            Ok(())
        } else {
            Err(StoreError::other("visite périmée"))
        }
    }
}

impl RunStore {
    pub async fn family(&self, id: &str) -> Result<Vec<String>> {
        let id = id.to_owned();
        self.store
            .read(move |c| {
                let mut stmt = c.prepare(&format!("{TREE} SELECT id FROM family"))?;
                Ok(stmt
                    .query_map([id], |row| row.get(0))?
                    .collect::<std::result::Result<_, _>>()?)
            })
            .await
    }

    pub(super) async fn cancel_tree(&self, run: &Run) -> Result<()> {
        let (id, revision) = (run.id.clone(), run.revision);
        let now = self.clock.now_rfc3339();
        self.store
            .write(move |tx| {
                let active: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM workflow_runs
                 WHERE id=?1 AND revision=?2 AND state IN ('running','paused','blocked'))",
                    params![id,revision],
                    |r| r.get(0),
                )?;
                if !active {
                    return Err(StoreError::other("run absent ou déjà terminé"));
                }
                let cancel = format!(
                    "{TREE} UPDATE workflow_runs SET state='cancelled', revision=revision+1,
                 finished_at=?2, updated_at=?2,
                 error=CASE WHEN id=?1 THEN 'annulé par le propriétaire' ELSE 'parent annulé' END
                 WHERE id IN (SELECT id FROM family) AND state IN ('running','paused','blocked')"
                );
                tx.execute(&cancel, params![id, now])?;
                let clear =
                    format!("{TREE} DELETE FROM kv WHERE k IN (SELECT 'wf.held.'||id FROM family UNION ALL SELECT 'wf.checkpoint.'||id FROM family)");
                tx.execute(&clear, [id])?;
                Ok(())
            })
            .await
    }

    pub async fn waiters(&self) -> Result<Vec<Run>> {
        self.store
            .read(|c| {
                let mut query = c.prepare(&format!(
                    "{SELECT} WHERE state='paused' AND EXISTS
                 (SELECT 1 FROM kv WHERE k='wf.held.'||workflow_runs.id)
                 ORDER BY started_at,rowid"
                ))?;
                Ok(query
                    .query_map([], row_to_run)?
                    .collect::<std::result::Result<_, _>>()?)
            })
            .await
    }

    /// Une transition bloquée a déjà incrémenté iterations. Une relance explicite
    /// utilise donc une nouvelle visite, sans réutiliser les effets précédents.
    pub async fn redirect(&self, run: &Run, target: Option<String>) -> Result<()> {
        let run = run.clone();
        let now = self.clock.now_rfc3339();
        let ms = self.clock.now_ms();
        self.store
            .write(move |tx| {
                let changed = tx.execute(
                    "UPDATE workflow_runs SET current_step=COALESCE(?2,current_step,blocked_step),
                 blocked_step=NULL, state='running',revision=revision+1,updated_at=?3,error=NULL,
                 held_ms=held_ms+MAX(?4-COALESCE(held_since_ms,?4),0),held_since_ms=NULL
                 WHERE id=?1 AND revision=?5 AND state IN ('running','paused','blocked')
                 AND COALESCE(?2,current_step,blocked_step) IS NOT NULL
                 AND NOT EXISTS(SELECT 1 FROM kv WHERE k='wf.held.'||?1)",
                    params![run.id, target, now, ms, run.revision],
                )?;
                if changed != 1 {
                    return Err(StoreError::other("visite périmée ou étape non récupérable"));
                }
                tx.execute("DELETE FROM kv WHERE k='wf.checkpoint.'||?1", [&run.id])?;
                if target.is_none() {
                    prepare_retry(tx, &run)?;
                }
                Ok(())
            })
            .await
    }

    /// Une seule transaction libère la place et son marqueur de file.
    pub async fn admit_waiter(&self, run: &Run, limit: u32) -> Result<()> {
        let id = run.id.clone();
        let now = self.clock.now_rfc3339();
        let ms = self.clock.now_ms();
        self.store
            .write(move |tx| {
                let key = format!("wf.held.{id}");
                let n = tx.execute(
                    "UPDATE workflow_runs SET state='running',revision=revision+1,error=NULL,
                 updated_at=?2, held_ms=held_ms+MAX(?3-COALESCE(held_since_ms,?3),0),
                 held_since_ms=NULL
                 WHERE id=?1 AND state='paused' AND current_step IS NOT NULL
                 AND EXISTS(SELECT 1 FROM kv WHERE k=?4)
                 AND (SELECT count(*) FROM workflow_runs b
                      WHERE b.workflow_id=workflow_runs.workflow_id
                      AND b.state IN ('running','paused','blocked')
                      AND NOT EXISTS(SELECT 1 FROM kv WHERE k='wf.held.'||b.id)) < ?5",
                    params![id, now, ms, key, limit.max(1)],
                )?;
                if n == 1 {
                    tx.execute("DELETE FROM kv WHERE k=?1", [key])?;
                }
                Ok(())
            })
            .await
    }
}

/// Les choix et les tentatives sont modifiés dans la même transaction que le curseur.
fn prepare_retry(tx: &penelope_store::rusqlite::Transaction<'_>, run: &Run) -> Result<()> {
    if let Some(step) = &run.current_step {
        let key = |what: &str| format!("wf.{what}.{}.{step}.{}", run.id, run.iterations);
        let attempt = key("attempt");
        let n = penelope_store::kv_get(tx, &attempt)?
            .map(|v| v.parse::<u32>())
            .transpose()
            .map_err(|_| StoreError::other("tentative illisible"))?
            .unwrap_or_default();
        let next = n
            .checked_add(1)
            .ok_or_else(|| StoreError::other("trop de tentatives"))?;
        for what in [
            "agent", "answer", "asked", "asked_at", "wait", "child", "approval",
        ] {
            tx.execute(
                "DELETE FROM kv WHERE k=?1 OR instr(k,?1||'.')=1",
                [key(what)],
            )?;
        }
        penelope_store::kv_set(tx, &attempt, &next.to_string())?;
    } else if let Some(step) = &run.blocked_step {
        // Reprendre une liste figée sans rejouer les éléments déjà livrés.
        let copied = tx.execute(
            "INSERT INTO workflow_items(run_id,step_id,visit,idx,item,label,state,child_run,attempts,error,started_at,ended_at)
             SELECT run_id,step_id,?3,idx,item,label,
                    CASE WHEN state='failed' THEN 'todo' ELSE state END,
                    CASE WHEN state!='failed' THEN child_run END,attempts,NULL,
                    CASE WHEN state!='failed' THEN started_at END,
                    CASE WHEN state!='failed' THEN ended_at END
             FROM workflow_items WHERE run_id=?1 AND step_id=?2 AND visit=?3-1",
            params![run.id, step, run.iterations],
        )?;
        if copied > 0 {
            penelope_store::kv_set(
                tx,
                &format!("wf.foreach.{}.{step}.{}", run.id, run.iterations),
                "1",
            )?;
        }
    }
    Ok(())
}

const TREE: &str = "WITH RECURSIVE family(id) AS (
    SELECT id FROM workflow_runs WHERE id=?1 UNION
    SELECT r.id FROM workflow_runs r JOIN family f ON r.parent_run=f.id)";
