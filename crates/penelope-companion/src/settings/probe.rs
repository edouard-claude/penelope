//! Découverte volontaire depuis le Mac, sans secret ni appel d’outil.
use super::rpc::{Failure, Reply, daemon, local};
#[path = "../../../penelope-mcp/src/public_http.rs"]
mod public_http;
use reqwest::{Client, Url, header};
use serde_json::{Value, json};
use std::time::Duration;

fn endpoint(raw: &str) -> Result<Url, &'static str> {
    let invalid = "Utilise HTTPS ou HTTP sur localhost, sans identifiants, paramètres ni fragment.";
    let url = Url::parse(raw).map_err(|_| invalid)?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || local && url.scheme() == "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
        || raw.contains(['@', '$', '\\'])
    {
        return Err(invalid);
    }
    Ok(url)
}

pub(super) fn inspect(params: &Value) -> Reply {
    let url = endpoint(params["url"].as_str().unwrap_or_default())?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Réseau indisponible.")?;
    rt.block_on(discover(url, None))
}

fn packet(bytes: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    (v["jsonrpc"] == "2.0" && v["id"] == 1).then_some(v)
}

async fn read(mut r: reqwest::Response) -> Option<Value> {
    let mut bytes = Vec::new();
    let mut pos = 0;
    while let Some(chunk) = r.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 65536 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
        while let Some(n) = bytes[pos..].iter().position(|b| *b == b'\n') {
            let line = &bytes[pos..pos + n];
            if let Some(data) = line.strip_prefix(b"data:")
                && let Some(v) = packet(data)
            {
                return Some(v);
            }
            pos += n + 1;
        }
    }
    packet(&bytes)
}

async fn discover(url: Url, pinned: Option<reqwest::ClientBuilder>) -> Reply {
    let fail = "Découverte impossible. Vérifie l’adresse MCP et l’accès depuis le Mac.";
    let client = pinned
        .unwrap_or_else(Client::builder)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| fail)?;
    let info = json!({"name":"penelope-ui","version":env!("CARGO_PKG_VERSION")});
    let host = url.host_str().ok_or(fail)?;
    let suggestion = host
        .replace(|c: char| !c.is_ascii_alphanumeric(), "-")
        .trim_matches('-')
        .chars()
        .take(48)
        .collect::<String>();
    let mut out = json!({"host":url.origin().ascii_serialization(),"suggestion":suggestion});
    for (method, params) in [
        (
            "server/discover",
            json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{},"io.modelcontextprotocol/clientInfo":info}}),
        ),
        (
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":info}),
        ),
    ] {
        let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        let r = client
            .post(url.clone())
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|_| fail)?;
        let status = r.status().as_u16();
        out["status"] = json!(status);
        if matches!(status, 401 | 403) {
            let schemes = r
                .headers()
                .get_all(header::WWW_AUTHENTICATE)
                .iter()
                .filter_map(|v| v.to_str().ok())
                .flat_map(|v| v.split(','))
                .filter_map(|v| v.split_whitespace().next())
                .map(str::to_ascii_lowercase)
                .collect::<Vec<_>>();
            out["auth"] = json!(
                ["basic", "bearer"]
                    .into_iter()
                    .filter(|s| schemes.iter().any(|x| x == s))
                    .collect::<Vec<_>>()
            );
            return Ok(out);
        }
        if matches!(status, 400 | 404 | 405 | 422) {
            continue;
        }
        if !r.status().is_success() {
            return Err(fail);
        }
        let Some(v) = read(r).await else {
            return Err(fail);
        };
        let result = &v["result"];
        if !result["protocolVersion"].is_string()
            && !result["serverInfo"].is_object()
            && !result["capabilities"].is_object()
        {
            continue;
        }
        let clean = |x: &Value| {
            x.as_str()
                .unwrap_or_default()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || " ._-/".contains(*c))
                .take(60)
                .collect::<String>()
        };
        out["name"] = json!(clean(&result["serverInfo"]["name"]));
        out["protocol"] = json!(clean(&result["protocolVersion"]));
        return Ok(out);
    }
    Err(fail)
}

