//! Administration des serveurs MCP par RPC.

use penelope_app::{ports::McpAdmin, services::Services};
use penelope_kernel::api::{DoctorCheck, method};
use serde_json::{Value, json};
use std::sync::Arc;
fn required_str(p: &Value, k: &str) -> anyhow::Result<String> {
    p[k].as_str()
        .map(String::from)
        .ok_or_else(|| anyhow::anyhow!("paramètre `{k}` manquant"))
}

/// Déclaration de serveur passée en paramètre : `toml` (texte d'un fichier `mcp.d`) ou
/// `config` (objet JSON).
fn mcp_config_param(p: &Value) -> anyhow::Result<penelope_mcp::config::ServerConfig> {
    if let Some(raw) = p.get("toml").and_then(|v| v.as_str()) {
        let default_name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let mut v = penelope_mcp::config::parse_file(raw, default_name)?;
        if v.len() != 1 {
            anyhow::bail!(
                "une déclaration à la fois : le fichier en contient {}",
                v.len()
            );
        }
        let cfg = v.remove(0);
        if cfg.name.is_empty() {
            anyhow::bail!("paramètre `name` manquant (ou champ `name` dans la déclaration)");
        }
        return Ok(cfg);
    }
    match p.get("config") {
        Some(c) => Ok(serde_json::from_value(c.clone())?),
        None => anyhow::bail!("paramètre `toml` manquant"),
    }
}

/// Résultat d'une modification : ce qui a changé et l'état du serveur après coup.
async fn mcp_change(
    sup: &dyn penelope_app::ports::McpAdmin,
    name: &str,
    report: &crate::ReloadReport,
) -> Value {
    let status = sup.statuses().await.into_iter().find(|s| s.name == name);
    json!({"report": report, "status": status})
}

