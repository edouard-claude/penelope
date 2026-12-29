//! Skills, workflows et sous-agents.

use super::*;

impl NativeToolExecutor {
    /// L'état du gate « vas-y » du plan de la session (#302) : ce que `workflow_start`
    /// refusé et `workflow_plan` sur un plan approuvé disent au modèle.
    pub(crate) async fn plan_gate(&self) -> ToolResult<penelope_workflow::plan::gate::Gate> {
        let s = &self.services;
        let plans = penelope_workflow::plan::PlanStore::new(s.store.clone());
        Ok(penelope_workflow::plan::gate::gate(&plans, &s.runs, &self.env.session_id).await?)
    }

    /// `workflow_start` depuis un canal, hors run : refusé, avec l'état réel du plan
    /// (#302). Le 03/10, le refus renvoyait à `workflow_plan` alors que le plan était
    /// approuvé et son run lancé ; la session a relancé quatre fois. Vérifié au
    /// précontrôle, avant toute carte, et à l'exécution.
    pub(crate) async fn channel_start_gate(&self) -> ToolResult<()> {
        if !self.env.origin.is_channel() || self.env.in_workflow {
            return Ok(());
        }
        Err(ToolError::Denied(self.plan_refusal().await?))
    }

    /// Le refus dit l'état du run du plan, erreur comprise : encadré si ce run a lu une
    /// source externe.
    async fn plan_refusal(&self) -> ToolResult<String> {
        use penelope_workflow::plan::gate::Gate;
        let gate = self.plan_gate().await?;
        let run = match &gate {
            Gate::Launched(p) => Some(&p.run.id),
            Gate::InReview {
                previous: Some(p), ..
            } => Some(&p.run.id),
            _ => None,
        };
        let refusal = gate.refusal();
        let Some(run) = run else {
            return Ok(refusal);
        };
        let sources = penelope_vault::turn_trust::shown_run_sources(&self.services, run).await;
        Ok(if sources.is_empty() {
            refusal
        } else {
            penelope_vault::turn_trust::frame_result(&refusal, &format!("run {run}"), &sources)
        })
    }

    /// Skills.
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

    /// Le run de cette étape et ceux qui l'ont lancé (sa série), du plus proche au plus
    /// lointain.
    async fn own_runs(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut next = self.env.run_id.clone();
        while let Some(id) = next.take() {
            if out.contains(&id) || out.len() > 8 {
                break;
            }
            next = self
                .services
                .runs
                .get(&id)
                .await
                .ok()
                .flatten()
                .and_then(|r| r.parent_run);
            out.push(id);
        }
        out
    }

    /// `workflow_status` et `workflow_control` : l'état lisible d'un run et son pilotage
    /// (#346).
    async fn run_tool(&self, name: &str, args: &Value) -> ToolResult<Value> {
        let s = &self.services;
        Ok(match name {
            "workflow_status" => {
                let run_id = str_arg(args, "run_id")?;
                let status = match &self.orchestrator {
                    Some(o) => o.run_status(&run_id).await,
                    None => None,
                };
                match status {
                    Some(v) => v.map_err(ToolError::Other)?,
                    None => serde_json::to_value(s.runs.get(&run_id).await?).unwrap_or_default(),
                }
            }
            "workflow_control" => {
                let op = str_arg(args, "op")?;
                let run_id = str_arg(args, "run_id")?;
                // Un run ne décide pas de sa propre autonomie, ni de celle d'un autre (#346).
                if self.env.in_workflow && matches!(op.as_str(), "autonomous" | "supervised") {
                    return Err(ToolError::Other(
                        "l'autonomie d'un run est une décision du propriétaire".into(),
                    ));
                }
                // Un run ne s'arrête pas lui-même, ni la série qui l'a lancé (#354) : le
                // 12/10, l'étape `dev` d'une story s'est crue bloquée et a annulé son run
                // alors qu'il avançait.
                if self.env.in_workflow
                    && matches!(op.as_str(), "pause" | "cancel")
                    && self.own_runs().await.contains(&run_id)
                {
                    return Err(ToolError::Denied(
                        "un run ne s'arrête pas lui-même : s'il est vraiment bloqué, rends \
                         `return_value(result=\"blocked\", content=<pourquoi, et ce qu'il \
                         faudrait>)` puis `step_done()` ; le propriétaire décide"
                            .into(),
                    ));
                }
                match &self.orchestrator {
                    Some(o) => o
                        .control_run(&run_id, &op)
                        .await
                        .map_err(ToolError::Other)?,
                    None => {
                        return Err(ToolError::Denied(
                            "pilotage indisponible sans orchestrateur".into(),
                        ));
                    }
                }
            }
            other => return Err(ToolError::Unknown(other.to_string())),
        })
    }

