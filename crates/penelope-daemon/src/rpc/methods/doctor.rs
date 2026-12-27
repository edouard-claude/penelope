//! Contrôles de `doctor` qui restent au daemon quand le diagnostic sort dans
//! `penelope-ops` (épopée #208, T28) : ils lisent des modules du daemon (`tool_jobs`,
//! `prompt_snapshot`, `history`) qui restent propres au daemon.

use penelope_app::ports::McpAdmin;
use penelope_app::services::Services;
use penelope_kernel::api::DoctorCheck;
use penelope_kernel::time::InstantExt as _;
use std::sync::Arc;

/// Les contrôles de `doctor::run` avec ceux du daemon à leur rang (après la rétention),
/// puis ceux des serveurs MCP : l'ordre de la sortie d'avant T28.
pub(super) async fn run(s: &Services, sup: Option<Arc<dyn McpAdmin>>) -> Vec<DoctorCheck> {
    let mut checks = penelope_ops::doctor::run_with(s, daemon_checks(s).await).await;
    if let Some(sup) = sup {
        checks.extend(mcp_checks(s, &*sup).await);
    }
    checks
}

/// Contrôles du daemon que `doctor::run_with` place après la rétention : stabilité du
/// prompt, journal, jobs d'outils.
pub(super) async fn daemon_checks(s: &Services) -> Vec<DoctorCheck> {
    vec![
        prompt_stability_check(s).await,
        crate::history::doctor_check(s).await,
        tool_jobs_check(s).await,
    ]
}

use penelope_mcp_host::rpc_admin::mcp_checks;

/// #204 : un job d'outil tourne hors d'un tour. Deux façons de mal finir : un job qui
/// traîne parce que personne ne l'a relu, et un job de la base que plus aucun jeton de ce
/// processus ne couvre — ce que laisse un redémarrage. Les deux sont nommés, avec leur âge
/// et leur session.
pub(super) async fn tool_jobs_check(s: &Services) -> DoctorCheck {
    const ID: &str = "tool_jobs";
    const LABEL: &str = "Jobs d'outils";
    /// Au-delà, un job n'est plus une commande longue mais un oubli.
    const OLD_S: i64 = 3_600;
    let cfg = s.config.config();
    let now = s.clock.now_ms();
    let live = penelope_executor::jobs::store(s)
        .live()
        .await
        .unwrap_or_default();
    let here = live.iter().filter(|j| s.jobs.covers(&j.id)).count();
    if live.is_empty() {
        return DoctorCheck::ok(ID, LABEL, "aucun job en cours".to_string());
    }
    let detail = |extra: &str| {
        format!(
            "{} job(s) en cours ({} dans ce processus), plafonds {}/session et {} au              total{extra} : {}",
            live.len(),
            here,
            cfg.tools.jobs_per_session,
            cfg.tools.jobs_total,
            live.iter()
                .map(|j| format!(
                    "`{}` {} ({} s, session {})",
                    j.id,
                    j.tool,
                    j.age_s(now),
                    j.session_id
                ))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    // Un job de la base sans jeton ici n'est plus interruptible : c'est le reste d'un
    // processus mort, que la reprise au démarrage aurait dû trancher.
    if live.len() > here {
        return DoctorCheck::fail(
            ID,
            LABEL,
            detail(", dont certains sans processus"),
            Some("penelope restart".into()),
        );
    }
    let vieux = live.iter().filter(|j| j.age_s(now) > OLD_S).count();
    if vieux > 0 {
        return DoctorCheck::fail(
            ID,
            LABEL,
            detail(&format!(", dont {vieux} de plus d'une heure")),
            Some("penelope jobs".into()),
        );
    }
    DoctorCheck::ok(ID, LABEL, detail(""))
}

/// #205 : un préfixe stable est la condition du coût (#17). Quand il bouge plusieurs fois
/// par jour **hors** pause et hors compaction, chaque tour repaie son prompt entier : c'est
/// la cause n° 1 des ratés de cache, et l'instantané dit désormais quelle tuile bouge.
pub(super) async fn prompt_stability_check(s: &Services) -> DoctorCheck {
    const ID: &str = "prompt.stability";
    const LABEL: &str = "Stabilité du prompt système";
    /// Au-delà, ce n'est plus un rechargement isolé mais un préfixe qui ne tient pas.
    const MAX_PER_DAY: i64 = 5;
    let since = (s.clock.now_utc() - penelope_kernel::time::days(1)).iso_millis();
    let rows: Vec<(String, i64)> = s
        .store
        .read(move |c| {
            let mut st = c.prepare(
                "SELECT miss_cause, COUNT(DISTINCT system_hash)
                 FROM usage
                 WHERE ts >= ?1 AND miss_cause LIKE 'prefixe%' AND system_hash IS NOT NULL
                 GROUP BY miss_cause",
            )?;
            let r = st.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(r.collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap_or_default();
    let total: i64 = rows.iter().map(|(_, n)| n).sum();
    let (rows_count, bytes) = crate::prompt_snapshot::weight_bytes(s)
        .await
        .unwrap_or((0, 0));
    let kept = format!(
        "{rows_count} prompts gardés, {:.1} Mo",
        bytes as f64 / (1024.0 * 1024.0)
    );
    if total <= MAX_PER_DAY {
        return DoctorCheck::ok(
            ID,
            LABEL,
            format!("{total} changement(s) de préfixe en 24 h ; {kept}"),
        );
    }
    // La cause la plus fréquente porte déjà le nom de la tuile (`prefixe:T1`).
    let worst = rows
        .iter()
        .max_by_key(|(_, n)| *n)
        .map(|(cause, _)| penelope_kernel::budget::miss_label(cause))
        .unwrap_or_default();
    DoctorCheck::fail(
        ID,
        LABEL,
        format!("{total} changements de préfixe en 24 h, surtout : {worst} ; {kept}"),
        Some("penelope usage --by miss --since <jour> pour voir quelle tuile bouge".into()),
    )
}

#[cfg(test)]
mod tests;
