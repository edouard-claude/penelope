//! La lecture progresse indépendamment du client RPC. Seuls les deltas
//! textuels en phrases complètes alimentent l'anticipation.
use super::*;
use penelope_executor::voice::oral;
use tokio::sync::mpsc;

struct Speech {
    generated: String,
    offset: usize,
    remaining: usize,
    tx: mpsc::Sender<String>,
    blocked: bool,
}
impl Speech {
    fn delta(&mut self, text: &str) {
        if self.blocked {
            return;
        }
        if self.generated.len() + text.len() > 32768 {
            self.blocked = true;
            return;
        }
        self.generated.push_str(text);
        while let Some(pos) = self.generated[self.offset..]
            .char_indices()
            .find_map(|(i, ch)| {
                let j = self.offset + i + ch.len_utf8();
                (matches!(ch, '.' | '?' | '!')
                    && self.generated[j..].starts_with(char::is_whitespace))
                .then_some(j)
            })
        {
            let phrase = &self.generated[self.offset..pos];
            if phrase.contains(['`', '<', '{', '[', '|', '~'])
                || phrase.contains("://")
                || phrase.len() > 700
            {
                self.blocked = true;
                break;
            }
            self.enqueue(oral(phrase, self.remaining));
            self.offset = pos;
            if self.blocked {
                break;
            }
        }
    }
    fn enqueue(&mut self, body: String) {
        if !body.is_empty() {
            self.remaining = self.remaining.saturating_sub(body.chars().count());
            if self.tx.try_send(body).is_err() || self.remaining == 0 {
                self.blocked = true;
                self.remaining = 0
            }
        }
    }
    fn finish(mut self, answer: &str) {
        // Une révision du préfixe ou une étape d'outil ne doit jamais le faire relire.
        if let Some(rest) = answer.strip_prefix(&self.generated[..self.offset]) {
            let body = oral(rest, self.remaining);
            for part in penelope_executor::voice::chunks(&body, 220) {
                self.enqueue(part);
                if self.remaining == 0 {
                    break;
                }
            }
        }
    }
}

impl Live<'_> {
    pub(super) async fn respond(&self, text: &str) -> anyhow::Result<()> {
        let a = self.audio;
        let info =
            crate::client::call(&a.socket, m::CHAT_VOICE, json!({"session":a.session})).await?;
        anyhow::ensure!(
            info["local"] == true && info["session"] == a.session,
            "fil indisponible"
        );
        let speak = a
            .prefs
            .aloud(&a.session, true, info["quiet"] != false, text)
            && !self.mute.get();
        let (tx, rx) = mpsc::channel(8);
        let mut speech = Speech {
            generated: String::new(),
            offset: 0,
            remaining: a.prefs.max_chars.clamp(1, 1500),
            tx,
            blocked: !speak,
        };
        let request = json!({"session":a.session,"text":text,"voice":true,"generation":penelope_kernel::ids::Ulid::new().to_string()});
        let generation = async move {
            let result = crate::client::call_stream(&a.socket, m::CHAT_STREAM, request, |event| {
                match event["type"].as_str() {
                    Some("voice") => {
                        self.receipt.borrow_mut().turn =
                            event["turn"].as_str().unwrap_or_default().to_string()
                    }
                    Some("delta") => {
                        if let Some(part) = event["text"].as_str() {
                            let mut r = self.receipt.borrow_mut();
                            if r.generated == 0 {
                                r.token_ms = r.elapsed();
                                let _ = self.out.send(b'K', &[]);
                            }
                            r.generated += part.chars().count();
                            speech.delta(part)
                        }
                    }
                    Some("tool_call" | "tool_result" | "approval" | "error") => {
                        speech.blocked = true
                    }
                    _ => {}
                }
            })
            .await?;
            let answer = match result["outcome"].as_str() {
                Some("answered") => result["text"].as_str().unwrap_or_default(),
                Some("awaiting_approval") => {
                    "Une autorisation est nécessaire. Consulte les demandes en attente."
                }
                _ => anyhow::bail!("tour interrompu"),
            };
            if self.out.console {
                println!("{answer}")
            }
            self.receipt.borrow_mut().generated = answer.chars().count();
            let preview: String = answer.chars().take(16000).collect();
            self.out.send(b'Y', preview.as_bytes())?;
            if speak {
                speech.finish(answer)
            }
            Ok(())
        };
        let playback = async {
            if speak {
                tokio::select! {
                    _=self.cancel_audio.notified()=>{},
                    r=self.play(rx)=>if r.is_err(){
                        self.receipt.borrow_mut().fallback=true;
                        self.out.send(b'H',&[])?;
                    }
                }
            }
            Ok(())
        };
        tokio::try_join!(generation, playback)?;
        Ok(())
    }
    async fn play(&self, mut rx: mpsc::Receiver<String>) -> anyhow::Result<()> {
        let (model, provider) = self
            .audio
            .tts
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("TTS absent"))?;
        while let Some(part) = rx.recv().await {
            if self.mute.get() {
                return Ok(());
            }
            let wav = timeout(
                Duration::from_secs(20),
                provider.speak(model, &part, &self.audio.prefs.tts_voice, "wav"),
            )
            .await?
            .map_err(|_| anyhow::anyhow!("synthèse indisponible"))?;
            let sound = Wav::parse(&wav).map_err(anyhow::Error::msg)?;
            anyhow::ensure!(sound.playable(), "format indisponible");
            {
                let mut echo = self.echo.borrow_mut();
                if echo.len() == 8 {
                    echo.remove(0);
                }
                echo.push((tokio::time::Instant::now(), normalized(&part)));
                let mut r = self.receipt.borrow_mut();
                if r.wav_ms.is_none() {
                    r.wav_ms = r.elapsed()
                }
                r.synthesized += part.chars().count();
                r.segments += 1;
            }
            if self.out.console {
                let mut player = Process::new("ffplay")
                    .args([
                        "-nodisp",
                        "-autoexit",
                        "-loglevel",
                        "error",
                        "-af",
                        &format!(
                            "atempo={}",
                            f32::from(self.audio.prefs.speed_percent) / 100.
                        ),
                        "-i",
                        "pipe:0",
                    ])
                    .stdin(Stdio::piped())
                    .kill_on_drop(true)
                    .spawn()?;
                player.stdin.take().unwrap().write_all(&wav).await?;
                anyhow::ensure!(player.wait().await?.success(), "lecture impossible");
                self.receipt.borrow_mut().played += 1;
            } else {
                self.out.send(b'W', &wav)?;
            }
        }
        Ok(())
    }
}
