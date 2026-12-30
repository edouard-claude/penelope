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
        let Incoming::Text {
            chat_id,
            topic_id: Some(topic),
            message_id,
            update_id,
            text,
            forwarded,
            ..
        } = incoming
        else {
            return Ok(false);
        };
        if mode != "read" {
            return Ok(false);
        }
        let (chat, topic, reply, id) = (*chat_id, Some(*topic), Some(*message_id), *update_id);
        let origin = Origin::Telegram {
            chat_id: chat,
            topic_id: topic,
            message_id: reply,
        };
        let session = self.daemon.chat_session_for(&origin).await?;
        let request = if *forwarded {
            penelope_observe::injection::wrap_untrusted("partage anonyme", text)
        } else {
            text.clone()
        };
        self.react(chat, *message_id, reaction::RECEIVED);
        let me = self.clone();
        tokio::spawn(async move {
            let daemon = &me.daemon;
            let (ingest_id, cancel) = daemon.bus.start_ingest(&session);
            let result = me
                .read_captions(id, &session, &request, &origin, &cancel)
                .await;
            daemon.bus.end_ingest(&session, ingest_id);
            if let Err(error) = result
                && !cancel.is_cancelled()
            {
                let _ = me.reply(chat, topic, reply, &error).await;
            }
        });
        Ok(true)
    }

    async fn read_captions(
        &self,
        id: i64,
        session: &str,
        request: &str,
        origin: &Origin,
        cancel: &penelope_llm::CancelToken,
    ) -> Result<(), String> {
        // Le pont ne reçoit que le numéro d'une mise à jour autorisée, jamais
        // une URL inventée par le modèle ou issue d'une citation.
        let value = self
            .bot
            .call("readPublicCaptions", None, json!({"update_id":id}))
            .await
            .map_err(|_| "Lecture des sous-titres indisponible.")?;
        let body = value["body"]
            .as_str()
            .filter(|t| !t.is_empty() && t.len() <= 800_000)
            .ok_or_else(|| {
                value["error"]
                    .as_str()
                    .unwrap_or("Sous-titres indisponibles.")
                    .to_owned()
            })?;
        if cancel.is_cancelled() {
            return Ok(());
        }
        let name = format!("youtube-{id}.txt");
        let doc = penelope_dream::ingest::ingest(
            &self.daemon.dream(),
            &name,
            body.as_bytes().to_vec(),
            "youtube",
            penelope_memory::Origin::Untrusted,
            Some(session),
            cancel,
        )
        .await?;
        let summary = doc.summary.as_deref().ok_or_else(|| {
            format!(
                "Transcription indexée dans {}. Résumé indisponible.",
                doc.file
            )
        })?;
        let block = penelope_observe::injection::wrap_untrusted(&doc.file, summary);
        let content = format!(
            "{request}\n\n[Transcription YouTube indexée dans {}. Synthèse des sous-titres]\n{block}",
            doc.file
        );
        if !cancel.is_cancelled() {
            self.daemon
                .enqueue_message(session, &content, origin, Some(format!("tg:{id}")))
                .await
                .map_err(|_| "Transcription enregistrée, réponse indisponible.")?;
        }
        Ok(())
    }
}
