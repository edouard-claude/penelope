//! Conversations et notes partagées uniquement sur demande.
#![forbid(unsafe_code)]
mod activity;
pub use activity::{StreamTimeout, monitor_chat};
pub const WORKER_EXIT_TIMEOUT: u64 = activity::LIMIT.as_secs() + 30;
mod auth;
mod desktop;
mod device;
mod journal;
mod presence;
mod reply;
mod state;
mod surface;
mod widgets;
mod worker;
use anyhow::{Context, Result, ensure};
use journal::Journal;
use serde_json::{Value, json};
use state::{Event, Host, State};
use std::time::Duration;
use tokio::time::{sleep, timeout};

#[derive(clap::Subcommand, Debug, Clone)]
pub enum Command {
    /// Crée une fois le journal sur le VPS.
    Init,
    /// Crée la clé de signature locale hors du dépôt et affiche uniquement la clé publique.
    Identity { path: std::path::PathBuf },
    /// Lit une action JSON sur stdin et projette les conversations des apps.
    Surface,
    /// Vérifie une requête du compagnon avant toute action locale.
    DeviceAccess,
    /// Rattrape le journal et indique la prise en cours.
    Status,
    /// Traite les tours en privilégiant le Mac.
    Worker {
        #[arg(value_enum)]
        host: Host,
    },
    /// Soumet un tour avec un identifiant stable pour les reprises.
    Send {
        #[arg(long)]
        session: String,
        #[arg(long)]
        id: String,
        text: String,
    },
    /// Note partagée, sans valeur pour la retirer du contexte.
    Note {
        #[arg(long)]
        session: String,
        #[arg(long)]
        id: String,
        name: String,
        value: Option<String>,
    },
    /// Affiche la projection d'un seul fil.
    History { session: String },
    /// Consulte le résultat sans rappeler le modèle.
    Result { id: String },
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(|_| anyhow::anyhow!("aléa indisponible"))?;
    Ok(bytes)
}
fn valid(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
fn result(state: &State, id: &str) -> Value {
    if state.expired.contains(id) {
        return json!({"id":id,"state":"expired"});
    }
    if let Some((host, answer)) = state.answers.get(id) {
        let mut row = json!({"id":id,"host":host,"state":if answer.is_some(){"answered"}else{"uncertain"},"text":answer});
        if let Some(reason) = state.timeouts.get(id) {
            row["timeout"] = json!(reason);
        }
        if let Some(stats) = state.metrics.get(id) {
            row["metrics"] = json!(stats)
        }
        return row;
    }
    let label = match state.requests.get(id) {
        Some(Event::Note { .. }) => "saved",
        Some(_) if state.active.contains_key(id) => {
            return json!({"id":id,"state":"started","host":state.active.get(id).map(|c|c.host)});
        }
        Some(_) => "pending",
        None => "unknown",
    };
    json!({"id":id,"state":label})
}
async fn send(j: &mut Journal, id: String, session: String, text: String) -> Result<Value> {
    ensure!(
        valid(&id)
            && valid(&session)
            && session != auth::DEVICE
            && session != "ui-runtime-v1"
            && !text.trim().is_empty()
            && text.len() <= 32000,
        "identifiant, fil ou texte invalide"
    );
    j.submit(Event::Ask {
        id: id.clone(),
        session,
        text,
        model: None,
    })
    .await?;
    timeout(Duration::from_secs(240), async {
        loop {
            j.refresh().await?;
            if j.state.answers.contains_key(&id) {
                return Ok(result(&j.state, &id));
            }
            sleep(Duration::from_millis(350)).await
        }
    })
    .await
    .with_context(|| format!("délai dépassé, consulter result {id}"))?
}
pub async fn chat(session: &str, text: &str) -> Result<String> {
    let id = format!("{:032x}", u128::from_be_bytes(random()?));
    let mut j = Journal::open(false).await?;
    eprintln!("Tour partagé {id}");
    let response = send(&mut j, id, session.into(), text.into()).await?;
    Ok(response["text"]
        .as_str()
        .context("résultat incertain, pas de rejeu automatique")?
        .to_owned())
}
pub async fn run(cmd: Command) -> Result<()> {
    if let Command::Identity { path } = cmd {
        return auth::generate(&path);
    }
    if matches!(cmd, Command::DeviceAccess) {
        return device::check();
    }
    if let Command::Worker { host } = cmd {
        return worker::serve(host).await;
    }
    let mut j = Journal::open(matches!(cmd, Command::Init)).await?;
    let value = match cmd {
        Command::Worker { .. } | Command::Identity { .. } | Command::DeviceAccess => unreachable!(),
        Command::Surface => surface::exchange(&mut j).await?,
        Command::Init | Command::Status => {
            json!({"rejected":j.rejected,"sequence":j.state.seq,"queued":j.state.pending.len(),"active":j.state.active.values().min_by_key(|a|a.fence).map(|a|json!({"host":a.host,"fence":a.fence}))})
        }
        Command::Send { session, id, text } => send(&mut j, id, session, text).await?,
        Command::Note {
            session,
            id,
            name,
            value,
        } => {
            ensure!(
                valid(&id)
                    && valid(&session)
                    && valid(&name)
                    && session != auth::DEVICE
                    && (session != "ui-runtime-v1" || (j.local() && name == "snapshot"))
                    && value.as_ref().is_none_or(|v| v.len() <= 8192),
                "identifiant, fil ou note invalide"
            );
            j.submit(Event::Note {
                id: id.clone(),
                session,
                name,
                value,
            })
            .await?;
            json!({"id":id,"state":"saved"})
        }
        Command::Result { id } => result(&j.state, &id),
        Command::History { session } => {
            let notes = j
                .state
                .notes
                .iter()
                .filter(|((s, _), _)| s == &session)
                .map(|((_, k), v)| (k, v))
                .collect::<std::collections::BTreeMap<_, _>>();
            json!({"session":session,"notes":notes,"turns":j.state.history.get(&session).cloned().unwrap_or_default()})
        }
    };
    println!("{value}");
    Ok(())
}
