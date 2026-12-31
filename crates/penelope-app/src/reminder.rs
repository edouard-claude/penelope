//! Un réveil explicite du propriétaire. La mission planifiée arbitre l'échéance
//! et le journal. Ici restent le silence, l'autorisation de la sortie locale et
//! la preuve de livraison. Seule l'occurrence courante peut émettre.

use crate::bus::Origin;
use crate::mission::{Mission, State, scheduled};
use crate::ports::{DeliveryAttempt, DeliveryReceipt, Messenger};
use penelope_kernel::{
    Config, EffectId, EffectKind, EffectLedger, EffectSpec, EffectState, EventLog, KernelError,
    Planned, SharedClock,
};
use serde::Serialize;
use serde_json::{Value, json};

mod projection;
pub use projection::{Calendar, Projection};
pub use scheduled::Daily;

#[derive(Debug, Serialize)]
pub struct Wake {
    pub next_ms: i64,
    pub due_ms: Option<i64>,
    pub mission_id: Option<String>,
    /// L'échéance courante attend la fin des heures silencieuses.
    pub deferred: bool,
    pub receipt: Option<String>,
    pub pending: Vec<Pending>,
}

/// Une mission peut exister avant même la planification de son effet.
#[derive(Debug, Serialize)]
pub struct Pending {
    pub mission_id: String,
    pub due_ms: i64,
    pub effect_id: Option<EffectId>,
    pub state: Option<EffectState>,
    pub attempt: Option<i64>,
    pub suspension: Option<&'static str>,
}

pub struct Reminders {
    events: EventLog,
    clock: SharedClock,
    effects: EffectLedger,
}

impl Reminders {
    pub fn new(events: EventLog, clock: SharedClock) -> Self {
        let effects = EffectLedger::new(events.store().clone(), clock.clone());
        Self {
            events,
            clock,
            effects,
        }
    }

    pub async fn wake(
        &self,
        id: &str,
        daily: Option<Daily>,
        cfg: &Config,
        channel: &dyn Messenger,
    ) -> anyhow::Result<Wake> {
        anyhow::ensure!(
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
            "identifiant de rappel invalide"
        );
        if let Some(d) = &daily {
            anyhow::ensure!(!d.text.trim().is_empty(), "texte du rappel vide");
            anyhow::ensure!(
                d.at.subsec_nanosecond() == 0,
                "heure attendue à la seconde près"
            );
        }
        let now = self.clock.now_utc();
        let quiet = cfg.quiet_at(now.as_millisecond());
        let (next_ms, current, previous) =
            scheduled::admit(&self.events, id.to_owned(), daily, now).await?;
        let mut wake = Wake {
            next_ms,
            due_ms: current.as_ref().map(|m| m.started_ms),
            mission_id: current.as_ref().map(|m| m.session_id.clone()),
            deferred: false,
            receipt: None,
            pending: Vec::new(),
        };
        // Une ancienne échéance n'autorise plus aucun envoi, même si le
        // registre ne contient encore aucune intention pour cette mission.
        for mission in previous {
            self.inspect(mission, &mut wake, false, channel).await?;
        }
        if let Some(mission) = current {
            match mission.state {
                State::Done => wake.receipt = Some(mission.note),
                State::Running => {
                    let due = now.as_millisecond() >= mission.started_ms;
                    if due && !quiet {
                        self.deliver(id, &mission, cfg, channel).await?;
                    }
                    let deferred = due && (quiet || cfg.quiet_at(self.clock.now_ms()));
                    self.inspect(mission, &mut wake, deferred, channel).await?;
                }
                _ => {}
            }
        }
        Ok(wake)
    }

