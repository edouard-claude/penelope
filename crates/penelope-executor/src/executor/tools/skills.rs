//! Skills et sous-agents.

use super::*;

impl NativeToolExecutor {
    pub(super) async fn skill_tools(
        &self,
        name: &str,
        args: &Value,
        _cancel: &penelope_llm::CancelToken,
    ) -> ToolResult<ToolOutcome> {
        let s = &self.services;

        let v = match name {
            "skill_search" => {
                let hits = s
                    .skills
                    .search(&str_arg(args, "query")?, u_arg(args, "limit").unwrap_or(5));
                json!(
                    hits.iter()
                        .map(|(k, score)| {
                            // Une skill dont un binaire requis manque est annoncée telle
                            // quelle (issue #156) : elle reste listée — c'est au
                            // propriétaire d'installer, jamais à Pénélope (#146) — mais
                            // le modèle sait avant de l'appliquer qu'elle échouera.
                            let mut o = json!({
                                "name": k.name, "description": k.description, "score": score
                            });
                            let missing = penelope_app::machine::missing_binaries(&k.requires);
                            if !missing.is_empty() {
                                o["binaires_manquants"] = json!(missing);
                            }
                            o
                        })
                        .collect::<Vec<_>>()
                )
            }
            "skill_load" => {
                let name = str_arg(args, "name")?;
                let sk = s
                    .skills
                    .get(&name)
                    .ok_or_else(|| ToolError::Invalid(format!("skill `{name}` introuvable")))?;
                // Un corps venu d'ailleurs parle en outils Claude Code et en chemins
                // relatifs : la table de correspondance et le dossier absolu sont posés
                // devant, sans toucher au fichier (issue #146).
                let content = match penelope_skills::install::portage_note(&sk) {
                    Some(note) => format!("{note}{}", sk.body),
                    None => sk.body.clone(),
                };
                let mut out = json!({
                    "name": sk.name, "allowed_tools": sk.allowed_tools,
                    "requires": sk.requires, "content": content
                });
                // Dit avant l'application, pas au premier échec de commande (issue #156).
                let missing = penelope_app::machine::missing_binaries(&sk.requires);
                if !missing.is_empty() {
                    out["binaires_manquants"] = json!(missing);
                    out["remarque"] = json!(format!(
                        "Binaire(s) absent(s) de cette machine : {}. Les étapes qui les \
                         appellent échoueront ; dis-le au propriétaire plutôt que de \
                         contourner.",
                        missing.join(", ")
                    ));
                }
                // Le corps lu reste dans l'historique : sa modification ultérieure sera
                // dite au modèle (`<mise-a-jour>`, #236).
                if !self.env.session_id.is_empty() {
                    let loaded = json!({"name": sk.name, "body_hash": sk.body_hash});
                    let draft = penelope_kernel::event::EventDraft::new(
                        penelope_context::store::KIND_SKILL_LOADED,
                        loaded,
                    )
                    .session(&self.env.session_id);
                    if let Err(e) = s.events.append(draft).await {
                        tracing::warn!(error = %e, "chargement de skill non journalisé");
                    }
                }
                out
            }
            "skill_propose" | "skill_patch" => {
                let skill_name = str_arg(args, "name")?;
                let existing = s.skills.get(&skill_name);
                let proposal = penelope_skills::SkillProposal {
                    name: skill_name.clone(),
                    description: args
                        .get("description")
                        .and_then(|v| v.as_str())
                        .map(String::from)
                        .or_else(|| existing.as_ref().map(|k| k.description.clone()))
                        .unwrap_or_default(),
                    body: str_arg(args, "body")?,
                    allowed_tools: args
                        .get("allowed_tools")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .or_else(|| existing.as_ref().map(|k| k.allowed_tools.clone()))
                        .unwrap_or_default(),
                    kind: if name == "skill_patch" {
                        "patch"
                    } else {
                        "create"
                    }
                    .into(),
                    diff: String::new(),
                    rationale: String::new(),
                };
                proposal.validate().map_err(ToolError::Invalid)?;
                let root = s.platform.dirs.skills();
                let path = penelope_skills::write_skill(&root, &proposal).map_err(ToolError::Io)?;
                penelope_app::services::reload_skills(s)
                    .await
                    .map_err(|e| ToolError::Io(e.to_string()))?;
                json!({"written": path, "name": proposal.name})
            }

            other => return Err(ToolError::Unknown(other.to_string())),
        };
        Ok(ToolOutcome::ok(v))
    }
    pub(super) async fn delegate(
        &self,
        args: &Value,
        cancel: &penelope_llm::CancelToken,
    ) -> ToolResult<ToolOutcome> {
        let o = self
            .orchestrator
            .as_ref()
            .ok_or_else(|| ToolError::Other("sous-agents indisponibles".into()))?;
        let request = penelope_app::ports::SubAgentRequest {
            kind: args
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("general")
                .to_string(),
            prompt: str_arg(args, "prompt")?,
            model: args.get("model").and_then(|v| v.as_str()).map(String::from),
            tools: args
                .get("tools")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            max_calls: args
                .get("budget")
                .and_then(|v| v.as_u64())
                .map(|n| n.clamp(1, 200) as u32),
        };
        let v = o
            .spawn_sub_agent(&self.env.session_id, request, &self.env.origin, cancel)
            .await
            .map_err(ToolError::Other)?;
        Ok(ToolOutcome::ok(v))
    }
}