/// Administration des serveurs MCP.
pub async fn rpc(
    s: &Services,
    supervisor: Option<Arc<dyn McpAdmin>>,
    method: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    let mcp = || {
        supervisor
            .clone()
            .ok_or_else(|| anyhow::anyhow!("superviseur MCP non démarré dans ce daemon"))
    };
    match method {
        method::MCP_PROMPTS => Ok(json!(
            mcp()?
                .prompts(&required_str(p, "name")?)
                .await
                .map_err(anyhow::Error::msg)?
        )),
        method::MCP_PROMPT => {
            let sup = mcp()?;
            let name = required_str(p, "name")?;
            let prompt = required_str(p, "prompt")?;
            let args = p["args"].clone();
            anyhow::ensure!(args.is_object(), "arguments invalides");
            let rendered = sup
                .get_prompt(&name, &prompt, args)
                .await
                .map_err(anyhow::Error::msg)?;
            let lines: Vec<_> = rendered["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| m["content"]["text"].as_str().or(m["content"].as_str()))
                .collect();
            anyhow::ensure!(!lines.is_empty(), "aucun texte rendu");
            Ok(json!({"text":lines.join("\n\n")}))
        }

        method::MCP_LIST => {
            let sup = mcp()?;
            sup.refresh().await;
            let servers: Vec<Value> = sup
                .statuses()
                .await
                .into_iter()
                .map(|st| {
                    json!({
                        "name": st.name,
                        "state": st.state.as_str(),
                        "transport": st.transport,
                        "tools": st.tool_count,
                        "running": st.running,
                        "lazy": st.lazy,
                        "keychain": st.keychain,
                        "protocol": st.protocol,
                        "calls": st.calls,
                        "errors": st.errors,
                        "p95_ms": st.p95_ms.round(),
                        "last_error": st.last_error,
                    })
                })
                .collect();
            let invalid: Vec<Value> = sup
                .invalid()
                .into_iter()
                .map(|(file, error)| json!({"file": file, "error": error}))
                .collect();
            Ok(json!({"servers": servers, "invalid": invalid, "dir": sup.dir()}))
        }
        method::MCP_SHOW => {
            let name = required_str(p, "name")?;
            mcp()?.show(&name).await.map_err(anyhow::Error::msg)
        }
        method::MCP_ADD => {
            let sup = mcp()?;
            let cfg = mcp_config_param(p)?;
            let name = cfg.name.clone();
            let report = sup.add(cfg, false).await.map_err(anyhow::Error::msg)?;
            Ok(mcp_change(&*sup, &name, &report).await)
        }
        method::MCP_EDIT => {
            let sup = mcp()?;
            let name = required_str(p, "name")?;
            let patch = p
                .get("patch")
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("paramètre `patch` manquant"))?;
            let report = sup.edit(&name, &patch).await.map_err(anyhow::Error::msg)?;
            Ok(mcp_change(&*sup, &name, &report).await)
        }
        method::MCP_RM => {
            let name = required_str(p, "name")?;
            let report = mcp()?.remove(&name).await.map_err(anyhow::Error::msg)?;
            Ok(json!({"report": report}))
        }
        method::MCP_ENABLE | method::MCP_DISABLE => {
            let sup = mcp()?;
            let name = required_str(p, "name")?;
            let report = sup
                .set_enabled(&name, method == method::MCP_ENABLE)
                .await
                .map_err(anyhow::Error::msg)?;
            Ok(mcp_change(&*sup, &name, &report).await)
        }
        method::MCP_RESTART => {
            let name = required_str(p, "name")?;
            let status = mcp()?.restart(&name).await.map_err(anyhow::Error::msg)?;
            Ok(serde_json::to_value(status)?)
        }
        method::MCP_TEST => {
            let sup = mcp()?;
            let cfg = match p.get("name").and_then(|n| n.as_str()) {
                Some(name) if p.get("toml").is_none() => sup
                    .config_of(name)
                    .await
                    .ok_or_else(|| anyhow::anyhow!("serveur MCP introuvable : `{name}`"))?,
                _ => mcp_config_param(p)?,
            };
            Ok(sup.test(&cfg).await)
        }
        method::MCP_LOGS => {
            let name = required_str(p, "name")?;
            let n = p.get("lines").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let lines = mcp()?
                .logs(&name, n.clamp(1, 500))
                .await
                .map_err(anyhow::Error::msg)?;
            Ok(json!({"name": name, "lines": lines}))
        }
        method::MCP_AUTH => {
            let name = required_str(p, "name")?;
            if let Some(callback) = p.get("callback").and_then(|c| c.as_str()) {
                let server = crate::auth::complete(s, callback)
                    .await
                    .map_err(anyhow::Error::msg)?;
                if server != name {
                    anyhow::bail!("cette adresse autorise `{server}`, pas `{name}`");
                }
                let status = match supervisor.clone() {
                    Some(sup) => sup
                        .restart(&server)
                        .await
                        .map(|st| serde_json::to_value(st).unwrap_or_default())
                        .unwrap_or_else(|e| json!({"error": e})),
                    None => Value::Null,
                };
                return Ok(json!({"server": server, "authorized": true, "status": status}));
            }
            let sup = supervisor
                .clone()
                .ok_or_else(|| anyhow::anyhow!("superviseur MCP indisponible"))?;
            let cfg = sup
                .config_of(&name)
                .await
                .ok_or_else(|| anyhow::anyhow!("serveur MCP `{name}` inconnu"))?;
            let start = crate::auth::start(s, &cfg, None)
                .await
                .map_err(anyhow::Error::msg)?;
            let mut v = serde_json::to_value(&start)?;
            v["text"] = json!(crate::auth::prompt_text(&start));
            Ok(v)
        }
        other => Err(anyhow::anyhow!("méthode inconnue : {other}")),
    }
}

