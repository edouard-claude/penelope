//! Offline metadata comparison. Never emit target bodies, names, credentials or paths.
use super::*;
use std::path::Component;

fn definitions(db: &Connection, sql: &str) -> Result<HashMap<String, String>> {
    let mut statement = db.prepare(sql)?;
    Ok(statement
        .query_map([], |r| {
            let definition: String = r.get(1)?;
            Ok((
                r.get(0)?,
                format!("{:x}", Sha256::digest(definition.as_bytes())),
            ))
        })?
        .collect::<Result<_, _>>()?)
}

// Inventory only relative regular-file names. Never open files or follow links.
fn inventory(root: &Path) -> (HashSet<PathBuf>, usize) {
    let mut files = HashSet::new();
    let mut skipped = 0;
    let mut pending = vec![PathBuf::new()];
    let mut remaining = 100_000;
    while let Some(dir) = pending.pop() {
        let path = root.join(&dir);
        if !path.canonicalize().is_ok_and(|p| p == path) {
            skipped += 1;
            continue;
        }
        let Ok(entries) = fs::read_dir(path) else {
            skipped += 1;
            continue;
        };
        for entry in entries {
            if remaining == 0 {
                return (files, skipped + 1);
            }
            remaining -= 1;
            let Ok(entry) = entry else {
                skipped += 1;
                continue;
            };
            let name = dir.join(entry.file_name());
            match fs::symlink_metadata(entry.path()) {
                Ok(m) if m.is_dir() => pending.push(name),
                Ok(m) if m.is_file() && m.nlink() == 1 => {
                    files.insert(name);
                }
                _ => skipped += 1,
            }
        }
    }
    (files, skipped)
}

fn status(base: &Path, rel: &Path) -> &'static str {
    if rel.as_os_str().is_empty() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return "outside_workspace";
    }
    let file = base.join(rel);
    let Ok(meta) = file.symlink_metadata() else {
        return "missing_or_unreadable";
    };
    if !meta.is_file() || meta.nlink() != 1 || !file.canonicalize().is_ok_and(|p| p == file) {
        return "redirected_or_special";
    }
    "present"
}

pub(super) fn compare(
    src: &Connection,
    target: &Connection,
    source_data: &Path,
    data: &Path,
) -> Result<Value> {
    let (a, skipped_a) = inventory(&source_data.join("workspace"));
    let (b, skipped_b) = inventory(&data.join("workspace"));
    let mut report = json!({"workspace":{
        "source":a.len(),"target":b.len(),"missing":a.difference(&b).count(),"extra":b.difference(&a).count(),
        "source_skipped":skipped_a,"target_skipped":skipped_b
    }});
    let mut changed = HashSet::new();
    for (kind, sql) in [
        (
            "tasks",
            "select id,json_array(kind,spec,target) from schedules where state='active'",
        ),
        (
            "connectors",
            "select name,json_array(transport,config) from mcp_servers where state!='disabled'",
        ),
        (
            "permissions",
            "select id,json_array(scope,decision,tool,server,arg_match,window,window_ref) from policies where revoked_at is null",
        ),
    ] {
        let before = definitions(src, sql)?;
        let after = definitions(target, sql)?;
        let mut modified = 0;
        for (id, value) in &before {
            if after.get(id).is_some_and(|v| v != value) {
                modified += 1;
                if kind == "tasks" {
                    changed.insert(id.to_owned());
                }
            }
        }
        let missing = before.keys().filter(|id| !after.contains_key(*id)).count();
        report[kind] = json!({"source":before.len(),"target":after.len(),"missing":missing,
            "extra":after.len()-(before.len()-missing),"changed":modified});
    }
    let mut tasks = vec![];
    let mut stmt =
        src.prepare("select id,target,kind,spec from schedules where state='active' order by id")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let raw: String = row.get(1)?;
        let key = digest(json!(id));
        let current: Option<String> = target
            .query_row(
                "select target from schedules where id=? and state='active'",
                [&id],
                |r| r.get(0),
            )
            .optional()?;
        let mut item = json!({"task":key,"active":current.is_some()});
        let mut blockers = Vec::new();
        if current.is_none() {
            blockers.push("task_missing_or_inactive");
        } else if changed.contains(&id) {
            blockers.push("task_definition_changed");
        }
        if matches!(
            row.get::<_, String>(2)?.as_str(),
            "mcp_poll" | "mcp_subscribe"
        ) {
            let spec: Value = serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default();
            if !target.prepare("select 1 from mcp_servers where name=? and state in ('ready','configured','connecting')")?.exists([spec["server"].as_str()])? {
                blockers.push("connector_missing_or_unavailable");
            }
        }
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(path) = v["etat"].as_str() {
                let rel = Path::new(path);
                item["source_state"] = json!(status(&source_data.join("workspace"), rel));
                item["target_state"] = json!(status(&data.join("workspace"), rel));
                if item["target_state"] != "present" {
                    blockers.push("state_unavailable");
                }
                item["state_binding_matches"] = json!(
                    current
                        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                        .is_some_and(|t| t["etat"] == v["etat"])
                );
                if item["state_binding_matches"] == false {
                    blockers.push("state_binding_changed");
                }
            }
        } else {
            item["reason"] = json!("unreadable_target");
            blockers.push("unreadable_target");
        }
        item["blockers"] = json!(blockers);
        tasks.push(item)
    }
    report["checks"] = json!(tasks);
    Ok(report)
}

