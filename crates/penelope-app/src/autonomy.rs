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
    checked(s, run_id).await.unwrap_or(false)
}

/// Un état illisible exige de demander, même si la session est en mode auto.
pub async fn checked(s: &Services, run_id: &str) -> Option<bool> {
    let mut current = run_id.to_owned();
    for _ in 0..MAX_CHAIN {
        match s.kv_get(&key(&current)).await.ok()?.as_deref() {
            Some("1") => return Some(true),
            Some("0") => return Some(false),
            Some(_) => return None,
            None => {}
        }
        let run = s.runs.get(&current).await.ok()??;
        // Un rechargement du registre ne change pas le mode d'un run lancé.
        if let Some(raw) = &run.definition {
            let wf = penelope_workflow::Workflow::from_json(raw).ok()?;
            if wf.settings.autonomous {
                return Some(true);
            }
        }
        let Some(parent) = run.parent_run else {
            return Some(false);
        };
        current = parent;
    }
    None
}

/// Fixe le choix du propriétaire pour un run (et, par la chaîne, ses sous-runs).
pub async fn set(s: &Services, run_id: &str, autonomous: bool) -> anyhow::Result<()> {
    s.kv_set(&key(run_id), if autonomous { "1" } else { "0" })
        .await
}
