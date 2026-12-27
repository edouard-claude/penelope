//! Le profil, ses rôles et le routage hybride proviennent du Mac.
use super::*;

pub(super) async fn enrich(data: &mut Value, config: &Value) {
    data["cloud_enabled"] = json!(config["providers"]["openrouter"]["enabled"] == true);
    data["hybrid"] = config["models"]["routing"]["hybrid"].clone();
    data["needs_owner"] = json!(forms::needs_owner(config));
    #[cfg(all(feature = "host", unix))]
    if let Some(base) = config["providers"]["local"]["base_url"].as_str() {
        data["served"] = json!(served(base).await.unwrap_or_default());
    }
}

#[cfg(all(feature = "host", unix))]
async fn served(base: &str) -> Option<Vec<String>> {
    let url = reqwest::Url::parse(&format!("{}/models", base.trim_end_matches('/'))).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
    {
        return None;
    }
    let mut res = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .ok()?
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let mut raw = vec![];
    while let Some(chunk) = res.chunk().await.ok()? {
        if raw.len() + chunk.len() > 512 * 1024 {
            return None;
        }
        raw.extend_from_slice(&chunk);
    }
    let v: Value = serde_json::from_slice(&raw).ok()?;
    Some(
        rows(&v["data"])
            .iter()
            .filter_map(|r| r["id"].as_str())
            .filter(|s| s.len() <= 512)
            .map(str::to_owned)
            .collect(),
    )
}

pub fn display(id: &str) -> &str {
    id.split("/models--")
        .nth(1)
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.split_once("--"))
        .map(|(_, m)| m)
        .unwrap_or(id)
}
pub fn options(d: &Value) -> Vec<(String, String, String)> {
    let mut out = vec![(
        "primary".into(),
        "Modèle principal".into(),
        string(&d["primary"]["label"]),
    )];
    for (k, title) in [
        ("low", "Simple"),
        ("medium", "Intermédiaire"),
        ("high", "Complexe"),
    ] {
        if let Some(alias) = d["routing"][k]["alias"].as_str() {
            out.push((format!("routing.{k}"), title.into(), alias.into()))
        }
    }
    for r in rows(&d["roles"]) {
        out.push((string(&r["role"]), string(&r["name"]), string(&r["label"])));
    }
    out
}
pub const LIMITS: [(&str, &str); 3] = [
    ("max_usd_per_million", "Plafond en $ / million de tokens"),
    ("local_chars", "Seuil local en caractères"),
    ("local_ms", "Délai local en ms"),
];
fn limit_value(key: &str, s: &str) -> Option<Value> {
    let n = if key == "max_usd_per_million" {
        json!(s.replace(',', ".").parse::<f64>().ok()?)
    } else {
        json!(s.parse::<u64>().ok()?)
    };
    (n.as_f64()? > 0.).then_some(n)
}
fn assignment(target: &str, value: &str) -> (&'static str, Value) {
    if let Some(key) = target.strip_prefix("alias/") {
        (
            "config.set",
            json!({"path":format!("models.aliases.{key}"),"value":value}),
        )
    } else if let Some(key) = target.strip_prefix("hybrid.") {
        (
            "config.set",
            json!({"path":format!("models.routing.hybrid.{key}"),"value":if LIMITS.iter().any(|x|x.0==key){limit_value(key,value).unwrap_or_default()}else{json!(value)}}),
        )
    } else {
        ("model.set", json!({"target":target,"model":value}))
    }
}

