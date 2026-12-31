use super::rpc::{Reply, local};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

fn session(thread: &str) -> Result<String, &'static str> {
    session_for(thread, false)
}
pub(super) fn companion_dir() -> Result<PathBuf, &'static str> {
    let dir = if let Some(home) = std::env::var_os("PENELOPE_HOME") {
        PathBuf::from(home).join("companion")
    } else {
        PathBuf::from(std::env::var_os("HOME").ok_or("Dossier personnel introuvable.")?)
            .join("Library/Application Support/PenelopeSync")
    };
    Ok(dir)
}
fn bind_thread(thread: &str, id: &str) -> Result<(), &'static str> {
    let dir = companion_dir()?;
    let bad = "Impossible de relier le fil à la session.";
    let tmp = dir.join(uuid::Uuid::new_v4().to_string());
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|_| bad)?;
    let saved = file
        .write_all(id.as_bytes())
        .and_then(|_| fs::hard_link(&tmp, dir.join(thread)));
    let _ = fs::remove_file(tmp);
    saved.map_err(|_| bad)
}
fn linked_thread(id: &str) -> Reply {
    let missing = "Aucun fil partagé associé à cet identifiant.";
    if !id.starts_with("s_") || id.len() < 6 {
        return Err(missing);
    }
    let mut matched = None;
    for f in fs::read_dir(companion_dir()?)
        .map_err(|_| missing)?
        .flatten()
    {
        let Some(key) = f.file_name().to_str().map(String::from) else {
            continue;
        };
        if !key.starts_with("ui-") {
            continue;
        }
        if let Ok(sid) = session(&key)
            && sid.starts_with(id)
        {
            if matched.is_some() {
                return Err("Identifiant ambigu. Saisis davantage de caractères.");
            }
            matched = Some((key, sid));
        }
    }
    let (key, sid) = matched.ok_or(missing)?;
    let list = local("session.list", json!({}))?;
    let row = list
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"] == sid))
        .ok_or(missing)?;
    Ok(json!({"thread":key,"title":row["title"]}))
}
pub(super) const NO_SESSION: &str = "Ce fil n’a pas encore de session sur le Mac.";
pub(super) fn session_for(thread: &str, create: bool) -> Result<String, &'static str> {
    let absent = NO_SESSION;
    if thread != "ui-main"
        && !thread
            .strip_prefix("ui-")
            .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok())
    {
        return Err(absent);
    }
    let dir = companion_dir()?;
    let path = dir.join(thread);
    if create && !path.try_exists().map_err(|_| absent)? {
        fs::create_dir_all(&dir).map_err(|_| absent)?;
        let new = local("session.new", json!({"title":thread}))?;
        if let Err(e) = bind_thread(thread, new["id"].as_str().ok_or(absent)?)
            && !path.exists()
        {
            return Err(e);
        }
    }
    bound_session(&path)
}

