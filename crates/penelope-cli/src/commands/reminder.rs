//! Démonstration locale, sans daemon. Répéter avec le seul identifiant pour réveiller.
//! ```sh
//! penelope v2-rappel --home /tmp/demo-v2 --id thomas --at 08:01 --tz Europe/Paris \
//!     --text "Appeler Thomas" --now 2026-01-01T07:01:00Z --json
//! ```
//!
//! Dans tests/v2_rappel.rs :
//! - concurrent_wakes_deliver_once_without_model : concurrence et échéance suivante.
//! - missed_unplanned_mission_is_visible_without_late_dispatch : mission sans effet.
//! - next_due_preserves_in_flight_mission_across_restart : tentative interrompue et rapprochement.
//! - cli_preserves_seconds_and_non_integral_offset : secondes et décalage de 5 h 45.
//! - cli_reopens_and_catches_up_only_the_latest : reprise et échéances manquées.
//! - uncertain_delivery_never_resends : suspension faute de reçu.
//! - completed_effect_repairs_mission_without_resending : reprise après le reçu.
//! - paris_skips_gap_and_uses_first_fold : transitions du fuseau.
//! - quiet_hours_defer_only_the_authorized_text : silence et consigne immuable.
//! - stale_monday_cannot_dispatch_after_tuesday : curseur avancé avant réservation.
//! - late_monday_receipt_survives_tuesday_dispatch : reçu tardif après réservation.
//! - quiet_tuesday_does_not_replay_mondays_receipt : échéance différée puis livrée.
//! - quiet_hours_begin_before_dispatch : début du silence après admission.

use super::{Cli, CliError, CliResult, json, output, v2};
use penelope_app::reminder::{Daily, Reminders};
use penelope_kernel::EventLog;
use penelope_kernel::time::{NaiveTime, Timestamp, Tz};

#[derive(Debug, clap::Args)]
pub struct Args {
    #[arg(long)]
    id: String,
    /// Heure locale du rappel quotidien.
    #[arg(long, requires_all = ["tz", "text"])]
    at: Option<NaiveTime>,
    /// Fuseau IANA explicite.
    #[arg(long, requires = "at")]
    tz: Option<Tz>,
    #[arg(long, requires = "at")]
    text: Option<String>,
    /// Instant RFC 3339 de la simulation (horloge système par défaut).
    #[arg(long)]
    now: Option<Timestamp>,
}

pub(super) async fn run(cli: &Cli, args: &Args) -> CliResult<()> {
    let daily = match (args.at, args.tz, &args.text) {
        (Some(at), Some(tz), Some(text)) => Some(Daily::new(at, tz, text.clone())),
        (None, None, None) => None,
        _ => {
            return Err(CliError::Usage(
                "préciser --at, --tz et --text ensemble".into(),
            ));
        }
    };
    let v2::Profile {
        store,
        cfg,
        channel,
        ..
    } = v2::profile(cli)?;
    let clock = v2::clock(args.now);
    let events = EventLog::new(store, clock.clone());
    let result = Reminders::new(events, clock)
        .wake(&args.id, daily, &cfg, &channel)
        .await
        .map_err(|e| CliError::Validation(e.to_string()))?;
    output::print(
        &json!({"reminder": result, "messages": channel.texts()}),
        cli.json,
    );
    Ok(())
}
