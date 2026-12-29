use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::PathBuf,
    time::{Duration, Instant},
};

pub(super) use super::Reply;

pub(super) fn local(method: &str, params: Value) -> Reply {
    if method == "ui.read" {
        return phone_read(&params);
    }
    if matches!(method, "ui.mcp.lookup" | "ui.mcp.url") {
        return super::probe::limited(method, params);
    }
    if method == "ui.mcp.inspect" {
        return super::probe::inspect(&params);
    }
    if method == "ui.mcp.connect" {
        return super::probe::connect(params);
    }
    if method == "ui.deposit" {
        return super::deposit::run(&params);
    }
    if method == "ui.command" {
        return super::dispatch::run(params);
    }
    daemon(method, params).map_err(Failure::message)
}

#[derive(Debug, PartialEq)]
pub(super) enum Failure {
    DeclarationRejected,
    Other(&'static str),
}
impl Failure {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::DeclarationRejected => {
                "Déclaration refusée. Vérifie le nom, les champs et leur type."
            }
            Self::Other(message) => message,
        }
    }
}
pub(super) fn daemon(method: &str, params: Value) -> Result<Value, Failure> {
    let reply = exchange(method, params).map_err(Failure::Other)?;
    decode(method, reply)
}

fn exchange(method: &str, params: Value) -> Reply {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("Dossier personnel introuvable")?);
    let state = std::env::var_os("PENELOPE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("Library/Application Support/Penelope"))
        .join("state");
    let offline = "Moteur local indisponible. Vérifie que le daemon est démarré.";
    let owner = home.metadata().map_err(|_| offline)?.uid();
    for file in ["rpc.sock", "rpc.token"] {
        let info = fs::symlink_metadata(state.join(file)).map_err(|_| offline)?;
        if info.uid() != owner
            || info.mode() & 0o077 != 0
            || !(if file == "rpc.sock" {
                info.file_type().is_socket()
            } else {
                info.is_file()
            })
        {
            return Err("Accès refusé. Vérifie les permissions de la socket et du jeton.");
        }
    }
    let started = Instant::now();
    let socket = UnixStream::connect(state.join("rpc.sock")).map_err(|_| {
        log_fault(method, started, "connexion", offline);
        offline
    })?;
    let auth = fs::read_to_string(state.join("rpc.token")).map_err(|_| offline)?;
    if auth.trim().is_empty() {
        return Err(offline);
    }
    let packet = json!({"jsonrpc":"2.0","id":1,"auth":auth.trim(),"method":method,"params":params});
    send(socket, method, &packet, read_limit(method), started)
}

fn read_limit(method: &str) -> Duration {
    Duration::from_secs(match method {
        "mem.document" => 750,
        "doctor" => 60,
        _ => 30,
    })
}

const DEADLINE: &str = "Délai du diagnostic dépassé (60 s). Réessaie dans un instant.";
const DISCONNECTED: &str = "Connexion au moteur interrompue pendant le diagnostic.";
const INVALID: &str = "Réponse de diagnostic invalide.";

fn log_fault(method: &str, started: Instant, phase: &str, reason: &str) {
    if method == "doctor" {
        // Champs fermés uniquement. Ne jamais journaliser la réponse, même invalide.
        let _ = writeln!(
            std::io::stderr().lock(),
            "rpc doctor phase={phase} durée_ms={} erreur={reason}",
            started.elapsed().as_millis()
        );
    }
}

