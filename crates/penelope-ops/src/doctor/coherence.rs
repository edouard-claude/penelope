//! Contrôles de cohérence : configuration, bac à sable, canaux, rétention, prompt.

use super::*;
use penelope_kernel::time::InstantExt as _;

/// Cohérence de la configuration et des déclencheurs (issue #16).
pub async fn coherence_checks(s: &Services) -> Vec<DoctorCheck> {
    use penelope_kernel::coherence::{Gravity, contradictions};
    let cfg = s.config.config();
    let mut out: Vec<DoctorCheck> = contradictions(&cfg)
        .into_iter()
        .map(|c| {
            let check = DoctorCheck::fail(
                "config_coherence",
                "Configuration cohérente",
                format!("{} ({})", c.message, c.keys.join(", ")),
                c.keys.first().map(|k| format!("penelope config get {k}")),
            );
            if c.gravity == Gravity::Refus {
                check.critical()
            } else {
                check
            }
        })
        .collect();
    // Heures calmes : un déclencheur planifié qui y tombe sans `urgent` est retenu par
    // l'ordonnanceur jusqu'à la fin de la plage (#296) ; le dire ici, et comment l'éviter.
    if let Some(quiet) = cfg.quiet_range()
        && let Ok(schedules) = s.schedules.list().await
    {
        for sc in schedules
            .iter()
            .filter(|x| x.state == "active" && !x.is_urgent())
        {
            let Some(next) = sc.next_run.as_deref() else {
                continue;
            };
            let Ok(at) = penelope_kernel::time::parse(next) else {
                continue;
            };
            let local = match cfg.owner.timezone.parse::<penelope_kernel::time::Tz>() {
                Ok(tz) => at.zoned(tz).datetime().time(),
                Err(_) => at.utc_datetime().time(),
            };
            let minute = local.hour() as u32 * 60 + local.minute() as u32;
            if quiet.contains(minute) {
                out.push(DoctorCheck::fail(
                    "config_coherence",
                    "Configuration cohérente",
                    format!(
                        "le déclencheur `{}` part à {:02}:{:02}, pendant les heures calmes \
                         (`telegram.quiet_hours` = {}) : il sera retenu jusqu'à {}, puis \
                         livré sous « Pendant les heures calmes » ; `\"urgent\": true` dans \
                         sa spécification pour qu'il parte à l'heure",
                        sc.id,
                        local.hour() as u32,
                        local.minute() as u32,
                        quiet.text(),
                        quiet.end_text()
                    ),
                    Some(format!("penelope schedule pause {}", sc.id)),
                ));
            }
        }
    }
    if out.is_empty() {
        out.push(DoctorCheck::ok(
            "config_coherence",
            "Configuration cohérente",
            "aucun réglage n'annule un autre",
        ));
    }
    out
}

/// #68 : un bac à sable qui lit tout le disque ne retient ni les clés SSH ni les jetons.
pub(super) fn sandbox_reads_check(s: &Services) -> DoctorCheck {
    const ID: &str = "sandbox.deny_read";
    const LABEL: &str = "Lectures refusées au shell";
    let cfg = s.config.config();
    if cfg.sandbox.default_profile == "full" {
        return DoctorCheck::fail(
            ID,
            LABEL,
            "profil `full` : aucune restriction, une commande lit et envoie ce qu'elle veut",
            Some("penelope config set sandbox.default_profile workspace-write".into()),
        );
    }
    if cfg.sandbox.deny_read.is_empty() {
        return DoctorCheck::fail(
            ID,
            LABEL,
            "aucune lecture refusée : `~/.ssh`, les secrets et la base restent lisibles par \
             `shell_exec`",
            Some(
                "penelope config set sandbox.deny_read '[\"~/.ssh\", \"{data}/secrets.enc\"]'"
                    .into(),
            ),
        );
    }
    let missing: Vec<&str> = ["~/.ssh", "{data}/secrets.enc", "{data}/penelope.db"]
        .into_iter()
        .filter(|d| !cfg.sandbox.deny_read.iter().any(|x| x == d))
        .collect();
    if missing.is_empty() {
        DoctorCheck::ok(
            ID,
            LABEL,
            format!("{} chemin(s) refusé(s)", cfg.sandbox.deny_read.len()),
        )
    } else {
        DoctorCheck::fail(
            ID,
            LABEL,
            format!("lisibles par le shell : {}", missing.join(", ")),
            None,
        )
    }
}

