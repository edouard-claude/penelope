//! Ordonnanceur (§12.9, §6.9) : les déclencheurs enregistrés battent enfin.
//!
//! ```text
//! toutes les 10 s
//!   ├─ intentions échues ─────────────► expirées
//!   ├─ schedules dus (cron, interval) ─► cible
//!   ├─ mcp_poll dus ──► outil MCP en lecture ─► éléments nouveaux ou modifiés ─► cible
//!   ├─ watch_file ────► fichier modifié ────────────────────────────────────────► cible
//!   ├─ event ─────────► rattrapage des événements manqués ──► cible
//!   └─ mcp_subscribe ─► ressource MCP abonnée, relue sur notification (fenêtre) ─► cible
//!
//! hors du battement
//!   event ──► réveil après commit, relecture durable par règle ──► cible
//!   webhook ─► POST signé reçu par `webhook_server` (127.0.0.1 par défaut, #294) ──► cible
//!
//! cible  prompt  ─► tour « déclencheur » dans une session neuve à chaque exécution, réponse
//!                   dans le chat (ou le sujet) d'origine ; échec ou annulation : alerte
//!        notify  ─► message direct au propriétaire, sans modèle
//! ```
//!
//! Un schedule `once` (rappel daté) passe en `done` après son tir. Un tir manqué pendant
//! un arrêt ou une veille part une fois au redémarrage ou au réveil, jamais en rafale, et
//! dit l'heure à laquelle il était prévu (`wake.rs`, #228). Pendant les heures calmes du
//! propriétaire, une planification sans `urgent` reste due et part à la fin de la plage,
//! par le même chemin, groupée avec les autres (`quiet.rs`, #296).

use crate::agents::Context;
use penelope_app::bus::ChannelDelivery;
use penelope_app::bus::Origin;
use penelope_app::helpers::owner_origin_of;
use penelope_app::ports::{McpAdmin, Messenger, Slot};
use penelope_app::services::Services;
use penelope_kernel::schedules::{PolledItem, Schedule, TargetKind, TriggerKind};
use penelope_kernel::session::SessionKind;
use penelope_kernel::turn::TurnKind;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// Période de l'ordonnanceur.
pub const TICK: Duration = Duration::from_secs(10);

/// Branchements que l'ordonnanceur reçoit de la composition : canal du propriétaire,
/// livraison des alertes, MCP pour le digest. Lus au moment de s'en servir.
#[derive(Clone, Default)]
pub struct Ports {
    pub messenger: Slot<dyn Messenger>,
    pub delivery: Slot<dyn ChannelDelivery>,
    pub mcp: Slot<dyn McpAdmin>,
    pub orchestrator: Slot<dyn penelope_executor::executor::Orchestrator>,
}

/// Ce qu'un passage a fait, pour les journaux et les tests.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize)]
pub struct TickReport {
    pub fired: Vec<String>,
    pub errors: Vec<(String, String)>,
    pub intents_expired: usize,
    /// Planifications dues que les heures calmes retiennent (#296).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<String>,
}

/// Boucle de l'ordonnanceur, jusqu'à l'arrêt du daemon.
pub async fn scheduler_loop(d: Context, ports: Ports) {
    // La boîte de dépôt du vault passe à côté : une ingestion (résumé compris) ne doit pas
    // retarder un rappel.
    let inbox_busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut watch = WakeWatch::new(d.services.clock.now_ms());
    let mut live = d.services.events.subscribe();
    while !d.handle.is_shutting_down() {
        if penelope_app::vigilance::stopped(&d.services).await {
            tokio::time::sleep(TICK).await;
            continue;
        }
        // Au réveil, connexions vérifiées avant que rien ne parte (#228).
        wake_check(&d, &ports, &mut watch).await;
        if !inbox_busy.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let (d2, busy, messenger) = (d.clone(), inbox_busy.clone(), ports.messenger.clone());
            tokio::spawn(async move {
                match penelope_dream::ingest::scan_inbox(&d2.dream(), &messenger).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(fichiers = n, "boîte de dépôt du vault traitée"),
                    Err(e) => tracing::warn!(error = %e, "boîte de dépôt du vault"),
                }
                busy.store(false, std::sync::atomic::Ordering::SeqCst);
            });
        }
        let feed = Arc::new(DigestFeed {
            services: d.services.clone(),
            mcp: ports.mcp.clone(),
        });
        let dream = d.dream();
        let crons = penelope_dream::system_crons(&dream, feed, &ports.messenger, &ports.mcp);
        if let Err(e) = crons.await {
            tracing::warn!(error = %e, "consolidation ou digest programmés");
        }
        match tick_after(&d, &ports, watch.last()).await {
            Ok(r) if !r.fired.is_empty() || !r.errors.is_empty() => {
                tracing::info!(?r, "ordonnanceur")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "ordonnanceur"),
        }
        realtime::listen(&d, &ports, &mut live, TICK).await;
    }
}

