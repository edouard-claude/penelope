//! Extension du pont local. Seul le pont peut attribuer un droit de lecture
//! éphémère à une mise à jour reçue dans le sujet autorisé.
use super::*;

impl TelegramGateway {
    pub(super) async fn captions(
        self: &Arc<Self>,
        update: &Value,
        incoming: &Incoming,
    ) -> anyhow::Result<bool> {
        let Some(mode) = update["_local_captions"].as_str() else {
            return Ok(false);
        };
        if self.daemon.services.config.config().telegram.api_base != "http://127.0.0.1:18285" {
            return Ok(false);
        }
        let (Incoming::Command {
            chat_id,
            topic_id: Some(topic),
            message_id,
            update_id,
            ..
        }
        | Incoming::Text {
            chat_id,
            topic_id: Some(topic),
            message_id,
            update_id,
            ..
        }) = incoming
        else {
            return Ok(false);
        };
        let (chat, topic, reply, id) = (*chat_id, Some(*topic), Some(*message_id), *update_id);
        if mode != "read" {
            self.reply(chat, topic, reply,
                "Envoie un nouveau message dans Dose avec `/youtube` suivi du lien pour lire les sous-titres publics.").await?;
            return Ok(true);
        }
        let me = self.clone();
        tokio::spawn(async move {
            // Le pont attend l'identifiant de mise à jour. Aucune URL fournie
            // par un modèle ou extraite de la conversation ne lui est envoyée.
            let result = me
                .bot
                .call("readPublicCaptions", None, json!({"update_id":id}))
                .await;
            let value = result.unwrap_or(Value::Null);
            let error = match value["body"].as_str() {
                Some(body) if !body.is_empty() && body.len() <= 800_000 => {
                    if me
                        .send_long_as_document(chat, topic, body, "Sous-titres YouTube")
                        .await
                        .is_ok()
                    {
                        return;
                    }
                    "Lecture effectuée, mais envoi du document impossible."
                }
                _ => value["error"]
                    .as_str()
                    .unwrap_or("Lecture des sous-titres indisponible."),
            };
            let _ = me.reply(chat, topic, reply, error).await;
        });
        Ok(true)
    }
}