    async fn inspect(
        &self,
        mission: Mission,
        wake: &mut Wake,
        deferred: bool,
        channel: &dyn Messenger,
    ) -> anyhow::Result<()> {
        let mut effect = self.effects.find(&notification(&mission)).await?;
        if let Some(e) = &effect
            && matches!(e.state, EffectState::Unknown | EffectState::Dispatching)
        {
            // Un autre réveil peut encore être actif. Ne jamais déclarer
            // toutes les tentatives orphelines depuis un simple réveil.
            let expected = DeliveryAttempt {
                effect_id: e.id.clone(),
                number: e.attempts,
            };
            if let Ok(Some(remote)) = channel
                .lookup_receipt(&Origin::Cli, &mission.session_id, &expected)
                .await
                && valid(&remote, &expected)
            {
                self.effects
                    .confirm_attempt(&e.id, e.attempts, json!(remote))
                    .await?;
            }
            // La tentative a pu changer pendant la consultation, même
            // lorsque la réponse est négative. Seul le registre fait foi.
            effect = self.effects.get(&e.id).await?;
        }
        if let Some(e) = &effect
            && e.state == EffectState::Completed
        {
            let attempt = DeliveryAttempt {
                effect_id: e.id.clone(),
                number: e.attempts,
            };
            let result = e.result.as_ref().unwrap_or(&Value::Null);
            // Les preuves de 02 n'avaient que le champ receipt.
            anyhow::ensure!(
                result.get("attempt").is_none_or(|a| *a == json!(attempt)),
                "reçu d'une autre tentative, relance suspendue"
            );
            let proof = receipt(result)?;
            scheduled::finish(&self.events, &mission, &proof, attempt).await?;
            if wake.due_ms == Some(mission.started_ms) {
                wake.receipt = Some(proof);
            }
            return Ok(());
        }
        if deferred
            && effect
                .as_ref()
                .is_none_or(|e| e.state == EffectState::Planned)
        {
            wake.deferred = true;
        }
        let state = effect.as_ref().map(|e| e.state);
        let suspension = matches!(state, Some(EffectState::Unknown | EffectState::Dispatching))
            .then_some("résultat inconnu, relance suspendue faute de preuve vérifiable");
        if state == Some(EffectState::Unknown)
            && wake.due_ms == Some(mission.started_ms)
            && !deferred
        {
            anyhow::bail!(
                "résultat inconnu, relance suspendue ({})",
                mission.session_id
            );
        }
        wake.pending.push(Pending {
            mission_id: mission.session_id,
            due_ms: mission.started_ms,
            state,
            suspension,
            attempt: effect.as_ref().map(|e| e.attempts).filter(|n| *n > 0),
            effect_id: effect.map(|e| e.id),
        });
        Ok(())
    }

    async fn deliver(
        &self,
        reminder_id: &str,
        mission: &Mission,
        cfg: &Config,
        channel: &dyn Messenger,
    ) -> anyhow::Result<()> {
        match self.effects.plan(notification(mission)).await? {
            Planned::Fresh(id) => {
                let clock = self.clock.clone();
                let quiet = cfg.quiet_range();
                let timezone = cfg.owner.timezone.clone();
                let reminder_id = reminder_id.to_owned();
                let expected = mission.clone();
                let attempt = match self
                    .effects
                    .prepare(&id)
                    .dispatch_if(move |tx| {
                        if !scheduled::eligible(tx, &reminder_id, &expected)? {
                            return Ok(false);
                        }
                        let now = clock.now_ms();
                        Ok((expected.started_ms..expected.deadline_ms).contains(&now)
                            && !quiet.is_some_and(|range| range.contains_at(now, &timezone)))
                    })
                    .await
                {
                    Ok(attempt) => attempt,
                    Err(KernelError::Conflict(_)) => return Ok(()),
                    Err(e) => return Err(e.into()),
                };
                let expected = DeliveryAttempt {
                    effect_id: id.clone(),
                    number: attempt.number(),
                };
                match channel
                    .send_attempt(&Origin::Cli, &mission.session_id, &mission.goal, &expected)
                    .await
                {
                    Ok(proof) if valid(&proof, &expected) => {
                        // Une lecture distante concurrente a pu confirmer
                        // cette même livraison avant le retour de l'envoi.
                        self.effects
                            .confirm_attempt(&id, expected.number, json!(proof))
                            .await?;
                    }
                    _ => {
                        // Après perte de la réponse, inspect consulte le
                        // service avant de signaler la suspension.
                        if let Err(error) = attempt.uncertain("livraison sans preuve".into()).await
                            && !self.effects.get(&id).await?.is_some_and(|e| {
                                e.state == EffectState::Completed && e.attempts == expected.number
                            })
                        {
                            return Err(error.into());
                        }
                    }
                }
            }
            // La lecture commune dans inspect rattache uniquement la
            // preuve effectivement enregistrée à la mission correspondante.
            Planned::Replayed(_) | Planned::InFlight(_) | Planned::NeedsDecision(_) => {}
            Planned::Ignored => anyhow::bail!("livraison ignorée"),
        };
        Ok(())
    }
}

pub(crate) fn valid(proof: &DeliveryReceipt, expected: &DeliveryAttempt) -> bool {
    proof.attempt == *expected && !proof.receipt.trim().is_empty()
}

fn notification(mission: &Mission) -> EffectSpec {
    EffectSpec::new(
        EffectKind::Tool,
        "reminder.local",
        json!({"occurrence": mission.session_id, "target": Origin::Cli, "text": mission.goal}),
    )
    .session(&mission.session_id)
}

fn receipt(value: &Value) -> anyhow::Result<String> {
    value["receipt"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("reçu absent"))
}
