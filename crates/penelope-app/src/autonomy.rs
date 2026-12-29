//! Autonomie d’un run (#346, #546). Aucun droit supplémentaire sur les outils.
//!
//! ```text
//!  run ──► wf.autonomous.<run> = 1 | 0 ?   le propriétaire l'a décidé (`wf control`)
//!   │            sinon
//!   ├──► settings.autonomous du workflow ?   déclaré (`backlog`)
//!   │            sinon
//!   └──► même question pour le parent        un sous-run `tache` suit sa série
//! ```
//!
//! Le mode ne remplace jamais une approbation explicite.

use crate::services::Services;

/// Profondeur maximale suivie dans la chaîne des parents ; celle des sous-workflows est
/// bornée bien en dessous.
const MAX_CHAIN: usize = 8;

/// Le choix du propriétaire pour un run : `"1"` autonome, `"0"` supervisé.
pub fn key(run_id: &str) -> String {
    format!("wf.autonomous.{run_id}")
}

/// Le run `run_id` est-il autonome : par décision du propriétaire, par son workflow, ou
/// par celui d'un parent. Une lecture qui échoue vaut « non » : le doute demande.
pub async fn is_autonomous(s: &Services, run_id: &str) -> bool {
    let mut current = Some(run_id.to_string());
    for _ in 0..MAX_CHAIN {
        let Some(id) = current.take() else {
            return false;
        };
        let Ok(value) = s.kv_get(&key(&id)).await else {
            return false;
        };
        match value.as_deref() {
            Some("1") => return true,
            Some("0") => return false,
            Some(_) => return false,
            None => {}
        }
        let Ok(Some(run)) = s.runs.get(&id).await else {
            return false;
        };
        if s.workflows
            .get(&run.workflow_id)
            .is_some_and(|w| w.settings.autonomous)
        {
            return true;
        }
        current = run.parent_run;
    }
    false
}

/// Fixe le choix du propriétaire pour un run (et, par la chaîne, ses sous-runs).
pub async fn set(s: &Services, run_id: &str, autonomous: bool) -> anyhow::Result<()> {
    s.kv_set(&key(run_id), if autonomous { "1" } else { "0" })
        .await
}
