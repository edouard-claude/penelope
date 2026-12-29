//! Réglages du compagnon. L'adaptateur injecté transporte les requêtes, le Mac
//! reste seul responsable de l'autorisation et des appels au daemon.
use serde_json::{Value, json};
#[cfg(all(feature = "host", unix))]
mod deposit;
#[cfg(all(feature = "host", unix))]
mod dispatch;
pub mod forms;
pub mod mcp;
pub mod models;
pub mod phone;
#[cfg(all(feature = "host", unix))]
mod probe;
#[cfg(all(feature = "host", unix))]
pub mod rpc;
#[cfg(all(feature = "host", unix))]
mod workflow;
use forms::{valid_name, visible};
pub type Reply = Result<Value, &'static str>;
pub type Packet = (&'static str, Value);
pub fn string(v: &Value) -> String {
    v.as_str().unwrap_or_default().into()
}
pub fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
const READS: [&str; 9] = [
    "mcp.list",
    "secret.list",
    "config.get",
    "model.list",
    "skill.list",
    "hooks.list",
    "vault.check",
    "usage",
    "status",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Show,
    Auth,
    Test,
    Restart,
    Enable,
    Disable,
    RemoveServer,
    RemoveSecret,
    Reload,
    Skills,
}
impl Action {
    pub fn packet(self, name: &str) -> Packet {
        use Action::*;
        let method = match self {
            Show => "mcp.show",
            Auth => "mcp.auth",
            Test => "mcp.test",
            Restart => "mcp.restart",
            Enable => "mcp.enable",
            Disable => "mcp.disable",
            RemoveServer => "mcp.rm",
            RemoveSecret => "secret.rm",
            Reload => "config.reload",
            Skills => return ("skill.reload", json!({})),
        };
        (method, json!({"name":name}))
    }
    pub fn confirmation(self) -> Option<&'static str> {
        use Action::*;
        Some(match self {
            Test => "Tester et éventuellement appeler un outil de",
            Restart => "Redémarrer",
            Enable => "Activer",
            Disable => "Désactiver",
            RemoveSecret => "Supprimer le secret",
            RemoveServer => "Supprimer le serveur",
            Reload => "Recharger la configuration depuis le disque",
            Show | Auth | Skills => return None,
        })
    }
}
pub enum Shortcut<'a> {
    Create,
    Action(Action, &'a str),
}
pub fn shortcut(tab: usize, args: &str) -> Option<Shortcut<'_>> {
    use Action::*;
    let parts = args.split_whitespace().collect::<Vec<_>>();
    let (action, name) = match (tab, parts.as_slice()) {
        (0, ["+"]) => return Some(Shortcut::Create),
        (0, [name]) => (Show, *name),
        (0, ["auth", name]) => (Auth, *name),
        (0, ["test", name]) => (Test, *name),
        (0, ["restart", name]) => (Restart, *name),
        (0, ["enable", name]) => (Enable, *name),
        (0, ["disable", name]) => (Disable, *name),
        (1, ["rm", name]) => (RemoveSecret, *name),
        _ => return None,
    };
    Some(Shortcut::Action(action, name))
}
pub enum Outcome {
    Data {
        data: Value,
        backend: Option<String>,
        warnings: Option<bool>,
    },
    Edit(String, Value),
    Tested {
        tools: Value,
        millis: Option<u64>,
    },
}
pub async fn execute(
    call: impl AsyncFn(&'static str, Value) -> Reply,
    tab: usize,
    request: Option<Packet>,
) -> Result<Outcome, &'static str> {
    let read = *READS.get(tab).ok_or("Rubrique inconnue.")?;
    let (action, params) = request.unwrap_or_else(|| (read, json!({})));
    let mut value = call(action, params).await?;
    let mut backend = None;
    let (mut data, warnings) = match action {
        method if method == read => {
            if read == "secret.list"
                && let Ok(info) = call("secret.backend", json!({})).await
            {
                backend = Some(string(&info["backend"]));
            }
            (value, None)
        }
        "mcp.show" => {
            if let Some(fields) = value.as_object_mut() {
                fields.remove("logs");
                if let Some(status) = fields.get_mut("status") {
                    mcp::present_status(status);
                }
            }
            return Ok(Outcome::Edit(string(&value["config"]["name"]), value));
        }
        "mcp.auth" if value["url"].is_string() => {
            return Ok(Outcome::Edit(string(&value["server"]), value));
        }
        "mcp.test" if value["ok"] == true => {
            return Ok(Outcome::Tested {
                tools: value["tools"].clone(),
                millis: value["ms"].as_u64(),
            });
        }
        "mcp.test" if value["auth_required"] == true => return Err("Autorisation requise"),
        "mcp.test" => return Err("Échec du test MCP. Vérifie le transport et les accès."),
        _ => {
            let warnings = value["warnings"].as_array().is_some_and(|x| !x.is_empty());
            (
                call(read, json!({})).await.unwrap_or_default(),
                Some(warnings),
            )
        }
    };
    if read == "mcp.list" && !data.is_null() {
        mcp::present_failures(&mut data);
    }
    if read == "model.list"
        && !data.is_null()
        && let Ok(config) = call("config.get", json!({})).await
    {
        models::enrich(&mut data, &config).await;
    }
    Ok(Outcome::Data {
        data,
        backend,
        warnings,
    })
}

#[test]
fn shortcuts_preserve_confirmation() {
    assert!(matches!(
        shortcut(0, "auth svc"),
        Some(Shortcut::Action(Action::Auth, "svc"))
    ));
    assert!(matches!(
        shortcut(1, "rm key"),
        Some(Shortcut::Action(Action::RemoveSecret, "key"))
    ));
    assert!(shortcut(0, "rm key").is_none());
    assert!(Action::RemoveSecret.confirmation().is_some());
    assert!(Action::Test.confirmation().is_some());
    assert!(Action::Show.confirmation().is_none());
}

#[cfg(all(test, feature = "host", unix))]
#[test]
fn mutation_is_never_retried_on_reload_error() {
    let events = std::cell::RefCell::new(Vec::new());
    let port = async |method: &'static str, _: Value| {
        events.borrow_mut().push(method);
        if method == "secret.rm" {
            Ok(json!({}))
        } else {
            Err("indisponible")
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let answer = runtime
        .block_on(execute(port, 1, Some(Action::RemoveSecret.packet("demo"))))
        .unwrap();
    assert!(matches!(
        answer,
        Outcome::Data {
            data: Value::Null,
            warnings: Some(false),
            ..
        }
    ));
    assert_eq!(*events.borrow(), ["secret.rm", "secret.list"]);
}
