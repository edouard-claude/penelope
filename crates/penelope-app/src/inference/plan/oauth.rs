//! Public client registration and OIDC validation for the local CLI.
use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ring::{
    digest,
    rand::{SecureRandom as _, SystemRandom},
    signature,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use url::Url;

const ISSUER: &str = "https://auth.openai.com";
const DYNAMIC: &str = "dynamic_agent_client";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| anyhow::anyhow!("entropie indisponible"))?;
    Ok(b)
}
pub(super) fn host() -> Result<String> {
    let mut b = random::<16>()?;
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let h = format!("{:032x}", u128::from_be_bytes(b));
    Ok(format!(
        "urn:uuid:{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}
pub(super) struct Login {
    pub generation: u64,
    pub expires: tokio::time::Instant,
    pub nonce: String,
    pub verifier: String,
    pub redirect: String,
    listener: TcpListener,
    state: String,
    client: Option<String>,
}
impl Login {
    pub async fn new(profile: &Profile, generation: u64) -> Result<(Self, String)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let redirect = format!("http://{}/auth/callback", listener.local_addr()?);
        let state = B64.encode(random::<32>()?);
        let nonce = B64.encode(random::<32>()?);
        let verifier = B64.encode(random::<32>()?);
        let challenge = B64.encode(digest::digest(&digest::SHA256, verifier.as_bytes()));
        let mut url = Url::parse(&format!("{ISSUER}/api/accounts/authorize"))?;
        let client = profile.client.clone();
        url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("scope", SCOPE),
            ("resource", RESOURCE),
            ("client_id", client.as_deref().unwrap_or(DYNAMIC)),
            ("ext_agent_host_id", &profile.host),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
            ("redirect_uri", &redirect),
        ]);
        if client.is_none() {
            url.query_pairs_mut()
                .append_pair("agent_name_hint", "Pénélope");
        } else if profile.tokens.as_ref().is_some_and(|t| !t.permitted()) {
            url.query_pairs_mut().append_pair("prompt", "consent");
        }
        let expires = tokio::time::Instant::now() + Duration::from_secs(180);
        Ok((
            Self {
                generation,
                listener,
                state,
                nonce,
                verifier,
                redirect,
                client,
                expires,
            },
            url.to_string(),
        ))
    }

    fn parse(&self, request: &str) -> Result<(String, String)> {
        let mut lines = request.lines();
        let mut first = lines
            .next()
            .context("requête absente")?
            .split_ascii_whitespace();
        ensure!(first.next() == Some("GET"), "méthode invalide");
        let query = first
            .next()
            .and_then(|path| path.strip_prefix("/auth/callback?"))
            .context("chemin invalide")?;
        let host = self.listener.local_addr()?.to_string();
        let mut hosts = lines
            .filter_map(|l| l.split_once(':'))
            .filter(|(k, _)| k.eq_ignore_ascii_case("host"));
        ensure!(
            hosts.next().is_some_and(|(_, v)| v.trim() == host) && hosts.next().is_none(),
            "hôte invalide"
        );
        let mut fields = HashMap::new();
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            ensure!(
                fields.insert(k.into_owned(), v.into_owned()).is_none(),
                "paramètre doublé"
            );
        }
        ensure!(
            fields.get("state") == Some(&self.state)
                && fields.get("iss").is_none_or(|iss| iss == ISSUER),
            "retour OAuth invalide"
        );
        ensure!(!fields.contains_key("error"), "consentement refusé");
        let client = fields
            .remove("client_id")
            .or_else(|| self.client.clone())
            .filter(|c| {
                !c.is_empty() && c != DYNAMIC && self.client.as_ref().is_none_or(|x| x == c)
            })
            .context("inscription ChatGPT invalide")?;
        let code = fields
            .remove("code")
            .filter(|c| !c.is_empty())
            .context("code absent")?;
        Ok((client, code))
    }

    pub async fn receive(&self) -> Result<(String, String)> {
        let (mut socket, _) = self.listener.accept().await?;
        let mut raw = Vec::new();
        while !raw.ends_with(b"\r\n\r\n") {
            ensure!(raw.len() < 16384, "retour trop long");
            raw.push(socket.read_u8().await?);
        }
        let result = self.parse(std::str::from_utf8(&raw)?);
        let _=socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\nRetournez dans Penelope pour verifier la connexion.").await;
        result
    }
}

pub(super) fn verify(
    jwt: &str,
    keys: &Value,
    client: &str,
    nonce: &str,
    now: i64,
) -> Result<String> {
    let (signed, sig) = jwt.rsplit_once('.').context("signature absente")?;
    let (header, claims) = signed.split_once('.').context("jeton invalide")?;
    let h: Value = serde_json::from_slice(&B64.decode(header)?)?;
    ensure!(
        h["alg"] == "RS256" && h["kid"].is_string() && h.get("crit").is_none(),
        "signature non prise en charge"
    );
    let mut matching = keys["keys"]
        .as_array()
        .context("JWKS invalide")?
        .iter()
        .filter(|k| {
            k["kid"] == h["kid"]
                && k["kty"] == "RSA"
                && k.get("use").is_none_or(|u| u == "sig")
                && k.get("alg").is_none_or(|a| a == "RS256")
        });
    let key = matching.next().context("clé absente")?;
    ensure!(matching.next().is_none(), "clé ambiguë");
    let n = B64.decode(key["n"].as_str().context("clé invalide")?)?;
    let e = B64.decode(key["e"].as_str().context("clé invalide")?)?;
    signature::RsaPublicKeyComponents { n, e }
        .verify(
            &signature::RSA_PKCS1_2048_8192_SHA256,
            signed.as_bytes(),
            &B64.decode(sig)?,
        )
        .map_err(|_| anyhow::anyhow!("signature ChatGPT invalide"))?;
    let c: Value = serde_json::from_slice(&B64.decode(claims)?)?;
    let audience = &c["aud"];
    ensure!(
        c["iss"] == ISSUER
            && c["nonce"] == nonce
            && c["exp"].as_i64().is_some_and(|t| t > now)
            && c.get("azp").is_none_or(|a| a == client)
            && (audience == client
                || audience.as_array().is_some_and(
                    |a| a.iter().any(|id| id == client) && (a.len() == 1 || c["azp"] == client)
                )),
        "identité ChatGPT invalide"
    );
    Ok(c["sub"]
        .as_str()
        .filter(|v| !v.is_empty())
        .context("sujet absent")?
        .to_owned())
}
