//! Port `Transcriber` et photos d'un tour : un vocal transcrit, des images montrées au
//! modèle ou décrites par le rôle `image_describe`.

use super::*;

impl Core {
    /// Message utilisateur d'un tour avec photos.
    pub(super) async fn photo_message(
        &self,
        text: &str,
        images: &[std::path::PathBuf],
        model_id: &str,
        session_id: &str,
        turn_id: &str,
    ) -> ChatMessage {
        let s = &self.services;
        let sees = s
            .catalog
            .get(penelope_llm::catalog::strip_provider(model_id))
            .map(|i| i.accepts_images())
            .unwrap_or(false);
        // L'image est réduite pour le modèle qui la lira (issue #242).
        let (cfg, describe) = (s.config.config(), penelope_executor::vision::Task::Describe);
        let describer = penelope_executor::vision::alias_for(&cfg, &s.catalog, describe);
        let describer = cfg.alias_model(&describer);
        let reader = if sees {
            model_id
        } else {
            describer.unwrap_or(model_id)
        };
        let mut urls = Vec::new();
        let mut unreadable = 0;
        for p in images {
            match penelope_app::media::model_data_url(s, p, reader, session_id).await {
                Ok(u) => urls.push(u),
                Err(e) => {
                    tracing::warn!(error = %e, "photo illisible");
                    unreadable += 1;
                }
            }
        }
        let count = if urls.len() > 1 {
            format!("{} photos", urls.len())
        } else {
            "une photo".to_string()
        };
        let mut request = if text.trim().is_empty() {
            format!("(Le propriétaire envoie {count}, sans légende.)")
        } else {
            text.trim().to_string()
        };
        if unreadable > 0 {
            request.push_str(&format!(
                "
({unreadable} photo(s) illisible(s) ignorée(s).)"
            ));
        }
        // Le chemin reste : `image_inspect` y relit un texte ou y pointe un élément (#125).
        let saved: Vec<String> = images.iter().map(|p| p.display().to_string()).collect();
        if !saved.is_empty() {
            request.push_str(&format!(
                "\n(photo enregistrée : {} ; `image_inspect` pour y lire le texte ou y \
                 pointer un élément)",
                saved.join(", ")
            ));
        }
        if sees && !urls.is_empty() {
            let mut content = vec![penelope_llm::types::Content::text(request)];
            content.extend(
                urls.into_iter()
                    .map(|url| penelope_llm::types::Content::ImageUrl { url, detail: None }),
            );
            return ChatMessage {
                content,
                ..ChatMessage::user("")
            };
        }
        if urls.is_empty() {
            return ChatMessage::user(request);
        }
        let description = match self.describe_images(&urls, text, session_id, turn_id).await {
            Ok(d) => d,
            Err(e) => format!("(description impossible : {e})"),
        };
        // Le texte lu sur l'image n'est pas la parole du propriétaire (#542).
        let description = penelope_observe::injection::wrap_untrusted("image", &description);
        ChatMessage::user(format!(
            "{request}

[{count} : description par le modèle de vision, le modèle de la              conversation ne lit pas les images]
{description}"
        ))
    }
}

#[async_trait::async_trait]
impl Transcriber for Core {
    /// Un modèle local sans endpoint actif qui le sert (`providers.extra.*` ou
    /// `providers.local`) est dit, plutôt que d'envoyer l'audio ailleurs (#335).
    async fn transcribe(
        &self,
        audio: Vec<u8>,
        filename: &str,
        session_id: &str,
    ) -> Result<String, String> {
        let s = &self.services;
        let cfg = s.config.config();
        let model = cfg
            .role_model("stt")
            .ok_or_else(|| "aucun modèle pour le rôle `stt`".to_string())?;
        if self.provider_override_active().is_none() {
            cfg.providers.check_local(&model)?;
            if !cfg.loopback_model(&model) || !cfg.local_only() {
                return Err("providers.local et local_only requis pour le vocal".into());
            }
        }
        let (audio, filename) = if self.provider_override_active().is_none() {
            (
                decode(audio)
                    .await
                    .map_err(|_| "audio illisible ou trop long (10 min maximum)".to_owned())?,
                "voice.wav",
            )
        } else {
            (audio, filename)
        };
        let model = codex_scope::background(&self.services, &model, "transcription").await;
        let provider = self.provider_for(&model).await?;
        let language = Some(cfg.owner.language.clone()).filter(|l| !l.is_empty());
        let t = tokio::time::timeout(
            std::time::Duration::from_secs(180),
            provider.transcribe(&model, audio, filename, language.as_deref()),
        )
        .await
        .map_err(|_| "transcription trop longue (plus de 3 min)".to_string())?
        .map_err(|e| format!("{} ({model})", e.message))?;
        let _ = s
            .budget
            .record(penelope_kernel::budget::UsageRecord {
                session_id: Some(session_id.to_string()),
                model: penelope_llm::catalog::strip_provider(&model).to_string(),
                provider: provider.name().to_string(),
                role: Some("stt".into()),
                cost_usd: t.cost_usd.unwrap_or(0.0),
                estimated: t.cost_usd.is_none(),
                ..Default::default()
            })
            .await;
        Ok(t.text)
    }

