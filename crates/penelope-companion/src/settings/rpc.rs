use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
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
    if method == "ui.inference" {
        let sid =
            super::dispatch::session_for(params["thread"].as_str().unwrap_or_default(), false)?;
        if params["preview"] == true {
            return daemon(
                "session.model",
                json!({"session":sid,"inference":"Quel modèle utilises-tu ?"}),
            )
            .map_err(Failure::message);
        }
        let id = params["id"]
            .as_str()
            .filter(|id| id.len() == 26 && id.bytes().all(|c| c.is_ascii_alphanumeric()))
            .ok_or("Accord absent")?;
        let verb = match params["approved"].as_bool() {
            Some(true) => "Autoriser",
            Some(false) => "Refuser",
            None => return Err("Choix absent"),
        };
        return daemon(
            "session.model",
            json!({"session":sid,"inference":format!("{verb} {id}")}),
        )
        .map_err(Failure::message);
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

const OFFLINE: &str = "Moteur local indisponible. Vérifie que le daemon est démarré.";
const REFUSED: &str = "Accès refusé. Vérifie les permissions de la socket et du jeton.";

fn exchange(method: &str, params: Value) -> Reply {
    let trace = Trace {
        method,
        started: Instant::now(),
        log: &|line| {
            let _ = writeln!(std::io::stderr().lock(), "{line}");
        },
    };
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| trace.fault("préparation", "Dossier personnel introuvable"))?;
    let state = std::env::var_os("PENELOPE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("Library/Application Support/Penelope"))
        .join("state");
    let (socket, auth) = home
        .metadata()
        .map_err(|_| ("préparation", OFFLINE))
        .and_then(|info| open(&state, info.uid()))
        .map_err(|(phase, reason)| trace.fault(phase, reason))?;
    let packet = json!({"jsonrpc":"2.0","id":1,"auth":auth.trim(),"method":method,"params":params});
    send(socket, &packet, read_limit(method), &trace)
}

/// Contrôle des accès, connexion et lecture du jeton. L'échec porte sa phase.
fn open(state: &Path, owner: u32) -> Result<(UnixStream, String), (&'static str, &'static str)> {
    for file in ["rpc.sock", "rpc.token"] {
        let info = fs::symlink_metadata(state.join(file)).map_err(|_| ("préparation", OFFLINE))?;
        if info.uid() != owner
            || info.mode() & 0o077 != 0
            || !(if file == "rpc.sock" {
                info.file_type().is_socket()
            } else {
                info.is_file()
            })
        {
            return Err(("accès", REFUSED));
        }
    }
    let socket = UnixStream::connect(state.join("rpc.sock")).map_err(|_| ("connexion", OFFLINE))?;
    let auth = fs::read_to_string(state.join("rpc.token")).map_err(|_| ("jeton", OFFLINE))?;
    if auth.trim().is_empty() {
        return Err(("jeton", OFFLINE));
    }
    Ok((socket, auth))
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

/// Durée et phase d'un diagnostic, en champs fermés. Ne jamais journaliser la réponse,
/// même invalide.
struct Trace<'a> {
    method: &'a str,
    started: Instant,
    log: &'a dyn Fn(&str),
}
impl Trace<'_> {
    fn note(&self, phase: &str, outcome: &str) {
        if self.method == "doctor" {
            (self.log)(&format!(
                "rpc doctor phase={phase} durée_ms={} {outcome}",
                self.started.elapsed().as_millis()
            ));
        }
    }
    fn fault(&self, phase: &str, reason: &'static str) -> &'static str {
        self.note(phase, &format!("erreur={reason}"));
        reason
    }
}

/// Lit une ligne. `read` reçoit le délai restant et `clock` le temps écoulé. Le délai
/// de `doctor` couvre toute la réponse, sans repartir à chaque fragment ni après un
/// signal reçu pendant la lecture.
fn receive(
    limit: Duration,
    whole: bool,
    clock: impl Fn() -> Duration,
    mut read: impl FnMut(Duration, &mut [u8]) -> std::io::Result<usize>,
) -> Result<Vec<u8>, (&'static str, &'static str)> {
    let mut line = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let remaining = if whole {
            limit.saturating_sub(clock())
        } else {
            limit
        };
        if remaining.is_zero() {
            return Err(("lecture", DEADLINE));
        }
        let count = match read(remaining, &mut buf) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            other => other.map_err(|e| ("lecture", transport(&e)))?,
        };
        // A socket may return data after its deadline when the caller was descheduled.
        if whole && clock() >= limit {
            return Err(("lecture", DEADLINE));
        }
        if count == 0 {
            return Err(("lecture", DISCONNECTED));
        }
        let end = buf[..count].iter().position(|b| *b == b'\n');
        line.extend_from_slice(&buf[..end.unwrap_or(count)]);
        if line.len() > 8 * 1024 * 1024 {
            return Err(("taille", INVALID));
        }
        if end.is_some() {
            return Ok(line);
        }
    }
}

