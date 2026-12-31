//! Le pont du Mac enveloppe le paquet appairé avec les droits locaux de la
//! connexion. Les champs envoyés par le téléphone ne fixent jamais ces droits.
use serde_json::Value;

/// Une seule table pour les droits sur le Mac et les demandes biométriques d’iOS.
macro_rules! methods {
    ($($variant:ident => ($name:literal,$grant:literal,$reason:literal)),+ $(,)?)=>{
        #[derive(Debug,Clone,Copy,PartialEq,Eq)]
        pub enum Method { $($variant),+ }
        impl Method {
            pub const ALL:&[Self]=&[$(Self::$variant),+];
            pub fn parse(method:&str)->Option<Self>{
                match method { $($name=>Some(Self::$variant),)+ _=>None }
            }
            pub fn wire(self)->&'static str { match self { $(Self::$variant=>$name),+ } }
            pub fn grant(self)->&'static str { match self { $(Self::$variant=>$grant),+ } }
            pub fn biometric_reason(self)->&'static str { match self { $(Self::$variant=>$reason),+ } }
            pub fn needs_biometry(self)->bool { !self.biometric_reason().is_empty() }
        }
    }
}
methods! {
    Approvals => ("ui.approvals","decisions","Consulter les demandes de ce fil sur le Mac"),
    Inference => ("ui.inference","decisions","Vérifier ou décider cet envoi au modèle distant"),
    Decide => ("ui.decide","decisions","Confirmer cette décision sur le Mac"),
    Deposit => ("ui.deposit","deposits","Joindre ce fichier sur ton Mac"),
    Lookup => ("ui.mcp.lookup","mcp","Analyser cette adresse MCP depuis le Mac"),
    AddUrl => ("ui.mcp.url","mcp","Ajouter ce serveur MCP HTTPS au Mac"),
    Read => ("ui.read","reads","Consulter Pénélope sur le Mac"),
    Command => ("ui.command","settings",""),
    Inspect => ("ui.mcp.inspect","settings",""),
    Connect => ("ui.mcp.connect","settings",""),
    McpList => ("mcp.list","settings",""),
    McpAdd => ("mcp.add","settings",""),
    McpShow => ("mcp.show","settings",""),
    McpEdit => ("mcp.edit","settings",""),
    McpRm => ("mcp.rm","settings",""),
    McpTest => ("mcp.test","settings",""),
    McpAuth => ("mcp.auth","settings",""),
    McpEnable => ("mcp.enable","settings",""),
    McpDisable => ("mcp.disable","settings",""),
    McpRestart => ("mcp.restart","settings",""),
    SecretBackend => ("secret.backend","settings",""),
    SecretList => ("secret.list","settings",""),
    SecretSet => ("secret.set","settings",""),
    SecretRm => ("secret.rm","settings",""),
    ConfigGet => ("config.get","settings",""),
    ConfigSet => ("config.set","settings",""),
    ConfigReload => ("config.reload","settings",""),
    ModelList => ("model.list","settings",""),
    ModelSet => ("model.set","settings",""),
    SkillList => ("skill.list","settings",""),
    SkillReload => ("skill.reload","settings",""),
    HooksList => ("hooks.list","settings",""),
    HooksEdit => ("hooks.edit","settings",""),
    VaultCheck => ("vault.check","settings",""),
    Usage => ("usage","settings",""),
    Status => ("status","settings",""),
}
pub fn permitted(envelope: &Value) -> bool {
    let g = &envelope["grants"];
    let p = &envelope["packet"];
    let args = &p["params"];
    let Some(method) = p["method"].as_str().and_then(Method::parse) else {
        return false;
    };
    if !args.is_object() {
        return false;
    }
    match method {
        Method::Read => (g[method.grant()] == true || g["settings"] == true) && readable(args),
        Method::Command
            if matches!(args["name"].as_str(), Some("approvals" | "approval_decide")) =>
        {
            false
        }
        _ => g[method.grant()] == true,
    }
}
#[test]
fn unique_method_contract() {
    for &m in Method::ALL {
        assert_eq!(Method::parse(m.wire()), Some(m));
        assert_eq!(m.needs_biometry(), m.grant() != "settings");
    }
    assert!(Method::parse("ui.unknown").is_none());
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
        ("ui.inference", "decisions"),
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