/// Une socket par appel. Sa fermeture à la sortie isole un nouvel essai
/// d'une éventuelle réponse tardive.
fn send(
    mut socket: UnixStream,
    method: &str,
    packet: &Value,
    limit: Duration,
    started: Instant,
) -> Reply {
    let fault = |phase, reason| {
        log_fault(method, started, phase, reason);
        if method == "doctor" {
            reason
        } else {
            super::phone::UNKNOWN
        }
    };
    let transport = |phase, error: std::io::Error| {
        let reason = match error.kind() {
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => DEADLINE,
            _ => DISCONNECTED,
        };
        fault(phase, reason)
    };
    let mut request = serde_json::to_vec(packet).map_err(|_| fault("encodage", INVALID))?;
    request.push(b'\n');
    socket
        .set_write_timeout(Some(limit))
        .and_then(|_| socket.write_all(&request))
        .map_err(|e| transport("écriture", e))?;

    // Même plafond de lecture que la CLI pour le diagnostic. Une réponse
    // fragmentée ne renouvelle pas le délai à chaque lecture.
    let deadline = Instant::now() + limit;
    let mut line = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let remaining = if method == "doctor" {
            deadline.saturating_duration_since(Instant::now())
        } else {
            limit
        };
        if remaining.is_zero() {
            return Err(fault("lecture", DEADLINE));
        }
        let count = socket
            .set_read_timeout(Some(remaining))
            .and_then(|_| socket.read(&mut buf))
            .map_err(|e| transport("lecture", e))?;
        if count == 0 {
            return Err(fault("lecture", DISCONNECTED));
        }
        let end = buf[..count].iter().position(|b| *b == b'\n');
        line.extend_from_slice(&buf[..end.unwrap_or(count)]);
        if line.len() > 8 * 1024 * 1024 {
            return Err(fault("taille", INVALID));
        }
        if end.is_some() {
            break;
        }
    }
    let reply: Value = serde_json::from_slice(&line).map_err(|_| fault("décodage", INVALID))?;
    if reply["id"] != 1
        || reply["jsonrpc"] != "2.0"
        || reply.get("result").is_some() == reply.get("error").is_some()
        || (method == "doctor" && reply.get("result").is_some_and(|v| !v.is_array()))
        || (reply.get("error").is_some()
            && (!reply["error"]["code"].is_number() || !reply["error"]["message"].is_string()))
    {
        return Err(fault("enveloppe", INVALID));
    }
    Ok(reply)
}

fn decode(method: &str, mut reply: Value) -> Result<Value, Failure> {
    // Les erreurs brutes peuvent reprendre une valeur saisie.
    if reply.get("result").is_none() {
        if !reply["error"]["code"].is_number() || !reply["error"]["message"].is_string() {
            return Err(Failure::Other(super::phone::UNKNOWN));
        }
        if reply["error"]["message"]
            .as_str()
            .is_some_and(|s| s.contains(&format!("{} est obligatoire", super::forms::OWNER)))
        {
            return Err(Failure::Other(penelope_commands::MISSING_OWNER));
        }
        return Err(Failure::Other(match method {
            "secret.set" => "Écriture refusée. Vérifie le nom et l’accès au trousseau.",
            "mcp.add" | "mcp.edit" => {
                return Err(Failure::DeclarationRejected);
            }
            "config.set" => "Paramètre refusé. Vérifie le chemin, la valeur et son type.",
            _ => "Action refusée par le moteur local.",
        }));
    }
    Ok(reply["result"].take())
}
pub async fn call(method: &'static str, params: Value) -> Reply {
    tokio::task::spawn_blocking(move || local(method, params))
        .await
        .map_err(|_| "Lecture interrompue")?
}
#[test]
#[ignore = "requiert le daemon local"]
fn read_live() {
    for m in super::READS {
        assert!(local(m, json!({})).is_ok(), "{}", m);
    }
    assert!(local("secret.backend", json!({})).unwrap()["backend"].is_string());
}

