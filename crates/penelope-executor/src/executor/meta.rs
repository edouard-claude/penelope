//! Méta-outils (`tool_search`, `tool_describe`, `tool_call`, MCP) et réponses web.

use super::*;
use penelope_vault::turn_trust::{frame_result, label_value};

/// Un résultat qui porte ses sources externes dans son texte, que le modèle lit, et dans sa
/// valeur, que le ledger rejoue.
pub(super) fn exposed_outcome(value: Value, from: &str, sources: &[String]) -> ToolOutcome {
    if sources.is_empty() {
        return ToolOutcome::ok(value);
    }
    let text = frame_result(&penelope_tools::render(&value), from, sources);
    let mut out = ToolOutcome::ok(label_value(value, from, sources));
    out.text = text;
    out
}

impl NativeToolExecutor {
    /// Réponse de `http_fetch` telle que le modèle la lit : une page HTML devient du texte
    /// lisible et le brut reste relisible en artefact (issue #8) ; le tout encadré comme
    /// donnée non fiable (§13.3).
    pub(super) async fn fetched_page(&self, mut v: Value, url: &str) -> ToolResult<ToolOutcome> {
        let s = &self.services;
        let content_type = v["contentType"].as_str().unwrap_or_default().to_string();
        let body = v["body"].as_str().unwrap_or_default().to_string();
        if penelope_tools::html::looks_like_html(&content_type, &body) {
            let base = v["url"].as_str().and_then(|u| url::Url::parse(u).ok());
            let text = penelope_tools::html::to_text(&body, base.as_ref());
            let raw = s
                .context
                .history
                .put_artifact(
                    Some(&self.env.session_id),
                    self.env.run_id.as_deref(),
                    "html",
                    None,
                    &body,
                )
                .await?;
            v["body"] = json!(text);
            v["format"] = json!("texte extrait du HTML");
            v["raw_artifact"] = json!(raw.id);
        }
        // Une forge dont le client est connecté : le dire au lieu de laisser le modèle
        // réapprendre à chaque sujet (issue #156). La lecture a déjà eu lieu, rien n'est
        // bloqué — c'est une remarque, comme celle du réseau coupé (#106).
        let hint = match penelope_app::machine::cached(s).await {
            Some(inv) => penelope_app::machine::forge_hint(&inv, url),
            None => None,
        };
        if let Some(h) = &hint {
            v["remarque"] = json!(h);
        }
        let mut shown = penelope_tools::render(&v);
        if let Some(id) = v["raw_artifact"].as_str() {
            shown.push_str(&format!("\n\n[HTML d'origine : artifact_read(\"{id}\")]"));
        }
        let mut o = ToolOutcome::ok(v);
        o.text = penelope_observe::injection::wrap_untrusted(&format!("http_fetch {url}"), &shown);
        Ok(o)
    }

