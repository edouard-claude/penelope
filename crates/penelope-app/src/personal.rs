//! Lecture directe et commandes privées. Aucun outil du modèle n'appelle ce module.
use crate::services::Services;
use anyhow::{Context, Result, ensure};
use penelope_memory::personal::{Change, Link, Observation, Permit, Personal, Query, Scope, Trace};
use serde_json::{Value, json};

/// L'adaptateur fixe la source et le compte. Le document ne fournit ni lien ni autorité.
pub async fn capture(memory: &Personal, permit: &Permit, qualified: &str, content: &Value) {
    for item in content["observations"]
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
    {
        let field = |name: &str| item[name].as_str().unwrap_or_default().to_owned();
        let trace = Observation {
            source: qualified.into(),
            account: permit.account().into(),
            conversation: field("conversation"),
            reference: field("reference"),
            version: field("version"),
            excerpt: field("excerpt"),
            category: "observation".into(),
            event_ms: item["event_ms"].as_i64(),
            confidence: 40,
            ..Default::default()
        };
        if memory.observe(permit, trace, vec![]).await.is_err() {
            tracing::debug!("observation refusée");
        }
    }
}

pub fn question(text: &str) -> Option<String> {
    let normalized = text
        .trim()
        .trim_end_matches('?')
        .trim()
        .to_lowercase()
        .replace('’', "'");
    match normalized.as_str() {
        "que sais-tu de moi" | "que sais tu de moi" => Some("profil".into()),
        "qu'as-tu appris cette nuit" => Some("bilan".into()),
        _ => normalized
            .strip_prefix("tu te souviens de ")
            .map(|q| format!("chercher {q}")),
    }
}

fn pair(s: &str) -> (&str, &str) {
    s.trim()
        .split_once(' ')
        .map_or((s.trim(), ""), |(k, v)| (k, v.trim()))
}
fn confirmed(s: &str) -> Result<&str> {
    s.strip_suffix(" CONFIRMER")
        .context("Ajouter CONFIRMER après la cible")
}
async fn lookup(m: &Personal, scope: &Scope, id: i64) -> Result<Trace> {
    m.recall(
        scope,
        Query {
            id: Some(id),
            ..Default::default()
        },
    )
    .await?
    .rows
    .into_iter()
    .next()
    .context("Source inaccessible ou retirée")
}

async fn search(m: &Personal, scope: &Scope, verb: &str, arg: &str) -> Result<Value> {
    let mut q = Query::default();
    match verb {
        "profil" => q.owner_only = true,
        "source" => q.id = Some(arg.parse()?),
        "entité" => q.entity = Some(arg.into()),
        "chercher" => q.text = arg.into(),
        "avant" => {
            let (ms, text) = pair(arg);
            q.known_at = Some(ms.parse()?);
            q.text = text.into();
        }
        _ => {}
    }
    let result = m.recall(scope, q).await?;
    let mut lines = result.rows.iter().map(Trace::citation).collect::<Vec<_>>();
    if lines.is_empty() {
        lines.push("Aucune trace accessible. La source peut être indisponible.".into());
    }
    if result.rows.iter().any(|t| t.state == "disputed") {
        lines.push("Sources contradictoires. Quelle version confirmer ?".into());
    }
    if result.rows.iter().any(|t| t.origin == "external") {
        lines.push(
            "Extrait externe conservé. Original non relu, validité actuelle non vérifiée.".into(),
        );
    }
    if result
        .rows
        .iter()
        .any(|t| t.excerpt.to_lowercase().contains("réservation"))
    {
        lines
            .push("Une réservation seule ne prouve ni le paiement ni la validité actuelle.".into());
    }
    if verb == "source"
        && let Some(t) = result.rows.first()
    {
        lines.push(format!(
            "Observé le {} · enregistré le {} · preuve(s) {:?} · confirmation {:?}",
            t.observed_ms, t.saved_ms, t.links, t.confirmed_ms
        ));
    }
    Ok(json!({"text":lines.join("\n"),"scope":scope.key(),"recall":result}))
}

