//! Dialogue local. Une nouvelle prise de parole abandonne la requête en cours,
//! ferme son flux RPC et coupe le lecteur avant de traiter la nouvelle phrase.
use super::*;
use detector::{Detector, FRAME, Signal};
use penelope_executor::voice::{Wav, tts_model};
use penelope_llm::Provider;
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command as Process,
    time::timeout,
};
mod detector;

mod stream;
#[cfg(test)]
mod tests;
mod transport;
use futures::{
    FutureExt,
    future::LocalBoxFuture,
    stream::{FuturesUnordered, StreamExt},
};
use std::cell::{Cell, RefCell};
#[cfg(test)]
use transport::packet;
use transport::{Input, Output};

type Engine = (String, Arc<dyn Provider>);

struct Audio {
    stt: Engine,
    tts: Option<Engine>,
    language: String,
    prefs: penelope_kernel::config::Voice,
    socket: std::path::PathBuf,
    session: String,
    _lease: std::fs::File,
}
impl Audio {
    async fn open(
        cli: &Cli,
        args: &cli::VoiceArgs,
        web_thread: Option<&str>,
    ) -> anyhow::Result<Self> {
        let home = cli
            .home
            .clone()
            .ok_or_else(|| anyhow::anyhow!("--home V2 requis"))?;
        anyhow::ensure!(home.join(".penelope-v2").is_file(), "profil V2 requis");
        // Pendant le démarrage du daemon, SQLite peut retirer un auxiliaire
        // entre read_dir et stat. Revalider tout le profil, sans ignorer une entrée.
        for attempt in 0..=3 {
            match penelope_platform::dirs::connect_v2(&home) {
                Ok(_) => break,
                Err(penelope_platform::PlatformError::Io(e))
                    if e.kind() == std::io::ErrorKind::NotFound && attempt < 3 =>
                {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
                Err(e) => return Err(e.into()),
            }
        }
        let platform = penelope_platform::Platform::bootstrap(Some(home.clone()))?;
        let socket = platform.dirs.socket_path();
        let (cfg, _) =
            penelope_kernel::Config::read(&std::fs::read_to_string(platform.dirs.config_file())?)?;
        cfg.validate_local_voice()?;
        anyhow::ensure!(cfg.local_only(), "la voix exige local_only ou offline");
        let requested = if let Some(thread) = web_thread {
            Some(transport::bind_thread(&home, &socket, thread).await?)
        } else if args.duplex {
            Some(
                timeout(
                    Duration::from_secs(12),
                    transport::select_thread(&home, &socket),
                )
                .await??,
            )
        } else {
            args.session.clone()
        };
        let info =
            crate::client::call(&socket, m::CHAT_VOICE, json!({"session":requested})).await?;
        anyhow::ensure!(info["local"] == true, "daemon local requis");
        let session = info["session"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("fil absent"))?
            .to_string();
        let dir = platform.dirs.data().join("audio");
        std::fs::create_dir_all(&dir)?;
        let lease = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("output.lock"))?;
        anyhow::ensure!(
            penelope_platform::try_exclusive(&lease),
            "sortie vocale déjà utilisée"
        );
        let catalog = penelope_llm::Catalog::new();
        // Même admission et sondes que le texte, avec le créneau audio réservé.
        catalog.admission.configure(
            cfg.models
                .routing
                .hybrid
                .as_ref()
                .map(|h| h.resources.clone())
                .unwrap_or_default(),
            Some(dir),
        );
        let set = penelope_llm::build_local_providers(&cfg, platform.secrets.as_ref(), catalog)
            .map_err(|_| anyhow::anyhow!("moteur local indisponible"))?;
        let resolve = |id: String| -> anyhow::Result<Engine> {
            anyhow::ensure!(cfg.loopback_model(&id), "modèle vocal hors boucle locale");
            let p = set
                .resolve_loopback(&id)
                .map_err(|_| anyhow::anyhow!("moteur absent"))?;
            Ok((id, p))
        };
        let stt = resolve(
            cfg.role_model("stt")
                .ok_or_else(|| anyhow::anyhow!("stt absent"))?,
        )?;
        let tts = resolve(tts_model(&cfg)).ok();
        Ok(Self {
            stt,
            tts,
            language: cfg.owner.language,
            prefs: cfg.voice,
            socket,
            session,
            _lease: lease,
        })
    }
    async fn recognize(&self, data: Vec<u8>) -> anyhow::Result<String> {
        let wav = Wav {
            format: 1,
            channels: 1,
            rate: 16000,
            bits: 16,
            data,
        }
        .to_bytes();
        let lang = (!self.language.is_empty()).then_some(self.language.as_str());
        let hypothesis = timeout(
            Duration::from_secs(20),
            self.stt.1.transcribe(&self.stt.0, wav, "voice.wav", lang),
        )
        .await?
        .map_err(|_| anyhow::anyhow!("ASR indisponible"))?;
        anyhow::ensure!(hypothesis.text.len() <= 16384, "transcription trop longue");
        Ok(hypothesis.text.trim().to_owned())
    }
}