/// #113 : un groupe s'ouvre par son identifiant ; celui d'une conversation refusée est
/// donné ici, avec la commande qui l'autorise.
pub async fn telegram_chats_check(s: &Services) -> DoctorCheck {
    const ID: &str = "telegram.allowed_chats";
    const LABEL: &str = "Conversations Telegram";
    let cfg = s.config.config();
    let allowed = &cfg.telegram.allowed_chats;
    let refused: Vec<String> = crate::helpers::seen_chats(s)
        .await
        .iter()
        .filter(|c| !c["id"].as_i64().is_some_and(|id| allowed.contains(&id)))
        .take(5)
        .map(|c| {
            format!(
                "{} « {} » `{}` (vu le {})",
                c["type"].as_str().unwrap_or("?"),
                c["title"].as_str().unwrap_or_default(),
                crate::helpers::shown(&c["id"]),
                c["last_seen"]
                    .as_str()
                    .unwrap_or_default()
                    .get(..16)
                    .unwrap_or_default()
            )
        })
        .collect();
    let mut detail = if allowed.is_empty() {
        "conversation privée seulement".to_string()
    } else {
        format!(
            "privée et {} groupe(s) : {}",
            allowed.len(),
            allowed
                .iter()
                .map(|c| format!("`{c}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    if !refused.is_empty() {
        detail.push_str(&format!(" ; refusées récemment : {}", refused.join(", ")));
    }
    if cfg.telegram.allow_groups && allowed.is_empty() {
        return DoctorCheck::fail(
            ID,
            LABEL,
            format!(
                "`telegram.allow_groups` n'ouvre plus aucun groupe : il faut l'identifiant \
                 ({detail})"
            ),
            Some("penelope config set telegram.allowed_chats '[-100…]'".into()),
        );
    }
    DoctorCheck::ok(ID, LABEL, detail)
}

/// #106 : le réseau du shell est fermé par défaut et accordé par appel ; ouvert à toutes
/// les commandes, une lecture peut partir dans le même appel sans que la carte le dise.
pub async fn sandbox_network_check(s: &Services) -> DoctorCheck {
    const ID: &str = "sandbox.shell_network";
    const LABEL: &str = "Réseau du shell";
    let cfg = s.config.config();
    if cfg.sandbox.default_profile == "full" {
        return DoctorCheck::fail(
            ID,
            LABEL,
            "profil `full` : réseau ouvert à toute commande, sans bac à sable",
            Some("penelope config set sandbox.default_profile workspace-write".into()),
        );
    }
    if cfg.sandbox.shell_network {
        return DoctorCheck::fail(
            ID,
            LABEL,
            "ouvert à toutes les commandes de `shell_exec` : une commande peut envoyer ce \
             qu'elle lit sans que la carte d'approbation le dise",
            Some("penelope config set sandbox.shell_network false".into()),
        );
    }
    let granted = s
        .policies
        .active_rules()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| {
            r.tool.as_deref() == Some("shell_exec")
                && r.arg_match.as_ref().and_then(|p| p.get("network"))
                    == Some(&serde_json::Value::Bool(true))
        })
        .count();
    DoctorCheck::ok(
        ID,
        LABEL,
        format!(
            "fermé, accordé par appel (`network: true`, approbation) ; {granted} règle(s) \
             « Toujours » avec réseau"
        ),
    )
}

/// #44 : une panique dans une closure d'écriture est rattrapée, mais elle dit qu'un
/// chemin d'écriture est cassé. Le compteur remonte dans `doctor`.
pub(super) fn writer_panics_check() -> DoctorCheck {
    let n = penelope_store::writer_panics();
    if n == 0 {
        DoctorCheck::ok("store.writer", "Écrivain de la base", "aucune panique")
    } else {
        DoctorCheck::fail(
            "store.writer",
            "Écrivain de la base",
            format!(
                "{n} panique(s) rattrapée(s) depuis le démarrage : l'écriture concernée a \
                 été annulée, le journal la nomme en niveau `error`"
            ),
            None,
        )
    }
}

/// Les clés du fichier que ce binaire ignore, sur **une** ligne (#76, #469) : celles
/// qu'il ne connaît pas (version plus récente, ou faute de frappe) et celles qui ont été
/// retirées. Le 11/11, le journal avertissait de deux clés retirées pendant que cette
/// ligne écrivait « toutes connues » : elle ne lisait que les premières.
pub(super) fn config_unknown_check(s: &Services) -> DoctorCheck {
    let ignored = s.config.ignored_keys();
    let mut parts = Vec::new();
    if !ignored.retired.is_empty() {
        parts.push(format!(
            "retirée(s), encore dans le fichier : {}",
            ignored.retired.join(", ")
        ));
    }
    if !ignored.unknown.is_empty() {
        parts.push(format!(
            "ignorée(s) par cette version : {} (écrite(s) par une version plus récente, ou \
             faute de frappe)",
            ignored.unknown.join(", ")
        ));
    }
    if parts.is_empty() {
        return DoctorCheck::ok("config.unknown", "Clés de configuration", "toutes connues");
    }
    let fix = if ignored.retired.is_empty() {
        "penelope config validate".to_string()
    } else {
        format!("penelope config unset {}", ignored.retired.join(" "))
    };
    DoctorCheck::fail(
        "config.unknown",
        "Clés de configuration",
        parts.join(" ; "),
        Some(fix),
    )
}

/// #78 : ce que gardent les tables qui grossissent avec l'activité (arguments et
/// résultats d'outils, messages envoyés, demandes, tâches MCP, sorties d'étapes), et la
/// date de la dernière passe de rétention qui les vide.
pub(super) async fn retention_check(s: &Services) -> DoctorCheck {
    const ID: &str = "retention";
    const LABEL: &str = "Rétention";
    let cfg = s.config.config();
    let (days, history, samples) = (
        cfg.retention.days,
        cfg.retention.memory_history_days,
        cfg.observability.dataset.retention_days,
    );
    let policy = |n: u32| {
        if n == 0 {
            "désactivée".to_owned()
        } else {
            format!("{n} j")
        }
    };
    let policies = format!(
        "générale {}, historique {}, échantillons {}",
        policy(days),
        policy(history),
        policy(samples)
    );
    let read = s
        .store
        .read(|c| {
            let sizes: [i64; 6] = c.query_row(
                "SELECT
                   (SELECT coalesce(sum(length(request) + coalesce(length(result), 0)), 0)
                      FROM effects),
                   (SELECT coalesce(sum(length(payload)), 0) FROM tg_outbox),
                   (SELECT coalesce(sum(length(payload)), 0) FROM approval_requests),
                   (SELECT coalesce(sum(length(request) + coalesce(length(result), 0)), 0)
                      FROM mcp_tasks),
                   (SELECT coalesce(sum(coalesce(length(output), 0)), 0) FROM workflow_step_log),
                   (SELECT coalesce(sum(length(rendered)), 0) FROM prompt_snapshots)",
                [],
                |r| {
                    Ok([
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ])
                },
            )?;
            let last = penelope_store::kv_get(c, "retention.last")?;
            Ok((
                sizes,
                last,
                penelope_store::kv_get(c, "retention.partial")?.is_some(),
            ))
        })
        .await;
    let Ok((sizes, last, partial)) = read else {
        return DoctorCheck::fail(ID, LABEL, "tables illisibles", None);
    };
    let mo = |b: i64| format!("{:.1} Mo", b as f64 / (1024.0 * 1024.0));
    let kept = format!(
        "effets {}, envois Telegram {}, demandes {}, tâches MCP {}, étapes {}, prompts {}",
        mo(sizes[0]),
        mo(sizes[1]),
        mo(sizes[2]),
        mo(sizes[3]),
        mo(sizes[4]),
        mo(sizes[5])
    );
    let kept = format!("{kept}. {policies}");
    if partial {
        return DoctorCheck::fail(
            ID,
            LABEL,
            format!("passe partielle ou interrompue. {kept}"),
            Some("vérifier les accès et la reprise dans cinq minutes".into()),
        );
    }
    if days == 0 && history == 0 && samples == 0 {
        return DoctorCheck::ok(ID, LABEL, format!("désactivée. {kept}"));
    }
    let age_h = last
        .and_then(|v| v.parse::<i64>().ok())
        .map(|ms| (s.clock.now_ms() - ms) / 3_600_000);
    match age_h {
        Some(h) if (0..=48).contains(&h) => DoctorCheck::ok(
            ID,
            LABEL,
            format!("dernière passe il y a {h} h ; contenu gardé : {kept}"),
        ),
        Some(h) => DoctorCheck::fail(
            ID,
            LABEL,
            format!("dernière passe il y a {h} h, attendue chaque jour ; contenu gardé : {kept}"),
            Some("penelope restart".into()),
        ),
        None => DoctorCheck::fail(
            ID,
            LABEL,
            format!("aucune passe enregistrée ; contenu gardé : {kept}"),
            Some("penelope restart".into()),
        ),
    }
}

/// #79 : la journée budgétaire suit `owner.timezone`. Après un changement de fuseau, ou
/// juste après la mise à jour qui a quitté l'UTC, des consommations récentes portent le
/// jour de l'ancien fuseau : le total du jour peut être décalé de quelques heures.
pub(super) async fn budget_days_check(s: &Services) -> DoctorCheck {
    const ID: &str = "budget.day";
    const LABEL: &str = "Jour budgétaire";
    let tz = s.config.config().owner.timezone.clone();
    match s.budget.mixed_days().await {
        Ok(0) => DoctorCheck::ok(ID, LABEL, format!("minuit à {tz}")),
        Ok(n) => DoctorCheck::fail(
            ID,
            LABEL,
            format!(
                "{n} consommation(s) des dernières 48 h comptée(s) dans un autre fuseau que \
                 {tz} (changement de `owner.timezone`, ou version antérieure qui comptait en \
                 UTC) : le total du jour peut être décalé jusqu'à demain"
            ),
            None,
        ),
        Err(e) => DoctorCheck::fail(ID, LABEL, e.to_string(), None),
    }
}

pub(super) fn clock_check(s: &Services) -> DoctorCheck {
    let now = s.clock.now_ms();
    let system = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(now);
    let drift = (now - system).abs();
    if drift <= 2000 {
        DoctorCheck::ok("clock", "Horloge", format!("dérive {drift} ms"))
    } else {
        DoctorCheck::fail(
            "clock",
            "Horloge",
            format!("dérive de {drift} ms : les schedules seront décalés"),
            Some("sudo sntp -sS time.apple.com".into()),
        )
    }
}

pub(super) async fn reachable_check(host: &str) -> DoctorCheck {
    let id = format!("net.{host}");
    let label = format!("Réseau vers {host}");
    match tokio::time::timeout(
        std::time::Duration::from_secs(3),
        tokio::net::lookup_host(format!("{host}:443")),
    )
    .await
    {
        Ok(Ok(mut addrs)) => match addrs.next() {
            Some(a) => DoctorCheck::ok(&id, &label, format!("résout vers {}", a.ip())),
            None => DoctorCheck::fail(&id, &label, "aucune adresse", None),
        },
        Ok(Err(e)) => DoctorCheck::fail(&id, &label, e.to_string(), None),
        Err(_) => DoctorCheck::fail(&id, &label, "délai de résolution dépassé", None),
    }
}
