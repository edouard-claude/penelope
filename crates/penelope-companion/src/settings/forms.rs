use super::*;

pub use penelope_commands::OWNER_FIELD as OWNER;
pub fn needs_owner(data: &Value) -> bool {
    OWNER.split('.').fold(data, |v, key| &v[key]) == 0
}
fn protected(key: &str) -> bool {
    let key = key.to_lowercase();
    [
        "api_key",
        "secret",
        "password",
        "credential",
        "authorization",
        "private_key",
        "access_key",
        "passphrase",
        "headers",
        "cookie",
    ]
    .iter()
    .any(|x| key.contains(x))
        || key.ends_with("token")
        || key.ends_with("env")
        || key.ends_with("args")
}
pub fn visible(key: &str, v: &Value) -> String {
    if protected(key) || v.is_array() || v.is_object() {
        return "•••".into();
    }
    if v.is_null() {
        return "Non défini".into();
    }
    if let Some(s) = v.as_str() {
        if s.contains("://") && (s.contains('@') || s.contains('?')) {
            return "•••".into();
        }
        return s.into();
    }
    v.to_string()
}
pub fn flatten(prefix: &str, v: &Value, out: &mut Vec<(String, Value)>) {
    if let Some(map) = v.as_object() {
        for (k, v) in map {
            if k.contains('.') {
                continue;
            }
            let path = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            flatten(&path, v, out)
        }
    } else {
        out.push((prefix.into(), v.clone()))
    }
}
fn parse_value(old: &Value, raw: &str) -> Option<Value> {
    if old.is_string() {
        return Some(json!(raw));
    }
    let parsed = serde_json::from_str::<Value>(raw).ok()?;
    (old.is_null() || std::mem::discriminant(old) == std::mem::discriminant(&parsed))
        .then_some(parsed)
}
pub fn valid_name(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && !s.starts_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

pub const HTTP_TEMPLATE: &str = "url = \"\"\ntimeout = \"45s\"\n";
pub const PROCESS_TEMPLATE: &str = "command = \"\"\nargs = []\nlazy_start = true\n";
pub struct Edit<'a> {
    pub tab: usize,
    pub field: &'a str,
    pub data: &'a Value,
    pub detail: &'a Value,
}
impl Edit<'_> {
    pub fn adding(&self) -> bool {
        self.field == "+"
    }
    pub fn oauth(&self) -> bool {
        self.tab == 0 && !self.adding() && self.detail["url"].is_string()
    }
    pub fn initial(&self) -> String {
        match self.tab {
            0 if self.adding() => HTTP_TEMPLATE.into(),
            0 if !self.oauth() => "{}".into(),
            2 if visible(self.field, self.detail) != "•••" => self
                .detail
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| self.detail.to_string()),
            _ => String::new(),
        }
    }
    pub fn prepare(
        &self,
        name: &str,
        raw: &str,
        server: Option<&mcp::ServerForm>,
    ) -> Result<Packet, &'static str> {
        let tab = self.tab;
        let adding = self.adding();
        let oauth = self.oauth();
        let key = name.trim();
        if key.is_empty()
            || (tab == 0 && key.contains('.'))
            || (matches!(tab, 0 | 1 | 5) && !valid_name(key))
        {
            return Err(
                "Nom incorrect. Utilise des lettres, chiffres, points, tirets ou underscores.",
            );
        }

        if server.is_none() && raw.trim().is_empty() && tab != 2 {
            return Err("Saisis une valeur.");
        }
        if tab == 1 && adding && rows(self.data).iter().any(|x| x == key) {
            return Err("Ce nom existe déjà. Utilise Remplacer.");
        }
        let (method, p) = match (tab, server) {
            (0, Some(server)) => {
                let p = server.payload(key, &self.detail["config"])?;
                (
                    if p["authorization"].is_string() {
                        "ui.mcp.connect"
                    } else if adding {
                        "mcp.add"
                    } else {
                        "mcp.edit"
                    },
                    p,
                )
            }
            (0, _) if adding => ("mcp.add", json!({"name":key,"toml":raw})),
            (0, _) if oauth => ("mcp.auth", json!({"name":key,"callback":raw})),
            (0 | 5, _) => {
                let Ok(patch) = serde_json::from_str::<Value>(raw) else {
                    return Err("JSON invalide.");
                };
                if patch
                    .as_object()
                    .is_none_or(|x| x.is_empty() || x.contains_key("name"))
                {
                    return Err("Indique les champs à modifier, sans le nom.");
                }
                (
                    if tab == 0 { "mcp.edit" } else { "hooks.edit" },
                    json!({"name":key,"patch":patch}),
                )
            }
            (1, _) => ("secret.set", json!({"name":key,"value":raw})),
            (2, _) => {
                let Some(value) = parse_value(self.detail, raw) else {
                    return Err("Type incorrect. Vérifie la valeur JSON.");
                };
                if key == OWNER && value.as_u64().unwrap_or_default() == 0 {
                    return Err("Indique ton identifiant numérique de propriétaire positif.");
                }
                if key != OWNER && needs_owner(self.data) {
                    return Err(
                        "Renseigne ton identifiant propriétaire dans Configuration avant de modifier ce réglage.",
                    );
                }
                if protected(key)
                    && value.is_string()
                    && !raw.is_empty()
                    && !(raw.starts_with("${SECRET:") && raw.ends_with('}'))
                {
                    return Err("Utilise une référence au trousseau.");
                }
                ("config.set", json!({"path":key,"value":value}))
            }
            _ => ("model.set", json!({"target":key,"model":raw})),
        };

        Ok((method, p))
    }
}
#[test]
fn values() {
    assert_eq!(parse_value(&json!(""), "true"), Some(json!("true")));
    assert_eq!(parse_value(&json!(3), "true"), None);
    assert_eq!(parse_value(&json!([]), "[2]"), Some(json!([2])));
    assert!(valid_name("prod.api-key") && !valid_name("../file"));
    for k in ["channel.token", "providers.a.api_key", "password", "env"] {
        assert_eq!(visible(k, &json!("hidden")), "•••");
    }
}

#[test]
fn protect_credentials_and_owner() {
    let data = json!({"owner":{(OWNER.split_once('.').unwrap().1):0}});
    let detail = json!(0);
    let owner = Edit {
        tab: 2,
        field: OWNER,
        data: &data,
        detail: &detail,
    };
    assert!(owner.prepare(owner.field, "0", None).is_err());
    assert!(owner.prepare("other", "1", None).is_err());
    assert_eq!(
        owner.prepare(owner.field, "42", None).unwrap().1["value"],
        42
    );
    let field = "providers.cloud.api_key";
    let detail = json!("masked");
    let editor = Edit {
        tab: 2,
        field,
        data: &Value::Null,
        detail: &detail,
    };
    assert!(editor.initial().is_empty());
    assert!(editor.prepare(field, "clear", None).is_err());
    assert!(editor.prepare(field, "${SECRET:key}", None).is_ok());
    let secrets = json!(["known"]);
    let create = Edit {
        tab: 1,
        field: "+",
        data: &secrets,
        detail: &Value::Null,
    };
    assert!(create.prepare("known", "replacement", None).is_err());
}