pub(super) async fn run(cli: &Cli, args: &cli::VoiceArgs) -> CliResult<()> {
    if let Some(origin) = &args.web {
        return tokio::select! {
            _=tokio::signal::ctrl_c()=>Ok(()),
            result=transport::web(cli,args,origin)=>result.map_err(|_|CliError::Io("liaison Web locale indisponible".into()))
        };
    }
    let audio = Audio::open(cli, args, None)
        .await
        .map_err(|e| CliError::Validation(e.to_string()))?;
    let session = async {
        if args.stdio {
            return transport::stdio(&audio, args.threshold, args.duplex).await;
        }
        let mut mic = Process::new("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "avfoundation",
                "-i",
                &format!(":{}", args.input),
                "-ac",
                "1",
                "-ar",
                "16000",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let pcm = mic
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("micro indisponible"))?;
        eprintln!("Micro actif en continu. Utilise un casque. Ctrl-C pour terminer.");
        transport::serve(&audio, args.threshold, pcm, tokio::io::sink(), false, true).await
    };
    tokio::select! {
        _=tokio::signal::ctrl_c()=>Ok(()),
        result=session=>result.map_err(|_|CliError::Io("session vocale interrompue".into()))
    }
}

fn normalized(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
fn incomplete(text: &str) -> bool {
    let words = normalized(text);
    text.ends_with("...")
        || text.ends_with('…')
        || [
            "euh",
            "attends",
            "je réfléchis",
            "concernant",
            "les",
            "le",
            "la",
            "finalement",
            "en fait",
            "et",
            "mais",
            "pour",
            "de",
            "un",
            "une",
        ]
        .iter()
        .any(|w| words == *w || words.ends_with(&format!(" {w}")))
}

#[derive(Default)]
struct Receipt {
    start: Option<tokio::time::Instant>,
    partial_ms: Option<u64>,
    endpoint_ms: Option<u64>,
    final_ms: Option<u64>,
    token_ms: Option<u64>,
    wav_ms: Option<u64>,
    turn: String,
    generated: usize,
    synthesized: usize,
    segments: usize,
    played: usize,
    fallback: bool,
}
impl Receipt {
    fn elapsed(&self) -> Option<u64> {
        self.start.map(|t| t.elapsed().as_millis() as u64)
    }
}
struct Live<'a> {
    audio: &'a Audio,
    out: Output,
    receipt: RefCell<Receipt>,
    echo: RefCell<Vec<(tokio::time::Instant, String)>>,
    mute: Cell<bool>,
    cancel_audio: tokio::sync::Notify,
}
impl Live<'_> {
    fn report(&self, interrupted: bool) -> LocalBoxFuture<'_, ()> {
        let r = self.receipt.borrow();
        let p = json!({"session":self.audio.session,"turn":r.turn,"generated":r.generated,"synthesized":r.synthesized,"segments":r.segments,"played":r.played,"interrupted":interrupted,"fallback":r.fallback,
            "partial_ms":r.partial_ms,"endpoint_ms":r.endpoint_ms,"final_ms":r.final_ms,
            "token_ms":r.token_ms,"wav_ms":r.wav_ms});
        async move {
            if p["turn"] != "" {
                let _ = timeout(
                    Duration::from_secs(2),
                    crate::client::call(&self.audio.socket, m::CHAT_VOICE, p),
                )
                .await;
            }
        }
        .boxed_local()
    }
    async fn turn(
        &self,
        pending: &RefCell<Vec<u8>>,
        prefix: &RefCell<String>,
    ) -> anyhow::Result<()> {
        // Si le locuteur reprend pendant l’ASR, on garde la première moitié
        // pour la réunir à la prochaine prise. Jamais de tour sur une hypothèse.
        let pcm = pending.borrow().clone();
        let result = self.audio.recognize(pcm).await;
        pending.borrow_mut().clear();
        let mut text = result?;
        {
            let mut r = self.receipt.borrow_mut();
            r.final_ms = r.elapsed();
        }
        let key = normalized(&text);
        if key.is_empty()
            || matches!(
                key.as_str(),
                "euh"
                    | "hum"
                    | "hm"
                    | "tais toi"
                    | "silence"
                    | "stop"
                    | "laisse tomber"
                    | "non finalement laisse tomber"
            )
        {
            prefix.borrow_mut().clear();
            self.out.send(b'F', text.as_bytes())?;
            return Ok(());
        }
        if self.echo.borrow().iter().any(|(at, s)| {
            at.elapsed() < Duration::from_secs(45)
                && (s == &key || (key.len() > 5 && s.contains(&key)))
        }) {
            return Ok(());
        }
        let previous = prefix.take();
        anyhow::ensure!(previous.len() + text.len() < 32768, "prise trop longue");
        if !previous.is_empty() {
            text = format!("{previous} {text}")
        }
        self.out.send(b'F', text.as_bytes())?;
        if incomplete(&text) {
            *prefix.borrow_mut() = text;
            tokio::time::sleep(Duration::from_millis(1600)).await;
            prefix.borrow_mut().clear();
            return Ok(());
        }
        if self.out.console {
            println!("› {text}")
        }
        self.out.send(b'B', &[])?;
        timeout(Duration::from_secs(180), self.respond(&text)).await?
    }
}

