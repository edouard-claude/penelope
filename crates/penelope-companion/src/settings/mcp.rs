use super::*;

#[derive(Clone, Default)]
pub struct ServerForm {
    pub auth: String,
    pub user: String,
    pub password: String,
    pub local: bool,
    pub endpoint: String,
    pub timeout: String,
    pub args: String,
    pub key: String,
    pub secret: String,
    pub disabled: bool,
}
impl ServerForm {
    pub fn from(v: &Value) -> Self {
        let local = v["transport"] == "stdio" || !string(&v["command"]).is_empty();
        let k = if local { "command" } else { "url" };
        let endpoint = if visible(k, &v[k]) == "•••" {
            String::new()
        } else {
            string(&v[k])
        };
        let timeout = if v["timeout"].is_string() {
            string(&v["timeout"])
        } else {
            "45s".into()
        };
        Self {
            local,
            endpoint,
            timeout,
            disabled: v["enabled"] == false,
            ..Default::default()
        }
    }
    pub fn payload(&self, name: &str, old: &Value) -> Result<Value, &'static str> {
        let adding = old.is_null();
        let mut patch = json!({});
        let key = if self.local { "command" } else { "url" };
        if !self.endpoint.trim().is_empty() {
            if !self.local
                && (!self.endpoint.starts_with("https://") && !self.endpoint.starts_with("http://")
                    || self.endpoint.contains('@'))
            {
                return Err("Indique une URL HTTP ou HTTPS sans identifiants.");
            }
            patch[key] = json!(self.endpoint.trim());
        } else if adding {
            return Err("Indique une adresse ou une commande.");
        }
        patch["timeout"] = json!(self.timeout.trim());
        patch["enabled"] = json!(!self.disabled);
        if self.local && !self.args.is_empty() {
            patch["args"] = json!(self.args.lines().collect::<Vec<_>>());
        }
        if !self.secret.is_empty() || !self.key.is_empty() {
            if self.key.trim().is_empty() || !valid_name(&self.secret) {
                return Err("Précise le champ et le nom du secret.");
            }
            let k = if self.local { "env" } else { "headers" };
            let mut map = old[k].as_object().cloned().unwrap_or_default();
            map.insert(
                self.key.trim().to_owned(),
                json!(format!("${{SECRET:{}}}", self.secret)),
            );
            patch[k] = Value::Object(map);
        }
        if adding {
            patch["name"] = json!(name);
            patch["transport"] = json!(if self.local { "stdio" } else { "http" });
            let mut packet = json!({"config":patch});
            if !self.local && matches!(self.auth.as_str(), "basic" | "bearer") {
                use base64::Engine;
                if self.password.trim().is_empty() || self.password.contains(['\r', '\n']) {
                    return Err("Saisis le secret.");
                }
                let value = if self.auth == "basic" {
                    if self.user.is_empty() || self.user.contains(':') {
                        return Err("Indique un identifiant sans deux-points.");
                    }
                    format!(
                        "Basic {}",
                        base64::engine::general_purpose::STANDARD
                            .encode(format!("{}:{}", self.user, self.password))
                    )
                } else {
                    format!("Bearer {}", self.password.trim())
                };
                packet["authorization"] = json!(value);
            }
            Ok(packet)
        } else {
            patch.as_object_mut().unwrap().retain(|k, v| old[k] != *v);
            if patch == json!({}) {
                return Err("Aucune modification.");
            }
            Ok(json!({"name":name,"patch":patch}))
        }
    }
}

#[test]
fn patch_preserves_unedited_fields() {
    let old = json!({"timeout":"20s","enabled":true,"command":"hello","args":["x"],"env":{"OLD":"retained"}});
    let mut f = ServerForm::from(&old);
    assert!(f.payload("demo", &old).is_err());
    f.secret = "repo.token".into();
    f.key = "API".into();
    assert_eq!(
        f.payload("demo", &old).unwrap()["patch"],
        json!({"env":{"OLD":"retained","API":"${SECRET:repo.token}"}})
    );
}

impl ServerForm {
    pub fn select_auth(&mut self, auth: &str) {
        self.auth = auth.into();
        self.password.clear();
        self.user.clear();
        self.key.clear();
        self.secret.clear();
    }
    pub fn set_endpoint(&mut self, url: String, adding: bool) {
        self.endpoint = url;
        if adding && !self.local {
            self.select_auth("");
        }
    }
    pub fn suggest(&mut self, report: &Value, name: &mut String) {
        if name.is_empty() {
            *name = string(&report["suggestion"]);
        }
        if let Some([scheme]) = report["auth"].as_array().map(Vec::as_slice)
            && self.auth.is_empty()
        {
            self.auth = string(scheme);
        }
    }
    pub fn quick(&self, name: &str) -> Result<Packet, &'static str> {
        let key = name.trim();
        if !valid_name(key) || key.contains('.') {
            return Err("Choisis un nom sans espace ni point.");
        }
        if self.local || !matches!(self.auth.as_str(), "" | "basic" | "bearer") {
            return Err("Connexion HTTP requise.");
        }
        let data = self.payload(key, &Value::Null)?;
        Ok((
            "ui.mcp.url",
            json!({"name":key,"url":data["config"]["url"],"authorization":data["authorization"]}),
        ))
    }
}
pub fn inspect(limited: bool, url: &str) -> Packet {
    (
        if limited {
            "ui.mcp.lookup"
        } else {
            "ui.mcp.inspect"
        },
        json!({"url":url}),
    )
}
pub fn auth_methods(limited: bool) -> impl Iterator<Item = (&'static str, &'static str)> {
    [
        ("", "Aucune"),
        ("basic", "Basic"),
        ("bearer", "Bearer"),
        ("header", "En-tête"),
        ("oauth", "OAuth"),
    ]
    .into_iter()
    .filter(move |(id, _)| !limited || !matches!(*id, "header" | "oauth"))
}
#[test]
fn quick_drops_credentials_when_changing_hosts() {
    let mut form = ServerForm::from(&Value::Null);
    form.set_endpoint("https://one.example".into(), true);
    form.select_auth("basic");
    form.user = "demo".into();
    form.password = "fake".into();
    assert!(form.quick("demo").unwrap().1["authorization"].is_string());
    form.set_endpoint("https://two.example".into(), true);
    assert!(form.quick("demo").unwrap().1["authorization"].is_null());
    assert!(form.password.is_empty() && form.user.is_empty());
    form.local = true;
    assert!(form.quick("demo").is_err());
}

