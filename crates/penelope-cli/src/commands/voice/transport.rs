//! Flux ordonné. Les contrôles remontent sur la même liaison que les échantillons.
//! Un changement de connexion détruit le décodeur et les deux files.
use super::*;
use futures::SinkExt;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
};
use tokio_tungstenite::tungstenite::{
    Message,
    handshake::server::{Request, Response},
    protocol::WebSocketConfig,
};

pub(super) enum Input {
    Frame(Box<[u8; FRAME]>),
    Interrupt,
    Mute(bool),
    Mic(bool),
    Played(u64),
}

async fn read(
    mut source: impl AsyncRead + Unpin,
    framed: bool,
    tx: mpsc::Sender<Input>,
) -> anyhow::Result<()> {
    let mut pcm = Vec::with_capacity(17024);
    loop {
        if framed {
            let n = source.read_u32().await? as usize;
            anyhow::ensure!((1..=16385).contains(&n), "taille micro");
            let kind = source.read_u8().await?;
            let mut data = vec![0; n - 1];
            source.read_exact(&mut data).await?;
            let control = match (kind, data.as_slice()) {
                (b'P', samples) if !samples.is_empty() && samples.len() % 2 == 0 => {
                    pcm.extend(samples);
                    None
                }
                (b'C', []) => Some(Input::Interrupt),
                (b'M', [v @ 0..=1]) => {
                    pcm.clear();
                    Some(Input::Mic(*v == 1))
                }
                (b'O', [v @ 0..=1]) => Some(Input::Mute(*v == 0)),
                (b'A', ack) if ack.len() == 8 => {
                    Some(Input::Played(u64::from_be_bytes(ack.try_into()?)))
                }
                _ => anyhow::bail!("commande vocale invalide"),
            };
            if let Some(cmd) = control {
                tx.send(cmd).await.map_err(|_| anyhow::anyhow!("fermé"))?
            }
        } else {
            pcm.resize(FRAME, 0);
            source.read_exact(&mut pcm).await?;
        }
        let (frames, rest) = pcm.as_chunks::<FRAME>();
        for frame in frames {
            tx.send(Input::Frame(Box::new(*frame)))
                .await
                .map_err(|_| anyhow::anyhow!("fermé"))?
        }
        pcm.drain(..pcm.len() - rest.len());
    }
}

pub(super) fn packet(
    mut out: impl std::io::Write,
    kind: u8,
    payload: &[u8],
) -> std::io::Result<()> {
    if payload.len() > 16 * 1024 * 1024 {
        return Err(std::io::Error::other("trame excessive"));
    }
    out.write_all(&(1 + payload.len() as u32).to_be_bytes())?;
    out.write_all(&[kind])?;
    out.write_all(payload)
}

struct Item {
    generation: u64,
    revision: u64,
    kind: u8,
    data: Vec<u8>,
}
pub(super) struct Output {
    pub generation: Cell<u64>,
    revision: Cell<u64>,
    tx: mpsc::Sender<Item>,
    framed: bool,
    pub console: bool,
}
impl Output {
    pub fn send(&self, kind: u8, body: &[u8]) -> anyhow::Result<()> {
        if self.console || (!self.framed && !b"RSTWDEL".contains(&kind)) {
            return Ok(());
        }
        let mut data = Vec::new();
        if self.framed && !b"RIZ".contains(&kind) {
            data.extend_from_slice(&self.generation.get().to_be_bytes());
            data.push(kind);
            data.extend_from_slice(body);
            let mut envelope = Vec::new();
            packet(&mut envelope, b'G', &data)?;
            data = envelope;
        } else {
            packet(&mut data, kind, body)?
        }
        self.tx
            .try_send(Item {
                generation: self.generation.get(),
                revision: self.revision.get(),
                kind,
                data,
            })
            .map_err(|_| anyhow::anyhow!("sortie saturée"))
    }
    pub fn purge(&self) {
        self.revision.set(self.revision.get() + 1)
    }
    pub fn advance(&self) -> anyhow::Result<()> {
        self.generation.set(self.generation.get() + 1);
        self.purge();
        self.send(b'S', &[])
    }
    async fn write(
        &self,
        mut sink: impl AsyncWrite + Unpin,
        mut rx: mpsc::Receiver<Item>,
    ) -> anyhow::Result<()> {
        while let Some(item) = rx.recv().await {
            if (item.generation != self.generation.get() && !b"RIZ".contains(&item.kind))
                || (item.kind == b'W' && item.revision != self.revision.get())
            {
                continue;
            }
            timeout(Duration::from_secs(3), async {
                sink.write_all(&item.data).await?;
                sink.flush().await
            })
            .await??;
        }
        Ok(())
    }
}

