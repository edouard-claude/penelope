//! Modèle d'un tour, et l'accès des `Services` aux écarts annoncés (#333, #335).

use crate::helpers::{last_model_key, pin_key};
use crate::model_watch::{Place, Watch, fallback_key, short};
use crate::ports::ProviderSource;
use crate::services::Services;
use penelope_llm::Provider;
use serde_json::{Value, json};
mod aliases;
pub use aliases::conversation_aliases;
use std::sync::Arc;

/// Les écarts, vus des services.
pub fn watch(s: &Services) -> Watch<'_> {
    Watch {
        store: &s.store,
        events: &s.events,
        now_ms: s.clock.now_ms(),
    }
}

/// Le modèle d'un tour et son fournisseur, avec les replis qui restent.
pub struct Route {
    pub model_id: String,
    pub provider: Arc<dyn Provider>,
    pub fallbacks: Vec<String>,
}

/// Modèle, fournisseur et replis d'un tour de conversation.
///
/// Un modèle **épinglé** par le propriétaire (`/model`) n'a pas de repli : il échoue en
/// le disant plutôt que de basculer (#333). Sinon, la chaîne du profil actif ; et si le
/// fournisseur du modèle choisi manque (compte Codex déconnecté, endpoint local éteint),
/// le premier repli joignable sert, annoncé, au lieu d'un échec avant la chaîne (#335).
pub async fn route(
    s: &Services,
    providers: &dyn ProviderSource,
    session_id: &str,
    alias: &str,
    model_id: &str,
) -> Result<Route, String> {
    let pinned = crate::helpers::pinned_model(s, session_id).await.is_some();
    let cfg = s.config.config();
    if cfg.local_only() && !cfg.loopback_model(model_id) {
        return Err("mode local_only : modèle distant refusé".into());
    }
    let fallbacks: Vec<String> = if pinned || cfg.local_only() {
        Vec::new()
    } else if let Some(h) = &cfg.models.routing.hybrid {
        // A cloud failure may return to the Mac. Local failures never escalate silently.
        if model_id == h.cloud {
            vec![h.local.clone()]
        } else {
            Vec::new()
        }
    } else {
        cfg.fallback_labels(alias)
            .iter()
            .filter_map(|l| cfg.alias_model(l).map(String::from))
            .filter(|m| m != model_id)
            .collect()
    };
    let error = match providers.provider_for(model_id).await {
        Ok(provider) => {
            return Ok(Route {
                model_id: model_id.to_string(),
                provider,
                fallbacks,
            });
        }
        Err(e) => e,
    };
    for (i, next) in fallbacks.iter().enumerate() {
        if let Ok(provider) = providers.provider_for(next).await {
            let text = format!(
                "⚠️ repli sur `{}` : `{}` injoignable ({error})",
                short(next),
                short(model_id)
            );
            let place = Place {
                session: Some(session_id),
                origin: None,
            };
            watch(s)
                .deviate(&place, &fallback_key(session_id), next, &text)
                .await;
            return Ok(Route {
                model_id: next.clone(),
                provider,
                fallbacks: fallbacks[i + 1..].to_vec(),
            });
        }
    }
    Err(error)
}

pub fn last_model_why_key(session_id: &str) -> String {
    format!("session.model_last.why.{session_id}")
}

pub async fn pin_model(s: &Services, session_id: &str, alias: Option<&str>) -> anyhow::Result<()> {
    if s.config.config().local_only() && alias.is_some() {
        anyhow::bail!("modèle imposé par local_only");
    }
    if let Some(a) = alias {
        let cfg = s.config.config();
        if cfg.alias_model(a).is_none() {
            anyhow::bail!(
                "alias inconnu `{a}` ; alias disponibles : {}",
                conversation_aliases(&cfg).join(", ")
            );
        }
    }
    s.kv_set(&pin_key(session_id), alias.unwrap_or("")).await
}

pub async fn session_model_view(s: &Services, session_id: &str) -> anyhow::Result<Value> {
    let cfg = s.config.config();
    let model_of = |a: &str| cfg.alias_model(a).map(String::from);
    let pinned = crate::helpers::pinned_model(s, session_id).await;
    let last = s
        .kv_get(&last_model_key(session_id))
        .await?
        .filter(|a| !a.is_empty());
    let why = s
        .kv_get(&last_model_why_key(session_id))
        .await?
        .filter(|a| !a.is_empty());
    let choices: Vec<Value> = conversation_aliases(&cfg)
        .into_iter()
        .map(|a| json!({"alias": a, "model": model_of(&a)}))
        .collect();
    let mut view = json!({
        "session": session_id,
        "mode": if pinned.is_some() { "épinglé" } else { "automatique" },
        "pinned": pinned.as_ref().map(|p| p.alias.clone()),
        "pinned_model": pinned.as_ref().map(|p| p.model_id.clone()),
        "last_alias": last,
        "last_model": last.as_deref().and_then(model_of),
        "last_boundary": why,
        "classifier": cfg.models.routing.classifier,
        "choices": choices,
    });
    if let Some(h) = &cfg.models.routing.hybrid {
        view["hybrid"] = json!(h.mode);
        view["classifier"] = json!(false);
        view["route_reason"] = json!(s.kv_get(&format!("session.hybrid.{session_id}")).await?);
        if cfg.local_only() {
            view["mode"] = json!("local_only");
            view["pinned"] = Value::Null;
            view["pinned_model"] = Value::Null;
            view["choices"] = json!([]);
        }
    }
    Ok(view)
}

#[cfg(test)]
mod tests;