pub(super) fn bound_session(path: &std::path::Path) -> Result<String, &'static str> {
    let absent = NO_SESSION;
    if !fs::symlink_metadata(path).is_ok_and(|f| f.is_file() && f.len() <= 128) {
        return Err(absent);
    }
    let id = fs::read_to_string(path).map_err(|_| absent)?;
    if !id.starts_with("s_") || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(absent);
    }
    Ok(id)
}
fn usage(
    name: &str,
    arg: &str,
    sid: impl FnOnce() -> Result<String, &'static str>,
) -> Result<(&'static str, Value), &'static str> {
    let bad = "Paramètre absent ou invalide.";
    Ok(match name {
        "usage" | "budget"
            if name == "usage"
                || (!matches!(arg, "" | "session" | "off")
                    && !arg.starts_with("session ")
                    && arg.replace(',', ".").parse::<f64>().is_err()) =>
        {
            let by = match arg {
                "" | "sessions" => "session",
                "requêtes" | "requetes" | "tours" | "turns" => "turn",
                "modèles" | "modeles" | "models" => "model",
                "jours" => "day",
                "rôles" | "roles" => "role",
                other => other,
            };
            let mut data = json!({"by":by,"limit":10});
            if by == "turn" {
                data["session"] = json!(sid()?);
            }
            ("usage", data)
        }
        "budget" => {
            let arg = if arg == "session" {
                ""
            } else {
                arg.strip_prefix("session ").unwrap_or(arg).trim()
            };
            let mut data = json!({"session":sid()?});
            if !arg.is_empty() {
                data["usd"] = if matches!(arg, "off" | "défaut" | "defaut" | "0") {
                    json!(0)
                } else {
                    json!(
                        arg.replace(',', ".")
                            .parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite() && *v > 0.)
                            .ok_or(bad)?
                    )
                };
            }
            ("session.budget", data)
        }
        _ => return Err(bad),
    })
}
fn forget_session(p: &Value, arg: &str) -> Reply {
    let bad = "Paramètre absent ou invalide.";

    let id = p["session"].as_str().unwrap_or_default();
    let sessions = local("session.list", json!({}))?;
    let rows = sessions.as_array().ok_or(bad)?;
    if id.is_empty() {
        return Ok(json!(
            rows.iter()
                .filter(|v| arg.is_empty()
                    || v["id"].as_str().is_some_and(|id| id.starts_with(arg))
                    || v["title"].as_str().is_some_and(|s| s.contains(arg)))
                .map(|v| json!({"id":v["id"],"title":v["title"]}))
                .collect::<Vec<_>>()
        ));
    }
    if p["confirmed"] != true || !rows.iter().any(|v| v["id"] == id) {
        return Err(bad);
    }
    local("mem.forget_session", json!({"session":id,"confirmed":true}))
}
fn prompt(arg: &str) -> Reply {
    let bad = "Paramètre absent ou invalide.";

    let mut words = arg.split_whitespace();
    let (method, params) = match (words.next(), words.next()) {
        (None, _) => return Ok(local("mcp.list", json!({}))?["servers"].take()),
        (Some(server), None) => ("mcp.prompts", json!({"name":server})),
        (Some(server), Some(prompt)) => {
            let mut args = json!({});
            for pair in words {
                let (k, v) = pair.split_once('=').ok_or(bad)?;
                args[k] = json!(v)
            }
            (
                "mcp.prompt",
                json!({"name":server,"prompt":prompt,"args":args}),
            )
        }
    };
    local(method, params)
}
fn welcome(p: &Value, name: &str, arg: &str) -> Reply {
    let bad = "Paramètre absent ou invalide.";

    let rel = p["rel"]
        .as_str()
        .filter(|r| {
            r.starts_with("accueil/accueil-")
                && r.ends_with(".md")
                && !r.contains("..")
                && r.matches('/').count() == 1
        })
        .ok_or(bad)?;
    let now = local("onboard.next", json!({}))?;
    let (method, params) = if name == "welcome_save" && now["done"] == true && now["rel"] == rel {
        ("onboard.write", json!({"rel":rel}))
    } else if name == "welcome_answer"
        && now["question"]["rel"] == rel
        && now["question"]["n"] == p["n"]
    {
        ("onboard.answer", json!({"rel":rel,"n":p["n"],"answer":arg}))
    } else {
        return Err(bad);
    };
    let result = local(method, params)?;
    if method == "onboard.answer" {
        return local("onboard.next", json!({}));
    }
    Ok(result)
}

#[derive(serde::Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Command {
    Note,
    Status,
    Retiens,
    Mien,
    Forget,
    P,
    WelcomeAnswer,
    WelcomeSave,
    Tool,
    Title,
    Close,
    Purge,
    Switch,
    Fork,
    Rewind,
    Compact,
    Export,
    Stop,
    Projet,
    Mode,
    Usage,
    Budget,
    Context,
    Mission,
    Recall,
    Appris,
    Pratique,
    Oublie,
    Dream,
    Accueil,
    Audit,
    Intentions,
    Policies,
    Quiet,
    Doctor,
    Restart,
    Upgrade,
    Mcp,
    Logs,
    Skill,
    Approvals,
    ApprovalDecide,
}