#[test]
#[ignore = "daemon jetable avec secrets sur fichier uniquement"]
fn disposable_settings() {
    assert_eq!(std::env::var("PENELOPE_SECRETS").as_deref(), Ok("file"));
    let dir = PathBuf::from(std::env::var_os("PENELOPE_HOME").unwrap());
    assert!(dir.join(".disposable-ui-test").is_file());
    assert_ne!(
        dir,
        PathBuf::from(std::env::var_os("HOME").unwrap())
            .join("Library/Application Support/Penelope")
    );
    assert!(local("secret.list", json!({})).unwrap() == json!([]));
    let query = json!({"name":"mcp.connected","input":""});
    let desktop = local("ui.read", query.clone()).unwrap();
    let phone = phone_request(json!({"method":"ui.read","params":query}));
    assert!(desktop.is_array());
    assert_eq!(phone["result"], desktop);
    assert!(
        local(
            "ui.read",
            json!({"name":"restart","input":"","confirmed":true})
        )
        .is_err()
    );
    local("model.set", json!({"target":"primary","model":"fast"})).unwrap();
    assert_eq!(
        local("model.list", json!({})).unwrap()["primary"]["label"],
        "fast"
    );
    local(
        "config.set",
        json!({"path":"models.routing.hybrid.cloud","value":"openrouter:test/test"}),
    )
    .unwrap();
    local(
        "config.set",
        json!({"path":"models.routing.hybrid.max_usd_per_million","value":2.0}),
    )
    .unwrap();
    local(
        "config.set",
        json!({"path":"models.routing.hybrid.mode","value":"balanced"}),
    )
    .unwrap();
    assert_eq!(
        local("config.get", json!({})).unwrap()["models"]["routing"]["hybrid"]["mode"],
        "balanced"
    );
    local(
        "config.set",
        json!({"path":"models.routing.hybrid.mode","value":"local_only"}),
    )
    .unwrap();
    assert_eq!(
        local(
            "ui.command",
            json!({"name":"tool","operation":"model.route_test","input":"bonjour"})
        )
        .unwrap()["reason"],
        "local_only"
    );
    let run = |method: &str, arg: &str| {
        local(
            "ui.command",
            json!({"name":"tool","operation":method,"input":arg,"confirmed":true}),
        )
        .unwrap_or_else(|e| panic!("{method} : {e}"))
    };
    for m in [
        "session.list",
        "wf.runs",
        "wf.worktrees",
        "schedule.list",
        "config.status",
        "jobs",
        "intent.list",
        "approvals",
        "policies",
        "audit.verify",
        "history.verify",
        "mem.candidates",
    ] {
        run(m, "");
    }
    let workflows = run("wf.list", "");
    if let Some(id) = workflows[0]["id"].as_str() {
        run("wf.show", id);
        assert!(run("wf.validate", id)["valid"].is_boolean());
        let schedule = run("schedule.add", &format!("08:15|{id}"));
        let key = schedule["id"].as_str().unwrap();
        for op in ["schedule.pause", "schedule.resume", "schedule.rm"] {
            run(op, key);
        }
    }
    let question = run("onboard.next", "");
    let q = &question["question"];
    assert!(q["n"].is_number());
    let step = local(
        "ui.command",
        json!({"name":"welcome_answer","rel":q["rel"],"n":q["n"],"input":""}),
    )
    .unwrap();
    assert_ne!(step["question"]["n"], q["n"]);
    let name = "ui-test-case";
    let p = json!({"name":name});
    local("secret.set", json!({"name":name,"value":"dummy"})).unwrap();
    assert!(
        local("secret.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .contains(&json!(name))
    );
    local("secret.rm", p.clone()).unwrap();
    local("mcp.add",json!({"config":{"name":name,"transport":"stdio","command":"/usr/bin/false","enabled":false}})).unwrap();
    local("mcp.edit", json!({"name":name,"patch":{"timeout":"37s"}})).unwrap();
    assert_eq!(
        local("mcp.show", p.clone()).unwrap()["config"]["timeout"],
        "37s"
    );
    local("mcp.rm", p).unwrap();
    local("ui.mcp.connect",json!({"config":{"name":name,"transport":"http","url":"http://127.0.0.1:1/mcp","enabled":false},"authorization":"Basic ZGVtbzpkZW1v"})).unwrap();
    let cfg = local("mcp.show", json!({"name":name})).unwrap();
    assert!(!cfg.to_string().contains("ZGVtbzpkZW1v"));
    assert!(
        local("secret.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str().unwrap().starts_with("mcp_"))
    );
    local("mcp.rm", json!({"name":name})).unwrap();
    local(
        "config.set",
        json!({"path":super::forms::OWNER,"value":12345}),
    )
    .unwrap();
    local(
        "config.set",
        json!({"path":"owner.timezone","value":"Asia/Bangkok"}),
    )
    .unwrap();
    assert_eq!(
        local("config.get", json!({})).unwrap()["owner"]["timezone"],
        "Asia/Bangkok"
    );
}

fn allowed(method: &str) -> bool {
    crate::device::Method::parse(method).is_some()
}
// Les champs masqués restent sur le Mac. Les références du trousseau sont
// réinjectées localement lors d’une modification partielle des en-têtes.
pub(super) fn mask(path: &str, v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (k, val) in map {
                mask(&format!("{path}.{k}"), val)
            }
        }
        Value::Array(values) => {
            for val in values {
                mask(path, val)
            }
        }
        _ if v.is_string() && super::forms::visible(path, v) == "•••" => *v = json!("•••"),
        _ => {}
    }
}
fn restore_maps(params: &mut Value, old: &Value) {
    for field in ["env", "headers"] {
        if let Some(map) = params["patch"]
            .get_mut(field)
            .and_then(Value::as_object_mut)
        {
            map.retain(|key, value| {
                if value == "•••" {
                    let Some(before) = old[field].get(key) else {
                        return false;
                    };
                    *value = before.clone();
                }
                true
            });
        }
    }
}
fn subset(value: &mut Value, fields: &[&str]) {
    if let Some(obj) = value.as_object_mut() {
        obj.retain(|key, _| fields.contains(&key.as_str()));
    }
}
// Reconstituer la requête pour ne jamais relayer de champs de contrôle du client.
fn phone_read(p: &Value) -> Reply {
    let name = p["name"].as_str().unwrap_or("");
    let arg = p["input"].as_str().ok_or("refused")?;
    if name == "mcp.connected" && arg.is_empty() {
        let data = local("mcp.list", json!({}))?;
        return Ok(json!(crate::actions::ready_servers(&data)?));
    }
    if !crate::actions::limited_read(name, arg) {
        return Err("refused");
    }
    let mut v = super::dispatch::run(json!({"name":name,"input":arg,"thread":p["thread"]}))?;
    match name {
        "status" => subset(
            &mut v,
            &[
                "version",
                "sessions_active",
                "runs_active",
                "approvals_pending",
                "turns_queued",
                "mcp_ready",
                "spent_today_usd",
            ],
        ),
        "context" => {
            subset(
                &mut v,
                &[
                    "window",
                    "window_known",
                    "window_source",
                    "last",
                    "compactions",
                    "totals",
                    "tiles",
                ],
            );
            subset(&mut v["last"], &["model", "prompt", "cached"]);
            subset(&mut v["totals"], &["calls"]);
            for tile in v["tiles"].as_array_mut().into_iter().flatten() {
                subset(tile, &["label", "tokens"])
            }
        }
        "usage" => {
            for row in v.as_array_mut().ok_or("refused")? {
                subset(row, &["calls", "tokens", "costUsd", "label"]);
                if !matches!(
                    arg,
                    "model"
                        | "models"
                        | "modèles"
                        | "modeles"
                        | "day"
                        | "jours"
                        | "role"
                        | "roles"
                        | "rôles"
                ) {
                    row["label"] = json!("Consommation")
                }
            }
        }
        "budget" => subset(&mut v, &["limit_usd", "spent_usd"]),
        "mode" => subset(&mut v, &["mode", "label"]),
        "quiet" => subset(&mut v, &["quiet_hours"]),
        _ => return Err("refused"),
    }
    Ok(v)
}
// Le client ne choisit ni la méthode du moteur ni une session locale.
// Le fil est résolu sur le Mac puis chaque demande est recoupée avec sa session.
fn phone_approval(p: &Value, deciding: bool) -> Value {
    let thread = p["thread"].as_str().unwrap_or_default();
    let id = p["id"].as_str().unwrap_or_default();
    let paired_list = !deciding && id.is_empty() && thread.is_empty() && p["scope"] == "paired";
    if (!paired_list && thread.is_empty())
        || ((deciding || !id.is_empty()) && !crate::approvals::valid(id))
    {
        return json!({"error":"refused"});
    }
    let mut params = json!({"name":"approvals","id":id,"thread":thread,"paired_list":paired_list});
    if deciding {
        if p["confirmed"] != true || !p["action"].is_string() {
            return json!({"error":"refused"});
        }
        params["name"] = json!("approval_decide");
        params["action"] = p["action"].clone();
        params["reason"] = p["reason"].clone();
        params["confirmed"] = json!(true);
    }
    match super::dispatch::run(params) {
        Ok(v) => json!({"result":v}),
        Err(super::dispatch::NO_SESSION) => json!({"error":"noSession"}),
        Err("Demande absente, expirée ou déjà traitée.") => json!({"error":"stale"}),
        Err(_) => json!({"error":"refused"}),
    }
}