type Job<'a> = LocalBoxFuture<'a, anyhow::Result<()>>;
fn idle<'a>() -> Job<'a> {
    std::future::pending().boxed_local()
}

async fn listen(
    live: &Live<'_>,
    threshold: u16,
    mut inputs: tokio::sync::mpsc::Receiver<Input>,
) -> anyhow::Result<()> {
    let out = &live.out;
    let audio = live.audio;
    out.send(b'R', &[])?;
    out.send(b'I', audio.session.as_bytes())?;
    out.send(b'Z', &audio.prefs.speed_percent.to_be_bytes())?;
    let mut detector = Detector::new(threshold);
    let prefix = RefCell::new(String::new());
    let pending_audio = RefCell::new(Vec::new());
    let mut active = idle();
    let mut partial = idle();
    let mut reports = FuturesUnordered::new();
    let mut running = false;
    let mut busy = false;
    let mut mic = true;
    loop {
        let command = tokio::select! {
            Some(()) = reports.next() => continue,
            result = &mut active => {
                active = idle();
                running = false;
                if reports.len() < 8 { reports.push(live.report(false)) }
                out.send(if result.is_ok() { b'D' } else { b'E' }, &[])?;
                continue
            }
            _ = &mut partial => {
                partial = idle();
                busy = false;
                continue
            }
            command = inputs.recv() => command
        };
        let Some(command) = command else { break };
        match command {
            Input::Mic(on) => {
                mic = on;
                if !running {
                    pending_audio.borrow_mut().clear()
                }
                detector = Detector::new(threshold);
                prefix.borrow_mut().clear();
                partial = idle();
                busy = false;
                continue;
            }
            Input::Mute(on) => {
                live.mute.set(on);
                if on {
                    live.cancel_audio.notify_waiters();
                    out.purge();
                }
                continue;
            }
            Input::Played(generation) => {
                if generation == out.generation.get() {
                    let mut r = live.receipt.borrow_mut();
                    if r.played < r.segments {
                        r.played += 1
                    }
                    drop(r);
                    if reports.len() < 8 {
                        reports.push(live.report(false))
                    }
                }
                continue;
            }
            Input::Interrupt => {
                pending_audio.borrow_mut().clear();
                prefix.borrow_mut().clear();
                detector = Detector::new(threshold);
            }
            Input::Frame(frame) => {
                if !mic {
                    continue;
                }
                detector.configure(audio.prefs.endpoint_ms, audio.prefs.partial_ms);
                match detector.push(&frame) {
                    Signal::Start => {}
                    Signal::End(bytes) => {
                        partial = idle();
                        busy = false;
                        if pending_audio.borrow().len() + bytes.len() > 1500 * FRAME {
                            pending_audio.borrow_mut().clear();
                            prefix.borrow_mut().clear();
                            out.send(b'L', &[])?;
                            continue;
                        }
                        pending_audio.borrow_mut().extend(bytes);
                        {
                            let mut r = live.receipt.borrow_mut();
                            r.endpoint_ms = r.elapsed();
                        }
                        out.send(b'T', &[])?;
                        active = live.turn(&pending_audio, &prefix).boxed_local();
                        running = true;
                        continue;
                    }
                    Signal::Silence => {
                        if !busy && let Some(bytes) = detector.snapshot() {
                            busy = true;
                            partial = async {
                                if let Ok(text) = audio.recognize(bytes).await {
                                    let mut r = live.receipt.borrow_mut();
                                    if r.partial_ms.is_none() {
                                        r.partial_ms = r.elapsed()
                                    }
                                    out.send(b'P', text.as_bytes())?;
                                }
                                Ok(())
                            }
                            .boxed_local();
                        }
                        continue;
                    }
                    Signal::TooLong => {
                        pending_audio.borrow_mut().clear();
                        partial = idle();
                        busy = false;
                        prefix.borrow_mut().clear();
                        out.send(b'L', &[])?;
                        continue;
                    }
                }
            }
        }
        out.advance()?;
        active = idle();
        partial = idle();
        busy = false;
        let pending = {
            let r = live.receipt.borrow();
            r.segments > r.played
        };
        if (running || pending) && reports.len() < 8 {
            reports.push(live.report(true))
        }
        live.receipt.replace(Receipt {
            start: Some(tokio::time::Instant::now()),
            ..Default::default()
        });
        running = false;
    }
    drop(active);
    drop(partial);
    if running || live.receipt.borrow().segments > live.receipt.borrow().played {
        live.report(true).await
    }
    Ok(())
}
