//! Port `TurnIntake` : l'entrée des tours dans la file ; la session d'un canal reste
//! dans engine.rs (`chat_session`).

use super::*;

#[async_trait::async_trait]
impl TurnIntake for Core {
    async fn enqueue_message(
        &self,
        session_id: &str,
        text: &str,
        origin: &Origin,
        dedup: Option<String>,
    ) -> anyhow::Result<Option<TurnId>> {
        let mut payload = json!({"text": text, "origin": origin.to_value()});
        penelope_app::inference::attach(&self.services, session_id, &mut payload).await;
        let id = self
            .services
            .turns
            .enqueue(session_id, TurnKind::Message, payload, dedup, 0)
            .await?;
        self.bus.notify_enqueued();
        Ok(id)
    }

    async fn enqueue_message_with_images(
        &self,
        session_id: &str,
        text: &str,
        images: &[std::path::PathBuf],
        origin: &Origin,
        dedup: Option<String>,
    ) -> anyhow::Result<Option<TurnId>> {
        let images: Vec<String> = images
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let payload = json!({"text": text, "images": images, "origin": origin.to_value()});
        let id = self
            .services
            .turns
            .enqueue(session_id, TurnKind::Message, payload, dedup, 0)
            .await?;
        self.bus.notify_enqueued();
        Ok(id)
    }

    async fn enqueue_retry(
        &self,
        session_id: &str,
        origin: &Origin,
        token: &str,
    ) -> anyhow::Result<Option<TurnId>> {
        let payload = json!({"retry": true, "origin": origin.to_value()});
        let id = self
            .services
            .turns
            .enqueue(
                session_id,
                TurnKind::Resume,
                payload,
                Some(format!("retry:{token}")),
                10,
            )
            .await?;
        self.bus.notify_enqueued();
        Ok(id)
    }

    async fn enqueue_resume(
        &self,
        session_id: &str,
        approval_id: &str,
        origin: &Origin,
    ) -> anyhow::Result<Option<TurnId>> {
        if let Some(sess) = self.services.sessions.get(session_id).await?
            && sess.kind == penelope_kernel::session::SessionKind::WorkflowRun
        {
            return Ok(None);
        }
        // La carte d'un sous-agent en arrière-plan : son job attend la décision (#422).
        let child = penelope_executor::jobs::child_approval_key(approval_id);
        if self.services.kv_get(&child).await?.is_some() {
            return Ok(None);
        }
        let payload = json!({"approval_id": approval_id, "origin": origin.to_value()});
        let id = self
            .services
            .turns
            .enqueue(
                session_id,
                TurnKind::Resume,
                payload,
                Some(format!("resume:{approval_id}")),
                10,
            )
            .await?;
        self.bus.notify_enqueued();
        Ok(id)
    }

    async fn chat_session_for(&self, origin: &Origin) -> anyhow::Result<String> {
        chat_session(&self.services, origin).await
    }
}
