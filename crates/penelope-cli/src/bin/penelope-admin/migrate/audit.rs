//! Offline metadata comparison. Never emit target bodies, names, credentials or paths.
use super::*;
use std::path::Component;

fn keys(db: &Connection, sql: &str) -> Result<HashSet<String>> {
    let mut statement = db.prepare(sql)?;
    Ok(statement
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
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
    let mut report = json!({});
    for (kind, sql) in [
        ("tasks", "select id from schedules where state='active'"),
        (
            "connectors",
            "select name from mcp_servers where state!='disabled'",
        ),
        (
            "permissions",
            "select id from policies where revoked_at is null",
        ),
    ] {
        let before = keys(src, sql)?;
        let after = keys(target, sql)?;
        report[kind] = json!({"source":before.len(),"target":after.len(),"missing":before.difference(&after).count(),"extra":after.difference(&before).count()});
    }
    let mut tasks = vec![];
    let mut stmt =
        src.prepare("select id,target from schedules where state='active' order by id")?;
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
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(path) = v["etat"].as_str() {
                let rel = Path::new(path);
                item["source_state"] = json!(status(&source_data.join("workspace"), rel));
                item["target_state"] = json!(status(&data.join("workspace"), rel));
                item["state_binding_matches"] = json!(
                    current
                        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                        .is_some_and(|t| t["etat"] == v["etat"])
                );
            }
        } else {
            item["reason"] = json!("unreadable_target");
        }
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
    assert_eq!(first["checks"][0]["target_state"], "missing_or_unreadable");
    assert!(!first.to_string().contains("private.json"));
    assert!(!first.to_string().contains("daily"));
    assert_eq!(first, report()?);
    fs::write(target.join("workspace/private.json"), "{}")?;
    assert_eq!(report()?["checks"][0]["target_state"], "present");
    assert_eq!(
        status(&root, Path::new("../private.json")),
        "outside_workspace"
    );
    Ok(())
}