/// Un passage.
pub async fn tick(d: &Context, ports: &Ports) -> anyhow::Result<TickReport> {
    tick_after(d, ports, None).await
}

/// Un passage, `wake` : la dernière sortie de veille, qui explique un créneau en retard.
pub async fn tick_after(
    d: &Context,
    ports: &Ports,
    wake: Option<Wake>,
) -> anyhow::Result<TickReport> {
    let s = &d.services;
    if penelope_app::vigilance::stopped(s).await {
        return Ok(TickReport::default());
    }
    let mcp = ports.mcp.get();
    if let Err(e) = penelope_app::vigilance::tick_with(
        s,
        mcp.as_deref()
            .map(|g| g as &dyn penelope_app::ports::McpGateway),
    )
    .await
    {
        tracing::warn!(error=%e,"veille différée");
    }
    if let Some(channel) = ports.messenger.get()
        && let Err(e) = penelope_app::vigilance::deliver(s, channel.as_ref()).await
    {
        tracing::warn!(error=%e,"avis de veille suspendu");
    }
    let mut report = TickReport {
        intents_expired: s.intents.expire_due().await?,
        ..Default::default()
    };

    rearm(d, ports).await?;
    // Les sessions des tirs et des runs finis se ferment ici (#459) ; un échec n'arrête
    // pas le passage.
    if let Err(error) = closing::close_finished(d).await {
        tracing::warn!(%error, "sessions finies non fermées");
    }
    let cfg = s.config.config();
    let tz = cfg.owner.timezone.clone();
    let quiet_range = cfg.quiet_range();
    drop(cfg);
    let mut batch = Batch::default();
    for sched in s.schedules.due().await? {
        if penelope_app::vigilance::schedule_stopped(s, &sched.target).await {
            continue;
        }
        // Heures calmes (#296) : un créneau sans `urgent` reste dû et partira au premier
        // passage après la plage, une fois, par le chemin des créneaux manqués.
        if quiet::holds(s, &sched) {
            quiet::mark_held(d, &sched).await?;
            if sched.kind == TriggerKind::McpPoll {
                quiet::accumulate(d, ports, &sched).await?;
            }
            report.held.push(sched.id.clone());
            continue;
        }
        // Les créneaux manqués ne partent qu'une fois : le suivant se compte depuis
        // maintenant. Le tir le dit, avec l'heure prévue (#228).
        let mut vars = BTreeMap::new();
        let range = quiet_range.as_ref().filter(|_| !sched.is_urgent());
        if let Some(mut late) = late_of(&sched, s.clock.now_ms(), &tz, wake, range) {
            if late.quiet {
                // Un sondage ne manque pas de créneaux : il rattrape tout d'un coup.
                if sched.kind == TriggerKind::McpPoll {
                    late.missed = 1;
                }
                vars.insert(
                    quiet::HELD.to_string(),
                    held_text(&late, s.clock.now_ms(), &tz),
                );
                quiet::clear_held(s, &sched.id).await;
            }
            vars.insert(LATE.to_string(), late_text(&late, s.clock.now_ms(), &tz));
        }
        let result = match sched.kind {
            TriggerKind::McpPoll => poll(d, ports, &sched, &vars, Some(&mut batch)).await,
            _ => fire(d, ports, &sched, &[], &vars, Some(&mut batch))
                .await
                .map(|_| true),
        };
        finish(d, ports, &sched, result, &mut report).await?;
    }

    // Fenêtre d'événements de ce passage : bornée au départ, pour qu'un événement écrit
    // pendant le passage soit vu au suivant plutôt que perdu.
    let from = event_cursor(d).await?;
    let to = last_event_id(d).await?;
    let schedules = s.schedules.list().await?;
    let events = if to > from
        && schedules
            .iter()
            .any(|r| r.state == "active" && r.kind == TriggerKind::McpSubscribe)
    {
        events_between(d, from, to).await?
    } else {
        Vec::new()
    };
    // Déclencheurs poussés retenus par les heures calmes (#296) : le curseur du journal
    // d'avant leur attente est gardé, et ils relisent tout depuis là à la fin de la plage.
    let pushed_from = s
        .kv_get(quiet::PUSHED_FROM)
        .await?
        .and_then(|v| v.parse::<i64>().ok());
    let mut catch_up: Option<Vec<penelope_kernel::event::Event>> = None;
    let mut still_held = false;
    for sched in schedules {
        if penelope_app::vigilance::schedule_stopped(s, &sched.target).await {
            continue;
        }
        if sched.state != "active"
            || !matches!(
                sched.kind,
                TriggerKind::WatchFile | TriggerKind::Event | TriggerKind::McpSubscribe
            )
        {
            continue;
        }
        if quiet::holds(s, &sched) {
            if pushed_from.is_none() && !still_held {
                s.kv_set(quiet::PUSHED_FROM, &from.to_string()).await?;
            }
            still_held = true;
            if sched.kind == TriggerKind::WatchFile {
                watch_file_seed(d, &sched).await?;
            }
            continue;
        }
        let held = pushed_from.is_some() && !sched.is_urgent();
        let vars = if held {
            quiet::pushed_vars(s)
        } else {
            BTreeMap::new()
        };
        let result = match sched.kind {
            TriggerKind::WatchFile => watch_file(d, ports, &sched, &vars, Some(&mut batch)).await,
            TriggerKind::Event => {
                let start = if held {
                    pushed_from.unwrap_or(from)
                } else {
                    from
                };
                realtime::dispatch(d, ports, &sched, start..=to, &vars, Some(&mut batch)).await
            }
            TriggerKind::McpSubscribe => {
                let window = match pushed_from {
                    Some(start) if held && start < from => {
                        if catch_up.is_none() {
                            catch_up = Some(events_between(d, start, to).await?);
                        }
                        catch_up.as_deref().unwrap_or_default()
                    }
                    _ => &events,
                };
                // À la fin de la plage, la ressource est relue tout de suite (#318) : les
                // notifications de la nuit sont vieilles, la fenêtre n'a rien à attendre.
                subscribe(d, ports, &sched, window, held, &vars, Some(&mut batch)).await
            }
            _ => continue,
        };
        match result {
            Ok(false) => {}
            other => finish(d, ports, &sched, other, &mut report).await?,
        }
    }
    if pushed_from.is_some() && !still_held {
        s.kv_delete(quiet::PUSHED_FROM).await?;
    }
    s.kv_set("scheduler.event_cursor", &to.to_string()).await?;
    cancelled_triggers(d, ports).await?;
    quiet::flush(d, ports, batch, &mut report).await?;
    Ok(report)
}

