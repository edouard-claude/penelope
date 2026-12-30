//! Le superviseur vu de l'exécuteur d'outils.

use super::*;

#[async_trait::async_trait]
impl penelope_app::ports::McpGateway for McpSupervisor {
    async fn observation_account(&self, qualified: &str, args: &Value) -> Option<String> {
        let tool = self.services.mcp_tools.get(qualified).await.ok()??;
        let slot = self.slot(&tool.server).await?;
        let cfg = slot.config();
        cfg.memory_account(&tool.name, args)
    }
    async fn watch_read(&self, qualified: &str, id: i64, revision: i64) -> Result<Value, String> {
        let denied = || "veille modifiée ou non autorisée".to_string();
        let initial = self
            .services
            .mcp_tools
            .get(qualified)
            .await
            .map_err(|_| denied())?
            .ok_or_else(denied)?;
        let slot = self.slot(&initial.server).await.ok_or_else(denied)?;
        let _usage = slot.in_use();
        let client = self.ensure_live(&slot).await?;
        let live = slot.live.lock().await;
        if !live
            .as_ref()
            .is_some_and(|v| Arc::ptr_eq(&client, &v.client))
        {
            return Err(denied());
        }
        let (tool, args) =
            penelope_app::vigilance::validate_read(&self.services, self, qualified, id, revision)
                .await
                .ok_or_else(denied)?;
        if initial.server != tool.server
            || initial.fingerprint() != tool.fingerprint()
            || !slot.config().enabled
        {
            return Err(denied());
        }
        let result = client
            .call_tool(
                &tool.name,
                args,
                tool.output_schema.as_ref(),
                Some(slot.config().timeout_for(&tool.name)),
            )
            .await
            .map_err(|_| "lecture incomplète".to_string())?;
        if result.needs_input() {
            return Err("saisie requise".into());
        }
        Ok(result_json(&result))
    }
    async fn call_tool(
        &self,
        qualified: &str,
        args: &Value,
        from: penelope_app::elicitation::Destination,
    ) -> Result<Value, String> {
        self.call(qualified, args, from).await
    }

    /// Une ligne par serveur qui a des outils, sans état volatil : le préfixe du prompt
    /// ne doit pas bouger à chaque reconnexion.
    async fn server_lines(&self) -> Vec<String> {
        let slots: Vec<Arc<Slot>> = self.slots.read().await.values().cloned().collect();
        slots
            .iter()
            .filter(|s| s.config().enabled)
            .filter_map(|s| {
                s.info(|i| {
                    (i.tool_count > 0).then(|| match i.state {
                        ServerState::Failed | ServerState::AuthRequired => {
                            format!("{} : {} outils (indisponible)", s.name, i.tool_count)
                        }
                        _ => format!("{} : {} outils", s.name, i.tool_count),
                    })
                })
            })
            .collect()
    }

    async fn tool_policy(&self, qualified: &str) -> Option<String> {
        let tool = self
            .services
            .mcp_tools
            .get(qualified)
            .await
            .ok()
            .flatten()?;
        let slot = self.slot(&tool.server).await?;
        slot.config().tool_policy.get(&tool.name).cloned()
    }

    /// Outils des serveurs `eager_schemas`, exposés directement au modèle.
    async fn eager_tools(&self) -> Vec<penelope_llm::ToolDef> {
        let names = self.enabled_servers(true).await;
        if names.is_empty() {
            return Vec::new();
        }
        let schemas = self.services.mcp_tools.eager_schemas(&names).await;
        tool_defs(schemas.unwrap_or_default())
    }

    /// Outils promus des serveurs actifs sans `eager_schemas` (ceux-là sont déjà tous
    /// exposés).
    async fn promoted_tools(&self) -> Vec<penelope_llm::ToolDef> {
        let names = self.enabled_servers(false).await;
        if names.is_empty() {
            return Vec::new();
        }
        let schemas = self.services.mcp_tools.promoted_schemas(&names).await;
        tool_defs(schemas.unwrap_or_default())
    }

    async fn subscribe_resource(&self, server: &str, uri: &str) -> Result<bool, String> {
        McpSupervisor::subscribe_resource(self, server, uri).await
    }

    async fn read_resource(&self, server: &str, uri: &str) -> Result<Value, String> {
        McpSupervisor::read_resource(self, server, uri).await
    }
}

impl McpSupervisor {
    /// Serveurs actifs, avec ou sans `eager_schemas`.
    async fn enabled_servers(&self, eager: bool) -> Vec<String> {
        let slots: Vec<Arc<Slot>> = self.slots.read().await.values().cloned().collect();
        slots
            .iter()
            .filter(|s| {
                let c = s.config();
                c.enabled && c.eager_schemas == eager
            })
            .map(|s| s.name.clone())
            .collect()
    }
}

/// Les schémas exposés du registre, en définitions d'outils.
fn tool_defs(schemas: Vec<serde_json::Value>) -> Vec<penelope_llm::ToolDef> {
    schemas
        .into_iter()
        .filter_map(|d| {
            Some(penelope_llm::ToolDef::new(
                d.get("name")?.as_str()?,
                d.get("description").and_then(|x| x.as_str()).unwrap_or(""),
                d.get("inputSchema")
                    .cloned()
                    .unwrap_or(json!({"type": "object"})),
            ))
        })
        .collect()
}
