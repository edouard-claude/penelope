//! Prospective consent for written owner messages and final remote answers.
//! A local answer may contain private memory, even without any tool call.
use super::*;

pub(in crate::inference) async fn remember(
    s: &Services,
    sid: &str,
    role: Role,
    text: &str,
    source: Option<&InferenceGrant>,
) {
    let generation = s.config.generation();
    let cfg = s.config.config();
    let Some(h) = &cfg.models.routing.hybrid else {
        return;
    };
    let eligible = |g: &InferenceGrant| {
        g.history
            && g.shared_history
            && g.session.as_deref() == Some(sid)
            && g.mission.is_none()
            && g.expires_ms > s.clock.now_ms()
    };
    if cfg.local_only() || !h.grants.iter().any(eligible) || !safe(text) {
        return;
    }
    let Ok((project, _)) = export_context(s, sid, text, h).await else {
        return;
    };
    let digest = canonical_hash(&json!([role, text]));
    for g in h
        .grants
        .iter()
        .filter(|g| eligible(g) && g.project == project && Some(*g) != source)
    {
        let registration = if h.chatgpt.as_ref() == Some(&g.model)
            && g.endpoint == penelope_llm::codex::plan::RESOURCE
        {
            let Ok(id) = plan::session(s) else { continue };
            Some(id)
        } else if h.cloud == g.model
            && catalog_refresh::endpoint(s).ok().as_ref() == Some(&g.endpoint)
        {
            None
        } else {
            continue;
        };
        if generation != s.config.generation() {
            return;
        }
        let key = history_key(sid, g, None, registration.as_deref());
        let hash = digest.clone();
        let _ = s
            .store
            .write(move |tx| {
                let mut hashes: Vec<String> = serde_json::from_str(
                    &penelope_store::kv_get(tx, &key)?.unwrap_or_else(|| "[]".into()),
                )?;
                if !hashes.contains(&hash) {
                    hashes.push(hash);
                    hashes.drain(..hashes.len().saturating_sub(64));
                    penelope_store::kv_set(tx, &key, &json!(hashes).to_string())?;
                }
                Ok(())
            })
            .await;
    }
}

pub(super) fn history_key(
    sid: &str,
    grant: &InferenceGrant,
    run: Option<&str>,
    registration: Option<&str>,
) -> String {
    let scope = match registration {
        Some(id) => json!([sid, grant, run, id]),
        None => json!([sid, grant, run]),
    };
    format!("inference.history.{}", canonical_hash(&scope))
}