    async fn describe_images(
        &self,
        urls: &[String],
        caption: &str,
        session_id: &str,
        turn_id: &str,
    ) -> Result<String, String> {
        let request = if caption.trim().is_empty() {
            "Décris ces images.".to_string()
        } else {
            format!("Légende du propriétaire : {}", caption.trim())
        };
        let (s, p) = (&self.services, self.providers.as_ref());
        let task = penelope_executor::vision::Task::Describe;
        penelope_executor::vision::ask(s, p, task, urls, &request, None, session_id, turn_id)
            .await
            .map(|a| a.text)
    }
}

/// Seuls les tubes sont accessibles au décodeur. Lire au plus un
/// échantillon de trop pour rejeter une prise tronquée.
async fn decode(input: Vec<u8>) -> anyhow::Result<Vec<u8>> {
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const MAX: usize = 600 * 32000;
    anyhow::ensure!(input.len() <= 20 * 1024 * 1024, "audio trop long");
    let exe = penelope_platform::audio::ffmpeg().ok_or_else(|| anyhow::anyhow!("ffmpeg absent"))?;
    let mut proc = tokio::process::Command::new(exe)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "pipe",
            "-format_whitelist",
            "ogg,mp3,wav,mov,matroska,webm,flac,aac,caf",
            "-threads",
            "1",
            "-i",
            "pipe:0",
            "-map",
            "0:a:0",
            "-vn",
            "-sn",
            "-dn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = proc.stdin.take().unwrap();
    let mut stdout = proc.stdout.take().unwrap().take((MAX + 2) as u64);
    let mut data = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        tokio::try_join!(async move { stdin.write_all(&input).await }, async {
            stdout.read_to_end(&mut data).await
        })?;
        anyhow::ensure!(
            !data.is_empty() && data.len() <= MAX && proc.wait().await?.success(),
            "décodage refusé"
        );
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    Ok(penelope_executor::voice::Wav {
        data,
        rate: 16000,
        channels: 1,
        format: 1,
        bits: 16,
    }
    .to_bytes())
}

/// Proposer la carte de confirmation du fil sans donner de pouvoir au micro.
pub(super) async fn voice_mission(
    s: &penelope_app::services::Services,
    turn: &Turn,
    text: &str,
    recorded: bool,
    episode: i64,
) -> anyhow::Result<Option<TurnOutcome>> {
    let history = &s.context.history;
    let draft = penelope_app::voice::mission_goal(text).is_some();
    if turn.payload["voice"]["live"] == true && (draft || penelope_app::voice::stop_request(text)) {
        let active = penelope_app::mission::read(s, &turn.session_id)
            .await?
            .is_some_and(|m| m.live());
        let answer = if draft && active {
            "Une mission est déjà en cours dans ce fil."
        } else if draft {
            "Brouillon disponible cinq minutes dans Missions. Vérifie l’objectif et complète la commande de vérification avant de confirmer."
        } else if active {
            "Confirme l’arrêt dans Missions, sur la carte du fil. Les actions déjà transmises restent engagées."
        } else {
            "Il n’y a aucune mission active dans ce fil."
        };
        if !recorded {
            let tokens = s.context.estimator.text_tokens("default", answer);
            history
                .append(
                    &turn.session_id,
                    &ChatMessage::assistant(answer),
                    tokens,
                    episode,
                    false,
                    None,
                )
                .await?;
        }
        return Ok(Some(TurnOutcome::Answered {
            text: answer.into(),
            iterations: 0,
            cost_usd: 0.0,
        }));
    }

    Ok(None)
}

#[cfg(test)]
#[tokio::test]
async fn voice_decode_converts_pcm_and_refuses_playlists() {
    if penelope_platform::audio::ffmpeg().is_none() {
        return;
    }
    use penelope_executor::voice::Wav;
    let input = Wav {
        data: vec![0; 3200],
        rate: 8000,
        channels: 2,
        format: 1,
        bits: 16,
    }
    .to_bytes();
    let wav = Wav::parse(&decode(input).await.unwrap()).unwrap();
    assert!(wav.playable());
    assert_eq!((wav.rate, wav.channels, wav.data.len()), (16000, 1, 3200));
    assert!(decode(b"#EXTM3U\nfile:///absent".to_vec()).await.is_err());
}