#[test]
fn no_private_names_or_paths_and_missing_state_is_idempotent() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let target = root.join("target");
    for base in [&root, &target] {
        fs::create_dir_all(base.join("workspace"))?;
    }
    let src = Connection::open_in_memory()?;
    let dst = Connection::open_in_memory()?;
    for db in [&src, &dst] {
        db.execute_batch(include_str!("fixture.sql"))?;
        db.execute(
            "update schedules set target=? where id='daily'",
            [r#"{"etat":"private.json"}"#],
        )?;
    }
    fs::write(root.join("workspace/private.json"), "{}")?;
    let report = || compare(&src, &dst, &root, &target);
    let first = report()?;
    assert_eq!(first["workspace"]["missing"], 1);
    assert_eq!(first["checks"][0]["blockers"], json!(["state_unavailable"]));
    assert_eq!(first["checks"][0]["target_state"], "missing_or_unreadable");
    assert!(!first.to_string().contains("private.json"));
    assert!(!first.to_string().contains("daily"));
    assert_eq!(first, report()?);
    fs::write(target.join("workspace/private.json"), "{}")?;
    assert_eq!(report()?["checks"][0]["target_state"], "present");
    assert_eq!(report()?["checks"][0]["blockers"], json!([]));
    for db in [&src, &dst] {
        db.execute_batch("insert into policies(id,scope,decision) values('private','global','ask');
            insert into mcp_servers(name,transport,state,config) values('private','stdio','ready','{}');
            update schedules set kind='mcp_poll',spec=json_object('server','private') where id='daily'")?;
    }
    dst.execute_batch(
        "update policies set decision='deny';
        update mcp_servers set config='secret', state='auth_required';
        update schedules set target='{}' where id='daily'",
    )?;
    std::os::unix::fs::symlink(&root, target.join("workspace/cycle"))?;
    let drift = report()?;
    assert_eq!(drift["workspace"]["target_skipped"], 1);
    for group in ["tasks", "connectors", "permissions"] {
        assert_eq!(drift[group]["changed"], 1);
        assert_eq!(drift[group]["missing"], 0);
    }
    assert_eq!(
        drift["checks"][0]["blockers"],
        json!([
            "task_definition_changed",
            "connector_missing_or_unavailable",
            "state_binding_changed"
        ])
    );
    assert!(!drift.to_string().contains("private"));
    assert!(!drift.to_string().contains("secret"));
    assert_eq!(
        status(&root, Path::new("../private.json")),
        "outside_workspace"
    );
    Ok(())
}
