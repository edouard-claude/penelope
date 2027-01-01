//! Un seul choix par tour. Le dernier choix est informatif.
use super::*;

impl Core {
    pub async fn select_model(
        &self,
        session: &penelope_kernel::session::Session,
    ) -> (String, String) {
        let s = &self.services;
        let cfg = s.config.config();
        let router = Router::new(s.catalog.clone());
        let input = RouteInput {
            pinned: self.pinned_model(session.id.as_str()).await,
            ..Default::default()
        };
        let d = router
            .route_deterministic(&cfg, &input)
            .unwrap_or_else(|| router.default_decision(&cfg));
        tracing::info!(model=%d.model_id,reason=?d.reason,"modèle choisi");
        let _ = s
            .kv_set(&last_model_key(session.id.as_str()), &d.alias)
            .await;
        (d.alias, d.model_id)
    }
}

#[async_trait::async_trait]
impl SessionModels for Core {
    async fn pinned_model(&self, session_id: &str) -> Option<StickyModel> {
        penelope_app::helpers::pinned_model(&self.services, session_id).await
    }

    async fn pin_model(&self, session_id: &str, alias: Option<&str>) -> anyhow::Result<()> {
        penelope_app::model_route::pin_model(&self.services, session_id, alias).await
    }
    async fn session_model_view(&self, session_id: &str) -> anyhow::Result<Value> {
        penelope_app::model_route::session_model_view(&self.services, session_id).await
    }
}
