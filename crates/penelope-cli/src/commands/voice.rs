//! Dialogue local. Une nouvelle prise de parole abandonne la requête en cours,
//! ferme son flux RPC et coupe le lecteur avant de traiter la nouvelle phrase.
use super::*;
use detector::{Detector, FRAME, Signal};
use penelope_executor::voice::{Wav, chunks, speech_text, tts_model};
use penelope_llm::Provider;
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command as Process,
    time::timeout,
};
mod detector;

// Longueur réseau (type compris), type ASCII, puis éventuellement un WAV.
// Aucun texte de conversation dans les journaux du client natif.
fn packet(mut out: impl std::io::Write, kind: u8, payload: &[u8]) -> std::io::Result<()> {
    if payload.len() > 16 * 1024 * 1024 {
        return Err(std::io::Error::other("réponse audio trop longue"));
    }
    out.write_all(&(1 + payload.len() as u32).to_be_bytes())?;
    out.write_all(&[kind])?;
    out.write_all(payload)?;
    out.flush()
}

fn event(kind: u8, payload: &[u8]) -> std::io::Result<()> {
    packet(std::io::stdout().lock(), kind, payload)
}

struct Audio {
    offline: bool,
    stt: (String, Arc<dyn Provider>),
    tts: (String, Arc<dyn Provider>),
    language: String,
    voice: String,
    limit: usize,
}

impl Audio {
    fn open(cli: &Cli) -> anyhow::Result<Self> {
        let platform = penelope_platform::Platform::bootstrap(cli.home.clone())?;
        let (cfg, _) =
            penelope_kernel::Config::read(&std::fs::read_to_string(platform.dirs.config_file())?)?;
        cfg.validate_local_voice()?;
        let stt = cfg
            .role_model("stt")
            .ok_or_else(|| anyhow::anyhow!("modèle stt absent"))?;
        let tts = tts_model(&cfg);
        for id in [&stt, &tts] {
            anyhow::ensure!(
                cfg.loopback_model(id),
                "serveur vocal local requis pour {id} (127.0.0.1 ou [::1] avec port)"
            );
        }
        let catalog = penelope_llm::Catalog::new();
        catalog.admission.configure(
            cfg.models
                .routing
                .hybrid
                .as_ref()
                .map(|h| h.resources.clone())
                .unwrap_or_default(),
            Some(platform.dirs.data()),
        );
        let set = penelope_llm::build_local_providers(&cfg, platform.secrets.as_ref(), catalog)
            .map_err(|e| anyhow::anyhow!("{}", e.message))?;
        let resolve = |id: String| {
            set.resolve_loopback(&id)
                .map(|p| (id, p))
                .map_err(anyhow::Error::msg)
        };
        Ok(Self {
            offline: cfg.offline(),
            stt: resolve(stt)?,
            tts: resolve(tts)?,
            language: cfg.owner.language,
            voice: cfg.voice.tts_voice,
            limit: cfg.voice.max_chars.clamp(1, 8000),
        })
    }

    async fn turn(
        &self,
        socket: &std::path::Path,
        session: Option<&str>,
        data: Vec<u8>,
        stdio: bool,
    ) -> anyhow::Result<()> {
        let wav = Wav {
            format: 1,
            channels: 1,
            rate: 16000,
            bits: 16,
            data,
        }
        .to_bytes();
        let language = (!self.language.is_empty()).then_some(self.language.as_str());
        let t = timeout(
            Duration::from_secs(45),
            self.stt
                .1
                .transcribe(&self.stt.0, wav, "voice.wav", language),
        )
        .await?
        .map_err(|e| anyhow::anyhow!("{}", e.message))?;
        let text = t.text.trim();
        if text.is_empty() {
            return Ok(());
        }
        if !stdio {
            eprintln!("› {text}");
        }
        let result = if let Some(shared) = session.and_then(|s| s.strip_prefix("sync:")) {
            anyhow::ensure!(!self.offline, "synchronisation interdite hors ligne");
            json!({"outcome":"answered","text":penelope_sync::chat(shared,text).await?})
        } else {
            crate::client::call_stream(
                socket,
                m::CHAT_STREAM,
                json!({"session":session,"text":text,"voice":true}),
                |_| {},
            )
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?
        };
        let answer = match result["outcome"].as_str() {
            Some("answered") => result["text"].as_str().unwrap_or_default(),
            Some("awaiting_approval") => {
                "Une autorisation est nécessaire. Consulte les demandes en attente."
            }
            _ => anyhow::bail!("tour interrompu ou en échec"),
        };
        if !stdio {
            println!("{answer}");
        }
        let body: String = speech_text(answer).chars().take(self.limit).collect();
        for part in chunks(&body, 350) {
            let bytes = timeout(
                Duration::from_secs(45),
                self.tts.1.speak(&self.tts.0, &part, &self.voice, "wav"),
            )
            .await?
            .map_err(|e| anyhow::anyhow!("{}", e.message))?;
            Wav::parse(&bytes).map_err(anyhow::Error::msg)?;
            if stdio {
                event(b'W', &bytes)?;
                continue;
            }
            let mut player = Process::new("ffplay")
                .args(["-nodisp", "-autoexit", "-loglevel", "error", "-i", "pipe:0"])
                .stdin(Stdio::piped())
                .kill_on_drop(true)
                .spawn()?;
            let mut input = player
                .stdin
                .take()
                .ok_or_else(|| anyhow::anyhow!("entrée ffplay absente"))?;
            input.write_all(&bytes).await?;
            drop(input);
            anyhow::ensure!(player.wait().await?.success(), "lecture audio impossible");
        }
        Ok(())
    }
}