/// Transport historique session.project, préfixe ':' réservé aux opérations typées.
pub async fn command(s: &Services, sid: &str, input: &str) -> Result<Value> {
    let session = s.sessions.require(sid).await?;
    ensure!(
        session.kind == penelope_kernel::session::SessionKind::Chat && session.closed_at.is_none(),
        "fil actif requis"
    );
    let m = s.personal();
    let scope = m.scope(sid).await?;
    let (scope, input) = match input.strip_prefix("fil ") {
        Some(sub) => (scope.conversation(), sub),
        None => (scope, input),
    };
    let (verb, arg) = pair(input);
    let mut status = String::new();
    match verb {
        "chercher" | "source" | "profil" | "entité" | "avant" => {
            return search(&m, &scope, verb, arg).await;
        }
        "bilan" => {
            let cfg = s.config.config();
            let next = penelope_kernel::cron::Cron::parse(&cfg.memory.dreaming_cron)
                .ok()
                .and_then(|cron| cron.next_after_ms(s.clock.now_ms(), &cfg.owner.timezone));
            let report = m.last().await?;
            let text = report.as_ref().map_or_else(
                || "Aucune passe avec travail.".into(),
                |r| {
                    format!(
                        "{} observations examinées, {} propositions, {} contradictions, {} suppressions, {} restantes. {} ms.",
                        r.examined, r.candidates, r.disputes, r.purged, r.remaining, r.elapsed_ms
                    )
                },
            );
            return Ok(json!({"text":text,"report":report,"next":next}));
        }
        "créer" => {
            let id = m.create(arg).await?;
            status = format!("Projet créé · {id}");
        }
        "lier" => m.bind(&scope, Some(arg)).await?,
        "détacher" => m.bind(&scope, None).await?,
        "renommer" | "décrire" | "archiver" | "restaurer" | "supprimer" => {
            let arg = if matches!(verb, "archiver" | "supprimer") {
                confirmed(arg)?
            } else {
                arg
            };
            let (id, rest) = pair(arg);
            let (version, value) = pair(rest);
            let change = match verb {
                "renommer" => Change::Rename(value.into()),
                "décrire" => Change::Describe(serde_json::from_str(value)?),
                "archiver" => Change::Archive,
                "restaurer" => Change::Restore,
                _ => Change::Delete,
            };
            m.change(id, version.parse()?, change).await?;
            if verb == "supprimer" {
                m.purge().await?;
            }
        }
        "déclarer" => {
            let (category, rest) = pair(arg);
            let (entity, text) = pair(rest);
            ensure!(!entity.is_empty(), "entité obligatoire");
            let id = m.declare(&scope, category, entity, text, vec![]).await?;
            status = format!("Déclaration #{id}");
        }
        "confirmer" => {
            let (id, rest) = pair(arg);
            let (other, text) = pair(rest);
            let t = lookup(&m, &scope, id.parse()?).await?;
            let mut links = vec![(t.id, Link::Confirms)];
            if other != "-" {
                let opposite = lookup(&m, &scope, other.parse()?).await?;
                ensure!(
                    opposite.id != t.id && opposite.entity == t.entity && !t.entity.is_empty(),
                    "sources incompatibles"
                );
                links.push((opposite.id, Link::Replaces));
            }
            let id = m
                .declare(&scope, &t.category, &t.entity, text, links)
                .await?;
            status = format!("Confirmation #{id}");
        }
        "corriger" => {
            let (id, text) = pair(arg);
            let t = lookup(&m, &scope, id.parse()?).await?;
            let id = m
                .declare(
                    &scope,
                    &t.category,
                    &t.entity,
                    text,
                    vec![(t.id, Link::Replaces)],
                )
                .await?;
            status = format!("Correction #{id}");
        }
        "oublier" => {
            let target = confirmed(arg)?;
            let id = if Some(target) == scope.key().strip_prefix("p:") {
                None
            } else {
                Some(target.parse()?)
            };
            m.forget(&scope, id).await?;
            m.purge().await?;
            status = "Purge de la cible terminée".into();
        }
        "invalider" => m.invalidate(&scope, confirmed(arg)?.parse()?).await?,
        "exporter" => {
            m.publish(&scope, arg.parse()?).await?;
            status = "Copie Markdown locale créée".into();
        }
        "autoriser" | "révoquer" | "cesser" => {
            let (source, rest) = pair(confirmed(arg)?);
            let (account, days) = pair(rest);
            m.policy(
                &scope,
                source,
                account,
                if verb == "autoriser" {
                    days.parse()?
                } else {
                    0
                },
                verb != "révoquer",
            )
            .await?;
            status = "Politique de conservation enregistrée".into();
        }
        "nuit" => {
            let settings: Value = serde_json::from_str(confirmed(arg)?)?;
            ensure!(
                settings.is_object() && settings["inference"].as_u64().unwrap_or(0) == 0,
                "consolidation déterministe, budget inférence nul"
            );
            s.kv_set("personal.night", &settings.to_string()).await?;
            status = "Paramètres enregistrés".into();
        }
        "liste" => {}
        _ => anyhow::bail!("Opération inconnue. Utiliser :liste, :chercher, :source ou :bilan."),
    }
    let current = m.scope(sid).await?;
    let projects = m.projects().await?;
    let active = current.key().strip_prefix("p:");
    let mut lines = vec![status, format!("Périmètre · {}", current.key())];
    for p in projects.iter().take(24) {
        lines.push(format!(
            "{} · {} v{} {}",
            p.name,
            p.id,
            p.revision,
            if p.archived { "archivé" } else { "" }
        ));
    }
    Ok(json!({"text":lines.join("\n"),"project":active,"projects":projects,"session":sid}))
}

