use super::*;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    net::TcpStream,
};
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{
        self, ClientConfig, RootCertStore,
        pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
    },
};

struct Identity {
    ca: PathBuf,
    key: PathBuf,
    cert: PathBuf,
}
type Stream = BufReader<TlsStream<TcpStream>>;
async fn connect(
    host: &str,
    port: u16,
    identity: &Identity,
    cert: bool,
    legacy: bool,
) -> Result<Stream> {
    let mut roots = RootCertStore::empty();
    for item in CertificateDer::pem_file_iter(&identity.ca)? {
        roots.add(item?)?
    }
    let version = if legacy {
        &rustls::version::TLS12
    } else {
        &rustls::version::TLS13
    };
    let cfg = ClientConfig::builder_with_provider(rustls::crypto::ring::default_provider().into())
        .with_protocol_versions(&[version])?
        .with_root_certificates(roots);
    let cfg = if cert {
        cfg.with_client_auth_cert(
            CertificateDer::pem_file_iter(&identity.cert)?
                .collect::<std::result::Result<_, _>>()?,
            PrivateKeyDer::from_pem_file(&identity.key)?,
        )?
    } else {
        cfg.with_no_client_auth()
    };
    let tcp = TcpStream::connect((host, port)).await?;
    let tls = TlsConnector::from(std::sync::Arc::new(cfg))
        .connect(ServerName::try_from(host.to_owned())?, tcp)
        .await?;
    Ok(BufReader::new(tls))
}
async fn line(s: &mut Stream) -> Result<String> {
    let mut text = String::new();
    (&mut *s).take(65536).read_line(&mut text).await?;
    ensure!(text.ends_with('\n'), "Réponse NATS incomplète");
    Ok(text.trim_end().into())
}
async fn authenticate(s: &mut Stream) -> Result<()> {
    ensure!(line(s).await?.starts_with("INFO "));
    s.write_all(b"CONNECT {\"verbose\":false}\r\nPING\r\n")
        .await?;
    ensure!(line(s).await? == "PONG", "Identité refusée");
    Ok(())
}
pub async fn probe(folder: &Path, name: &str, host: &str, pem: &str) -> Result<()> {
    let identity = Identity {
        ca: folder.join("ca.crt"),
        key: folder.join(format!("{name}.key")),
        cert: folder.join(format!("{name}.crt")),
    };
    timeout(Duration::from_secs(8), async {
        let mut s = connect(host, 4222, &identity, true, false).await?;
        let server = CertificateDer::from_pem_slice(pem.as_bytes())?;
        ensure!(
            s.get_ref()
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|chain| chain.first())
                == Some(&server),
            "Certificat servi différent"
        );
        authenticate(&mut s).await
    })
    .await?
}
pub async fn check_access() -> Result<()> {
    let url = url::Url::parse(&env::var("PENELOPE_NATS_URL")?)?;
    let host = url.host_str().context("hôte")?;
    let port = url.port().context("port")?;
    let other = if env::var("PENELOPE_NATS_DEVICE")? == "mac" {
        "vps"
    } else {
        "mac"
    };
    let identity = Identity {
        ca: env::var("PENELOPE_NATS_CA")?.into(),
        key: env::var("PENELOPE_NATS_KEY")?.into(),
        cert: env::var("PENELOPE_NATS_CERT")?.into(),
    };
    timeout(Duration::from_secs(24), async {
        let mut s = connect(host, port, &identity, true, false).await?;
        authenticate(&mut s).await?;
        for (cert, legacy) in [(false, false), (true, true)] {
            if let Ok(mut denied) = connect(host, port, &identity, cert, legacy).await {
                ensure!(
                    denied.read_u8().await.is_err(),
                    "Connexion non conforme acceptée"
                );
            }
        }
        for cmd in [
            format!("SUB _INBOX.{other}.> 1"),
            "SUB > 2".into(),
            "SUB penelope.sync.v1 3".into(),
            "PUB $JS.API.STREAM.LIST 0\r\n".into(),
            "PUB penelope.sync.test 0\r\n".into(),
        ] {
            s.write_all(format!("{cmd}\r\nPING\r\n").as_bytes()).await?;
            ensure!(
                line(&mut s).await?.contains("Permissions Violation")
                    && line(&mut s).await? == "PONG",
                "Droits NATS non conformes"
            );
        }
        println!("TLS 1.3 et cinq refus vérifiés");
        Ok(())
    })
    .await?
}
