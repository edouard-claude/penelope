use super::*;
pub struct Coordinator {
    pub context: Context,
}

#[async_trait::async_trait]
impl penelope_executor::executor::Orchestrator for Coordinator {
    async fn embed_query(&self, text: &str) -> Option<Vec<f32>> {
        penelope_vault::embeddings::query_vector(&self.context.embedder(), text).await
    }

    async fn schedule_create(
        &self,
        kind: penelope_kernel::schedules::TriggerKind,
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
        let model_id = if request.model.is_none()
            && let Some(h) = &cfg.models.routing.hybrid
        {
            h.local.clone()
        } else {
            cfg.alias_model(&alias)
                .map(String::from)
                .ok_or_else(|| format!("alias de modèle inconnu `{alias}`"))?
        };
        // Le sous-agent hérite du périmètre de son tour : l'abonnement ChatGPT sert ceux
        // du propriétaire, pas une planification qui passerait par là (#142).
        let model_id =
            penelope_app::codex_scope::for_origin(&self.context.services, &model_id, origin).await;
        let run_id = penelope_app::mission::read(&self.context.services, session_id)
            .await
            .map_err(|e| e.to_string())?
            .filter(|m| m.live())
            .and_then(|m| m.public_id());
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
            limits: super::worker::role_limits(&request.kind, request.max_calls),
        };
        // Jeton enfant : `/stop` sur le tour parent arrête le sous-agent, et un sous-agent
        // qui s'arrête ne touche pas au parent (issue #57). Dans un process enfant (#395),
        // sa panne ne touche pas non plus le daemon.
        let cancel = cancel.child();
        let text = if in_child {
            crate::agents::child::spawn_in_child(&self.context, task, &cancel).await?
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
}
