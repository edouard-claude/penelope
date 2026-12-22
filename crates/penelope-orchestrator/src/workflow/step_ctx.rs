//! Contexte d'une étape, rendu des gabarits et aiguillage par type d'étape.

use super::*;

pub(super) struct StepCtx<'a> {
    pub(super) d: &'a Context,
    pub(super) run: &'a Run,
    pub(super) wf: &'a Workflow,
    pub(super) step: &'a Step,
    pub(super) attempt: u32,
    pub(super) cancel: &'a CancelToken,
}

impl StepCtx<'_> {
    pub(super) fn s(&self) -> &Services {
        &self.d.services
    }

    pub(super) fn workdir(&self) -> std::path::PathBuf {
        self.run
            .workdir
            .clone()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                self.s()
                    .platform
                    .dirs
                    .state()
                    .join("runs")
                    .join(&self.run.id)
            })
    }

    /// Substitue les variables `{{…}}` d'un texte (§12.5).
    /// Rend un gabarit sans citation : prompt, `cwd`, champ JSON.
    pub(super) async fn render(&self, template: &str) -> String {
        self.render_quoted(template, penelope_workflow::conditions::Quoting::Raw)
            .await
    }

    async fn render_quoted(
        &self,
        template: &str,
        quoting: penelope_workflow::conditions::Quoting,
    ) -> String {
        let metadata = session_metadata(self.s(), &self.run.session_id).await;
        let workdir = self.workdir().to_string_lossy().to_string();
        let now = self.s().clock.now_rfc3339();
        let last = self
            .run
            .step_outputs
            .get("__last")
            .cloned()
            .unwrap_or(Value::Null);
        let reason = reason_of(&last);
        let brief = brief_of(self.s(), &self.run.id).await;
        let vars = TemplateVars {
            workdir: &workdir,
            reason: &reason,
            run_id: &self.run.id,
            now: &now,
            os: self.s().platform.os_name(),
            arch: std::env::consts::ARCH,
            params: &self.run.params,
            step_output: &last,
            steps: &self.run.step_outputs,
            metadata: &metadata,
            criteria_key: &self.step.criteria_key,
            brief: &brief,
        };
        let (out, unknown) =
            penelope_workflow::conditions::substitute_with(template, &vars, quoting);
        if !unknown.is_empty() {
            tracing::warn!(run = %self.run.id, step = %self.step.id, ?unknown, "variables inconnues");
        }
        out
    }

    /// Rend un gabarit destiné à un shell : les valeurs substituées y sont citées, sauf si
    /// l'étape le refuse (`quote: false`). Sans cela, un `{{workdir}}` qui contient une
    /// espace — « Application Support » sur tout Mac — casse la commande (issue #154).
    pub(super) async fn render_command(&self, template: &str) -> String {
        let quoting = if self.step.quote {
            penelope_workflow::conditions::Quoting::Shell
        } else {
            penelope_workflow::conditions::Quoting::Raw
        };
        self.render_quoted(template, quoting).await
    }

    /// Substitue récursivement les chaînes d'une valeur JSON.
    pub(super) async fn render_json(&self, v: &Value) -> Value {
        match v {
            Value::String(t) => Value::String(self.render(t).await),
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for i in items {
                    out.push(Box::pin(self.render_json(i)).await);
                }
                Value::Array(out)
            }
            Value::Object(m) => {
                let mut out = serde_json::Map::new();
                for (k, x) in m {
                    out.insert(k.clone(), Box::pin(self.render_json(x)).await);
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }

    pub(super) async fn executor(&self) -> NativeToolExecutor {
        self.executor_in(&self.run.session_id).await
    }

    /// Exécuteur des outils d'une étape qui parle dans `session` (la session neuve d'une
    /// étape `context: fresh`, sinon celle du run).
    pub(super) async fn executor_in(&self, session: &str) -> NativeToolExecutor {
        let d = self.d;
        let mut workspaces = vec![self.workdir()];
        workspaces.extend(penelope_executor::executor::default_workspaces(self.s()));
        let mut exec = NativeToolExecutor::new(
            d.services.clone(),
            ToolEnv {
                session_id: session.to_string(),
                run_id: Some(self.run.id.clone()),
                origin: origin_of(self.s(), &self.run.id).await,
                workspaces,
                in_workflow: true,
                turn_model: None,
            },
        );
        exec.admin = d.admin.clone();
        let ports = &d.workflows.ports;
        exec.messenger = ports.messenger.get();
        exec.mcp = ports.mcp.get();
        exec.orchestrator = ports.orchestrator.get();
        exec
    }

    /// Modèle d'une étape : celui qu'elle nomme, sinon son rôle par la résolution unique
    /// (#332), le rôle `workflow` pour une étape sans rôle que le profil connaisse.
    pub(super) fn model(&self, role: &str) -> Result<String, String> {
        let cfg = self.s().config.config();
        let alias = if !self.step.model.is_empty() {
            self.step.model.clone()
        } else {
            cfg.role_alias(step_role(&cfg, role))
        };
        cfg.alias_model(&alias)
            .map(String::from)
            .ok_or_else(|| format!("alias de modèle inconnu `{alias}`"))
    }
}

impl StepCtx<'_> {
    /// Garde Codex d'une étape (#333) : un run lancé par le propriétaire (gate « vas-y »,
    /// `/run`, CLI, outil de son tour) est son tour, il suit le principal ; seul un run
    /// planifié passe par la garde, annoncée dans la conversation du run.
    pub(super) async fn guard(&self, model_id: &str) -> String {
        let s = self.s();
        if scheduled_by(s, &self.run.id).await.is_none() {
            return model_id.to_string();
        }
        let origin = origin_of(s, &self.run.id).await;
        penelope_app::codex_scope::guarded(
            s,
            model_id,
            "ce workflow",
            "tâche planifiée",
            Some(&origin),
        )
        .await
    }
}

