//! A single ChatGPT registration per local profile, separate from the V1 CLI grant.
mod oauth;
#[cfg(test)]
mod tests;
use super::*;
use penelope_llm::codex::plan::RESOURCE;
use serde::{Deserialize, Serialize};
use std::time::Duration;

fn key(s: &Services) -> String {
    format!("chatgpt.siwc.{}", canonical_hash(&json!(s.config.path())))
}
const AUTH: &str = "https://auth.openai.com";
#[derive(Default)]
pub(super) struct State {
    pub(super) gate: Mutex<()>,
    pending: Mutex<Option<oauth::Login>>,
    epoch: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    server: std::sync::OnceLock<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Profile {
    host: String,
    client: Option<String>,
    subject: Option<String>,
    tokens: Option<Tokens>,
    models: Vec<Model>,
    stamp: i64,
}
#[derive(Serialize, Deserialize)]
struct Model {
    slug: String,
    display_name: String,
    window: u64,
}
#[derive(Serialize, Deserialize)]
struct Tokens {
    access: String,
    refresh: Option<String>,
    scope: String,
    expires: i64,
    session: String,
}
impl Tokens {
    fn permitted(&self) -> bool {
        ["resource.invoke", "chatgpt.tokens.use.direct"]
            .iter()
            .all(|need| self.scope.split_ascii_whitespace().any(|s| s == *need))
    }
    fn parse(v: &Value, old: Option<&Self>, now: i64) -> Result<Self> {
        let access = v["access_token"]
            .as_str()
            .filter(|v| !v.is_empty())
            .context("accès ChatGPT absent")?
            .to_owned();
        ensure!(
            v.get("token_type")
                .is_none_or(|t| t.as_str().is_some_and(|s| s.eq_ignore_ascii_case("bearer"))),
            "type de jeton inconnu"
        );
        let ttl = v["expires_in"]
            .as_i64()
            .filter(|n| *n > 0 && *n <= 31_536_000)
            .context("durée ChatGPT invalide")?;
        let refresh = v["refresh_token"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| old.and_then(|t| t.refresh.clone()));
        let scope = if v.get("scope").is_none() {
            old.map_or("", |t| &t.scope)
        } else {
            v["scope"].as_str().unwrap_or_default()
        }
        .to_owned();
        let session = old.map_or_else(|| Ulid::new().to_string(), |t| t.session.clone());
        Ok(Self {
            access,
            refresh,
            scope,
            expires: now + ttl * 1000,
            session,
        })
    }
}
impl Profile {
    fn load(s: &Services) -> Result<Self> {
        let data = s
            .platform
            .secrets
            .get(&key(s))
            .map_err(|_| anyhow::anyhow!("coffre ChatGPT indisponible"))?;
        Ok(data
            .map(|v| serde_json::from_str(&v))
            .transpose()?
            .unwrap_or_default())
    }
    fn save(&self, s: &Services) -> Result<()> {
        s.platform
            .secrets
            .set(&key(s), &serde_json::to_string(self)?)
            .map_err(|_| anyhow::anyhow!("écriture du coffre ChatGPT impossible"))
    }
    fn allowed(&self) -> Result<&Tokens> {
        self.tokens
            .as_ref()
            .filter(|t| t.permitted())
            .context("Accès au forfait absent, lancer penelope model auth chatgpt")
    }
    fn status(&self, s: &Services) -> Value {
        let enabled = configured(s).is_ok();
        let ready = enabled
            && self
                .allowed()
                .is_ok_and(|t| t.expires > s.clock.now_ms() || t.refresh.is_some())
            && self.window(s).is_ok();
        json!({"provider":"chatgpt","enabled":enabled,"connected":self.tokens.is_some(),
            "plan_authorized":self.allowed().is_ok(),"conversational":ready,"models":self.models})
    }
    fn window(&self, s: &Services) -> Result<u64> {
        let id = configured(s)?;
        let mut models = self
            .models
            .iter()
            .filter(|m| id.strip_prefix("codex:") == Some(&m.slug));
        let m = models
            .next()
            .context("Modèle absent du catalogue ChatGPT, vérifier model auth chatgpt --refresh")?;
        ensure!(models.next().is_none(), "modèle ambigu");
        Ok(m.window)
    }
}

fn configured(s: &Services) -> Result<String> {
    let c = s.config.config();
    ensure!(!c.local_only(), "local_only");
    c.models
        .routing
        .hybrid
        .as_ref()
        .and_then(|h| h.chatgpt.clone())
        .context("Codex indisponible, configurer models.routing.hybrid.chatgpt")
}
fn url(_s: &Services, base: &str, path: &str) -> String {
    #[cfg(test)]
    if let Some(server) = _s.inference.plan.server.get() {
        return format!("{server}{path}");
    }
    format!("{base}{path}")
}
async fn exchange(s: &Services, form: &[(&str, &str)]) -> Result<Value> {
    configured(s)?;
    let response = catalog_refresh::client()?
        .post(url(s, AUTH, "/api/accounts/oauth/token"))
        .form(form)
        .send()
        .await?;
    let status = response.status();
    let v: Value = response.json().await?;
    if !status.is_success() {
        if form.contains(&("grant_type", "refresh_token"))
            && matches!(
                v["error"].as_str().or_else(|| v["error"]["code"].as_str()),
                Some(
                    "invalid_grant"
                        | "invalid_refresh_token"
                        | "token_expired"
                        | "refresh_token_expired"
                        | "refresh_token_invalidated"
                        | "refresh_token_reused"
                )
            )
        {
            let mut p = Profile::load(s)?;
            p.tokens = None;
            p.models.clear();
            p.save(s)?;
        }
        anyhow::bail!("Connexion refusée ({status}), relancer penelope model auth chatgpt")
    }
    Ok(v)
}
async fn refresh(s: &Services, p: &mut Profile) -> Result<()> {
    let t = p.allowed()?;
    if t.expires > s.clock.now_ms() + 60_000 {
        return Ok(());
    }
    let refresh = t.refresh.as_deref().context("Reconnecter ChatGPT")?;
    let client = p.client.as_deref().context("inscription absente")?;
    let v = exchange(
        s,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client),
            ("refresh_token", refresh),
            ("resource", RESOURCE),
        ],
    )
    .await?;
    p.tokens = Some(Tokens::parse(&v, Some(t), s.clock.now_ms())?);
    p.save(s)?;
    p.allowed()?;
    Ok(())
}
async fn catalogue(s: &Services, p: &mut Profile) -> Result<()> {
    configured(s)?;
    refresh(s, p).await?;
    configured(s)?;
    let v: Value = catalog_refresh::client()?
        .get(url(s, RESOURCE, "/models"))
        .bearer_auth(&p.allowed()?.access)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    p.models = v["models"]
        .as_array()
        .context("catalogue ChatGPT invalide")?
        .iter()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| {
            let slug = m["slug"].as_str()?;
            let window = m["context_window"]
                .as_u64()
                .or_else(|| m["max_context_window"].as_u64())
                .filter(|w| *w > 0)
                .unwrap_or(8192);
            Some(Model {
                slug: slug.into(),
                display_name: m["display_name"].as_str().unwrap_or(slug).into(),
                window,
            })
        })
        .collect();
    p.stamp = s.clock.now_ms();
    p.save(s)
}

