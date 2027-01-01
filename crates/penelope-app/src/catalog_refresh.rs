//! Instantané public du Mac. Aucun timer, contexte, identifiant ou en-tête d'authentification.
use crate::services::Services;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Mutex;

const KEY: &str = "inference.catalog.v2";
#[derive(Default)]
pub struct Refresh {
    epoch: AtomicU64,
    result: Mutex<Option<Value>>,
}
pub(crate) fn endpoint(s: &Services) -> Result<String> {
    let c = s.config.config();
    ensure!(
        c.models
            .routing
            .hybrid
            .as_ref()
            .is_some_and(|h| h.cloud.starts_with("openrouter:"))
            && !c.local_only()
            && c.providers.openrouter.enabled,
        "OpenRouter interdit par la politique"
    );
    let base = c.providers.openrouter.base_url.trim_end_matches('/');
    ensure!(
        base == "https://openrouter.ai/api/v1" || penelope_kernel::config::loopback_url(base),
        "destination OpenRouter non vérifiée"
    );
    Ok(base.into())
}
pub(crate) fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(std::time::Duration::from_secs(30))
        .build()?)
}
pub async fn snapshot(s: &Services) -> Result<Value> {
    let raw = s.kv_get(KEY).await?;
    let Some(raw) = raw else {
        return Ok(json!({"data":[]}));
    };
    let v: Value = serde_json::from_str(&raw)?;
    if v["base"]
        != s.config
            .config()
            .providers
            .openrouter
            .base_url
            .trim_end_matches('/')
    {
        return Ok(json!({"data":[]}));
    }
    Ok(v)
}
async fn fetch(s: &Services, base: &str) -> Result<Value> {
    let mut res = client()?
        .get(format!("{base}/models"))
        .send()
        .await?
        .error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 8 * 1024 * 1024,
            "catalogue trop grand"
        );
        bytes.extend(chunk);
    }
    let raw: Value = serde_json::from_slice(&bytes)?;
    let rows = raw["data"].as_array().context("catalogue invalide")?;
    let data:Vec<_>=rows.iter().filter(|r|r["id"].as_str().is_some_and(|id|id.contains('/'))&&r["context_length"].as_u64().is_some_and(|n|n>0)).map(|r|json!({
        "id":r["id"],"name":r["name"],"architecture":r["architecture"],"pricing":r["pricing"],"context_length":r["context_length"],"supported_parameters":r["supported_parameters"]
    })).collect();
    ensure!(
        !data.is_empty() && endpoint(s)? == base,
        "catalogue vide ou destination changée"
    );
    let at = s.clock.now_ms();
    let v = json!({"at":at,"base":base,"data":data});
    s.kv_set(KEY, &v.to_string()).await?;
    s.catalog
        .replace(penelope_llm::catalog::parse_openrouter_models(&v), at);
    Ok(v)
}
pub async fn manual(s: &Services) -> Result<Value> {
    let refresh = &s.refresh;
    let before = refresh.epoch.load(Ordering::Acquire);
    let mut guard = refresh.result.lock().await;
    let base = endpoint(s)?;
    if before != refresh.epoch.load(Ordering::Acquire)
        && let Some(v) = guard.as_ref()
        && v["base"] == base
    {
        return Ok(v.clone());
    }
    let v = match fetch(s, &base).await {
        Ok(v) => v,
        Err(_) => {
            let mut v = snapshot(s).await?;
            v["base"] = json!(base);
            v["error"] = json!("Échec de l’actualisation, dernier instantané conservé");
            v
        }
    };
    *guard = Some(v.clone());
    refresh.epoch.fetch_add(1, Ordering::Release);
    Ok(v)
}
#[cfg(test)]
pub(crate) mod tests;
