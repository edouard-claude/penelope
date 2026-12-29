//! Progression des runs et orchestrateur offert aux outils.

use super::*;

/// Carte de progression du run : un message, mis à jour à chaque transition (§12.7).
pub(super) async fn progress(
    d: &Context,
    run: &Run,
    wf: &Workflow,
    last: Option<(&Step, &StepResult)>,
) {
    let Some(m) = d.workflows.ports.messenger.get() else {
        return;
    };
    let origin = origin_of(&d.services, &run.id).await;
    let (icon, state) = match run.state {
        RunState::Running => ("🔧", "en cours"),
        RunState::Paused => ("⏸", "en pause"),
        RunState::Blocked => ("⛔", "bloqué"),
        RunState::Done => ("✅", "terminé"),
        RunState::Failed => ("❌", "en échec"),
        RunState::Cancelled => ("🛑", "annulé"),
    };
    let mut text = format!("{icon} **{}** · `{}` · {state}", wf.metadata.name, run.id);
    if let Some(step) = run.current_step.as_ref().and_then(|id| wf.step(id)) {
        text.push_str(&format!(
            "\nÉtape : {} ({})",
            if step.name.is_empty() {
                &step.id
            } else {
                &step.name
            },
            step.phase.as_str()
        ));
    }
    // L'élément courant d'une liste déroulée (#338).
    if let Some(line) = position_of(&d.services, run).await {
        text.push_str(&format!("\nListe : {line}"));
    }
    // Chaque plafond face à sa consommation (#337).
    let budget = effective_budget(&d.services, run, &wf.settings.budget).await;
    let waited = owner_wait_ms(&d.services, run, wf).await;
    text.push_str(&format!(
        "\nBudget : {}",
        penelope_workflow::runs::budget_line(run, &budget, d.services.clock.now_ms(), waited)
    ));
    let brief = brief_of(&d.services, &run.id).await;
    if !brief.is_empty() {
        let short: String = brief.chars().take(BRIEF_CARD_CHARS).collect();
        let more = if brief.chars().count() > BRIEF_CARD_CHARS {
            "…"
        } else {
            ""
        };
        text.push_str(&format!("\nBrief : {}{more}", short.replace('\n', " ")));
    }
    if let Some((step, result)) = last {
        text.push_str(&format!(
            "\nDernière étape : `{}` → {}",
            step.id,
            result.as_str()
        ));
    }
    if let Some(e) = run.error.as_ref().filter(|e| !e.is_empty()) {
        text.push_str(&format!("\nRaison : {e}"));
    }
    if let Some(step) = &run.blocked_step {
        text.push_str(&format!(
            "\n\nÉtape « {step} » bloquée. Vérifie ses effets avant de la relancer dans /runs."
        ));
    } else if run.current_step.is_some()
        && matches!(run.state, RunState::Blocked | RunState::Paused)
        && d.services
            .kv_get(&format!("wf.held.{}", run.id))
            .await
            .is_ok_and(|v| v.is_none())
    {
        text.push_str(&format!("\n\n`/resume {}` pour reprendre.", run.id));
    }
    if let Err(e) = m
        .upsert_card(&origin, &format!("run.{}", run.id), &text)
        .await
    {
        tracing::debug!(run = %run.id, error = %e, "carte de progression non envoyée");
    }
}

// ------------------------------------------------------------------ orchestrateur

/// Workflows, sous-agents et images, offerts aux outils (`workflow_start`, …).
pub struct WorkflowOrchestrator {
    pub context: Context,
}

#[async_trait::async_trait]
impl penelope_executor::executor::Orchestrator for WorkflowOrchestrator {
    async fn embed_query(&self, text: &str) -> Option<Vec<f32>> {
        penelope_vault::embeddings::query_vector(&self.context.embedder(), text).await
    }

    async fn schedule_create(
        &self,
        kind: penelope_workflow::TriggerKind,
        spec: Value,
        target: Value,
        dedup: Value,
    ) -> Result<Value, String> {
        let mut v =
            crate::scheduler::create(&self.context.services, kind, spec, target, dedup).await?;
        // Le secret d'un webhook (#294) ne passe pas par le modèle : la réponse d'un outil
        // entre dans le journal de la conversation.
        crate::scheduler::withhold_secret(&mut v);
        Ok(v)
    }

    async fn schedule_list(&self) -> Result<Vec<Value>, String> {
        crate::scheduler::listing(&self.context.services)
            .await
            .map_err(|e| e.to_string())
    }

    async fn schedule_move(&self, id: &str, to: &Origin) -> Result<String, String> {
        crate::scheduler::retarget(&self.context.services, id, to).await
    }

    async fn schedule_delete(&self, id: &str) -> Result<(), String> {
        // Le secret d'un webhook part avec sa planification (#294).
        let found = crate::scheduler::remove(&self.context.services, id)
            .await
            .map_err(|e| e.to_string())?;
        // Un identifiant inconnu n'est pas une suppression réussie : même refus que la
        // RPC, Telegram et la CLI (#221, #223).
        if !found {
            return Err(format!("planification inconnue : {id}"));
        }
        Ok(())
    }

