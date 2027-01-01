//! Vue de lecture reconstruite sans accès au registre ni aux connecteurs.
//! Le registre reste la source des tentatives, y compris entre l'acquittement
//! d'un effet et la clôture de la mission.
use crate::mission::{Mission, State};
use crate::ports::DeliveryAttempt;
use anyhow::{Context, Result, ensure};
use penelope_kernel::{Event, EventLog, canonical::canonical_json};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Projection {
    pub calendars: BTreeMap<String, Calendar>,
    pub missions: BTreeMap<String, Mission>,
    pub deliveries: BTreeMap<String, DeliveryAttempt>,
}

#[derive(Debug, PartialEq)]
pub struct Calendar {
    pub spec: Value,
    pub target: Value,
    pub policy: Value,
    pub created_at: String,
    pub updated_at: String,
    pub last_ms: Option<i64>,
    pub next_ms: i64,
    pub runs: u64,
}

impl Projection {
    /// Fige la borne de relecture et refuse une chaîne rompue ou une
    /// projection incomplète. Les événements étrangers sont sans effet.
    pub async fn rebuild(log: &EventLog) -> Result<Self> {
        let mut view = Self::default();
        let mut cursor = 0;
        let report = log.verify().await?;
        ensure!(report.ok, "journal altéré");
        let mut remaining = report.checked;
        while remaining > 0 {
            let page = log.range(cursor, remaining.min(256) as i64).await?;
            ensure!(!page.is_empty(), "journal incomplet");
            for event in page {
                cursor = event.id;
                remaining -= 1;
                if event.kind.starts_with("reminder.") {
                    view.apply(event)
                        .with_context(|| format!("événement {cursor}"))?;
                }
            }
        }
        Ok(view)
    }

    fn apply(&mut self, event: Event) -> Result<()> {
        let p = &event.payload;
        ensure!(p["v"] == 1, "version de rappel inconnue ou contenu effacé");
        let name = || -> Result<String> {
            Ok(format!(
                "reminder:{}",
                p["id"].as_str().context("identifiant absent")?
            ))
        };
        let next = || p["next_ms"].as_i64().context("échéance absente");
        // Les événements de la fiche 02 ne portaient que l'heure du journal.
        let stamp = || p["updated_at"].as_str().unwrap_or(&event.ts).to_owned();
        match event.kind.as_str() {
            "reminder.created" => {
                let calendar = Calendar {
                    spec: p["schedule"].clone(),
                    target: p["target"].clone(),
                    policy: json!({"revision":p["revision"], "catch_up":p["catch_up"], "max_deliveries":p["max_deliveries"]}),
                    created_at: stamp(),
                    updated_at: stamp(),
                    last_ms: None,
                    next_ms: next()?,
                    runs: 0,
                };
                ensure!(
                    self.calendars.insert(name()?, calendar).is_none(),
                    "rappel dupliqué"
                );
            }
            // Seule l'occurrence retenue fait avancer le curseur.
            "reminder.missed" => {}
            "reminder.occurrence" => {
                let m: Mission = serde_json::from_value(p["mission"].clone())?;
                let key = name()?;
                let c = self.calendars.get_mut(&key).context("calendrier absent")?;
                ensure!(
                    m.state == State::Running
                        && m.session_id == format!("{key}:{}", m.started_ms)
                        && event.session_id.as_ref() == Some(&m.session_id)
                        && m.started_ms >= c.next_ms
                        && p["due_ms"] == m.started_ms
                        && m.deadline_ms == next()?
                        && c.spec == p["schedule"]
                        && c.target["template"] == m.goal,
                    "occurrence incohérente"
                );
                c.last_ms = Some(m.started_ms);
                c.next_ms = m.deadline_ms;
                c.updated_at = stamp();
                c.runs += 1;
                ensure!(
                    self.missions.insert(m.session_id.clone(), m).is_none(),
                    "occurrence dupliquée"
                );
            }
            "reminder.delivered" => {
                let id = event.session_id.context("mission absente")?;
                let m = self.missions.get_mut(&id).context("occurrence absente")?;
                ensure!(m.state == State::Running, "livraison dupliquée");
                m.note = p["receipt"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .context("reçu absent")?
                    .to_owned();
                m.state = State::Done;
                ensure!(
                    canonical_json(&serde_json::to_value(m)?) == canonical_json(&p["mission"]),
                    "clôture incohérente"
                );
                if let Some(attempt) = p.get("attempt") {
                    self.deliveries
                        .insert(id, serde_json::from_value(attempt.clone())?);
                }
            }
            _ => anyhow::bail!("événement de rappel inconnu"),
        }
        Ok(())
    }
}
