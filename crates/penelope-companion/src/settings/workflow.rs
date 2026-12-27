//! Le Mac ne publie que le sous-ensemble reconstruit par l'éditeur.
use super::rpc::{Reply, local};
use crate::model::Flow;
use serde_json::{Value, json};
use std::{fs, io::Write, path::PathBuf};

const INVALID: &str = "Définition incompatible avec le moteur.";
pub(super) fn publish(p: &Value) -> Reply {
    let mut flow: Flow = serde_json::from_value(p["flow"].clone()).map_err(|_| INVALID)?;
    flow.validate_shape()?;
    let schedule = p.get("schedule").map(crate::execution::cron).transpose()?;
    let nonce = uuid::Uuid::parse_str(p["nonce"].as_str().ok_or(INVALID)?).map_err(|_| INVALID)?;
    flow.slug = format!("ui-{}", &nonce.simple().to_string()[..16]);
    let raw = flow.json().map_err(|_| INVALID)?;
    let report = local("wf.validate", json!({"json":raw}))?;
    if raw.len() > 120000 || report["valid"] != true {
        return Err(INVALID);
    }
    let home = std::env::var_os("PENELOPE_HOME")
        .map(|h| PathBuf::from(h).join("data"))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Library/Application Support/Penelope")
        });
    let dir = home.join("workflows");
    fs::create_dir_all(&dir).map_err(|_| INVALID)?;
    let tmp = dir.join(format!(".{nonce}.tmp"));
    let dest = dir.join(format!("{}.workflow.json", flow.slug));
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|_| INVALID)?;
    let saved = file
        .write_all(raw.as_bytes())
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::hard_link(&tmp, dest));
    let _ = fs::remove_file(tmp);
    saved.map_err(|_| "Publication déjà reçue ou impossible.")?;
    let list = local("wf.list", json!({"refresh":true}))?;
    if !list
        .as_array()
        .is_some_and(|v| v.iter().any(|w| w["id"] == flow.slug))
    {
        return Err(INVALID);
    }
    if let Some(expr) = schedule {
        local(
            "schedule.add",
            json!({"kind":"cron","spec":{"expr":expr},"target":{"type":"workflow","workflowId":flow.slug,"params":{}}}),
        )?;
        return Ok(json!({"scheduled":true}));
    }
    let run = local("wf.run", json!({"id":flow.slug}))?;
    Ok(row(&run))
}
fn row(r: &Value) -> Value {
    json!({"id":r["id"],"step":r["current_step"],"state":r["state"],"visit":r["iterations"],"workflow":r["workflow_id"]})
}
pub(super) fn track(p: &Value) -> Reply {
    let id = p["id"].as_str().ok_or(INVALID)?;
    let out = local("wf.trace", json!({"run":id,"monitor":true}))?;
    if !out["workflow"]
        .as_str()
        .is_some_and(|id| id.starts_with("ui-"))
    {
        return Err(INVALID);
    }
    if let Some(op) = p["op"].as_str() {
        if !matches!(op, "pause" | "resume" | "cancel" | "answer")
            || p["visit"] != out["visit"]
            || p["step"] != out["step"]
            || (op == "answer"
                && (!out["question"].is_string() || p["question"] != out["question"]))
        {
            return Err("Étape périmée. Actualise le suivi.");
        }
        local(
            "wf.control",
            json!({"run":id,"op":op,"choice":p["choice"],"visit":out["question"]}),
        )?;
        return Ok(json!({"accepted":true}));
    }
    Ok(out)
}