    async fn start_workflow(
        &self,
        id: &str,
        params: Value,
        brief: Option<&str>,
        origin: &Origin,
        sources: &[String],
    ) -> Result<Value, String> {
        let from = super::start::Launch::Brief(brief, sources);
        let run = super::start::launch(&self.context, id, params, origin, None, 0, from).await?;
        // Le tour ne doit pas annoncer un état qu'il n'a pas vérifié (issue #154). Le
        // 21/09, « 🚀 Lancé — en cours » est parti dans le sujet pendant que le run mourait
        // à `git clone` quinze secondes plus tôt : l'outil avait rendu `running` avant que
        // la première étape ne tourne. On attend son verdict, au plus cinq secondes.
        let settled = first_verdict(&self.context, &run.id, Duration::from_secs(5)).await;
        let state = settled.as_ref().map_or(run.state, |r| r.state);
        let mut out = json!({"run_id": run.id, "state": state.as_str(), "workflow": id});
        match state {
            RunState::Blocked | RunState::Failed => {
                let step = settled
                    .as_ref()
                    .and_then(|r| r.step_outputs.get("__last"))
                    .and_then(|v| v.get("error").or_else(|| v.get("stderr")))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                out["remarque"] = json!(format!(
                    "Le run est déjà `{}` : ne l'annonce pas « en cours ». Dis ce qui a \
                     échoué{} et renvoie à la carte du run pour réessayer ou passer \
                     l'étape.",
                    state.as_str(),
                    if step.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", penelope_observe::redact(step.trim()))
                    }
                ));
            }
            RunState::Running if settled.is_some() => {
                out["remarque"] = json!(
                    "Première étape passée, le run continue. Relaie cet état tel quel : \
                     n'invente pas la liste des étapes à venir ni leur avancement."
                );
            }
            _ => {}
        }
        Ok(out)
    }

    async fn spawn_sub_agent(
        &self,
        session_id: &str,
        request: penelope_app::ports::SubAgentRequest,
        origin: &Origin,
        cancel: &CancelToken,
    ) -> Result<Value, String> {
        let cfg = self.context.services.config.config();
        let alias = request
            .model
            .clone()
            .unwrap_or_else(|| cfg.role_alias("chat_default"));
        let model_id = cfg
            .alias_model(&alias)
            .map(String::from)
            .ok_or_else(|| format!("alias de modèle inconnu `{alias}`"))?;
        // Le sous-agent hérite du périmètre de son tour : l'abonnement ChatGPT sert ceux
        // du propriétaire, pas une planification qui passerait par là (#142).
        let model_id =
            penelope_app::codex_scope::for_origin(&self.context.services, &model_id, origin).await;
        // Lancé depuis l'étape d'un run : le sous-agent travaille pour ce run, son
        // autonomie et son budget compris (#358). Le 12/10, un sous-agent d'une story
        // autonome a attendu 1 h 30 une approbation que personne n'a vue.
        let run_id = self
            .context
            .services
            .runs
            .list(None, 500)
            .await
            .ok()
            .and_then(|runs| {
                runs.into_iter()
                    .find(|r| r.session_id == session_id && !r.state.is_terminal())
            })
            .map(|r| r.id);
        let in_child = cfg.runners.sub_agents_in_child;
        let task = SubAgentTask {
            session_id,
            run_id: run_id.as_deref(),
            kind: &request.kind,
            prompt: &request.prompt,
            model_id: &model_id,
            tools: &request.tools,
            workspaces: penelope_executor::executor::default_workspaces(&self.context.services),
            // Un rôle de lecture a de quoi parcourir un dépôt (#367) ; `budget` l'emporte.
            limits: crate::workflow::step_agent::role_limits(&request.kind, request.max_calls),
        };
        // Jeton enfant : `/stop` sur le tour parent arrête le sous-agent, et un sous-agent
        // qui s'arrête ne touche pas au parent (issue #57). Dans un process enfant (#395),
        // sa panne ne touche pas non plus le daemon.
        let cancel = cancel.child();
        let text = if in_child {
            crate::workflow::child::spawn_in_child(&self.context, task, &cancel).await?
        } else {
            run_sub_agent(&self.context, task, &cancel).await?
        };
        Ok(json!({"text": text, "model": model_id, "kind": request.kind}))
    }

    async fn generate_image(&self, prompt: &str, size: Option<&str>) -> Result<Value, String> {
        let d = &self.context;
        penelope_executor::images::generate(&d.services, d.providers.as_ref(), prompt, size).await
    }

    async fn inspect_image(
        &self,
        session_id: &str,
        path: &std::path::Path,
        task: penelope_executor::vision::Task,
        question: &str,
    ) -> Result<Value, String> {
        let d = &self.context;
        penelope_executor::vision::inspect(
            &d.services,
            d.providers.as_ref(),
            session_id,
            path,
            task,
            question,
        )
        .await
    }

    async fn run_status(&self, run_id: &str) -> Option<Result<Value, String>> {
        Some(
            super::run_status(&self.context.services, run_id)
                .await
                .map_err(|e| e.to_string()),
        )
    }

    async fn control_run(&self, run_id: &str, op: &str) -> Result<Value, String> {
        // Autonomie demandée en conversation (#346) : l'outil `workflow_control` est une
        // écriture, la carte d'approbation la fait trancher par le propriétaire.
        if matches!(op, "autonomous" | "supervised") {
            let on = op == "autonomous";
            penelope_app::autonomy::set(&self.context.services, run_id, on)
                .await
                .map_err(|e| e.to_string())?;
            return Ok(json!({"run": run_id, "autonomous": on}));
        }
        let parsed = penelope_workflow::Control::parse(op)
            .ok_or_else(|| format!("opération inconnue : {op}"))?;
        // Passer une étape ou sauter ailleurs reste une décision du propriétaire (§12.7).
        if parsed.requires_approval() {
            return Err(format!(
                "`{op}` demande l'accord du propriétaire : `penelope wf control {run_id} {op}`"
            ));
        }
        let state = control(&self.context, run_id, &parsed)
            .await
            .map_err(|e| e.to_string())?;
        Ok(json!({"run": run_id, "state": state.as_str()}))
    }
}