pub(super) async fn serve(
    audio: &Audio,
    threshold: u16,
    source: impl AsyncRead + Unpin,
    sink: impl AsyncWrite + Unpin,
    framed: bool,
    console: bool,
) -> anyhow::Result<()> {
    let (tx, rx) = mpsc::channel(12);
    let out = Output {
        generation: Cell::new(0),
        revision: Cell::new(0),
        tx,
        framed,
        console,
    };
    let live = Live {
        audio,
        out,
        receipt: Default::default(),
        echo: Default::default(),
        mute: Cell::new(false),
        cancel_audio: Default::default(),
    };
    let (tx, inputs) = mpsc::channel(16);
    let read = read(source, framed, tx).fuse();
    tokio::pin!(read);
    let writer = live.out.write(sink, rx);
    let mut work = Box::pin(listen(&live, threshold, inputs));
    tokio::select! {
        result=&mut work=>result,
        result=writer=>result,
        result=&mut read=>{
            // Couper la lecture et signaler la dernière progression même à la déconnexion.
            drop(work);
            let interrupted = {let r=live.receipt.borrow(); r.segments>r.played || !r.turn.is_empty() && r.generated==0};
            if interrupted {live.report(true).await}
            result
        }
    }
}
pub(super) async fn stdio(audio: &Audio, threshold: u16, framed: bool) -> anyhow::Result<()> {
    serve(
        audio,
        threshold,
        tokio::io::stdin(),
        tokio::io::stdout(),
        framed,
        false,
    )
    .await
}

fn local_origin(origin: &str) -> bool {
    ["http://localhost:", "http://127.0.0.1:"].iter().any(|h| {
        origin
            .strip_prefix(h)
            .is_some_and(|port| port.parse::<u16>().is_ok_and(|p| p != 0))
    })
}

pub(super) async fn web(cli: &Cli, args: &cli::VoiceArgs, origin: &str) -> anyhow::Result<()> {
    anyhow::ensure!(local_origin(origin), "origine Web locale requise");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let mut bytes = [0u8; 24];
    getrandom::getrandom(&mut bytes).map_err(|_| anyhow::anyhow!("aléa indisponible"))?;
    let token = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let host = listener.local_addr()?.to_string();
    eprintln!(
        "Code Web à usage unique (2 min) {}-{token}",
        listener.local_addr()?.port()
    );
    let (stream, _) = timeout(Duration::from_secs(120), listener.accept()).await??;
    drop(listener);
    let cfg = WebSocketConfig::default()
        .max_message_size(Some(32768))
        .max_frame_size(Some(32768));
    let check = WebAccess {
        origin,
        host,
        token,
    };
    let ws = timeout(
        Duration::from_secs(6),
        tokio_tungstenite::accept_hdr_async_with_config(stream, check, Some(cfg)),
    )
    .await??;
    let (mut send, mut receive) = ws.split();
    let Some(Ok(Message::Binary(first))) = timeout(Duration::from_secs(6), receive.next()).await?
    else {
        anyhow::bail!("fil attendu")
    };
    anyhow::ensure!(
        (6..=44).contains(&first.len())
            && first[4] == b'U'
            && u32::from_be_bytes(first[..4].try_into()?) as usize == first.len() - 4,
        "fil invalide"
    );
    let audio = Audio::open(cli, args, Some(std::str::from_utf8(&first[5..])?)).await?;
    let (mut upstream, source) = tokio::io::duplex(32768);
    let (sink, mut downstream) = tokio::io::duplex(65536);
    let input = async {
        while let Some(message) = receive.next().await {
            match message? {
                Message::Binary(data) => upstream.write_all(&data).await?,
                Message::Close(_) => break,
                _ => anyhow::bail!("flux binaire requis"),
            }
        }
        Ok(())
    };
    let output = async {
        let mut buf = vec![0; 32768];
        loop {
            let n = downstream.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            send.send(Message::Binary(buf[..n].to_vec().into())).await?;
        }
        Ok(())
    };
    tokio::select! {r=input=>r,r=output=>r,r=serve(&audio,args.threshold,source,sink,true,false)=>r}
}