/// La génération n'emporte aucune citation dans l'historique ni dans un résumé.
pub async fn references(s: &Services, sid: &str, text: &str) -> Result<Option<String>> {
    if text.trim().is_empty()
        || !s
            .sessions
            .get(sid)
            .await?
            .is_some_and(|x| x.kind == penelope_kernel::session::SessionKind::Chat)
    {
        return Ok(None);
    }
    let m = s.personal();
    let scope = m.scope(sid).await?;
    let cfg = s.config.config();
    if cfg.memory.recall_budget_tokens == 0 {
        return Ok(None);
    }
    let q = Query {
        text: text.into(),
        limit: 3,
        token_budget: cfg.memory.recall_budget_tokens.min(512) as u64,
        ..Default::default()
    };
    let Ok(Ok(result)) = tokio::time::timeout(
        std::time::Duration::from_millis(cfg.memory.recall_timeout_ms),
        m.recall(&scope, q),
    )
    .await
    else {
        return Ok(None);
    };
    let mut block = String::new();
    if let Some(project) = scope.key().strip_prefix("p:") {
        block.push_str(&format!("\nProjet actif {project}."));
    }
    for row in result.rows {
        if matches!(
            row.state.as_str(),
            "replaced" | "invalid" | "expired" | "cancelled"
        ) {
            continue;
        }
        block.push_str(&format!("\nRéférence locale #{} ({}, {}). Consultation par le propriétaire via /projet :source {}. Ne pas en déduire le contenu.", row.id, row.origin, row.state, row.id));
    }
    Ok((!block.is_empty()).then_some(block))
}

pub async fn night(s: &Services) -> Result<()> {
    let cfg = s.config.config();
    let settings = s
        .kv_get("personal.night")
        .await?
        .map(|raw| serde_json::from_str::<Value>(&raw))
        .transpose()?
        .unwrap_or_default();
    if settings["enabled"] != false {
        if settings["priority"] != "normal" {
            tokio::task::yield_now().await;
        }
        s.personal()
            .consolidate(
                cfg.memory.dream_batch,
                settings["budget_ms"].as_u64().unwrap_or(3000).min(60000),
                settings["propose"] != false,
            )
            .await?;
    }
    Ok(())
}