/// Seuls un code numérique et une catégorie fermée passent du diagnostic stdio à
/// l'interface. Un ancien Core peut encore joindre des lignes de stderr au message.
fn exit_diagnostic(server: &Value) -> Option<String> {
    if server["transport"] != "stdio" {
        return None;
    }
    let raw = server["last_error"].as_str()?;
    let detail = raw.strip_prefix("transport : le serveur s'est arrêté : sorti avec le code ")?;
    let (code, _) = detail.split_once(" après ")?;
    let code = code.parse::<u8>().ok()?;
    let reason = if detail.contains("variable d’environnement manquante") {
        "variable d’environnement manquante"
    } else if detail.contains("accès refusé") {
        "accès refusé"
    } else {
        "vérifier le journal local"
    };
    Some(format!("code {code}, {reason}"))
}

/// Les lignes de l'Atelier affichent `state`. Conserver l'état du protocole à part
/// lorsqu'on lui substitue un libellé de présentation.
pub(super) fn present_failures(data: &mut Value) {
    if let Some(servers) = data.get_mut("servers").and_then(Value::as_array_mut) {
        for server in servers {
            present_status(server);
        }
    }
}

pub(super) fn present_status(server: &mut Value) {
    let diagnostic = exit_diagnostic(server);
    let Some(fields) = server.as_object_mut() else {
        return;
    };
    fields.remove("last_error");
    // Sans outil découvert, aucun appel ne peut relancer le serveur (#549). La liste
    // compte les outils dans `tools`, la fiche dans `tool_count`.
    let unknown_tools = ["tools", "tool_count"].iter().any(|k| server[*k] == 0);
    let state = match server["state"].as_str() {
        Some("on_demand") if unknown_tools => {
            "Aucun outil découvert, corrige puis choisis Redémarrer"
        }
        Some("on_demand") => "Reprise à la demande",
        Some("retry_scheduled") => "Reprise programmée",
        Some("failed") => "Échec définitif",
        _ => return,
    };
    server["status_code"] = server["state"].take();
    server["state"] = match diagnostic {
        Some(message) => json!(format!("{state} · {message}")),
        None => json!(state),
    };
}

#[test]
fn the_atelier_displays_only_exit_code_and_category() {
    let mut list = json!({"servers":[
        {"state":"on_demand","transport":"stdio","last_error":"transport : le serveur s'est arrêté : sorti avec le code 1 après 32 ms, variable d’environnement manquante ; stderr : Bearer secret"},
        {"state":"retry_scheduled","transport":"stdio","last_error":"stderr : Bearer secret"},
        {"state":"failed","transport":"stdio","last_error":"transport : le serveur s'est arrêté : sorti avec le code 7 après 32 ms, secret"},
        {"state":"ready","transport":"stdio"}
    ]});
    present_failures(&mut list);
    let rows = &list["servers"];
    assert_eq!(
        rows[0]["state"],
        "Reprise à la demande · code 1, variable d’environnement manquante"
    );
    assert_eq!(rows[0]["status_code"], "on_demand");
    assert_eq!(rows[1]["state"], "Reprise programmée");
    assert_eq!(
        rows[2]["state"],
        "Échec définitif · code 7, vérifier le journal local"
    );
    assert_eq!(rows[3]["state"], "ready");
    assert!(!list.to_string().contains("secret"));
}

#[test]
fn a_server_without_tools_asks_for_a_manual_restart() {
    let label = |mut server: Value| {
        present_status(&mut server);
        assert_eq!(server["status_code"], "on_demand");
        string(&server["state"])
    };
    let error =
        "transport : le serveur s'est arrêté : sorti avec le code 1 après 32 ms, accès refusé";
    assert_eq!(
        label(json!({"state":"on_demand","transport":"stdio","tools":0,"last_error":error})),
        "Aucun outil découvert, corrige puis choisis Redémarrer · code 1, accès refusé"
    );
    // La fiche porte le même compte sous un autre nom.
    assert_eq!(
        label(json!({"state":"on_demand","tool_count":0})),
        "Aucun outil découvert, corrige puis choisis Redémarrer"
    );
    for known in [json!({"tools":2}), json!({"tool_count":2}), json!({})] {
        let mut server = known;
        server["state"] = json!("on_demand");
        assert_eq!(label(server), "Reprise à la demande");
    }
}
