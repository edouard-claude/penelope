//! JetStream détient l'ordre. SQLite conserve uniquement les enveloppes chiffrées.
//! Un processus local peut rattraper le curseur d'un autre sans renvoyer un tour.
use super::{
    auth::{self, Identity, Phone},
    random,
    state::{Event, State},
};
use anyhow::{Context, Result, anyhow, ensure};
use async_nats::jetstream::{
    self,
    context::PublishErrorKind,
    message::PublishMessage,
    stream::{Config, DiscardPolicy, StorageType},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{env, time::Duration};
const STREAM: &str = "PENELOPE_SYNC_V1";
const SUBJECT: &str = "penelope.sync.v1";
pub struct Journal {
    pub client: async_nats::Client,
    js: jetstream::Context,
    stream: jetstream::stream::Stream,
    pub state: State,
    db: Connection,
    key: XChaCha20Poly1305,
    epoch: String,
    identity: Identity,
    pub rejected: u64,
    encrypted_seen: bool,
}
pub fn required(name: &str) -> Result<String> {
    env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .with_context(|| format!("{name} absent"))
}
fn options(url: &str) -> Result<async_nats::ConnectOptions> {
    ensure!(
        url.starts_with("tls://") && !url.contains('@'),
        "URL TLS sans identifiants obligatoire"
    );
    let device = required("PENELOPE_NATS_DEVICE")?;
    ensure!(
        device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "appareil invalide"
    );
    Ok(async_nats::ConnectOptions::new()
        .require_tls(true)
        .tls_first()
        .ignore_discovered_servers()
        .custom_inbox_prefix(format!("_INBOX.{device}"))
        .add_root_certificates(required("PENELOPE_NATS_CA")?.into())
        .add_client_certificate(
            required("PENELOPE_NATS_CERT")?.into(),
            required("PENELOPE_NATS_KEY")?.into(),
        ))
}

impl Journal {
    pub async fn open(init: bool) -> Result<Self> {
        if let Some(dir) = super::desktop::root() {
            let raw = std::fs::read_to_string(dir.join("../Penelope/config/config.toml"))?;
            let (cfg, _) = penelope_kernel::config::Config::read(&raw)?;
            ensure!(!cfg.offline(), "synchronisation interdite hors ligne");
        }
        let identity = Identity::load()?;
        let url = required("PENELOPE_NATS_URL")?;
        let key = STANDARD.decode(required("PENELOPE_SYNC_KEY")?)?;
        let key = XChaCha20Poly1305::new_from_slice(&key)
            .map_err(|_| anyhow!("clé de 32 octets requise"))?;
        let client = options(&url)?
            .connect(url)
            .await
            .map_err(|e| anyhow!("connexion NATS : {e}"))?;
        let js = jetstream::new(client.clone());
        let stream = if init {
            js.get_or_create_stream(Config {
                name: STREAM.into(),
                subjects: vec![SUBJECT.into()],
                storage: StorageType::File,
                discard: DiscardPolicy::New,
                deny_delete: true,
                deny_purge: true,
                max_bytes: 1024 * 1024 * 1024,
                ..Default::default()
            })
            .await?
        } else {
            js.get_stream(STREAM)
                .await
                .context("journal absent, initialiser le VPS avec penelope-sync init")?
        };
        let info = stream.cached_info();
        let cfg = &info.config;
        ensure!(
            cfg.storage == StorageType::File
                && cfg.discard == DiscardPolicy::New
                && cfg.deny_delete
                && cfg.deny_purge
                && cfg.max_age.is_zero()
                && cfg.subjects == [SUBJECT]
                && !cfg.allow_rollup,
            "politique JetStream incompatible"
        );
        ensure!(
            identity.legacy <= info.state.last_sequence,
            "limite de migration invalide"
        );
        let epoch = info.created.unix_timestamp_nanos().to_string();
        let db = Connection::open(required("PENELOPE_SYNC_DB")?)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
          CREATE TABLE IF NOT EXISTS origin(id INTEGER PRIMARY KEY, epoch TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS replica(seq INTEGER PRIMARY KEY, body BLOB NOT NULL);
          CREATE TABLE IF NOT EXISTS rejected(seq INTEGER PRIMARY KEY);
          CREATE TABLE IF NOT EXISTS results(fence INTEGER PRIMARY KEY, body BLOB NOT NULL);",
        )?;
        db.execute("INSERT OR IGNORE INTO origin VALUES(1,?)", [&epoch])?;
        let saved: String =
            db.query_row("SELECT epoch FROM origin WHERE id=1", [], |r| r.get(0))?;
        ensure!(
            epoch == saved,
            "journal remplacé, vérifier la restauration avant reprise"
        );
        let mut j = Self {
            client,
            stream,
            js,
            key,
            db,
            state: State::default(),
            epoch,
            identity,
            rejected: 0,
            encrypted_seen: false,
        };
        j.refresh().await?;
        Ok(j)
    }
    fn seal(&self, tag: &str, msg: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = random::<24>()?.to_vec();
        let bytes = self
            .key
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg,
                    aad: format!("v1/{}/{tag}", self.epoch).as_bytes(),
                },
            )
            .map_err(|_| anyhow!("chiffrement impossible"))?;
        nonce.extend(bytes);
        Ok(nonce)
    }
    fn decode(&self, tag: &str, body: &[u8]) -> Result<Vec<u8>> {
        ensure!(body.len() >= 40, "enveloppe tronquée");
        let bytes = self
            .key
            .decrypt(
                XNonce::from_slice(&body[..24]),
                Payload {
                    msg: &body[24..],
                    aad: format!("v1/{}/{tag}", self.epoch).as_bytes(),
                },
            )
            .map_err(|_| anyhow!("clé ou journal invalide"))?;
        Ok(bytes)
    }
    pub async fn refresh(&mut self) -> Result<()> {
        let info = self.stream.get_info().await?;
        let end = info.state.last_sequence;
        ensure!(
            info.created.unix_timestamp_nanos().to_string() == self.epoch
                && info.state.messages == end
                && self.state.seq <= end,
            "journal incomplet ou remplacé"
        );
        for seq in self.state.seq + 1..=end {
            let cached: Option<Vec<u8>> = self
                .db
                .query_row(
                    "SELECT body FROM replica WHERE seq=?",
                    [i64::try_from(seq)?],
                    |r| r.get(0),
                )
                .optional()?;
            let body = if let Some(bytes) = cached {
                bytes
            } else {
                let raw = self.stream.get_raw_message(seq).await?;
                ensure!(
                    raw.sequence == seq && raw.subject.as_str() == SUBJECT,
                    "événement inattendu"
                );
                let body = raw.payload.as_ref();

                self.db.execute(
                    "INSERT OR IGNORE INTO replica VALUES(?,?)",
                    params![i64::try_from(seq)?, body],
                )?;
                body.to_vec()
            };
            self.encrypted_seen |= body.len() >= 40;
            if self.ingest(seq, &body).is_err() {
                // Aucune erreur réseau ou disque n’est avalée ici. Une seule entrée est isolée.
                let new = self.db.execute(
                    "INSERT OR IGNORE INTO rejected VALUES(?)",
                    [i64::try_from(seq)?],
                )?;
                if new > 0 {
                    eprintln!("Alerte sync : entrée rejetée à la séquence {seq}");
                }
                self.rejected += 1;
                self.state.seq = seq;
            }
        }
        ensure!(
            !self.encrypted_seen || self.rejected < self.state.seq,
            "aucune entrée authentifiée, vérifier les clés avant reprise"
        );
        Ok(())
    }
    fn ingest(&mut self, seq: u64, body: &[u8]) -> Result<()> {
        let bytes = self.decode(&seq.to_string(), body)?;
        let verified = self.identity.read(&bytes, &self.epoch, seq, &self.state)?;
        let ask =
            matches!(verified.event, Event::Ask { .. }).then(|| verified.event.id().to_owned());
        self.state.apply(seq, verified.event)?;
        if let Some(id) = ask {
            self.state
                .submitted
                .insert(id, (verified.at, verified.phone));
        }
        Ok(())
    }
    pub fn local(&self) -> bool {
        self.identity.local()
    }
    pub async fn sync_phone(&mut self) -> Result<()> {
        let pin = auth::pinned()?;
        if pin != self.state.phone {
            self.submit(Event::Note {
                id: format!("key-{:032x}", u128::from_be_bytes(random()?)),
                session: auth::DEVICE.into(),
                name: "phone".into(),
                value: pin,
            })
            .await?;
            self.refresh().await?;
        }
        Ok(())
    }
    pub fn authorized(&self, id: &str) -> bool {
        let Some((at, phone)) = self.state.submitted.get(id) else {
            return false;
        };
        auth::fresh(*at)
            && phone.as_ref().is_none_or(|k| {
                self.state.phone.as_ref() == Some(k)
                    && (!self.local() || auth::pinned().ok().flatten().as_ref() == Some(k))
            })
    }
    // En cas de perte de l'accusé, aucune tentative d'inférence. Seul l'auteur
    // ayant reçu l'accusé de sa propre prise peut appeler le modèle.
    pub async fn append(&self, event: &Event) -> Result<bool> {
        self.append_as(event, None).await
    }
    async fn append_as(&self, event: &Event, proof: Option<&Phone>) -> Result<bool> {
        let seq = self.state.seq;
        let data = self.identity.encode(event, proof, &self.epoch, seq + 1)?;
        let bytes = self.seal(&(seq + 1).to_string(), &data)?;
        let msg = PublishMessage::build()
            .payload(bytes.into())
            .expected_last_sequence(seq);
        let ack = self.js.send_publish(SUBJECT, msg).await?;
        match ack.await {
            Ok(a) => {
                ensure!(
                    a.stream == STREAM && !a.duplicate && a.sequence == seq + 1,
                    "accusé inattendu"
                );
                Ok(true)
            }
            Err(e) if matches!(e.kind(), PublishErrorKind::WrongLastSequence) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    pub async fn submit(&mut self, evt: Event) -> Result<()> {
        self.submit_as(evt, None).await
    }
    pub async fn submit_as(&mut self, evt: Event, proof: Option<&Phone>) -> Result<()> {
        loop {
            self.refresh().await?;
            if let Some(p) = proof {
                ensure!(
                    auth::fresh(p.at) && p.verify(self.state.phone.as_deref())? == evt,
                    "signature refusée"
                );
            }
            if let Some(existing) = self.state.requests.get(evt.id()) {
                ensure!(
                    existing == &evt,
                    "cet identifiant désigne déjà une autre demande"
                );
                return Ok(());
            }
            if self.append_as(&evt, proof).await? {
                return Ok(());
            }
        }
    }
    pub fn save(&self, fence: u64, event: &Event) -> Result<()> {
        let bytes = self.seal(&format!("result/{fence}"), &serde_json::to_vec(event)?)?;
        self.db.execute(
            "INSERT INTO results VALUES(?,?)",
            params![i64::try_from(fence)?, bytes],
        )?;
        Ok(())
    }
    pub async fn flush(&mut self) -> Result<bool> {
        let row: Option<(i64, Vec<u8>)> = self
            .db
            .query_row(
                "SELECT fence,body FROM results ORDER BY fence LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((fence, body)) = row else {
            return Ok(false);
        };
        let fence = u64::try_from(fence)?;
        let event: Event =
            serde_json::from_slice(&self.decode(&format!("result/{fence}"), &body)?)?;
        if self.state.owns(event.id(), fence) && !self.append(&event).await? {
            return Ok(true);
        }
        self.db
            .execute("DELETE FROM results WHERE fence=?", [i64::try_from(fence)?])?;
        Ok(true)
    }
}