async fn finish(s: &Services, epoch: u64, login: oauth::Login) -> Result<Value> {
    let (client, code) = tokio::time::timeout_at(login.expires, login.receive())
        .await
        .context("Connexion expirée")??;
    let state = &s.inference.plan;
    let _guard = state.gate.lock().await;
    ensure!(
        epoch == state.epoch.load(std::sync::atomic::Ordering::SeqCst)
            && login.generation == s.config.generation(),
        "connexion annulée"
    );
    let mut profile = Profile::load(s)?;
    if profile.client.is_none() {
        profile.client = Some(client.clone());
        profile.save(s)?;
    }
    ensure!(
        profile.client.as_deref() == Some(&client),
        "inscription modifiée"
    );
    let v = exchange(
        s,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", &client),
            ("code", &code),
            ("code_verifier", &login.verifier),
            ("redirect_uri", &login.redirect),
            ("resource", RESOURCE),
        ],
    )
    .await?;
    configured(s)?;
    let keys = catalog_refresh::client()?
        .get(url(s, AUTH, "/.well-known/jwks.json"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let subject = oauth::verify(
        v["id_token"].as_str().context("identité absente")?,
        &keys,
        &client,
        &login.nonce,
        s.clock.now_ms() / 1000,
    )
    .map_err(|_| anyhow::anyhow!("identité ChatGPT invalide"))?;
    ensure!(
        profile.subject.as_ref().is_none_or(|sub| sub == &subject),
        "autre compte ChatGPT"
    );
    ensure!(login.generation == s.config.generation(), "profil modifié");
    profile.subject = Some(subject);
    profile.tokens = Some(Tokens::parse(&v, None, s.clock.now_ms())?);
    profile.models.clear();
    profile.save(s)?;
    if profile.allowed().is_ok() {
        catalogue(s, &mut profile).await.context(
            "Compte connecté, catalogue indisponible. Relancer model auth chatgpt --refresh",
        )?;
    }
    Ok(profile.status(s))
}

async fn revoke(s: &Services, p: &Profile) -> Result<()> {
    let token = p
        .tokens
        .as_ref()
        .and_then(|t| t.refresh.as_deref())
        .context("pas de session renouvelable")?;
    let client = p.client.as_deref().context("inscription absente")?;
    ensure!(!s.config.config().local_only(), "local_only");
    let response = catalog_refresh::client()?
        .post(url(s, AUTH, "/api/accounts/oauth/revoke"))
        .form(&[
            ("token", token),
            ("token_type_hint", "refresh_token"),
            ("client_id", client),
        ])
        .send()
        .await?;
    ensure!(response.status() == 200, "révocation non confirmée");
    Ok(())
}

pub fn summary(s: &Services) -> Value {
    let disabled =
        json!({"provider":"chatgpt","enabled":false,"connected":false,"conversational":false});
    if configured(s).is_err() {
        return disabled;
    }
    let Ok(profile) = Profile::load(s) else {
        return disabled;
    };
    let mut status = profile.status(s);
    if let Some(obj) = status.as_object_mut() {
        obj.remove("models");
    }
    status
}

pub async fn auth(s: &Services, action: &str) -> Result<Value> {
    use std::sync::atomic::Ordering::SeqCst;
    let state = &s.inference.plan;
    let guard = state.gate.lock().await;
    let mut profile = Profile::load(s)?;
    match action {
        "status" => Ok(profile.status(s)),
        "logout" => {
            state.epoch.fetch_add(1, SeqCst);
            state.pending.lock().await.take();
            let revoked = revoke(s, &profile).await.is_ok();
            profile.tokens = None;
            profile.models.clear();
            profile.save(s)?;
            Ok(json!({"provider":"chatgpt","connected":false,"revoked":revoked}))
        }
        "refresh" => {
            catalogue(s, &mut profile).await?;
            Ok(profile.status(s))
        }
        "start" => {
            configured(s)?;
            if profile.host.is_empty() {
                profile.host = oauth::host()?;
                profile.save(s)?;
            }
            let (login, url) = oauth::Login::new(&profile, s.config.generation()).await?;
            state.epoch.fetch_add(1, SeqCst);
            *state.pending.lock().await = Some(login);
            Ok(json!({"provider":"chatgpt","url":url}))
        }
        "wait" => {
            configured(s)?;
            let login = state
                .pending
                .lock()
                .await
                .take()
                .context("aucune connexion en cours")?;
            let epoch = state.epoch.load(SeqCst);
            drop(guard);
            finish(s, epoch, login).await
        }
        _ => anyhow::bail!("action ChatGPT inconnue"),
    }
}

pub(super) fn session(s: &Services) -> Result<String> {
    configured(s)?;
    let p = Profile::load(s)?;
    let t = p.allowed()?;
    p.window(s)?;
    ensure!(
        t.expires > s.clock.now_ms() || t.refresh.is_some(),
        "Reconnecter ChatGPT"
    );
    Ok(t.session.clone())
}
pub(super) async fn quote(s: &Services, sid: &str, words: &str) -> Result<Quote> {
    let generation = s.config.generation();
    let model = configured(s)?;
    let c = s.config.config();
    let h = c.models.routing.hybrid.as_ref().context("profil absent")?;
    let (project, binding) = export_context(s, sid, words, h).await?;
    let p = Profile::load(s)?;
    let window = p.window(s)?;
    let t = p.allowed()?;
    ensure!(
        t.expires > s.clock.now_ms() || t.refresh.is_some(),
        "Reconnecter ChatGPT"
    );
    ensure!(generation == s.config.generation(), "profil modifié");
    Ok(Quote {
        generation,
        project,
        binding,
        base: RESOURCE.into(),
        model,
        body: json!({"registration":t.session}),
        ceiling: 0.,
        pricing: Value::Null,
        window,
        parameters: json!(["tools"]),
        stamp: p.stamp,
    })
}

pub(super) async fn prepare(s: &Services, q: &Quote) -> Result<()> {
    let _guard = s.inference.plan.gate.lock().await;
    let mut profile = Profile::load(s)?;
    ensure!(
        profile.allowed()?.session == q.body["registration"]
            && s.config.generation() == q.generation,
        "connexion ou profil modifié"
    );
    refresh(s, &mut profile).await
}

pub(super) async fn send(
    s: &Services,
    q: &Quote,
    req: penelope_llm::ChatRequest,
    cancel: penelope_llm::CancelToken,
) -> penelope_llm::Result<penelope_llm::ChunkStream> {
    use penelope_llm::{LlmError, LlmErrorKind, codex::plan};
    let denied = |_| LlmError::new(LlmErrorKind::BadRequest, "Accès ChatGPT révoqué");
    let p = Profile::load(s).map_err(denied)?;
    let t = p.allowed().map_err(denied)?;
    if t.session != q.body["registration"]
        || t.expires <= s.clock.now_ms()
        || q.generation != s.config.generation()
        || cancel.is_cancelled()
    {
        return Err(denied(anyhow::anyhow!("accès révoqué")));
    }
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(90))
        .build()
        .map_err(|_| LlmError::new(LlmErrorKind::Other, "Transport ChatGPT indisponible"))?;
    let response = http
        .post(url(s, RESOURCE, "/responses"))
        .bearer_auth(&t.access)
        .header("Accept", "text/event-stream")
        .json(&plan::body(&req))
        .send()
        .await
        .map_err(|_| {
            LlmError::new(LlmErrorKind::Other, "Départ ChatGPT incertain, aucun rejeu").billed()
        })?;
    plan::stream(response, cancel).await
}