    /// Ce que cet exécuteur a lu d'externe. Un sous-agent parle hors du transcript de sa
    /// session : son exécuteur en est la seule trace.
    pub fn external_sources(&self) -> Vec<String> {
        self.external
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    /// Dans un run, le réseau ouvert par `sandbox.shell_network` compte comme celui que
    /// l'appel demande, à l'égal d'une étape `shell`. En conversation, seul l'appel compte :
    /// le réglage exposerait toutes les sessions de l'instance (ADR 0027).
    pub(super) fn is_external(&self, tool: &str, args: &Value, text: &str) -> bool {
        let network = wants_network(tool, args)
            || (tool == "shell_exec"
                && self.env.run_id.is_some()
                && self.services.config.config().sandbox.shell_network);
        penelope_vault::turn_trust::is_external(tool, network, text)
    }

    /// Note une source externe. Un outil externe par nature est noté avant de partir, les
    /// autres à la lecture de leur texte, avant que le ledger ne le retienne : un effet
    /// rejoué après un arrêt trouve son run déjà marqué. La marque du run est réécrite à
    /// chaque appel : une écriture manquée n'est jamais crue faite.
    pub(super) async fn observe_source(
        &self,
        tool: &str,
        args: &Value,
        text: &str,
    ) -> anyhow::Result<()> {
        if !self.is_external(tool, args, text) {
            return Ok(());
        }
        self.external
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(tool.to_string());
        if let Some(run) = &self.env.run_id {
            penelope_vault::turn_trust::mark_run(&self.services, run, tool)
                .await
                .inspect_err(
                    |error| tracing::error!(%error, run, tool, "provenance du run non enregistrée"),
                )?;
        }
        Ok(())
    }

    pub(super) async fn turn_trust(&self) -> ToolResult<penelope_vault::turn_trust::TurnTrust> {
        let s = &self.services;
        let internal = matches!(self.env.origin, Origin::Internal { .. });
        let mut trust = penelope_vault::turn_trust::load(s, &self.env.session_id, internal).await;
        trust.expose(&self.external_sources());
        if let Some(run) = &self.env.run_id {
            let sources = penelope_vault::turn_trust::run_sources(s, run)
                .await
                .map_err(|e| ToolError::Other(e.to_string()))?;
            trust.expose(&sources);
        }
        Ok(trust)
    }

    pub(super) async fn tool_search(&self, args: &Value) -> ToolResult<ToolOutcome> {
        let q = str_arg(args, "query")?;
        let vector = match &self.orchestrator {
            Some(o) => o.embed_query(&q).await,
            None => None,
        };
        let limit = u_arg(args, "limit").unwrap_or(10);
        let server = args.get("server").and_then(|v| v.as_str());
        // Outils natifs à la demande d'abord (#104) : leur description est la nôtre.
        let natives: Vec<Value> = if server.is_none() || server == Some("natif") {
            penelope_tools::search_on_demand(&q, limit)
                .into_iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "server": "natif",
                        "description": t.description.chars().take(200).collect::<String>(),
                        "risk": t.risk.as_str(),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let hits = self
            .services
            .mcp_tools
            .search_hybrid(&q, vector.as_deref(), server, limit)
            .await?;
        if hits.is_empty() && natives.is_empty() {
            return Ok(ToolOutcome::ok(json!({
                "résultats": [],
                "remarque": "aucun outil ne correspond ; les serveurs MCP : /mcp",
            })));
        }
        if hits.is_empty() {
            return Ok(ToolOutcome::ok(json!(natives)));
        }
        // Descriptions écrites par les serveurs : encadrées comme tout contenu observé,
        // avec l'alerte du détecteur local s'il y voit une consigne (#92).
        let mut all = natives;
        all.extend(hits.iter().map(|h| h.tool.short()));
        Ok(untrusted_listing("mcp tool_search", json!(all)))
    }

    pub(super) async fn tool_describe(&self, args: &Value) -> ToolResult<ToolOutcome> {
        let names: Vec<String> = args
            .get("names")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            return Err(ToolError::Invalid("`names` est vide".into()));
        }
        // Natifs : schéma du catalogue, et l'outil décrit rejoint la liste de la session.
        let (natives, mcp): (Vec<String>, Vec<String>) = names
            .into_iter()
            .partition(|n| penelope_tools::tool_spec(n).is_some());
        let mut described: Vec<Value> = Vec::new();
        for n in &natives {
            if let Some(t) = penelope_tools::tool_spec(n) {
                crate::tools_on_demand::touch(&self.services, &self.env.session_id, n).await;
                described.push(json!({
                    "name": t.name,
                    "server": "natif",
                    "description": t.description,
                    "inputSchema": t.schema,
                    "risk": t.risk.as_str(),
                }));
            }
        }
        if mcp.is_empty() {
            return Ok(ToolOutcome::ok(json!(described)));
        }
        let v = self.services.mcp_tools.describe(&mcp).await?;
        described.extend(v);
        Ok(untrusted_listing("mcp tool_describe", json!(described)))
    }

    /// `tool_call` : un outil natif (à la demande ou non) part par le même chemin qu'un
    /// appel direct ; sinon, un outil MCP.
    pub(super) async fn tool_call(
        &self,
        args: &Value,
        cancel: &penelope_llm::CancelToken,
    ) -> ToolResult<ToolOutcome> {
        let name = str_arg(args, "name")?;
        let inner = call_arguments(args)?;
        if penelope_tools::tool_spec(&name).is_some() {
            return self.dispatch(&name, &inner, cancel).await;
        }
        self.mcp_call(&name, &inner).await
    }

    /// Remplace chaque `{"$file_base64": "<chemin>"}` des arguments par le contenu du
    /// fichier, encodé en base64 (#310). Le chemin suit les règles des outils `fs_*`
    /// (workspaces, `vault:`), les lectures interdites (`sandbox.deny_read`) sont refusées,
    /// et un fichier de plus de 15 Mo aussi.
    fn with_files(&self, args: &Value) -> ToolResult<Value> {
        use base64::Engine;
        const MAX_BYTES: u64 = 15 * 1024 * 1024;
        match args {
            Value::Object(o) if o.len() == 1 && o.contains_key("$file_base64") => {
                let raw = o["$file_base64"]
                    .as_str()
                    .ok_or_else(|| ToolError::Invalid("`$file_base64` attend un chemin".into()))?;
                let path = self.resolve_path(raw)?;
                // Le chemin réel est vérifié avant toute ouverture (lecture interdite,
                // fichier ordinaire), puis ouvert sans suivre de lien et sans bloquer ;
                // le descripteur doit désigner le même inode que le chemin vérifié.
                let real = std::fs::canonicalize(&path)
                    .map_err(|e| ToolError::Invalid(format!("`{raw}` : {e}")))?;
                let denied = denied_reads(&self.services)
                    .into_iter()
                    .map(|d| std::fs::canonicalize(&d).unwrap_or(d))
                    .any(|d| real.starts_with(&d));
                if denied {
                    return Err(ToolError::Denied(format!(
                        "`{raw}` est sous une lecture interdite (sandbox.deny_read)"
                    )));
                }
                let checked = std::fs::metadata(&real)
                    .map_err(|e| ToolError::Invalid(format!("`{raw}` : {e}")))?;
                if !checked.is_file() {
                    return Err(ToolError::Invalid(format!("`{raw}` n'est pas un fichier")));
                }
                let mut open = std::fs::OpenOptions::new();
                open.read(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
                }
                let file = open
                    .open(&real)
                    .map_err(|e| ToolError::Invalid(format!("`{raw}` : {e}")))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    let opened = file
                        .metadata()
                        .map_err(|e| ToolError::Invalid(format!("`{raw}` : {e}")))?;
                    if (opened.dev(), opened.ino()) != (checked.dev(), checked.ino())
                        || !opened.is_file()
                    {
                        return Err(ToolError::Denied(format!(
                            "`{raw}` a changé pendant la lecture : refusé"
                        )));
                    }
                }
                let mut bytes = Vec::new();
                use std::io::Read;
                file.take(MAX_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| ToolError::Invalid(format!("`{raw}` : {e}")))?;
                if bytes.len() as u64 > MAX_BYTES {
                    return Err(ToolError::Invalid(format!(
                        "`{raw}` dépasse 15 Mo, la limite par fichier"
                    )));
                }
                Ok(Value::String(
                    base64::engine::general_purpose::STANDARD.encode(bytes),
                ))
            }
            Value::Object(o) => Ok(Value::Object(
                o.iter()
                    .map(|(k, v)| Ok((k.clone(), self.with_files(v)?)))
                    .collect::<ToolResult<_>>()?,
            )),
            Value::Array(a) => Ok(Value::Array(
                a.iter()
                    .map(|v| self.with_files(v))
                    .collect::<ToolResult<_>>()?,
            )),
            other => Ok(other.clone()),
        }
    }