fn phone_request(mut packet: Value) -> Value {
    if matches!(
        packet["method"].as_str(),
        Some("ui.approvals" | "ui.decide")
    ) {
        return phone_approval(&packet["params"], packet["method"] == "ui.decide");
    }
    if packet["method"] == "ui.command"
        && matches!(
            packet["params"]["name"].as_str(),
            Some("approvals" | "approval_decide")
        )
    {
        return json!({"error":"refused"});
    }
    if packet["method"] == "ui.deposit" {
        return match super::deposit::run(&packet["params"]) {
            Ok(v) => json!({"result":v}),
            Err(super::dispatch::NO_SESSION) => json!({"error":"noSession"}),
            Err(_) => json!({"error":"deposit"}),
        };
    }
    if packet["method"] == "ui.read" {
        return match local("ui.read", packet["params"].take()) {
            Ok(v) => json!({"result":v}),
            Err(super::dispatch::NO_SESSION) => json!({"error":"noSession"}),
            Err(_) => json!({"error":"refused"}),
        };
    }
    let method = packet["method"].take();
    let method = method.as_str().unwrap_or_default();
    if !allowed(method) || !packet["params"].is_object() {
        return json!({"error":"refused"});
    }
    let mut params = packet["params"].take();
    if method == "ui.command"
        && params["name"] == "tool"
        && crate::tools::desktop_only(params["operation"].as_str().unwrap_or_default())
    {
        return json!({"error":"refused"});
    }
    if method == "mcp.edit"
        && (params["patch"]["env"].is_object() || params["patch"]["headers"].is_object())
    {
        let Ok(current) = local("mcp.show", json!({"name":params["name"]})) else {
            return json!({"error":"refused"});
        };
        restore_maps(&mut params, &current["config"]);
    }
    match local(method, params) {
        Ok(mut data) => {
            match method {
                "mcp.show" => {
                    subset(&mut data, &["config", "tools"]);
                    mask("", &mut data["config"]);
                    for key in ["env", "headers"] {
                        if let Some(map) = data["config"][key].as_object_mut() {
                            for value in map.values_mut() {
                                *value = json!("•••");
                            }
                        }
                    }
                }
                "ui.mcp.inspect" | "ui.mcp.lookup" => subset(
                    &mut data,
                    &["host", "suggestion", "auth", "name", "protocol", "status"],
                ),
                "mcp.test" => subset(&mut data, &["ok", "tools", "ms", "auth_required"]),
                "mcp.list" => {
                    if let Some(list) = data["servers"].as_array_mut() {
                        for server in list {
                            subset(server, &["name", "state", "transport", "tools"]);
                        }
                    }
                    if let Some(list) = data["invalid"].as_array_mut() {
                        for file in list {
                            subset(file, &["file"]);
                        }
                    }
                }
                "config.get" => mask("", &mut data),
                "hooks.list" => {
                    subset(&mut data, &["hooks", "invalid"]);
                    if let Some(hooks) = data["hooks"].as_array_mut() {
                        for hook in hooks {
                            subset(hook, &["name"]);
                        }
                    }
                }
                "model.list" => subset(
                    &mut data,
                    &[
                        "profile",
                        "primary",
                        "roles",
                        "voice_roles",
                        "routing",
                        "aliases",
                    ],
                ),
                "status" => subset(
                    &mut data,
                    &[
                        "version",
                        "uptime_s",
                        "config_generation",
                        "sessions_active",
                        "runs_active",
                    ],
                ),
                "mcp.auth" => subset(&mut data, &["server", "url", "authorized"]),
                "ui.command" | "secret.backend" | "secret.list" | "skill.list" | "usage"
                | "vault.check" => {}
                _ => {
                    data =
                        json!({"warnings":data["warnings"].as_array().map(|w|vec![true;w.len()])})
                }
            }
            json!({"result":data})
        }
        Err(penelope_commands::MISSING_OWNER) => json!({"error":"owner"}),
        Err(super::dispatch::NO_SESSION) => json!({"error":"noSession"}),
        Err(_) => json!({"error":"refused"}),
    }
}
pub fn serve_phone() {
    let Ok(mut envelope) = serde_json::from_reader::<_, Value>(std::io::stdin().take(270000))
    else {
        return;
    };
    let reply = if crate::device::permitted(&envelope) {
        phone_request(envelope["packet"].take())
    } else {
        json!({"error":"denied"})
    };
    let _ = serde_json::to_writer(std::io::stdout(), &reply);
}
#[test]
fn no_general_rpc() {
    for method in [
        "backup",
        "shutdown",
        "skill.install",
        "config.set",
        "shell_exec",
    ] {
        assert_eq!(
            phone_request(
                json!({"method":"ui.command","params":{"name":"tool","operation":method}})
            )["error"],
            "refused"
        );
    }
    for m in [
        "chat.send",
        "secret.get",
        "backup",
        "shell_exec",
        "job.attach",
    ] {
        assert!(!allowed(m))
    }
}
#[test]
fn masked_maps() {
    let mut value = json!({"providers":{"local":{"api_key":"test"}},"channel":{"token":"test"}});
    mask("", &mut value);
    assert!(!value.to_string().contains("test"));
    let mut params = json!({"patch":{"env":{"OLD":"•••","NEW":"new"}}});
    restore_maps(&mut params, &json!({"env":{"OLD":"old"}}));
    assert_eq!(params["patch"]["env"], json!({"OLD":"old","NEW":"new"}));
}