    /// Workflows et sous-agents.
    pub(super) async fn workflow_tools(
        &self,
        name: &str,
        args: &Value,
        cancel: &penelope_llm::CancelToken,
    ) -> ToolResult<ToolOutcome> {
        let s = &self.services;
        let cfg = s.config.config();

        let v =
            match name {
                "workflow_list" => {
                    json!(
                s.workflows
                    .all()
                    .iter()
                    .map(|e| json!({"id": e.workflow.metadata.id, "name": e.workflow.metadata.name,
                                    "description": e.workflow.metadata.description}))
                    .collect::<Vec<_>>()
            )
                }
                "workflow_describe" => {
                    let id = str_arg(args, "id")?;
                    let w = s.workflows.get(&id).ok_or_else(|| {
                        ToolError::Invalid(format!("workflow `{id}` introuvable"))
                    })?;
                    json!({"definition": w, "graphe": w.render_graph()})
                }
                "workflow_plan" => {
                    use penelope_workflow::plan::{PlanError, PlanStep, PlanStore};
                    let id = str_arg(args, "id")?;
                    s.workflows.get(&id).ok_or_else(|| {
                        ToolError::Invalid(format!("workflow `{id}` introuvable"))
                    })?;
                    let plans = PlanStore::new(s.store.clone());
                    let existing = plans.get(&self.env.session_id).await?;
                    let restore = args.get("restore_version").and_then(Value::as_u64);
                    let goal = args.get("goal").and_then(Value::as_str);
                    let steps = args.get("steps");
                    let draft = if let Some(mut old) = existing {
                        if old.plan.can_execute()
                            && args.get("expected_version").is_none()
                            && goal.is_some()
                            && steps.is_some()
                        {
                            let new = new_workflow_plan(&id, args)?;
                            plans.start_next(&self.env.session_id, &old, &new).await?;
                            new
                        } else {
                            if old.workflow_id != id {
                                return Err(ToolError::Invalid(format!(
                                    "la session prépare déjà le workflow `{}`",
                                    old.workflow_id
                                )));
                            }
                            if restore.is_some() || goal.is_some() || steps.is_some() {
                                let previous = old.clone();
                                let expected = args
                                    .get("expected_version")
                                    .and_then(Value::as_u64)
                                    .ok_or_else(|| {
                                        ToolError::Invalid(
                                            "expected_version requis pour réviser".into(),
                                        )
                                    })?;
                                // Un plan approuvé ne se révise plus : le refus dit aussi où
                                // en est son run (#302), pas seulement « déjà approuvé ».
                                let state = if old.plan.can_execute() {
                                    Some(self.plan_refusal().await?)
                                } else {
                                    None
                                };
                                let refused = |e: PlanError| {
                                    ToolError::Invalid(match (&e, &state) {
                                        (PlanError::AlreadyApproved, Some(state)) => {
                                            format!("{e} ; {state}")
                                        }
                                        _ => e.to_string(),
                                    })
                                };
                                if let Some(version) = restore {
                                    old.restore(expected, version).map_err(refused)?;
                                } else {
                                    let goal = goal
                                        .ok_or_else(|| ToolError::Invalid("goal requis".into()))?;
                                    let steps: Vec<PlanStep> =
                                        serde_json::from_value(steps.cloned().ok_or_else(
                                            || ToolError::Invalid("steps requis".into()),
                                        )?)
                                        .map_err(|e| ToolError::Invalid(e.to_string()))?;
                                    old.revise(expected, goal, steps).map_err(refused)?;
                                }
                                old.params = args.get("params").cloned().unwrap_or(old.params);
                                old.brief = args
                                    .get("brief")
                                    .and_then(Value::as_str)
                                    .map(String::from)
                                    .or(old.brief);
                                plans.replace(&self.env.session_id, &previous, &old).await?;
                            }
                            old
                        }
                    } else {
                        let new = new_workflow_plan(&id, args)?;
                        plans.create(&self.env.session_id, &new).await?;
                        new
                    };
                    if let Some(messenger) = &self.messenger {
                        messenger
                            .send_plan_card(&self.env.origin, &self.env.session_id, &draft)
                            .await
                            .map_err(ToolError::Other)?;
                    }
                    serde_json::to_value(&draft).unwrap_or_default()
                }
                "workflow_start" => {
                    // Déjà refusé au précontrôle depuis un canal (#302) ; redit ici au cas où
                    // l'appel l'aurait contourné.
                    self.channel_start_gate().await?;
                    let o = self.orchestrator.as_ref().ok_or_else(|| {
                        ToolError::Other("moteur de workflows indisponible".into())
                    })?;
                    // Paramètres et brief viennent de ce tour : ses sources suivent le run.
                    let trust = self.turn_trust().await?;
                    let started = o
                        .start_workflow(
                            &str_arg(args, "id")?,
                            args.get("params").cloned().unwrap_or(json!({})),
                            args.get("brief").and_then(|v| v.as_str()),
                            &self.env.origin,
                            trust.external(),
                        )
                        .await
                        .map_err(ToolError::Other)?;
                    let run = started["run_id"].as_str().unwrap_or_default().to_string();
                    return Ok(self.run_outcome(&run, started).await);
                }
                // Avec le moteur : liste, attente et autonomie en plus du run (#346).
                "workflow_status" | "workflow_control" => {
                    let state = self.run_tool(name, args).await?;
                    return Ok(self.run_outcome(&str_arg(args, "run_id")?, state).await);
                }
                "workflow_author" => {
                    let draft = args.get("draft").cloned().unwrap_or(Value::Null);
                    let raw = match &draft {
                        Value::String(t) => t.clone(),
                        other => other.to_string(),
                    };
                    // Un brouillon refusé renvoie à la section de la documentation (issue #34).
                    let with_doc = |e: String| {
                        let (heading, link) = crate::selfdocs::workflow_doc_for(&e);
                        ToolError::Invalid(format!(
                            "{e}\nDocumentation : « {heading} », {link} (lire avec `self_docs` \
                         action `read`, file `docs/workflows.md`, section « {heading} »)."
                        ))
                    };
                    let w = penelope_workflow::Workflow::from_json(&raw)
                        .map_err(|e| with_doc(format!("JSON invalide : {e}")))?;
                    let known = penelope_app::services::workflow_known_with(
                        &cfg,
                        &s.mcp_tools,
                        &s.workflows,
                        &s.channel,
                    )
                    .await;
                    let dir = s.platform.dirs.workflows();
                    let path = s.workflows.write(&dir, &w, &known).map_err(with_doc)?;
                    s.workflows
                        .load_dir(&dir, penelope_workflow::registry::Scope::User, &known);
                    json!({"written": path, "id": w.metadata.id})
                }
                "sub_agent_spawn" => {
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
                    o.spawn_sub_agent(&self.env.session_id, request, &self.env.origin, cancel)
                        .await
                        .map_err(ToolError::Other)?
                }
                other => return Err(ToolError::Unknown(other.to_string())),
            };
        Ok(ToolOutcome::ok(v))
    }
}
