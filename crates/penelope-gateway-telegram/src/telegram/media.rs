//! Photos, albums, documents et notes vocales reçus.

use super::*;

/// Photos d'un même album, regroupées en un seul tour (§14.4).
pub(super) struct Album {
    origin: Origin,
    images: Vec<std::path::PathBuf>,
    caption: Option<String>,
    update_id: i64,
}

/// Fenêtre de regroupement d'un album : Telegram envoie ses photos une par une.
pub(super) const ALBUM_WINDOW: Duration = Duration::from_millis(1_500);

impl TelegramGateway {
    /// Vocal ou fichier audio (§14.4) : téléchargement, transcription par le rôle `stt`,
    /// texte montré en citation, puis traité comme un message tapé.
    /// Photo : enregistrée, puis confiée au tour (vision, §10.4). Les photos d'un album
    /// attendent leurs voisines pendant [`ALBUM_WINDOW`] et partent ensemble.
    pub(super) async fn photo(&self, incoming: Incoming) -> anyhow::Result<()> {
        let Incoming::Photo {
            update_id,
            chat_id,
            message_id,
            topic_id,
            sizes,
            media_group,
            caption,
            forwarded,
            ..
        } = incoming
        else {
            return Ok(());
        };
        let reply_to = Some(message_id);
        if sizes.is_empty() {
            return Ok(());
        }
        let caption = caption.map(|c| caption_of(c, forwarded));
        // La plus grande taille qui tient : une version plus légère plutôt qu'un refus
        // (issue #242). Le fournisseur n'est connu qu'au tour, qui réduit au besoin.
        let max = penelope_app::media::IMAGE_MAX_BYTES;
        let Some(photo) = penelope_telegram::largest_photo_within(&sizes, max) else {
            return self
                .reply(
                    chat_id,
                    topic_id,
                    reply_to,
                    "📷 Photo trop lourde (10 Mo au plus).",
                )
                .await;
        };
        self.react(chat_id, message_id, reaction::RECEIVED);
        let saved = match self.bot.download_file(&photo.file_id).await {
            Ok((bytes, _)) => penelope_app::media::save_photo(&self.daemon.services, &bytes),
            Err(e) => Err(format!("téléchargement impossible : {e}")),
        };
        let path = match saved {
            Ok(p) => p,
            Err(e) => {
                return self
                    .reply(
                        chat_id,
                        topic_id,
                        reply_to,
                        &format!("📷 Photo ignorée : {e}"),
                    )
                    .await;
            }
        };
        let origin = Origin::Telegram {
            chat_id,
            topic_id,
            message_id: Some(message_id),
        };
        let Some(group) = media_group else {
            return enqueue_photos(&self.daemon, &origin, vec![path], caption, update_id).await;
        };
        let first = {
            let mut albums = self
                .albums
                .lock()
                .map_err(|_| anyhow::anyhow!("albums verrouillés"))?;
            match albums.get_mut(&group) {
                Some(album) => {
                    album.images.push(path);
                    if album.caption.is_none() {
                        album.caption = caption;
                    }
                    false
                }
                None => {
                    albums.insert(
                        group.clone(),
                        Album {
                            origin,
                            images: vec![path],
                            caption,
                            update_id,
                        },
                    );
                    true
                }
            }
        };
        if first {
            let (daemon, albums) = (self.daemon.clone(), self.albums.clone());
            tokio::spawn(async move {
                tokio::time::sleep(ALBUM_WINDOW).await;
                let album = albums.lock().ok().and_then(|mut g| g.remove(&group));
                if let Some(a) = album
                    && let Err(e) =
                        enqueue_photos(&daemon, &a.origin, a.images, a.caption, a.update_id).await
                {
                    tracing::warn!(error = %e, "album Telegram non transmis");
                }
            });
        }
        Ok(())
    }
    /// Document : ingéré dans le vault s'il est lisible (§6.13), sinon rangé comme pièce
    /// jointe. Une légende est une demande : elle part en tour, document joint. `/mien` en
    /// tête de légende déclare un document rédigé par le propriétaire.
    pub(super) async fn document(&self, incoming: Incoming) -> anyhow::Result<()> {
        let Incoming::Document {
            update_id,
            chat_id,
            message_id,
            topic_id,
            file_id,
            file_name,
            file_size,
            caption,
            forwarded,
            ..
        } = incoming
        else {
            return Ok(());
        };
        let reply_to = Some(message_id);
        if file_size.unwrap_or(0) as usize > penelope_telegram::api::DOWNLOAD_MAX_BYTES {
            return self
                .reply(
                    chat_id,
                    topic_id,
                    reply_to,
                    "📄 Fichier trop gros : un bot Telegram ne télécharge pas plus de 20 Mo. \
                     Le déposer dans `vault/inbox/` fonctionne aussi.",
                )
                .await;
        }
        self.react(chat_id, message_id, reaction::RECEIVED);
        let bytes = match self.bot.download_file(&file_id).await {
            Ok((b, _)) => b,
            Err(e) => {
                return self
                    .reply(
                        chat_id,
                        topic_id,
                        reply_to,
                        &format!("📄 Téléchargement impossible : {e}"),
                    )
                    .await;
            }
        };
        let origin = Origin::Telegram {
            chat_id,
            topic_id,
            message_id: Some(message_id),
        };
        let session = self.daemon.chat_session_for(&origin).await?;
        // Le nom vient d'un tiers : ni marqueur, ni saut de ligne hors de sa mention.
        let file_name = penelope_observe::injection::single_line(&file_name);
        let caption = caption.unwrap_or_default();
        let caption = caption.trim();
        let (owner, request) = match caption.strip_prefix("/mien") {
            // La légende d'un message transféré n'est pas du propriétaire : elle ne déclare rien.
            _ if forwarded && !caption.is_empty() => (false, caption_of(caption.into(), true)),
            Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => {
                (true, rest.trim().to_string())
            }
            _ => (false, caption.to_string()),
        };
        // L'ingestion appelle le modèle : la file des updates n'attend pas.
        let daemon = self.daemon.clone();
        tokio::spawn(async move {
            let dedup = Some(format!("tg:{update_id}"));
            let messenger = daemon.slots.messenger();
            let say = |text: String| {
                let (m, o) = (messenger.clone(), origin.clone());
                async move {
                    if let Some(m) = m {
                        let _ = m.send_text(&o, &text).await;
                    }
                }
            };
            if penelope_memory::ingest::is_ingestible(&file_name) {
                let trust = if owner {
                    penelope_memory::Origin::Owner
                } else {
                    penelope_memory::Origin::Untrusted
                };
                // L'ingestion est déclarée pour cette session : `/stop tout` peut
                // l'interrompre (issue #155). Le jeton est retiré quoi qu'il arrive.
                let (ingest_id, cancel) = daemon.bus.start_ingest(&session);
                let outcome = penelope_dream::ingest::ingest(
                    &daemon.dream(),
                    &file_name,
                    bytes,
                    "telegram",
                    trust,
                    Some(&session),
                    &cancel,
                )
                .await;
                daemon.bus.end_ingest(&session, ingest_id);
                match outcome {
                    Ok(doc) => {
                        say(doc.report()).await;
                        if let (Some(m), Some(id)) = (&messenger, &doc.approval_id) {
                            let _ = m.send_approval(&origin, id).await;
                        }
                        if !request.is_empty() {
                            let text = doc.turn_text(&request);
                            if let Err(e) = daemon
                                .enqueue_message(&session, &text, &origin, dedup)
                                .await
                            {
                                tracing::warn!(error = %e, "demande sur document non transmise");
                            }
                        }
                    }
                    Err(e) => say(format!("📄 `{file_name}` non ingéré : {e}")).await,
                }
                return;
            }
            let (note, joined) = store_attachment(&daemon, &session, &file_name, &bytes).await;
            say(note).await;
            if let (false, Some(joined)) = (request.is_empty(), joined) {
                let text = format!("{request}\n\n{joined}");
                if let Err(e) = daemon
                    .enqueue_message(&session, &text, &origin, dedup)
                    .await
                {
                    tracing::warn!(error = %e, "demande sur pièce jointe non transmise");
                }
            }
        });
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn voice(
        &self,
        update_id: i64,
        chat_id: i64,
        topic_id: Option<i64>,
        message_id: i64,
        file_id: &str,
        file_name: Option<&str>,
        mime_type: Option<&str>,
        file_size: Option<i64>,
        dictated: bool,
    ) -> anyhow::Result<()> {
        let reply_to = Some(message_id);
        if file_size.unwrap_or(0) as usize > penelope_telegram::api::DOWNLOAD_MAX_BYTES {
            return self
                .reply(
                    chat_id,
                    topic_id,
                    reply_to,
                    "🎙️ Fichier trop gros : un bot Telegram ne télécharge pas plus de 20 Mo.",
                )
                .await;
        }
        self.react(chat_id, message_id, reaction::RECEIVED);
        let (audio, path) = match self.bot.download_file(file_id).await {
            Ok(x) => x,
            Err(e) => {
                return self
                    .reply(
                        chat_id,
                        topic_id,
                        reply_to,
                        &format!("🎙️ Téléchargement du vocal impossible : {e}"),
                    )
                    .await;
            }
        };
        let origin = Origin::Telegram {
            chat_id,
            topic_id,
            message_id: Some(message_id),
        };
        let session = self.daemon.chat_session_for(&origin).await?;
        let filename = audio_filename(&path, file_name, mime_type);
        // Conservation de l’original uniquement sur demande explicite.
        let cfg = self.daemon.services.config.config();
        let kept = cfg
            .voice
            .retain_input
            .then(|| {
                penelope_app::media::save_voice(
                    &self.daemon.services,
                    &format!("tg_{chat_id}_{message_id}"),
                    &filename,
                    &audio,
                )
                .inspect_err(|e| tracing::warn!(error = %e, "vocal reçu non conservé"))
                .ok()
            })
            .flatten();
        let text = match self.daemon.transcribe(audio, &filename, &session).await {
            Ok(t) => t,
            Err(e) => {
                self.reply(
                    chat_id,
                    topic_id,
                    reply_to,
                    &format!("🎙️ Transcription impossible : {e}"),
                )
                .await?;
                // L'original est alors la seule trace du vocal : il part au tour avec son
                // chemin, l'agent peut relancer la transcription, la purge le trouvera.
                let Some(path) = &kept else {
                    return Ok(());
                };
                let message = format!(
                    "(message vocal, transcription échouée : {e}){}",
                    penelope_app::media::voice_note(path)
                );
                penelope_app::voice::enqueue(
                    &self.daemon.services,
                    &session,
                    &origin,
                    &message,
                    format!("tg:{update_id}"),
                    false,
                )
                .await?;
                self.daemon.bus.notify_enqueued();
                return Ok(());
            }
        };
        if text.trim().is_empty() {
            // Aucun message ne citerait l'original : la purge ne le trouverait jamais.
            if let Some(path) = &kept {
                let _ = std::fs::remove_file(path);
            }
            return self
                .reply(
                    chat_id,
                    topic_id,
                    reply_to,
                    "🎙️ Rien d'audible dans ce vocal.",
                )
                .await;
        }
        let quoted: String = text
            .lines()
            .map(|l| format!("> {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        // La dictée du propriétaire est sa parole ; un fichier audio ou un vocal transféré,
        // celle d'un autre.
        let text = if dictated {
            text
        } else {
            let framed = penelope_observe::injection::wrap_untrusted("audio reçu", &text);
            format!("\n{framed}")
        };
        let mut message = format!("(message vocal transcrit) {text}");
        if let Some(path) = &kept {
            message.push_str(&penelope_app::media::voice_note(path));
        }
        let created = penelope_app::voice::enqueue(
            &self.daemon.services,
            &session,
            &origin,
            &message,
            format!("tg:{update_id}"),
            false,
        )
        .await?;
        if created.is_some() {
            self.daemon.bus.notify_enqueued();
            self.reply(chat_id, topic_id, reply_to, &format!("🎙️\n{quoted}"))
                .await?;
        }
        Ok(())
    }
}

/// Ce qui est dit au propriétaire pour un message que le canal ne sait pas lire (#461) ;
/// `what` est le champ de l'API qui le porte, s'il est connu.
pub(super) fn unsupported(what: &Option<String>) -> String {
    let named = match what {
        Some(field) => format!(" (`{field}`)"),
        None => String::new(),
    };
    format!(
        "📭 Je ne sais pas lire ce type de message{named} : rien n'est transmis. Un texte, \
         une photo, un fichier, une vidéo ou un vocal passent."
    )
}

/// La légende tapée par le propriétaire, ou celle d'un message transféré, encadrée.
fn caption_of(caption: String, forwarded: bool) -> String {
    if forwarded {
        penelope_observe::injection::wrap_untrusted("légende transférée", &caption)
    } else {
        caption
    }
}

/// Met les photos reçues en file, dans la session de la conversation.
async fn enqueue_photos(
    daemon: &Arc<Core>,
    origin: &Origin,
    images: Vec<std::path::PathBuf>,
    caption: Option<String>,
    update_id: i64,
) -> anyhow::Result<()> {
    let session = daemon.chat_session_for(origin).await?;
    daemon
        .enqueue_message_with_images(
            &session,
            caption.as_deref().unwrap_or_default(),
            &images,
            origin,
            Some(format!("tg:{update_id}")),
        )
        .await?;
    Ok(())
}

/// Range une pièce jointe non ingérable. Texte : artefact lisible par `artifact_read` ;
/// binaire : fichier dans le workspace. Renvoie le bilan et la mention à joindre au tour.
async fn store_attachment(
    daemon: &Arc<Core>,
    session: &str,
    name: &str,
    bytes: &[u8],
) -> (String, Option<String>) {
    let s = &daemon.services;
    let text = std::str::from_utf8(bytes)
        .ok()
        .filter(|t| bytes.len() <= 1024 * 1024 && !t.contains('\0'));
    if let Some(text) = text {
        let kind = penelope_context::store::guess_kind(text);
        let stored = s
            .context
            .history
            .put_artifact(Some(session), None, kind, Some(name), text)
            .await;
        return match stored {
            Ok(a) => (
                format!("📎 `{name}` enregistré comme artefact `{}`.", a.id),
                Some(format!(
                    "[Fichier joint : `{name}`, artefact `{}` ({} caractères) : `artifact_read` \
                     pour le lire. Contenu non vérifié.]",
                    a.id,
                    text.chars().count()
                )),
            ),
            Err(e) => (format!("📎 `{name}` non enregistré : {e}"), None),
        };
    }
    match penelope_app::media::save_attachment(s, name, bytes) {
        Ok(path) => (
            format!("📎 `{name}` déposé dans `{}`.", path.display()),
            Some(format!(
                "[Fichier joint : `{name}`, déposé dans `{}` ({} octets).]",
                path.display(),
                bytes.len()
            )),
        ),
        Err(e) => (format!("📎 `{name}` non enregistré : {e}"), None),
    }
}

/// Nom de fichier à transmettre au serveur de transcription : l'extension y dit le
/// format. Les vocaux Telegram (`.oga`, Opus dans Ogg) deviennent `.ogg`, que les
/// serveurs OpenAI-compatibles reconnaissent.
pub(super) fn audio_filename(
    file_path: &str,
    file_name: Option<&str>,
    mime_type: Option<&str>,
) -> String {
    let source = file_name.unwrap_or(file_path);
    let ext = std::path::Path::new(source)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    let ext = match (ext.as_deref(), mime_type) {
        (Some("oga") | Some("opus"), _) => "ogg".to_string(),
        (Some(e), _) if !e.is_empty() => e.to_string(),
        (_, Some("audio/mpeg")) => "mp3".into(),
        (_, Some("audio/mp4") | Some("audio/x-m4a") | Some("audio/m4a")) => "m4a".into(),
        (_, Some("audio/wav") | Some("audio/x-wav")) => "wav".into(),
        (_, Some("audio/flac")) => "flac".into(),
        _ => "ogg".into(),
    };
    format!("audio.{ext}")
}

impl TelegramGateway {
    /// Le canal est l'unique propriétaire de la réponse. Après dispatch, même un
    /// délai expiré interdit de renvoyer le son ou le texte à l'aveugle.
    pub(super) async fn voice_answer(
        &self,
        turn: &str,
        sid: &str,
        origin: &Origin,
        text: &str,
    ) -> anyhow::Result<bool> {
        use penelope_executor::voice;
        use penelope_kernel::effects::{EffectKind, EffectSpec, Planned};
        let s = &self.daemon.services;
        let Origin::Telegram {
            chat_id,
            topic_id,
            message_id,
        } = *origin
        else {
            return Ok(false);
        };
        let cfg = s.config.config();
        let metadata = penelope_app::voice::metadata(s, sid, turn).await?;
        if metadata["live"] != false
            || metadata["aloud"] != true
            || penelope_app::quiet::is_quiet(s)
        {
            return Ok(false);
        }
        let prepare = async {
            if self.daemon.provider_override_active().is_none()
                && (!cfg.local_only() || !cfg.loopback_model(&voice::tts_model(&cfg)))
            {
                return None;
            }
            let body = voice::oral(text, cfg.voice.max_chars.min(800));
            if body.is_empty() {
                return None;
            }
            let wav = voice::synthesize(
                s,
                self.daemon.providers.as_ref(),
                &body,
                &cfg.voice.tts_voice,
            )
            .await
            .ok()?;
            if !wav.playable() {
                return None;
            }
            let tmp = tempfile::tempdir().ok()?;
            let path = tmp.path().join("reply.ogg");
            let mut encoder = tokio::process::Command::new(penelope_platform::audio::ffmpeg()?)
                .args([
                    "-nostdin",
                    "-loglevel",
                    "error",
                    "-f",
                    "wav",
                    "-i",
                    "pipe:0",
                    "-c:a",
                    "libopus",
                    "-b:a",
                    "32k",
                ])
                .arg(&path)
                .stdin(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .ok()?;
            tokio::io::AsyncWriteExt::write_all(&mut encoder.stdin.take()?, &wav.to_bytes())
                .await
                .ok()?;
            encoder
                .wait()
                .await
                .ok()?
                .success()
                .then_some((tmp, path, wav.seconds().ceil() as u32))
        };
        let spec = EffectSpec::new(
            EffectKind::Telegram,
            "voice.reply",
            serde_json::json!({"turn":turn}),
        )
        .session(sid)
        .step(turn);
        if s.effects.find(&spec).await?.is_some() {
            return Ok(true);
        }
        let Ok(Some((_dir, path, seconds))) =
            tokio::time::timeout(std::time::Duration::from_secs(45), prepare).await
        else {
            self.reply(
                chat_id,
                topic_id,
                message_id,
                &format!("Voix indisponible.\n{text}"),
            )
            .await?;
            return Ok(true);
        };
        let Planned::Fresh(id) = s.effects.plan(spec).await? else {
            return Ok(true);
        };
        let receipt = s.effects.prepare(&id).dispatch().await?;
        match self
            .bot
            .send_voice(chat_id, topic_id, &path, seconds, None, message_id)
            .await
        {
            Ok(v) => {
                receipt
                    .complete(serde_json::json!({"message_id":v["message_id"]}))
                    .await?
            }
            Err(_) => {
                receipt
                    .uncertain("livraison vocale non confirmée".into())
                    .await?;
            }
        }
        Ok(true)
    }
}