pub fn run(p: Value) -> Reply {
    let bad = "Paramètre absent ou invalide.";
    let name = p["name"].as_str().ok_or(bad)?;
    if name == "inference" {
        let text = p["input"].as_str().ok_or(bad)?.trim();
        if text == "catalog" {
            return local("session.model", json!({"catalog":true}));
        }
        if text.starts_with("Autoriser ") || text.starts_with("Refuser ") {
            return Err(bad);
        }
        let id = session_for(p["thread"].as_str().ok_or(bad)?, true)?;
        return local("session.model", json!({"session":id,"inference":text}));
    }
    let command: Command = serde_json::from_value(p["name"].clone()).map_err(|_| bad)?;
    let arg = p["input"].as_str().unwrap_or_default().trim();
    let sid = || {
        session_for(
            p["thread"].as_str().unwrap_or_default(),
            matches!(name, "retiens" | "mien" | "title" | "note")
                || (p["confirmed"] == true
                    && crate::actions::requires_confirmation(name, arg)
                    && matches!(name, "mode" | "projet" | "budget" | "mission")
                    && arg != "stop"),
        )
    };
    if (crate::actions::requires_confirmation(name, arg) || crate::tools::confirmation_required(&p))
        && p["confirmed"] != true
    {
        return Err("Confirmation requise.");
    }
    if p.get("input").is_some_and(|a| !a.is_string())
        || p.get("thread")
            .is_some_and(|a| !a.is_string() && !a.is_null())
        || p.get("confirmed").is_some_and(|a| !a.is_boolean())
    {
        return Err(bad);
    }
    if arg.len() > 4096 {
        return Err(bad);
    }
    let (method, params) = match command {
        Command::Note if !arg.is_empty() => ("mem.note", json!({"text":arg,"session":sid()?})),
        Command::Status => ("status", json!({})),
        Command::Retiens if p["confirmed"] == true && !arg.is_empty() => {
            ("mem.remember", json!({"session":sid()?,"text":arg}))
        }
        Command::Mien if p["confirmed"] == true => (
            "mem.document",
            json!({"session":sid()?,"name":p["filename"],"data":p["data"],"owner":true}),
        ),
        Command::Forget => return forget_session(&p, arg),
        Command::P => return prompt(arg),
        Command::WelcomeAnswer | Command::WelcomeSave => return welcome(&p, name, arg),
        Command::Tool if p["operation"] == "approvals" => {
            return approval(&json!({"name":"approvals"}));
        }
        Command::Tool => crate::tools::prepare(p["operation"].as_str().ok_or(bad)?, arg, sid)?,
        Command::Title if crate::actions::valid_title(arg) => {
            ("session.title", json!({"session":sid()?,"title":arg}))
        }
        Command::Close | Command::Purge => {
            let id = sid()?;
            if name == "purge" && p["proof"] != "PURGER" {
                return Err(bad);
            }
            if !arg.is_empty() && arg != "PURGER" && arg != id {
                return Err("Choisis d’abord le fil correspondant à cet identifiant.");
            }
            (
                if name == "close" {
                    "session.close"
                } else {
                    "session.purge"
                },
                json!({"session":id}),
            )
        }
        Command::Switch => return linked_thread(arg),
        Command::Fork => {
            let mut data = json!({"session":sid()?});
            if !arg.is_empty() {
                data["title"] = json!(arg)
            }
            let result = local("session.fork", data)?;
            let thread = crate::live::id();
            bind_thread(&thread, result["session"].as_str().ok_or(bad)?)?;
            return Ok(json!({"thread":thread,"title":if arg.is_empty(){"Copie du fil"}else{arg}}));
        }
        Command::Rewind => (
            "session.rewind",
            json!({"session":sid()?,"turns":arg.parse::<u32>().ok().filter(|n|*n>0).ok_or(bad)?}),
        ),
        Command::Compact => ("session.compact", json!({"session":sid()?})),
        Command::Export => ("session.export", json!({"session":sid()?})),
        Command::Stop => ("chat.stop", json!({"session":sid()?})),
        Command::Projet => (
            "session.project",
            json!({"session":sid()?,"project":if arg.is_empty(){":liste"}else{arg}}),
        ),
        Command::Mode => ("session.mode", json!({"session":sid()?,"mode":arg})),
        Command::Usage | Command::Budget => usage(name, arg, sid)?,
        Command::Context => ("context", json!({"session":sid()?})),
        Command::Mission => match arg {
            "" | "status" => ("mission.status", json!({"session":sid()?})),
            "stop" => {
                let id = p["mission_id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or(bad)?;
                ("mission.stop", json!({"session":sid()?,"mission_id":id}))
            }
            _ => {
                let (goal, check) = arg.split_once(" --check ").ok_or(bad)?;
                (
                    "mission.start",
                    json!({"session":sid()?,"goal":goal,"check":check}),
                )
            }
        },
        Command::Recall if !arg.is_empty() => ("mem.search", json!({"query":arg})),
        Command::Appris => (
            "mem.learned",
            json!({"days":if arg.is_empty(){7}else{arg.parse::<u32>().ok().filter(|n|*n>0).ok_or(bad)?}}),
        ),
        Command::Pratique if !arg.is_empty() => ("mem.show", json!({"uid":arg})),
        Command::Oublie if !arg.is_empty() => {
            let rows = local("mem.search", json!({"query":arg}))?;
            let Some(uid) = p["session"].as_str().filter(|s| !s.is_empty()) else {
                return Ok(rows);
            };
            if p["confirmed"] != true
                || !rows
                    .as_array()
                    .is_some_and(|items| items.iter().any(|i| i["uid"] == uid))
            {
                return Err(bad);
            }
            ("mem.forget", json!({"uid":uid}))
        }
        Command::Dream => ("mem.dream", json!({"dry_run":false})),
        Command::Accueil => ("onboard.next", json!({"part":arg})),
        Command::Audit => ("mem.audit", json!({})),
        Command::Intentions => ("intent.list", json!({})),
        Command::Policies => ("policies", json!({})),
        Command::Quiet if arg.is_empty() => ("quiet", json!({})),
        Command::Quiet => (
            "quiet",
            json!({"range":if matches!(arg,"off"|"non"|"aucune"){""}else{arg}}),
        ),
        Command::Doctor => ("doctor", json!({})),
        Command::Restart => ("restart", json!({"by":"cli","why":"Interface Pénélope"})),
        Command::Upgrade => (
            "upgrade",
            match arg {
                "install" => json!({}),
                "rollback" => json!({"rollback":true}),
                "" | "check" => json!({"check":true}),
                _ => return Err(bad),
            },
        ),
        Command::Mcp if arg.starts_with("logs ") => {
            ("mcp.logs", json!({"name":arg[5..].trim(),"lines":30}))
        }
        Command::Logs if !arg.is_empty() => (
            "mcp.logs",
            json!({"name":arg.trim_start_matches("mcp "),"lines":30}),
        ),
        Command::Skill if !arg.is_empty() && !arg.starts_with("rollback ") => {
            ("skill.show", json!({"name":arg}))
        }
        Command::Skill if arg.starts_with("rollback ") => (
            "skill.rollback",
            json!({"name":arg.trim_start_matches("rollback ")}),
        ),
        Command::Approvals | Command::ApprovalDecide => return approval(&p),
        _ => return Err(bad),
    };
    let mut result = local(method, params)?;
    if name == "mission" && result.is_object() {
        result["thread"] = p["thread"].clone();
    }
    if method == "hooks.show" {
        result = result["hook"].take();
    }
    if name == "tool"
        || matches!(
            method,
            "status" | "skill.show" | "doctor" | "mcp.logs" | "session.export"
        )
    {
        super::rpc::mask("", &mut result);
    }
    Ok(result)
}

// Une réponse de chat est une indication, jamais une autorisation.
fn approval(p: &Value) -> Reply {
    let invalid = "Demande absente, expirée ou déjà traitée.";
    let id = p["id"].as_str().unwrap_or_default();
    let thread = p["thread"].as_str().unwrap_or_default();
    let sid = if !thread.is_empty() {
        Some(session(thread)?)
    } else {
        None
    };
    let deciding = p["name"] == "approval_decide";
    if (!id.is_empty() && !crate::approvals::valid(id)) || (id.is_empty() && deciding) {
        return Err(invalid);
    }
    let mut query = json!({"cards":true});
    if !id.is_empty() {
        query["id"] = json!(id)
    }
    let mut links = std::collections::HashMap::new();
    let paired = p["paired_list"] == true;
    if paired {
        for file in fs::read_dir(companion_dir()?)
            .map_err(|_| invalid)?
            .flatten()
        {
            let key = file.file_name().to_string_lossy().into_owned();
            if let Ok(sid) = session(&key) {
                links.insert(sid, key);
            }
        }
    }
    let answer = local("approvals", query)?;
    let list = answer
        .get("cards")
        .ok_or("Mets à jour le moteur du Mac pour gérer les approbations.")?;
    let mut cards = Vec::new();
    for a in list.as_array().ok_or(invalid)? {
        if a["state"] != "pending"
            || a["subject"] == "workflow_start"
            || a["kind"] == "workflow_gate"
            || (!id.is_empty() && a["id"] != id)
            || sid.as_ref().is_some_and(|s| a["session_id"] != s.as_str())
        {
            continue;
        }
        let linked = a["session_id"].as_str().and_then(|s| links.get(s));
        if paired && linked.is_none() {
            continue;
        }
        let payload = &a["payload"];
        let actions = a["actions"].clone();
        if deciding {
            let action = p["action"].as_str().ok_or(invalid)?;
            if !actions
                .as_array()
                .is_some_and(|items| items.iter().any(|k| k == action))
                || p["confirmed"] != true
            {
                return Err(invalid);
            }
            let reason = p["reason"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 1024);
            let saved = local(
                "approval.decide",
                json!({"id":id,"action":action,"confirmed":true,"reason":reason}),
            )?;
            return Ok(json!({"state":saved["state"],"rule":saved["rule_created"].is_string()}));
        }
        let mut info = json!({});
        for k in [
            "arguments",
            "why",
            "reason",
            "proposed",
            "existing",
            "quand",
            "scope",
            "limit",
            "spent",
            "message",
            "summary",
            "description",
            "question",
            "plan",
            "title",
            "text",
            "changes",
            "diff",
            "proposal",
            "details",
            "prompt",
            "command",
            "tool",
            "input",
            "name",
            "server",
            "instructions",
            "path",
            "value",
            "items",
            "request",
            "attempts",
            "source",
            "existing_text",
            "proposed_text",
            "candidates",
            "run_id",
        ] {
            if !payload[k].is_null() {
                info[k] = payload[k].clone()
            }
        }
        let mut card = json!({"id":a["id"],"subject":a["subject"],"kind":a["kind"],"risk":a["risk"],"actions":actions,"info":info,"double":payload["double"],"checkpoint":payload["checkpoint"],"clash":payload["contradiction"],"patterns":a["patterns"],"scheduled":a["scheduled"],"expires":a["expires_at"]});
        if let Some(key) = linked {
            card["thread"] = json!(key)
        }
        super::rpc::mask("", &mut card);
        cards.push(card);
    }
    if deciding {
        return Err(invalid);
    }
    Ok(json!(cards))
}

#[test]
#[ignore = "Lecture seule, avec le moteur local et une demande du chat en attente"]
fn read_live_cards() {
    let all = run(json!({"name":"approvals"})).unwrap();
    let dir = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Application Support/PenelopeSync");
    let mut found = false;
    for e in fs::read_dir(dir).unwrap().flatten() {
        let key = e.file_name().to_string_lossy().to_string();
        if session(&key).is_err() {
            continue;
        }
        for a in all.as_array().unwrap() {
            let cards = run(json!({"name":"approvals","thread":key,"id":a["id"]})).unwrap();
            if let Some(card) = cards.get(0) {
                assert!(card["actions"].is_array());
                assert!(card.get("payload").is_none());
                assert_eq!(card["id"], a["id"]);
                eprintln!(
                    "Carte liée au fil, {} choix",
                    card["actions"].as_array().unwrap().len()
                );
                found = true;
            }
        }
    }
    assert!(found || all == json!([]));
}

#[test]
#[ignore = "daemon jetable uniquement"]
fn disposable_owner() {
    assert!(
        PathBuf::from(std::env::var_os("PENELOPE_HOME").unwrap())
            .join(".disposable-ui-test")
            .is_file()
    );
    let thread = "ui-main";
    let mut p = json!({"thread":thread,"name":"retiens","input":"Les revues sont le jeudi."});
    assert!(run(p.clone()).is_err());
    p["confirmed"] = json!(true);
    assert!(run(p).unwrap()["uid"].is_string());
    let sid = session(thread).unwrap();
    let mut q = json!({"name":"forget","session":sid});
    assert!(run(q.clone()).is_err());
    q["confirmed"] = json!(true);
    assert_eq!(run(q).unwrap()["forgotten"], 1);
    assert!(run(json!({"thread":thread,"name":"mien","confirmed":true,"filename":"../texte.md","data":"Ym9uam91cg=="})).is_err());
    assert!(run(json!({"name":"p"})).unwrap().is_array());
}

#[test]
#[ignore = "daemon jetable uniquement"]
fn disposable_slash() {
    assert!(
        PathBuf::from(std::env::var_os("PENELOPE_HOME").unwrap())
            .join(".disposable-ui-test")
            .is_file()
    );
    let thread = crate::live::id();
    let command = |name: &str, arg: &str, confirmed: bool| {
        run(json!({"name":name,"input":arg,"thread":thread,"confirmed":confirmed}))
    };
    for name in ["context", "mode", "budget", "projet", "mission"] {
        assert!(command(name, "", false).is_err());
        assert!(session(&thread).is_err());
    }
    let title = command("title", "Voyage au Japon", false).unwrap();
    assert_eq!(title["title"], "Voyage au Japon");
    let id = session(&thread).unwrap();
    assert_eq!(id, title["session"]);
    let ctx = command("context", "", false).unwrap();
    assert_eq!(ctx["session"], id);
    assert!(ctx["totals"]["calls"].is_number());
    assert!(command("status", "", false).unwrap()["version"].is_string());
    assert_eq!(command("switch", &id, false).unwrap()["thread"], thread);
    let fork = command("fork", "Autre fil", true).unwrap();
    let child = session(fork["thread"].as_str().unwrap()).unwrap();
    assert_ne!(child, id);
    assert_eq!(
        command("switch", &child, false).unwrap()["thread"],
        fork["thread"]
    );
    let list = local("session.list", json!({})).unwrap();
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == id && s["title"] == "Voyage au Japon")
    );
    for (key, arg) in [
        ("status", ""),
        ("usage", "turn"),
        ("budget", "sessions"),
        ("mode", ""),
        ("projet", ""),
        ("budget", "session"),
        ("note", "Première réunion de préparation."),
        ("appris", "7"),
        ("recall", "réunion"),
        ("intentions", ""),
        ("quiet", ""),
        ("policies", ""),
        ("mission", "status"),
        ("context", ""),
        ("export", ""),
        ("stop", ""),
    ] {
        command(key, arg, false).unwrap_or_else(|e| panic!("/{key} {arg}: {e}"));
    }
    for (key, arg) in [
        ("budget", "session 3"),
        ("mode", "auto"),
        ("close", ""),
        ("purge", "PURGER"),
        ("restart", ""),
        ("upgrade", "rollback"),
        ("dream", ""),
    ] {
        assert!(command(key, arg, false).is_err(), "{key}");
    }
    assert_eq!(
        command("budget", "session 3", true).unwrap()["budget_usd"],
        3.0
    );
    assert_eq!(command("mode", "ask", true).unwrap()["mode"], "ask");
    assert!(command("purge", "", true).is_err());
    command("quiet", "22:00-07:00", true).unwrap();
    command("quiet", "off", true).unwrap();
}