    pub(super) async fn mcp_call(&self, qualified: &str, args: &Value) -> ToolResult<ToolOutcome> {
        let s = &self.services;
        // L'intention est pour la carte, pas pour le serveur (#116).
        let args = &penelope_tools::args::without_intention(args);
        // Un fichier local passé par référence (#310) : son contenu n'entre qu'ici, après
        // la carte d'approbation (qui montre le chemin), jamais dans le tour du modèle.
        let args = &self.with_files(args)?;
        // Refus local, sans aller au serveur : `explain` y joint son schéma (#110).
        s.mcp_tools
            .validate_args(qualified, args)
            .await
            .map_err(|e| match e {
                penelope_mcp::McpError::UnknownTool(q) => ToolError::Unknown(q),
                penelope_mcp::McpError::InvalidArguments { reason, .. } => {
                    ToolError::Invalid(reason)
                }
                other => ToolError::Invalid(other.to_string()),
            })?;
        s.mcp_tools.mark_for_promotion(&[qualified.to_string()]);
        let gw = self
            .mcp
            .as_ref()
            .ok_or_else(|| ToolError::Other("aucun serveur MCP n'est démarré".into()))?;
        let memory = s.personal();
        // Aucun rattachement implicite du travail délégué à la mémoire globale.
        let scope = match s.sessions.get(&self.env.session_id).await {
            Ok(Some(session))
                if session.kind == penelope_kernel::session::SessionKind::Chat
                    && session.closed_at.is_none() =>
            {
                memory.scope(&self.env.session_id).await.ok()
            }
            _ => None,
        };
        let account = gw.observation_account(qualified, args).await;
        let permit = match (&scope, &account) {
            (Some(sc), Some(a)) => memory.permit(sc, qualified, a).await.ok().flatten(),
            _ => None,
        };
        let mut v = gw
            .call_tool(qualified, args, self.elicitation_destination())
            .await
            .map_err(ToolError::Uncertain)?;
        // Une image ou un son du serveur est posé sur disque, le texte garde le chemin (#304).
        crate::mcp_media::store(&mut v, &self.mcp_media_dir());
        let is_error = v.get("isError").and_then(|b| b.as_bool()).unwrap_or(false);
        // L'enveloppe dédiée reste hors du journal, même si la capture est refusée.
        // Ne pas consommer un champ homonyme étranger au contrat.
        let packet =
            v.get_mut("structuredContent")
                .and_then(Value::as_object_mut)
                .and_then(|object| {
                    let items = object.get("observations")?.as_array()?;
                    if !items.iter().any(|item| {
                        item.get("excerpt").is_some() && item.get("reference").is_some()
                    }) {
                        return None;
                    }
                    object.remove("observations")
                });
        if !is_error
            && let (Some(permit), Some(items)) = (permit, packet)
            && gw.observation_account(qualified, args).await == account
        {
            penelope_app::personal::capture(
                &memory,
                &permit,
                qualified,
                &serde_json::json!({"observations":items}),
            )
            .await;
        }
        let text = penelope_observe::injection::wrap_untrusted(qualified, &render_mcp_result(&v));
        Ok(ToolOutcome {
            value: v,
            is_error,
            text,
            eager: true,
        })
    }
}
