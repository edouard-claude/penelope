//! Le pont du Mac enveloppe le paquet appairé avec les droits locaux de la
//! connexion. Les champs envoyés par le téléphone ne fixent jamais ces droits.
use serde_json::Value;

pub fn permitted(envelope: &Value) -> bool {
    let g = &envelope["grants"];
    let p = &envelope["packet"];
    let args = &p["params"];
    let Some(method) = p["method"].as_str() else {
        return false;
    };
    if !args.is_object() {
        return false;
    }
    match method {
        "ui.approvals" | "ui.decide" => g["decisions"] == true,
        "ui.deposit" => g["deposits"] == true,
        "ui.mcp.lookup" | "ui.mcp.url" => g["mcp"] == true,
        "ui.read" => (g["reads"] == true || g["settings"] == true) && readable(args),
        "ui.command" if matches!(args["name"].as_str(), Some("approvals" | "approval_decide")) => {
            false
        }
        "ui.command" | "ui.mcp.inspect" | "ui.mcp.connect" | "mcp.list" | "mcp.add"
        | "mcp.show" | "mcp.edit" | "mcp.rm" | "mcp.test" | "mcp.auth" | "mcp.enable"
        | "mcp.disable" | "mcp.restart" | "secret.backend" | "secret.list" | "secret.set"
        | "secret.rm" | "config.get" | "config.set" | "config.reload" | "model.list"
        | "model.set" | "skill.list" | "skill.reload" | "hooks.list" | "hooks.edit"
        | "vault.check" | "usage" | "status" => g["settings"] == true,
        _ => false,
    }
}
fn readable(v: &Value) -> bool {
    let arg = v["input"].as_str().unwrap_or_default();
    crate::actions::limited_read(v["name"].as_str().unwrap_or_default(), arg)
}
#[test]
fn grants_are_independent() {
    use serde_json::json;
    let mut e = json!({"grants":{"reads":true},"packet":{"method":"ui.read","params":{"name":"mode","input":"","grants":{"settings":true}}}});
    assert!(permitted(&e));
    e["packet"]["params"]["input"] = json!("auto");
    assert!(!permitted(&e));
    e["packet"]["method"] = json!("config.set");
    assert!(!permitted(&e));
    e["grants"] = json!({"settings":true});
    assert!(permitted(&e));
    for (m, k) in [
        ("ui.decide", "decisions"),
        ("ui.approvals", "decisions"),
        ("ui.mcp.url", "mcp"),
        ("ui.deposit", "deposits"),
    ] {
        e["packet"]["method"] = json!(m);
        e["grants"] = json!({"settings":true});
        assert!(!permitted(&e));
        e["grants"] = json!({k:true});
        assert!(permitted(&e));
        e["packet"]["method"] = json!("ui.command");
        assert!(!permitted(&e));
    }
}
