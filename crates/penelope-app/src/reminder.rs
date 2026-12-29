//! Un réveil explicite du propriétaire. La mission planifiée arbitre l'échéance
//! et le journal. Ici restent le silence, l'autorisation de la sortie locale et
//! la preuve de livraison. Seule l'occurrence courante peut émettre.

use crate::bus::Origin;
use crate::mission::{Mission, State, scheduled};
use crate::ports::Messenger;
use penelope_kernel::{
    Config, EffectId, EffectKind, EffectLedger, EffectSpec, EffectState, EventLog, KernelError,
    Planned, SharedClock,
};
use serde::Serialize;
use serde_json::{Value, json};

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
            self.inspect(mission, &mut wake, false).await?;
        }
        if let Some(mission) = current {
            match mission.state {
                State::Done => wake.receipt = Some(mission.note),
                State::Running => {
                    let due = now.as_millisecond() >= mission.started_ms;
                    if due && !quiet {
                        wake.receipt = self.deliver(id, &mission, cfg, channel).await?;
                    }
                    if wake.receipt.is_none() {
                        let deferred = due && (quiet || cfg.quiet_at(self.clock.now_ms()));
                        self.inspect(mission, &mut wake, deferred).await?;
                    }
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
    ) -> anyhow::Result<()> {
        let effect = self.effects.find(&notification(&mission)).await?;
        if let Some(e) = &effect
            && e.state == EffectState::Completed
        {
            let proof = receipt(e.result.as_ref().unwrap_or(&Value::Null))?;
            scheduled::finish(&self.events, &mission, &proof).await?;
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
        wake.pending.push(Pending {
            mission_id: mission.session_id,
            due_ms: mission.started_ms,
            state: effect.as_ref().map(|e| e.state),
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
    ) -> anyhow::Result<Option<String>> {
        let proof = match self.effects.plan(notification(mission)).await? {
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
                    Err(KernelError::Conflict(_)) => return Ok(None),
                    Err(e) => return Err(e.into()),
                };
                match channel
                    .send_with_receipt(&Origin::Cli, &mission.session_id, &mission.goal)
                    .await
                {
                    Ok(proof) if !proof.trim().is_empty() => {
                        attempt.complete(json!({"receipt": proof})).await?;
                        proof
                    }
                    _ => {
                        attempt.uncertain("livraison sans preuve".into()).await?;
                        anyhow::bail!("livraison incertaine, relance suspendue ({id})")
                    }
                }
            }
            Planned::Replayed(value) => receipt(&value)?,
            Planned::InFlight(_) => return Ok(None),
            Planned::NeedsDecision(id) => {
                anyhow::bail!("livraison suspendue, décision requise ({id})")
            }
            Planned::Ignored => anyhow::bail!("livraison ignorée"),
        };
        scheduled::finish(&self.events, mission, &proof).await?;
        Ok(Some(proof))
    }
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