#[test]
#[ignore = "daemon jetable uniquement"]
fn disposable_live_gate() {
    assert!(
        PathBuf::from(std::env::var_os("PENELOPE_HOME").unwrap())
            .join(".disposable-ui-test")
            .is_file()
    );
    let mut f = Flow::new("Test du passage", "gate", &["Valider"], false);
    let step = f.edit(1);
    step.kind = 2;
    step.edges = vec![0, 1];
    step.prompt = "Valider cette étape ?".into();
    let nonce = uuid::Uuid::new_v4().to_string();
    let p = json!({"flow":f,"nonce":nonce});
    let run = publish(&p).unwrap();
    assert!(publish(&p).is_err());
    let reopened = open(&run).unwrap();
    assert_eq!(reopened["name"], f.name);
    let mut rule = p.clone();
    rule["nonce"] = json!(uuid::Uuid::new_v4().to_string());
    rule["schedule"] = json!({"when":"Chaque jour","time":"03:18"});
    publish(&rule).unwrap();
    let id = local("schedule.list", json!({})).unwrap()[0]["id"].clone();
    schedule(&json!({"id":id,"active":false})).unwrap();
    assert!(schedule(&json!({"id":id,"active":false})).is_err());
    schedule(&json!({"id":id,"active":true})).unwrap();
    let read = || track(&json!({"id":run["id"]})).unwrap();
    let wait = |state: &str, last: Option<u64>| {
        let mut v = read();
        for _ in 0..100 {
            if v["state"] == state && last.is_none_or(|n| v["visit"].as_u64().unwrap() > n) {
                return v;
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
            v = read();
        }
        panic!("État attendu {state}, obtenu {v}");
    };
    let v = wait("waiting", None);
    let answer = |v: &Value, c: &str| {
        track(
            &json!({"id":v["id"],"step":v["step"],"visit":v["visit"],"op":"answer","question":v["question"],"choice":c}),
        )
    };
    answer(&v, "Réviser").unwrap();
    let next = wait("waiting", v["visit"].as_u64());
    assert!(answer(&v, "Valider").is_err());
    answer(&next, "Valider").unwrap();
    assert!(!wait("done", None)["history"].as_array().unwrap().is_empty());
}

// Seules les définitions éditables sont importées. Une étape inconnue n'est jamais aplatie.
pub(super) fn open(p: &Value) -> Reply {
    let slug = p["workflow"]
        .as_str()
        .filter(|id| {
            id.strip_prefix("ui-")
                .is_some_and(|t| t.len() == 16 && t.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .ok_or(INVALID)?;
    let root = std::env::var_os("PENELOPE_HOME")
        .map(|h| PathBuf::from(h).join("data"))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Library/Application Support/Penelope")
        });
    let path = root.join("workflows").join(format!("{slug}.workflow.json"));
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 120000) {
        return Err(INVALID);
    }
    let v: Value =
        serde_json::from_slice(&fs::read(path).map_err(|_| INVALID)?).map_err(|_| INVALID)?;
    let steps = v["steps"]
        .as_array()
        .filter(|a| (1..=40).contains(&a.len()))
        .ok_or(INVALID)?;
    let index = |x: &Value| -> Result<usize, &'static str> {
        let s = x.as_str().ok_or(INVALID)?;
        if s == "$done" {
            return Ok(0);
        }
        s.strip_prefix("step-")
            .and_then(|s| s.parse().ok())
            .ok_or(INVALID)
    };
    let mut f = Flow::new(
        v["metadata"]["name"].as_str().ok_or(INVALID)?,
        slug,
        &vec![""; steps.len()],
        false,
    );
    f.entry = index(&v["entryStep"])?;
    f.limit = v["settings"]["maxIterations"].as_u64().ok_or(INVALID)? as usize;
    for (n, t) in f.nodes.iter_mut().zip(steps) {
        n.id = index(&t["id"])?;
        n.name = t["name"].as_str().ok_or(INVALID)?.into();
        n.kind = match t["type"].as_str() {
            Some("agent") => 0,
            Some("sub_agent") => 1,
            Some("user") => 2,
            _ => return Err(INVALID),
        };
        if n.kind == 2 {
            n.labels = serde_json::from_value(t["choices"].clone()).map_err(|_| INVALID)?;
            n.prompt = n.name.clone()
        } else {
            n.prompt = t["prompt"].as_str().ok_or(INVALID)?.into()
        }
        n.edges = t["transitions"]
            .as_array()
            .ok_or(INVALID)?
            .iter()
            .map(|t| index(&t["goto"]))
            .collect::<Result<_, _>>()?;
    }
    f.next = f
        .nodes
        .iter()
        .map(|n| n.id)
        .max()
        .unwrap_or_default()
        .checked_add(1)
        .ok_or(INVALID)?;
    f.validate_shape()?;
    let canonical: Value =
        serde_json::from_str(&f.json().map_err(|_| INVALID)?).map_err(|_| INVALID)?;
    if canonical != v {
        return Err(INVALID);
    }
    Ok(json!(f))
}

pub(super) fn schedule(p: &Value) -> Reply {
    let id = p["id"].as_str().ok_or(INVALID)?;
    let active = p["active"].as_bool().ok_or(INVALID)?;
    let list = local("schedule.list", json!({}))?;
    let expected = if active { "paused" } else { "active" };
    if !list.as_array().is_some_and(|rows| {
        rows.iter().any(|r| {
            r["id"] == id
                && r["state"] == expected
                && r["target"]["workflowId"]
                    .as_str()
                    .is_some_and(|v| v.starts_with("ui-"))
        })
    }) {
        return Err(INVALID);
    }
    local(
        if active {
            "schedule.resume"
        } else {
            "schedule.pause"
        },
        json!({"id":id}),
    )
}

#[test]
#[ignore = "réponses réelles du modèle local et daemon jetable"]
fn generated_agent_artifacts() {
    let mut state = crate::State::new();
    let path = std::env::var_os("PENELOPE_REAL_ARTIFACT_DIR").unwrap();
    let mut kinds = (false, false);
    for entry in fs::read_dir(path).unwrap() {
        let file = entry.unwrap().path();
        if file.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let id = file.file_stem().unwrap().to_string_lossy();
        let packet = json!({"seq":1,"turns":[{"id":id,"question":"Création","session":"ui-main","result":{"host":"mac","state":"answered","text":v["text"]}}]});
        state.receive(packet, false);
        let post = state.threads[0].posts.last().unwrap();
        if let Some(i) = post.flow {
            let flow = &state.flows[i];
            flow.validate_shape().unwrap();
            assert_eq!(
                local("wf.validate", json!({"json":flow.json().unwrap()})).unwrap()["valid"],
                true
            );
            kinds.0 = true;
        } else if let Some(w) = &post.widget {
            assert!(
                crate::artifacts::render(w.code.strip_prefix("scene:v1:").unwrap(), w.value)
                    .unwrap()
                    .starts_with('<')
            );
            kinds.1 = true;
        } else {
            panic!("Proposition refusée {id}")
        }
    }
    assert_eq!(kinds, (true, true));
}