/// Une planification active sans prochain tir ne partirait plus jamais, sans erreur
/// (#458 : un calcul qui sortait sans résultat à l'heure ambiguë d'octobre). Chaque
/// passage, le premier après le démarrage compris, la recalcule ; si le calcul échoue
/// encore, `last_error` le dit et le propriétaire est prévenu, une fois.
async fn rearm(d: &Context, ports: &Ports) -> anyhow::Result<()> {
    let s = &d.services;
    let (rearmed, stuck) = s.schedules.rearm().await?;
    for sched in &rearmed {
        tracing::warn!(schedule = %sched.id, next = ?sched.next_run, "planification sans prochain tir : recalculée");
        let _ = s
            .events
            .append(penelope_kernel::event::EventDraft::new(
                "schedule.rearmed",
                json!({"schedule": sched.id, "next_run": sched.next_run}),
            ))
            .await;
    }
    for sched in &stuck {
        alert(d, ports, sched, penelope_kernel::schedules::NO_NEXT_RUN).await;
    }
    Ok(())
}

/// Exécution immédiate, hors calendrier (`schedule.run_now`).
pub async fn run_now(d: &Context, ports: &Ports, id: &str) -> anyhow::Result<Value> {
    let sched = d
        .services
        .schedules
        .get(id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("déclencheur introuvable : `{id}`"))?;
    anyhow::ensure!(
        !penelope_app::vigilance::schedule_stopped(&d.services, &sched.target).await,
        "autonomie suspendue"
    );
    // Un déclenchement manuel n'est jamais dédoublonné avec le passage prévu, ni avec une
    // relance précédente (« Relancer maintenant », issue #39).
    let manual: BTreeMap<String, String> = [(
        MANUAL.to_string(),
        penelope_kernel::ids::Ulid::new().to_string(),
    )]
    .into_iter()
    .collect();
    let result = match sched.kind {
        TriggerKind::McpPoll => poll(d, ports, &sched, &manual, None).await,
        // « Relire maintenant » : la ressource est relue sans attendre une notification ;
        // seuls ses éléments nouveaux tirent.
        TriggerKind::McpSubscribe => subscribe(d, ports, &sched, &[], true, &manual, None).await,
        _ => fire(d, ports, &sched, &[], &manual, None)
            .await
            .map(|_| true),
    };
    let mut report = TickReport::default();
    finish(d, ports, &sched, result, &mut report).await?;
    Ok(serde_json::to_value(report)?)
}