#[test]
fn phone_approvals_require_a_bound_thread() {
    for packet in [
        json!({"method":"ui.approvals","params":{"id":""}}),
        json!({"method":"ui.decide","params":{"thread":"ui-main","id":"","confirmed":true}}),
        json!({"method":"ui.decide","params":{"thread":"ui-main","id":"a_01234567890123456789012345","action":"once"}}),
        json!({"method":"ui.command","params":{"name":"approval_decide"}}),
    ] {
        assert_eq!(phone_request(packet)["error"], "refused");
    }
    assert_eq!(
        phone_request(json!({"method":"ui.approvals","params":{"thread":"../config"}}))["error"],
        "noSession"
    );
}

#[test]
fn only_a_confirmed_daemon_rejection_allows_credential_cleanup() {
    assert_eq!(
        decode("mcp.add", json!({})),
        Err(Failure::Other(super::phone::UNKNOWN))
    );
    assert_eq!(
        decode("mcp.add", json!({"error":{"code":-1,"message":"refus"}})),
        Err(Failure::DeclarationRejected)
    );
    assert!(decode("mcp.add", json!({"result":{}})).is_ok());
}

#[test]
fn doctor_has_a_bounded_independent_exchange() {
    assert_eq!(read_limit("doctor"), Duration::from_secs(60));
    assert_eq!(read_limit("mem.document"), Duration::from_secs(750));
    assert_eq!(read_limit("status"), Duration::from_secs(30));
    // 10 ms pour une seconde. L'ancien daemon peut encore émettre sa réponse
    // alors que la seconde connexion a déjà donné un résultat valide.
    let exchange = |seconds: u64, reply: &'static [u8]| {
        let (client, mut host) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let mut request = [0; 3];
            host.read_exact(&mut request).unwrap();
            std::thread::sleep(Duration::from_millis(seconds * 10));
            let _ = host.write_all(reply);
        });
        let result = send(
            client,
            "doctor",
            &json!({}),
            read_limit("doctor") / 100,
            Instant::now(),
        );
        (server, result)
    };
    let valid = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":[]}\n";
    for seconds in [5, 35] {
        let (job, result) = exchange(seconds, valid);
        assert_eq!(result.unwrap()["result"], json!([]));
        job.join().unwrap();
    }
    let (late, failure) = exchange(65, valid);
    assert_eq!(failure, Err(DEADLINE));
    for (response, reason) in [
        (b"".as_slice(), DISCONNECTED),
        (b"{secret}\n", INVALID),
        (b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n", INVALID),
        (b"{\"jsonrpc\":\"2.0\",\"id\":1}\n", INVALID),
    ] {
        let (job, result) = exchange(0, response);
        assert_eq!(result, Err(reason));
        job.join().unwrap();
    }
    let (retry, result) = exchange(0, valid);
    assert_eq!(result.unwrap()["result"], json!([]));
    retry.join().unwrap();
    late.join().unwrap();
}