pub(super) fn connect(mut params: Value) -> Reply {
    let config = &mut params["config"];
    let url = config["url"].as_str().ok_or("Adresse manquante")?;
    endpoint(url)?;
    if config["transport"] != "http" || !config["headers"].is_null() {
        return Err("Configuration invalide");
    }
    let key = format!("mcp_{}", uuid::Uuid::new_v4().simple());
    config["headers"] = json!({"Authorization":format!("${{SECRET:{key}}}")});
    let config = config.take();
    let value = params["authorization"].take();
    if !value.as_str().is_some_and(|v| {
        header::HeaderValue::from_str(v).is_ok()
            && (v.starts_with("Basic ") || v.starts_with("Bearer "))
    }) {
        return Err("Identifiants incorrects");
    }
    local("secret.set", json!({"name":key,"value":value}))?;
    let result = daemon("mcp.add", json!({"config":config}));
    // Après une perte de réponse le serveur peut déjà être enregistré.
    if matches!(result, Err(Failure::DeclarationRejected)) {
        local("secret.rm", json!({"name":key}))?;
    }
    result.map_err(Failure::message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    fn probe(reply: &'static str) -> Reply {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", l.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0; 8192];
            let n = s.read(&mut buf).unwrap();
            assert!(
                !String::from_utf8_lossy(&buf[..n])
                    .to_lowercase()
                    .contains("authorization:")
            );
            s.write_all(reply.as_bytes()).unwrap();
        });
        let r = inspect(&json!({"url":url}));
        worker.join().unwrap();
        r
    }
    #[test]
    fn safe_discovery() {
        for raw in [
            "http://other.test",
            "https://user:password@other.test",
            "https://other.test/?token=abc",
            "file:///tmp/file",
        ] {
            assert!(endpoint(raw).is_err())
        }
        let v=probe("HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"private\"\r\nWWW-Authenticate: Bearer\r\nContent-Length: 0\r\n\r\n").unwrap();
        assert_eq!(v["auth"], json!(["basic", "bearer"]));
        assert!(!v.to_string().contains("private"));
        assert!(probe("HTTP/1.1 302 Found\r\nLocation: https://example.invalid\r\nContent-Length: 0\r\n\r\n").is_err());
        let s=probe("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"id\":1,\"jsonrpc\":\"2.0\",\"result\":{\"serverInfo\":{\"name\":\"Demo\"}}}\n\n").unwrap();
        assert_eq!(s["name"], "Demo");
    }
}

// Liste fermée, reconstruite sur le Mac. Aucun TOML, argument, chemin ou secret existant.
pub(super) fn limited(method: &str, p: Value) -> Reply {
    let invalid = "Serveur HTTPS invalide.";
    let url = endpoint(p["url"].as_str().ok_or(invalid)?)?;
    if url.scheme() != "https" || url.host_str() == Some("localhost") {
        return Err(invalid);
    }
    if method == "ui.mcp.lookup" {
        return public_probe(url, true);
    }
    let key = p["name"].as_str().ok_or(invalid)?;
    if method != "ui.mcp.url"
        || !super::valid_name(key)
        || key.contains('.')
        || p.as_object()
            .unwrap()
            .keys()
            .any(|k| !matches!(k.as_str(), "name" | "url" | "authorization"))
    {
        return Err(invalid);
    }
    public_probe(url.clone(), false)?;
    let config = json!({"name":key,"transport":"http","url":url.as_str(),"enabled":true,"timeout":"45s","public_only":true});
    if p["authorization"].is_null() {
        local("mcp.add", json!({"config":config}))
    } else {
        connect(json!({"config":config,"authorization":p["authorization"]}))
    }
}

fn public_probe(url: Url, inspect: bool) -> Reply {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| public_http::INVALID)?
        .block_on(async {
            let client = public_http::pinned(&url).await?;
            if inspect {
                discover(url, Some(client)).await
            } else {
                Ok(Value::Null)
            }
        })
}

#[test]
fn limited_rejects_local_origins_without_sending() {
    for url in [
        "https://localhost.",
        "https://[::1]",
        "https://127.0.0.1",
        "https://10.0.0.8",
    ] {
        for m in ["ui.mcp.lookup", "ui.mcp.url"] {
            assert!(limited(m, json!({"name":"test","url":url})).is_err());
        }
    }
}
#[test]
fn limited_is_add_only() {
    for packet in [
        json!({"name":"x","url":"https://example.org","command":"abc"}),
        json!({"name":"x","url":"https://example.org","headers":{"X":"test"}}),
        json!({"name":"x","url":"http://localhost"}),
        json!({"name":"x","url":"https://example.org/${SECRET:key}"}),
    ] {
        assert!(limited("ui.mcp.url", packet).is_err())
    }
}