/// Le téléphone désigne un fil compagnon, jamais une session arbitraire du daemon.
pub(super) async fn select_thread(
    home: &std::path::Path,
    socket: &std::path::Path,
) -> anyhow::Result<String> {
    let mut query = Vec::new();
    packet(&mut query, b'Q', &[])?;
    let mut stdout = tokio::io::stdout();
    stdout.write_all(&query).await?;
    stdout.flush().await?;
    let mut source = tokio::io::stdin();
    let n = source.read_u32().await?;
    anyhow::ensure!(
        (2..=40).contains(&n) && source.read_u8().await? == b'U',
        "fil absent"
    );
    let mut buf = vec![0; n as usize - 1];
    source.read_exact(&mut buf).await?;
    bind_thread(home, socket, std::str::from_utf8(&buf)?).await
}

pub(super) async fn bind_thread(
    home: &std::path::Path,
    socket: &std::path::Path,
    thread: &str,
) -> anyhow::Result<String> {
    use std::io::Write;
    anyhow::ensure!(
        thread == "ui-main"
            || (thread.starts_with("ui-")
                && thread.len() == 39
                && thread[3..]
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| if [8, 13, 18, 23].contains(&i) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    })),
        "fil invalide"
    );
    let dir = home.join("companion");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(thread);
    if !path.try_exists()? {
        let new = crate::client::call(socket, m::SESSION_NEW, json!({"title":thread})).await?;
        let id = new["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("fil absent"))?;
        let tmp = dir.join(penelope_kernel::ids::Ulid::new().to_string());
        let mut file = std::fs::File::create_new(&tmp)?;
        let bound = file
            .write_all(id.as_bytes())
            .and_then(|_| std::fs::hard_link(&tmp, &path));
        std::fs::remove_file(tmp)?;
        if !path.exists() {
            bound?
        }
    }
    let meta = std::fs::symlink_metadata(&path)?;
    anyhow::ensure!(meta.is_file() && meta.len() <= 128, "liaison invalide");
    let id = std::fs::read_to_string(path)?;
    anyhow::ensure!(
        id.starts_with("s_") && id.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric()),
        "session invalide"
    );
    Ok(id)
}

struct WebAccess<'a> {
    origin: &'a str,
    host: String,
    token: String,
}

impl tokio_tungstenite::tungstenite::handshake::server::Callback for WebAccess<'_> {
    fn on_request(
        self,
        req: &Request,
        res: Response,
    ) -> Result<Response, tokio_tungstenite::tungstenite::handshake::server::ErrorResponse> {
        let Self {
            origin,
            host,
            token,
        } = self;
        let header = |k: &str| req.headers().get(k).and_then(|v| v.to_str().ok());
        if header("origin") == Some(origin)
            && header("host") == Some(&host)
            && req.uri().path() == format!("/{token}")
        {
            Ok(res)
        } else {
            Err(tokio_tungstenite::tungstenite::http::Response::builder()
                .status(403)
                .body(None)
                .unwrap())
        }
    }
}