pub(super) async fn run(cli: &Cli, args: &cli::VoiceArgs) -> CliResult<()> {
    let cli::VoiceArgs {
        ref session,
        input,
        threshold,
        stdio,
    } = *args;
    let socket = socket_path(cli.home.clone())?;
    let audio = Audio::open(cli).map_err(|e| CliError::Validation(e.to_string()))?;
    if stdio {
        return listen(
            tokio::io::stdin(),
            threshold,
            |bytes| audio.turn(&socket, session.as_deref(), bytes, true),
            |kind| event(kind, &[]).map_err(|e| CliError::Io(e.to_string())),
        )
        .await;
    }
    let mut mic = Process::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "avfoundation",
            "-i",
            &format!(":{input}"),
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
        .spawn()
        .map_err(|e| CliError::Io(format!("ffmpeg : {e}")))?;
    let pcm = mic
        .stdout
        .take()
        .ok_or_else(|| CliError::Io("microphone indisponible".into()))?;
    eprintln!("Micro actif en continu. Utilise un casque. Ctrl-C pour terminer.");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => Ok(()),
        result = listen(pcm, threshold, |bytes| audio.turn(&socket, session.as_deref(), bytes, false), |_| Ok(())) => result,
    }
}

async fn listen<R, F, T>(
    mut pcm: R,
    threshold: u16,
    mut turn: F,
    mut notify: impl FnMut(u8) -> CliResult<()>,
) -> CliResult<()>
where
    R: tokio::io::AsyncRead + Unpin,
    F: FnMut(Vec<u8>) -> T,
    T: std::future::Future<Output = anyhow::Result<()>>,
{
    notify(b'R')?;
    let mut detector = Detector::new(threshold);
    let mut frame = [0; FRAME];
    let mut used = 0;
    let mut active: futures::future::LocalBoxFuture<'_, anyhow::Result<()>> =
        Box::pin(std::future::pending());
    loop {
        tokio::select! {
            result = &mut active => {
                if let Err(e) = result {
                    notify(b'E')?;
                    eprintln!("Tour vocal : {e}");
                } else {
                    notify(b'D')?;
                }
                active = Box::pin(std::future::pending());
            }
            n = pcm.read(&mut frame[used..]) => {
                let n = n.map_err(|e| CliError::Io(e.to_string()))?;
                if n == 0 {
                    return Err(CliError::Io(
                        "capture interrompue, vérifier le micro et ses autorisations".into()
                    ));
                }
                used += n;
                if used < FRAME {
                    continue;
                }
                used = 0;
                match detector.push(&frame) {
                    Signal::Start => {
                        active = Box::pin(std::future::pending());
                        notify(b'S')?;
                    },
                    Signal::End(bytes) => {
                        notify(b'T')?;
                        active = Box::pin(turn(bytes));
                    },
                    Signal::TooLong => {
                        notify(b'L')?;
                        eprintln!("Plus de 30 secondes continues, prise ignorée.");
                    },
                    Signal::Silence => {}
                }
            }
        }
    }
}

#[tokio::test]
async fn speech_interrupts_an_unfinished_turn_before_the_next_pause() {
    use tokio::sync::oneshot;
    let (mut mic, pcm) = tokio::io::duplex(FRAME * 2);
    let (started, live) = oneshot::channel();
    let (playing, stopped) = oneshot::channel::<()>();
    let mut signals = Some((started, playing));
    let listener = listen(
        pcm,
        650,
        |_| {
            let (start, guard) = signals.take().expect("un seul tour complet");
            async move {
                let _guard = guard;
                start.send(()).unwrap();
                std::future::pending().await
            }
        },
        |_| Ok(()),
    );
    let input = async move {
        mic.write_all(&[8; FRAME * 5]).await.unwrap();
        mic.write_all(&[0; FRAME * 25]).await.unwrap();
        live.await.unwrap();
        mic.write_all(&[8; FRAME * 4]).await.unwrap();
        assert!(stopped.await.is_err());
    };
    timeout(Duration::from_secs(2), async {
        tokio::select! {
            _ = listener => panic!("écoute terminée prématurément"),
            _ = input => {}
        }
    })
    .await
    .unwrap();
}

#[test]
fn native_packets_keep_their_boundaries() {
    let mut out = Vec::new();
    packet(&mut out, b'W', &[0, 1, 2]).unwrap();
    packet(&mut out, b'S', &[]).unwrap();
    assert_eq!(out, b"\x00\x00\x00\x04W\x00\x01\x02\x00\x00\x00\x01S");
}
