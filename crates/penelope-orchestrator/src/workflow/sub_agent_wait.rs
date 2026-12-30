//! Un sous-agent en arrière-plan devant une carte (#422) : au lieu d'échouer, il pose la
//! carte au propriétaire, en disant qu'elle vient de lui et de quelle tâche, passe son job
//! en `input_required`, et attend la décision. Accordé, il reprend où il était ; refusé
//! ou expiré, il reçoit le refus comme résultat d'outil et continue ou conclut.
//!
//! Aucun tour du parent n'est lancé pendant l'attente : la garde de #396 (pas de réveil
//! avec une carte en attente) tient, et `job_status` montre l'état. La conversation du
//! sous-agent vit dans le daemon : un redémarrage pendant l'attente fait échouer le job
//! en le disant (`LOST_WAITING_ON_BOOT`). Arrêté ou perdu, sa demande est retirée
//! (`crate::withdrawn`, #464) : sa carte ne reste pas cliquable pour rien.
//!
//! Un sous-agent sans job (étape d'un run, appel attendu par son tour) attend de la même
//! façon (#545) : avant, il échouait en laissant sa demande en attente, et l'accord du
//! propriétaire n'allait nulle part. Sa demande porte la clé [`DIRECT`] ; elle vaut tant
//! que l'attente vit dans ce processus ([`is_waiting`]).

use super::*;
use penelope_executor::jobs;

/// Battement de la lecture de la décision.
const POLL: Duration = Duration::from_millis(250);

/// Valeur de `approval.child.<id>` pour un sous-agent sans job.
pub(crate) const DIRECT: &str = "direct";

/// Les demandes qu'un sous-agent sans job attend en ce moment dans ce processus.
static LIVE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Un sous-agent sans job attend-il encore cette décision ? Non après un redémarrage ou
/// une étape arrêtée par son délai : la demande n'a plus de demandeur.
pub(crate) fn is_waiting(approval_id: &str) -> bool {
    LIVE.lock()
        .map(|l| l.iter().any(|id| id == approval_id))
        .unwrap_or(true)
}

/// L'attente, retirée de [`LIVE`] même si sa tâche est abandonnée.
struct Live<'a>(&'a str);

impl<'a> Live<'a> {
    fn enter(id: &'a str) -> Live<'a> {
        if let Ok(mut l) = LIVE.lock() {
            l.push(id.to_string());
        }
        Live(id)
    }
}

impl Drop for Live<'_> {
    fn drop(&mut self) {
        if let Ok(mut l) = LIVE.lock() {
            l.retain(|id| id != self.0);
        }
    }
}

pub(super) struct Waiting<'a> {
    /// Le job d'arrière-plan qui porte le sous-agent, s'il y en a un.
    pub job: Option<&'a str>,
    pub run_id: Option<&'a str>,
    pub kind: &'a str,
    pub task: &'a str,
    pub approval_id: &'a str,
}

async fn send_card_once(d: &Context, run_id: Option<&str>, approval_id: &str) {
    let s = &d.services;
    let key = format!("wf.approval_sent.{approval_id}");
    if s.kv_get(&key).await.ok().flatten().is_some() {
        return;
    }
    let Some(m) = d.workflows.ports.messenger.get() else {
        return;
    };
    let origin = match run_id {
        Some(r) => origin_of(s, r).await,
        None => penelope_app::helpers::owner_origin_of(s),
    };
    if m.send_approval(&origin, approval_id).await.is_ok() {
        let _ = s.kv_set(&key, "1").await;
    }
}

/// Attend la décision du propriétaire. `Err` : le sous-agent a été arrêté pendant
/// l'attente.
pub(super) async fn await_owner(
    d: &Context,
    w: Waiting<'_>,
    cancel: &CancelToken,
) -> Result<(), String> {
    let s = &d.services;
    let store = jobs::store(s);
    if w.job.is_none() && d.workflows.ports.messenger.get().is_none() {
        // Sans canal (process enfant), personne ne verrait la carte : l'attendre
        // tiendrait le tour pour rien.
        if let Some(a) = s.approvals.get(w.approval_id).await.ok().flatten() {
            let why = "le sous-agent qui la posait ne peut pas attendre ici";
            let _ = crate::withdrawn::withdraw(s, None, &a, why).await;
        }
        return Err("le sous-agent a demandé un outil soumis à approbation".into());
    }
    let _live = Live::enter(w.approval_id);
    let _ = s
        .kv_set(
            &jobs::child_approval_key(w.approval_id),
            w.job.unwrap_or(DIRECT),
        )
        .await;
    let _ = s.approvals.note_child(w.approval_id, w.kind, w.task).await;
    if let Some(job) = w.job {
        let _ = store.set_waiting(job, true).await;
    }
    send_card_once(d, w.run_id, w.approval_id).await;
    tracing::info!(
        job = w.job.unwrap_or(DIRECT),
        approval = w.approval_id,
        "sous-agent en attente d'accord"
    );
    loop {
        let asked = s.approvals.get(w.approval_id).await.ok().flatten();
        let pending = asked
            .as_ref()
            .is_some_and(|a| a.state == penelope_hitl::ApprovalState::Pending);
        if cancel.is_cancelled() {
            // Plus personne n'attend cette décision : la carte est retirée tout de suite,
            // elle ne reste pas cliquable pour rien (#464).
            if let Some(a) = asked.filter(|_| pending) {
                let messenger = d.workflows.ports.messenger.get();
                let why = "le sous-agent qui la posait a été arrêté";
                let _ = crate::withdrawn::withdraw(s, messenger.as_deref(), &a, why).await;
            }
            return Err("sous-agent interrompu pendant l'attente de ton accord".into());
        }
        if !pending {
            break;
        }
        tokio::time::sleep(POLL).await;
    }
    if let Some(job) = w.job {
        let _ = store.set_waiting(job, false).await;
    }
    Ok(())
}