/// Replis d'un modèle d'étape, par la chaîne du profil actif (#335) : une étape
/// n'avait aucun repli, une panne du principal la faisait échouer.
pub(super) fn fallbacks_of(cfg: &penelope_kernel::config::Config, model_id: &str) -> Vec<String> {
    cfg.fallback_labels(model_id)
        .iter()
        .filter_map(|l| cfg.alias_model(l).map(String::from))
        .filter(|m| m != model_id)
        .collect()
}

/// Le rôle d'une étape : le sien s'il est connu (`code`, une surcharge du profil),
/// `workflow` sinon.
pub(super) fn step_role<'a>(cfg: &penelope_kernel::config::Config, role: &'a str) -> &'a str {
    let known = penelope_kernel::config::role_spec(role).is_some()
        || cfg.models.active().overrides.contains_key(role);
    if known && role != "chat_default" {
        role
    } else {
        "workflow"
    }
}

pub(super) async fn execute_step(ctx: &StepCtx<'_>) -> anyhow::Result<StepOutcome> {
    use penelope_workflow::model::StepKind;
    let kind = match StepKind::try_from(ctx.step.kind.as_str()) {
        Ok(kind) => kind,
        Err(other) => {
            return Ok(done(
                StepResult::Error,
                json!({"error": format!("type d'étape inconnu `{other}`")}),
            ));
        }
    };
    let timeout = ctx.step.timeout_ms.map(Duration::from_millis);
    let fut = async {
        match kind {
            StepKind::Agent => agent_step(ctx).await,
            StepKind::SubAgent => sub_agent_step(ctx).await,
            StepKind::Shell => shell_step(ctx).await,
            StepKind::Tool => tool_step(ctx).await,
            StepKind::User => user_step(ctx).await,
            StepKind::Parallel => parallel_step(ctx).await,
            StepKind::Workflow => workflow_step(ctx).await,
            StepKind::ForEach => foreach_step(ctx).await,
            StepKind::Wait => wait_step(ctx).await,
            StepKind::Verify => verify_step(ctx).await,
            StepKind::Delivery => delivery_step(ctx).await,
            StepKind::Mission => super::step_mission::mission_step(ctx).await,
        }
    };
    // Shell et outil bornent l'appel entre l'envoi et l'écriture du verdict.
    // Interrompre la transaction ici laisserait l'effet en cours jusqu'au redémarrage.
    match timeout {
        Some(t)
            if !matches!(
                kind,
                StepKind::Wait
                    | StepKind::User
                    | StepKind::Workflow
                    | StepKind::ForEach
                    | StepKind::Shell
                    | StepKind::Tool
            ) =>
        {
            match tokio::time::timeout(t, fut).await {
                Ok(r) => r,
                Err(_) => {
                    // Le jeton de l'étape seulement : le run continue et sa transition
                    // `step_result = timeout` décide de la suite (issue #56).
                    ctx.cancel.cancel();
                    Ok(done(
                        StepResult::Timeout,
                        json!({"error": format!("étape arrêtée après {} ms", t.as_millis())}),
                    ))
                }
            }
        }
        _ => fut.await,
    }
}

/// Ce que la dernière étape a refusé, pour `{{reason}}` : la saisie du propriétaire,
/// l'erreur, sinon le contenu d'un résultat en échec (#362). Le 13/10, les corrections
/// d'une revue (`result: failed`, `content: […]`) n'arrivaient pas à l'étape `dev`, qui
/// rendait « aucun changement » huit fois de suite.
pub(super) fn reason_of(last: &Value) -> String {
    if let Some(s) = last
        .get("input")
        .or_else(|| last.get("error"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return s.to_string();
    }
    let failed = matches!(
        last.get("result").and_then(|r| r.as_str()),
        Some("failed" | "failure" | "error" | "blocked")
    );
    match last.get("content") {
        Some(Value::String(s)) if failed => s.clone(),
        Some(c) if failed && !c.is_null() => c.to_string(),
        _ => String::new(),
    }
}
