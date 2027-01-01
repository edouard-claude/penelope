#![forbid(unsafe_code)]
use anyhow::{Context, Result, ensure};
use penelope_platform::{
    loopback::{self, Bytes, Method, Reply, Request, Response, StatusCode, empty, header},
    session,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, UNIX_EPOCH},
};
use tokio::sync::Mutex;
mod captions;
const MAX: usize = 52 << 20;
const LOCAL: &str = "readPublicCaptions";
const METHODS: &[&str] = &[
    "getMe",
    "getUpdates",
    "getFile",
    "setMyCommands",
    "sendMessage",
    "sendRichMessage",
    "sendMessageDraft",
    "sendRichMessageDraft",
    "editMessageText",
    "editRichMessage",
    "editMessageReplyMarkup",
    "deleteMessage",
    "sendDocument",
    "sendVoice",
    "sendPhoto",
    "sendChatAction",
    "setMessageReaction",
    "answerCallbackQuery",
    "createForumTopic",
    "editForumTopic",
    "closeForumTopic",
    LOCAL,
];

fn route<'a>(request: &'a Request<Bytes>, signature: &str) -> Option<(&'static str, &'a str)> {
    let headers = request.headers();
    if headers.get("host")? != "127.0.0.1:18285"
        || headers.contains_key("origin")
        || request.uri().query().is_some()
        || headers.contains_key("transfer-encoding")
    {
        return None;
    }
    let path = request.uri().path().strip_prefix('/')?;
    let (folder, path) = path
        .strip_prefix("file/")
        .map_or(("", path), |s| ("file/", s));
    let (client, name) = path.strip_prefix("bot")?.split_once('/')?;
    if client.len() != 64
        || !client
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || !penelope_kernel::hmac::constant_time_eq(
            format!("{:x}", Sha256::digest(client)).as_bytes(),
            signature.as_bytes(),
        )
    {
        return None;
    }
    let allowed = if folder.is_empty() {
        request.method() == Method::POST && METHODS.contains(&name)
    } else {
        request.method() == Method::GET
            && name.len() <= 512
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
            && name.split('/').all(|s| !matches!(s, "" | "." | ".."))
    };
    allowed.then_some((folder, name))
}
async fn bounded(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    ensure!(
        !response.status().is_redirection()
            && response.content_length().is_none_or(|n| n <= max as u64)
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= max);
        bytes.extend_from_slice(&chunk)
    }
    Ok(bytes)
}
struct Bridge {
    #[cfg(test)]
    endpoint: String,
    #[cfg(test)]
    exclusive: bool,
    dir: PathBuf,
    token: String,
    signature: String,
    floor: i64,
    client: reqwest::Client,
    scope: Option<captions::Scope>,
    grants: Mutex<captions::Grants>,
    reading: Mutex<()>,
    poll: Mutex<i64>,
}
impl Bridge {
    async fn call(
        &self,
        folder: &str,
        name: &str,
        method: Method,
        body: Bytes,
        mime: &str,
    ) -> Result<Reply> {
        #[cfg(not(test))]
        let url = format!("https://api.telegram.org/{folder}bot{}/{name}", self.token);
        #[cfg(test)]
        let url = format!("{}/{folder}bot{}/{name}", self.endpoint, self.token);
        let response = self
            .client
            .request(method, url)
            .header(header::CONTENT_TYPE, mime)
            .body(body)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("Transport indisponible"))?;
        let status = response.status();
        let mime = response
            .headers()
            .get(header::CONTENT_TYPE)
            .cloned()
            .unwrap_or(header::HeaderValue::from_static("application/octet-stream"));
        Ok(Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, mime)
            .body(
                bounded(response, MAX)
                    .await
                    .map_err(|_| anyhow::anyhow!("Réponse invalide"))?,
            )?)
    }
    async fn probe(&self) -> Result<()> {
        for name in ["getMe", "getWebhookInfo"] {
            let reply = self
                .call(
                    "",
                    name,
                    Method::POST,
                    Bytes::from_static(b"{}"),
                    "application/json",
                )
                .await?;
            let body: Value = serde_json::from_slice(reply.body())?;
            ensure!(reply.status() == 200 && body["ok"] == true);
            let bot = &body["result"];
            if name == "getMe" {
                ensure!(
                    bot["is_bot"] == true
                        && bot["id"].as_u64()
                            == self
                                .token
                                .split_once(':')
                                .and_then(|(id, _)| id.parse().ok())
                        && bot["id"].is_u64()
                )
            } else {
                ensure!(bot["url"] == "")
            }
        }
        Ok(())
    }
    fn measure(&self, name: &str, status: u16) -> Result<()> {
        if matches!(name, "getMe" | "getUpdates") {
            let mut out = tempfile::NamedTempFile::new_in(&self.dir)?;
            serde_json::to_writer(
                &mut out,
                &json!({"at":UNIX_EPOCH.elapsed()?.as_secs(),"status":status}),
            )?;
            out.persist(self.dir.join(format!("{name}.json")))?;
        }
        Ok(())
    }
    fn enabled(&self) -> bool {
        let path = self.dir.join("enabled");
        !path.is_symlink()
            && fs::read_to_string(path)
                .ok()
                .and_then(|s| s.trim().parse::<i64>().ok())
                == Some(self.floor)
    }
    async fn handle(&self, request: Request<Bytes>) -> Result<Reply> {
        let Some((folder, name)) = route(&request, &self.signature) else {
            return Ok(empty(StatusCode::FORBIDDEN));
        };
        if !self.enabled() {
            return Ok(empty(StatusCode::FORBIDDEN));
        }
        let mut poll = None;
        if name == "getUpdates" || name == LOCAL {
            #[cfg(test)]
            let exclusive = self.exclusive;
            #[cfg(not(test))]
            let exclusive = session::disabled("com.penelope.daemon").await?;
            if !exclusive {
                return Ok(empty(StatusCode::CONFLICT));
            }
            if request.body().len() > if name == LOCAL { 128 } else { 65536 } {
                return Ok(empty(StatusCode::PAYLOAD_TOO_LARGE));
            }
            let data: Value = serde_json::from_slice(request.body())?;
            if name == LOCAL {
                let id = data["update_id"].as_i64().context("update")?;
                let vid = self.grants.lock().await.redeem(id, Instant::now());
                let result = if let Some(vid) = vid {
                    if let Ok(_busy) = self.reading.try_lock() {
                        tokio::time::timeout(
                            Duration::from_secs(30),
                            captions::fetch(&self.client, &vid),
                        )
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .unwrap_or_else(
                            || json!({"error":"Aucune piste publique compatible vérifiée."}),
                        )
                    } else {
                        json!({"error":"Lecture en cours."})
                    }
                } else {
                    json!({"error":"Lien expiré."})
                };
                return Ok(Response::builder()
                    .header("Content-Type", "application/json")
                    .body(serde_json::to_vec(&json!({"ok":true,"result":result}))?)?);
            }
            let Ok(mut lock) = self.poll.try_lock() else {
                return Ok(empty(StatusCode::CONFLICT));
            };
            let Some(offset) = data["offset"].as_i64().filter(|n| *n >= *lock) else {
                return Ok(empty(StatusCode::CONFLICT));
            };
            *lock = offset;
            poll = Some(lock);
        }
        let mime = request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/json");
        let mut response = self
            .call(
                folder,
                name,
                request.method().clone(),
                request.body().clone(),
                mime,
            )
            .await?;
        if matches!(name, "getMe" | "getUpdates") {
            let mut body: Value = serde_json::from_slice(response.body())?;
            self.measure(
                name,
                if body["ok"] == true {
                    response.status().as_u16()
                } else {
                    502
                },
            )?;
            if poll.is_some() && response.status() == 200 {
                let mut grants = self.grants.lock().await;
                for update in body["result"].as_array_mut().context("mises à jour")? {
                    grants.mark(self.scope.as_ref(), update, Instant::now());
                }
                *response.body_mut() = serde_json::to_vec(&body)?;
            }
        }
        Ok(response)
    }
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let dir = PathBuf::from(std::env::args_os().nth(1).context("Dossier privé")?);
    ensure!(dir.canonicalize()? == dir && dir.metadata()?.mode() & 0o077 == 0);
    let listen = tokio::net::TcpListener::bind(("127.0.0.1", 18285)).await?;
    ensure!(session::disabled("com.penelope.daemon").await?);
    let floor = fs::read_to_string(dir.join("enabled"))?
        .trim()
        .parse::<i64>()?;
    ensure!(floor > 0);
    let signature = fs::read_to_string(dir.join("client.sha256"))?
        .trim()
        .to_owned();
    ensure!(signature.len() == 64);
    let token = session::credential("penelope.telegram_bot_token").await?;
    ensure!(
        regex::Regex::new(r"^[0-9]+:[A-Za-z0-9_-]{25,}$")?.is_match(&token),
        "Jeton invalide"
    );
    let path = dir.join("captions.json");
    let scope = if path.try_exists()? {
        ensure!(!path.is_symlink());
        Some(serde_json::from_slice(&fs::read(path)?)?)
    } else {
        None
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(85))
        .build()?;
    let bridge = Arc::new(Bridge {
        #[cfg(test)]
        endpoint: String::new(),
        #[cfg(test)]
        exclusive: false,
        dir,
        token,
        signature,
        floor,
        client,
        scope,
        grants: Mutex::default(),
        reading: Mutex::new(()),
        poll: Mutex::new(floor),
    });
    ensure!(bridge.enabled());
    bridge.probe().await?;
    loopback::serve(listen, MAX, 6, move |request| {
        let bridge = bridge.clone();
        async move {
            bridge
                .handle(request)
                .await
                .unwrap_or_else(|_| empty(StatusCode::BAD_GATEWAY))
        }
    })
    .await?;
    Ok(())
}
#[test]
fn closed_routes() {
    let key = "a".repeat(64);
    let hash = format!("{:x}", Sha256::digest(&key));
    for (prefix, uri, method, ok) in [
        ("", "getMe", "POST", true),
        ("", "getUpdates", "POST", true),
        ("", "setWebhook", "POST", false),
        ("file/", "../getMe", "GET", false),
        ("file/", "a/b", "GET", true),
        ("", "sendMessage", "GET", false),
    ] {
        let request = Request::builder()
            .method(method)
            .header("host", "127.0.0.1:18285")
            .uri(format!("/{prefix}bot{key}/{uri}"))
            .body(Bytes::new())
            .unwrap();
        assert_eq!(route(&request, &hash).is_some(), ok);
        assert!(route(&request, "bad").is_none());
    }
}
#[tokio::test]
async fn poll_requires_transfer_exclusivity_and_cursor() -> Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let tmp = tempfile::tempdir()?;
    let key = "a".repeat(64);
    let mut bridge = Bridge {
        dir: tmp.path().into(),
        endpoint: format!("http://{addr}"),
        exclusive: false,
        token: "fixture".into(),
        signature: format!("{:x}", Sha256::digest(&key)),
        floor: 30,
        client: reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()?,
        scope: None,
        grants: Mutex::default(),
        reading: Mutex::new(()),
        poll: Mutex::new(30),
    };
    let request = |offset: i64| {
        Request::builder()
            .method("POST")
            .uri(format!("/bot{key}/getUpdates"))
            .header("host", "127.0.0.1:18285")
            .body(Bytes::from(json!({"offset":offset}).to_string()))
            .unwrap()
    };
    assert_eq!(bridge.handle(request(30)).await?.status(), 403);
    fs::write(tmp.path().join("enabled"), "30")?;
    assert_eq!(bridge.handle(request(30)).await?.status(), 409);
    bridge.exclusive = true;
    assert_eq!(bridge.handle(request(29)).await?.status(), 409);
    let server = tokio::spawn(loopback::serve(listener, 1024, 1, |req| async move {
        assert_eq!(req.uri(), "/botfixture/getUpdates");
        Response::new(
            br#"{"ok":true,"result":[{"update_id":33,"_local_captions":"read"}]}"#.to_vec(),
        )
    }));
    let result = bridge.handle(request(31)).await?;
    assert_eq!(result.status(), 200);
    assert_eq!(
        serde_json::from_slice::<Value>(result.body())?["result"][0],
        json!({"update_id":33})
    );
    assert_eq!(bridge.handle(request(30)).await?.status(), 409);
    let _held = bridge.poll.lock().await;
    assert_eq!(bridge.handle(request(31)).await?.status(), 409);
    server.abort();
    Ok(())
}