fn transport(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => DEADLINE,
        _ => DISCONNECTED,
    }
}

/// Une socket par appel. Sa fermeture à la sortie isole un nouvel essai
/// d'une éventuelle réponse tardive.
fn send(mut socket: UnixStream, packet: &Value, limit: Duration, trace: &Trace) -> Reply {
    let doctor = trace.method == "doctor";
    let fault = |(phase, reason)| {
        trace.fault(phase, reason);
        if doctor {
            reason
        } else {
            super::phone::UNKNOWN
        }
    };
    let mut request = serde_json::to_vec(packet).map_err(|_| fault(("encodage", INVALID)))?;
    request.push(b'\n');
    socket
        .set_write_timeout(Some(limit))
        .and_then(|_| socket.write_all(&request))
        .map_err(|e| fault(("écriture", transport(&e))))?;

    // Même plafond de lecture que la CLI pour le diagnostic.
    let sent = Instant::now();
    let line = receive(
        limit,
        doctor,
        || sent.elapsed(),
        |remaining, buf| {
            socket.set_read_timeout(Some(remaining))?;
            socket.read(buf)
        },
    )
    .map_err(fault)?;
    let reply: Value = serde_json::from_slice(&line).map_err(|_| fault(("décodage", INVALID)))?;
    if reply["id"] != 1
        || reply["jsonrpc"] != "2.0"
        || reply.get("result").is_some() == reply.get("error").is_some()
        || (doctor && reply.get("result").is_some_and(|v| !valid_checks(v)))
        || (reply.get("error").is_some()
            && (!reply["error"]["code"]
                .as_i64()
                .is_some_and(|n| i32::try_from(n).is_ok())
                || !reply["error"]["message"].is_string()))
    {
        return Err(fault(("enveloppe", INVALID)));
    }
    trace.note(
        "terminée",
        if reply.get("error").is_some() {
            "issue=refus"
        } else {
            "issue=réponse"
        },
    );
    Ok(reply)
}

// Keep the host independent of the kernel while checking the DoctorCheck wire format.
fn valid_checks(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        items.iter().all(|item| {
            ["id", "label", "detail", "severity"]
                .iter()
                .all(|k| item[k].is_string())
                && item["ok"].is_boolean()
                && (item["fix"].is_null() || item["fix"].is_string())
        })
    })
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
    {
        let schedule = run("schedule.add", "notify|08:15|Rappel");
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
    let public_status = method == "ui.command" && params["name"] == "inference";
    match local(method, params) {
        Ok(mut data) => {
            if public_status && data["review"].is_object() {
                data["review"] = Value::Null;
                data["pending_review"] = json!(true);
            }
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
                    ],
                ),
                "mcp.auth" => subset(&mut data, &["server", "url", "authorized"]),
                "ui.inference" | "ui.command" | "secret.backend" | "secret.list" | "skill.list"
                | "usage" | "vault.check" => {}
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

#[cfg(test)]
mod tests;

/// Transport du journal local V2. Aucune résolution de la synchronisation V1.
pub fn surface_v2(input: &Value) -> Option<Value> {
    let root = PathBuf::from(std::env::var_os("PENELOPE_V2_HOME")?);
    let path = root.with_extension("surface");
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.file_type().is_socket()
        || meta.mode() & 0o077 != 0
        || meta.uid() != root.metadata().ok()?.uid()
        || fs::read(root.join(".penelope-v2")).ok()? != b"2\n"
    {
        return None;
    }
    let mut stream = UnixStream::connect(path).ok()?;
    let timeout = Some(Duration::from_secs(15));
    stream.set_read_timeout(timeout).ok()?;
    stream.set_write_timeout(timeout).ok()?;
    serde_json::to_writer(&mut stream, input).ok()?;
    stream.write_all(b"\n").ok()?;
    serde_json::from_reader(stream.take(8_388_608)).ok()
}
