//! Adaptateurs locaux bornés. Les chemins sont choisis par le propriétaire.
//! Seuls l'état et l'empreinte entrent en mémoire, jamais le contenu d'un fichier.
use super::*;
use penelope_kernel::{
    canonical::canonical_hash,
    risk::{PolicyDecision, RiskClass},
};
use penelope_memory::personal::Observation;
use std::{path::PathBuf, time::UNIX_EPOCH};

pub(super) fn supported(name: &str) -> bool {
    matches!(
        name,
        "local.file" | "local.directory" | "local.git" | "local.schedule" | "local.mission"
    )
}

async fn snapshot(s: &Services, w: &Watch) -> Result<String> {
    let spec = &w.spec;
    match spec.source.as_str() {
        "local.mission" => {
            let m = crate::mission::read(s, &w.sid)
                .await?
                .ok_or_else(|| StoreError::other("mission absente"))?;
            require(
                m.public_id().as_deref() == Some(&spec.reference),
                "génération remplacée",
            )?;
            Ok(m.state.as_str().to_owned())
        }
        "local.schedule" => {
            let schedule = s
                .schedules
                .get(&spec.reference)
                .await?
                .ok_or_else(|| StoreError::other("déclencheur absent"))?;
            require(
                schedule.target["origin_session"] == w.sid,
                "déclencheur étranger",
            )?;
            require(schedule.last_error.is_none(), "état inconnu")?;
            Ok(format!(
                "{} · {} · {}",
                schedule.kind.as_str(),
                schedule.state,
                schedule.runs
            ))
        }
        _ => {
            let raw = if spec.source == "local.git" {
                format!("{}/.git/HEAD", spec.reference.trim_end_matches('/'))
            } else {
                spec.reference.clone()
            };
            let roots = crate::helpers::default_workspaces(s);
            let path = penelope_tools::fs::resolve(&raw, &roots)
                .map_err(|_| StoreError::other("chemin refusé"))?;
            let denied = crate::helpers::denied_reads(s);
            require(
                !penelope_platform::sandbox::is_within(&path, &denied),
                "lecture refusée",
            )?;
            let directory = spec.source == "local.directory";
            let name = if directory { "fs_list" } else { "fs_read" };
            let verdict = s
                .policies
                .evaluate(
                    &s.config.config().mcp.policy,
                    name,
                    None,
                    &json!({"path":path}),
                    RiskClass::Read,
                    None,
                    Some(&w.sid),
                )
                .await?;
            require(
                verdict.decision == PolicyDecision::Auto,
                "lecture non autorisée",
            )?;
            let git = spec.source == "local.git";
            tokio::task::spawn_blocking(move || metadata(path, directory, git, &roots, &denied))
                .await
                .map_err(|_| StoreError::other("lecture interrompue"))?
        }
    }
}
fn metadata(
    path: PathBuf,
    directory: bool,
    git: bool,
    roots: &[PathBuf],
    denied: &[PathBuf],
) -> Result<String> {
    let m = std::fs::symlink_metadata(&path)?;
    require(
        if directory { m.is_dir() } else { m.is_file() },
        "type inattendu",
    )?;
    let modified = m
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_err(|_| StoreError::other("date inconnue"))?
        .as_nanos();
    let mut state = format!("{}:{modified}", m.len());
    if git {
        require(m.len() <= 512, "HEAD tronqué")?;
        let head = std::fs::read_to_string(&path)?;
        state = head.trim().to_owned();
        if let Some(branch) = head.trim().strip_prefix("ref: refs/heads/") {
            let base = path
                .parent()
                .ok_or_else(|| StoreError::other("dépôt absent"))?
                .join("refs/heads");
            let tip = base.join(branch).canonicalize()?;
            require(
                tip.starts_with(base)
                    && penelope_platform::sandbox::is_within(&tip, roots)
                    && !penelope_platform::sandbox::is_within(&tip, denied),
                "référence hors périmètre",
            )?;
            let info = std::fs::metadata(&tip)?;
            require(
                info.is_file() && info.len() <= 512,
                "référence absente ou tronquée",
            )?;
            state.push_str(std::fs::read_to_string(tip)?.trim());
        }
    }
    Ok(format!("Empreinte {}", canonical_hash(&json!(state))))
}

pub(super) async fn inspect(s: &Services, w: &Watch) -> Result<()> {
    let memory = s.personal();
    let scope = memory.scope(&w.sid).await?;
    require(
        scope.key() == w.scope && !stopped(s).await,
        "portée retirée",
    )?;
    let spec = &w.spec;
    let permit = memory
        .permit(&scope, &spec.source, &spec.account)
        .await?
        .ok_or_else(|| StoreError::other("accès retiré"))?;
    let excerpt = snapshot(s, w).await?;
    let id = w.id;
    let text = excerpt.clone();
    let revision = w.revision;
    let previous = s
        .store
        .read(move |c| {
            let w = load(c, id)?;
            require(
                w.revision == revision && allowed(c, &w)? && available(c, &w.scope)?,
                "veille modifiée",
            )?;
            Ok(c.query_row(
                "SELECT id,excerpt=? FROM observations WHERE scope=? AND source=? AND account=? AND reference=? AND conversation=? ORDER BY id DESC LIMIT 1",
                params![
                    text,
                    w.scope,
                    w.spec.source,
                    w.spec.account,
                    w.spec.reference,
                    w.spec.conversation
                ],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?)
        })
        .await?;
    if previous.is_some_and(|(_, same)| same) {
        return Ok(());
    }
    memory
        .observe(
            &permit,
            Observation {
                source: spec.source.clone(),
                account: spec.account.clone(),
                conversation: spec.conversation.clone(),
                reference: spec.reference.clone(),
                version: canonical_hash(&json!([previous.map(|p| p.0), excerpt])),
                excerpt,
                category: "observation".into(),
                confidence: 90,
                ..Default::default()
            },
            vec![],
        )
        .await?;
    Ok(())
}