pub fn choices(d: &Value) -> Vec<(String, String, String)> {
    let h = &d["hybrid"];
    let mut choices = options(d);
    if h.is_object() {
        for (key, title) in LIMITS {
            choices.push((format!("hybrid.{key}"), title.into(), h[key].to_string()))
        }
    }
    for (key, title) in [
        ("local", "Serveur local"),
        ("cloud", "Modèle distant"),
        ("mode", "Mode d’inférence"),
    ] {
        if h.is_object() {
            choices.push((format!("hybrid.{key}"), title.into(), string(&h[key])))
        }
    }
    for a in rows(&d["aliases"]) {
        let alias = string(&a["alias"]);
        {
            choices.push((
                format!("alias/{alias}"),
                format!("Alias · {alias}"),
                string(&a["model"]),
            ))
        }
    }

    choices
}
pub fn can_balance(d: &Value) -> bool {
    let h = &d["hybrid"];
    d["cloud_enabled"] == true
        && string(&h["cloud"]).starts_with("openrouter:")
        && LIMITS
            .iter()
            .all(|(k, _)| h[*k].as_f64().is_some_and(|n| n > 0.))
}
pub fn is_external(d: &Value, candidate: &str) -> bool {
    candidate.starts_with("openrouter:")
        || candidate == "balanced"
        || rows(&d["aliases"])
            .iter()
            .any(|a| a["alias"] == candidate && string(&a["model"]).starts_with("openrouter:"))
}
pub const MODES: [(&str, &str, &str); 2] = [
    (
        "local_only",
        "Local uniquement",
        "Le chat reste sur le serveur local.",
    ),
    (
        "balanced",
        "Hybride",
        "Les demandes peuvent être envoyées au fournisseur distant.",
    ),
];
pub fn modes(d: &Value) -> impl Iterator<Item = (&'static str, &'static str, &'static str, bool)> {
    let enabled = can_balance(d);
    MODES
        .into_iter()
        .map(move |(id, title, help)| (id, title, help, id != "balanced" || enabled))
}
pub struct Target<'a>(pub &'a str);
impl Target<'_> {
    pub fn local(&self) -> bool {
        self.0 == "hybrid.local"
    }
    pub fn cloud(&self) -> bool {
        self.0 == "hybrid.cloud"
    }
    pub fn mode(&self) -> bool {
        self.0 == "hybrid.mode"
    }
    pub fn limit(&self) -> Option<&'static str> {
        LIMITS
            .iter()
            .find(|(key, _)| self.0.strip_prefix("hybrid.") == Some(*key))
            .map(|t| t.0)
    }
    pub fn accepts(&self, id: &str) -> bool {
        (!self.local() || id.starts_with("local:"))
            && (!self.cloud() || id.starts_with("openrouter:"))
    }
    pub fn alias_choice(&self, a: &Value) -> String {
        string(
            &a[if self.0.starts_with("alias/") || self.local() || self.cloud() {
                "model"
            } else {
                "alias"
            }],
        )
    }
    pub fn prepare(&self, d: &Value, old: &str, candidate: &str) -> Option<Packet> {
        if candidate.is_empty()
            || candidate == old
            || !self.accepts(candidate)
            || self
                .limit()
                .is_some_and(|k| limit_value(k, candidate).is_none())
            || self.mode() && !modes(d).any(|(id, _, _, enabled)| candidate == id && enabled)
        {
            return None;
        }
        Some(assignment(self.0, candidate))
    }
}
pub fn local_choices(d: &Value) -> impl Iterator<Item = &str> {
    rows(&d["served"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| !id.starts_with('/'))
}
pub fn local_id(id: &str) -> String {
    format!("local:{id}")
}
pub fn cloud_id(id: &str) -> String {
    format!("openrouter:{id}")
}
#[test]
fn disallow_incompatible_route() {
    let d = json!({"cloud_enabled":true,"hybrid":{"cloud":"openrouter:mock","local_chars":1,"local_ms":1,"max_usd_per_million":1}});
    assert!(
        Target("hybrid.mode")
            .prepare(&Value::Null, "local_only", "balanced")
            .is_none()
    );
    assert!(
        Target("hybrid.mode")
            .prepare(&d, "local_only", "balanced")
            .is_some()
    );
    assert!(
        Target("hybrid.local")
            .prepare(&d, "", "openrouter:test")
            .is_none()
    );
    assert!(Target("hybrid.local_ms").prepare(&d, "", "0").is_none());
}
#[test]
fn targets_and_display() {
    assert_eq!(
        limit_value("max_usd_per_million", "1,25"),
        Some(json!(1.25))
    );
    assert!(limit_value("local_ms", "0").is_none());
    assert_eq!(display("/cache/models--org--Model/snapshots/hash"), "Model");
    assert_eq!(
        assignment("hybrid.mode", "balanced").1["path"],
        "models.routing.hybrid.mode"
    );
    assert_eq!(assignment("primary", "fast").1["target"], "primary");
}