/// Variable d'un déclenchement manuel : rend sa clé de dédoublonnage unique.
const MANUAL: &str = "declenchement_manuel";

/// Enregistre le tir (ou l'erreur) et programme la suite.
pub(super) async fn finish(
    d: &Context,
    ports: &Ports,
    sched: &Schedule,
    result: anyhow::Result<bool>,
    report: &mut TickReport,
) -> anyhow::Result<()> {
    let s = &d.services;
    let error = match &result {
        Ok(_) => None,
        Err(e) => Some(e.to_string()),
    };
    // Seule une exécution menée à terme compte (issue #39) : un prompt déclenché ne l'est
    // qu'à la fin de son tour, un déclenchement en échec garde son erreur sans compter. Un
    // passage de sondage sans nouveauté compte, lui : il a fait tout son travail. Le passage
    // suivant est programmé dans tous les cas (aucun pour `watch_file` et `event`).
    let prompt = sched.target_kind() == Some(TargetKind::Prompt);
    match (&error, &result) {
        (None, Ok(true)) if prompt => s.schedules.advance(&sched.id, None).await?,
        (None, _) => {
            // Un sondage sans nouveauté d'un prompt en panne est son retour (#229).
            if let Some(failures) = s.schedules.mark_run(&sched.id, None).await?
                && prompt
            {
                recovered(d, ports, sched, failures).await;
            }
        }
        (Some(e), _) => {
            s.schedules.advance(&sched.id, Some(e)).await?;
            if prompt {
                alert(d, ports, sched, e).await;
            }
        }
    }
    match (&result, error) {
        (Ok(fired), None) => {
            if *fired {
                report.fired.push(sched.id.clone());
            }
            if *fired && sched.spec.get("once").and_then(|o| o.as_bool()) == Some(true) {
                s.schedules.set_state(&sched.id, "done").await?;
            }
        }
        (_, Some(e)) => {
            tracing::warn!(schedule = %sched.id, error = %e, "déclencheur en échec");
            report.errors.push((sched.id.clone(), e));
        }
        _ => {}
    }
    Ok(())
}

mod agenda;
mod closing;
mod digest;
mod fire;
mod origin;
mod outcome;
mod quiet;
mod realtime;
mod templating;
mod triggers;
mod wake;
mod webhook;
pub use digest::{DigestFeed, digest_inputs, digest_inputs_with};
use fire::fire;
pub use fire::{alert, create, label, recovered};
pub use origin::{destination, due_today, listing, place_name, relocate, retarget};
use origin::{due_today_dated, target_origin};
use outcome::{cancelled_triggers, save_state};
pub use outcome::{
    final_already_sent, may_end_silent, repeats, scheduled_turn, trigger_outcome,
    trigger_outcome_of,
};
use quiet::Batch;
use templating::{items_lines, substitute, tool_payload};
pub use triggers::mcp_subscribe::{SubscribeState, resource_payload, subscription_state};
use triggers::{
    backfills, event, event_cursor, events_between, fetch, last_event_id, poll, retriggers,
    subscribe, watch_file, watch_file_seed,
};
use wake::LATE;
pub use wake::{Late, Wake, WakeWatch, health, held_text, late_of, late_text, wake_check};
use webhook::{DELIVERY, UNTRUSTED_BODY};
pub use webhook::{SIGNATURE_HEADER, remove, set_state, webhook_server, withhold_secret};

#[cfg(test)]
mod tests;