#[test]
fn missing_confirmation_stops_before_dispatch() {
    for packet in [
        json!({"name":"tool","operation":"schedule.add","input":"notify|11:00|daily"}),
        json!({"name":"tool","operation":"schedule.pause","input":"r1","confirmed":"true"}),
        json!({"name":"mission","input":"stop"}),
        json!({"name":"welcome_save"}),
    ] {
        assert_eq!(run(packet), Err("Confirmation requise."))
    }
}

#[test]
fn old_packets_fail_before_session_lookup_even_when_confirmed() {
    for name in [
        "run",
        "resume",
        "wf_schedule",
        "wf_publish",
        "wf_open",
        "wf_track",
        "launch_plan",
    ] {
        assert_eq!(
            run(json!({"name":name,"thread":"ui-main","confirmed":true})).unwrap_err(),
            "Paramètre absent ou invalide."
        );
    }
    for op in [
        "wf.run",
        "wf.control",
        "wf.show",
        "wf.plan.go",
        "wf.validate",
        "wf.runs",
        "wf.trace",
        "wf.list",
        "wf.plan.show",
        "wf.worktrees",
    ] {
        assert_eq!(
            run(json!({"name":"tool","operation":op,"confirmed":true})).unwrap_err(),
            "Action inconnue"
        );
    }
    assert!(run(json!({"name":"mission","input":"stop","confirmed":true})).is_err());
}