pub async fn mcp_checks(s: &Services, sup: &dyn McpAdmin) -> Vec<DoctorCheck> {
    let mut out = Vec::new();
    // L'URL enregistrée chez le fournisseur doit être exactement celle-ci.
    let mcfg = &s.config.config().mcp;
    let redirect = if mcfg.oauth_redirect_mode == "public_callback" {
        mcfg.public_callback_url.clone()
    } else {
        penelope_mcp::oauth::loopback_redirect(&mcfg.callback_host, mcfg.callback_port)
    };
    out.push(DoctorCheck::ok(
        "mcp.oauth.redirect",
        "Retour OAuth MCP",
        format!("{redirect} (à enregistrer tel quel chez le fournisseur)"),
    ));
    for st in sup.statuses().await {
        let id = format!("mcp.{}", st.name);
        let label = format!("Serveur MCP `{}`", st.name);
        if let Some(cfg) = sup.config_of(&st.name).await
            && let Err(e) = cfg.resolve_secrets(s.platform.secrets.as_ref())
        {
            out.push(DoctorCheck::fail(
                &id,
                &label,
                e.to_string(),
                Some("penelope secret set <nom du secret>".into()),
            ));
            continue;
        }
        use penelope_mcp::ServerState::*;
        out.push(match st.state {
            Ready | Degraded => DoctorCheck::ok(
                &id,
                &label,
                format!("{} outil(s), {} appel(s)", st.tool_count, st.calls),
            ),
            Configured if st.tool_count > 0 => DoctorCheck::ok(
                &id,
                &label,
                format!("{} outil(s), démarre au premier appel", st.tool_count),
            ),
            Disabled => DoctorCheck::ok(&id, &label, "désactivé".to_string()),
            _ => DoctorCheck::fail(
                &id,
                &label,
                format!(
                    "{} : {}",
                    st.state.as_str(),
                    st.last_error
                        .as_deref()
                        .unwrap_or("pas encore joint")
                        .chars()
                        .take(300)
                        .collect::<String>()
                ),
                // Relancer un serveur sans jeton ne lui en rend pas un (#466).
                Some(if st.state == AuthRequired {
                    format!("penelope mcp auth {}", st.name)
                } else {
                    format!("penelope mcp logs {0} ; penelope mcp restart {0}", st.name)
                }),
            ),
        });
        // #122 : un serveur qui joint le trousseau se voit, et la raison avec.
        if st.keychain {
            let why = if st.transport == "stdio"
                && sup
                    .config_of(&st.name)
                    .await
                    .is_some_and(|c| c.sandbox_profile == "full")
            {
                "ouvert : profil `full` (sandbox.allow_full_for)"
            } else {
                "ouvert, le reste du bac à sable tient (sandbox.allow_keychain_for)"
            };
            out.push(DoctorCheck::ok(
                &format!("{id}.keychain"),
                &format!("Trousseau de `{}`", st.name),
                why,
            ));
        }
        // #89 : un serveur stdio confiné doit refuser les mêmes lectures que le shell.
        if let Some(cfg) = sup.config_of(&st.name).await
            && cfg.effective_transport() == "stdio"
            && let Ok(p) = crate::stdio_profile(s, &cfg)
            && p.enforced()
            && p.deny_read.is_empty()
        {
            out.push(DoctorCheck::fail(
                &format!("{id}.sandbox"),
                &format!("Bac à sable de `{}`", st.name),
                "aucune lecture refusée : ce serveur lit `~/.ssh`, les secrets et la base",
                Some(
                    "penelope config set sandbox.deny_read '[\"~/.ssh\", \"{data}/secrets.enc\"]'"
                        .into(),
                ),
            ));
        }
    }
    for (file, error) in sup.invalid() {
        out.push(DoctorCheck::fail(
            &format!("mcp.invalid.{file}"),
            &format!("Déclaration MCP `{file}`"),
            &error,
            Some(format!(
                "corriger {}",
                sup.dir().join(format!("{file}.toml")).display()
            )),
        ));
    }
    out
}
