use super::*;
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeSet;

fn resumed(base: &Path) -> Result<Vec<String>> {
    let db = Connection::open_with_flags(
        base.parent().context("base")?.join("Penelope/penelope.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    db.busy_timeout(Duration::from_millis(300))?;
    let active = db
        .prepare("select session_id from turn_queue where state='leased' and kind='resume'")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    let valid = regex::Regex::new("^ui-(main|[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12})$")?;
    let mut ids = vec![];
    for item in fs::read_dir(base)? {
        let item = item?;
        let name = item.file_name().to_string_lossy().into_owned();
        if valid.is_match(&name)
            && item.file_type()?.is_file()
            && item.metadata()?.len() <= 128
            && active.contains(fs::read_to_string(item.path())?.trim())
        {
            ids.push(name)
        }
    }
    ids.sort();
    ids.truncate(8);
    Ok(ids)
}

fn snapshot(rows: &[Value], resumed: Vec<String>) -> Result<String> {
    let mut rules = vec![];
    for row in rows {
        let t = &row["target"];
        if t["companion"] != true || t["type"] != "notify" || t.get("workflowId").is_some() {
            continue;
        }
        let id = row["id"].as_str().context("id")?;
        if id.len() > 128 {
            continue;
        }
        let expr: String = row["spec"]["expr"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(96)
            .collect();
        rules.push(
            json!({"id":id,"name":"Notification","active":row["state"]=="active","expr":expr}),
        );
        if rules.len() == 6 {
            break;
        }
    }
    let mut state = json!({"rules":rules});
    if !resumed.is_empty() {
        state["resumed"] = json!(resumed);
        state["observed"] = json!(std::time::UNIX_EPOCH.elapsed()?.as_secs() / 60 * 60);
    }
    while serde_json::to_vec(&state)?.len() > 4000 {
        state["rules"]
            .as_array_mut()
            .context("rules")?
            .pop()
            .context("taille")?;
    }
    Ok(serde_json::to_string(&state)?)
}
async fn publish(
    previous: &mut Option<String>,
    next: String,
    send: impl AsyncFnOnce(&str) -> Result<()>,
) -> Result<()> {
    if previous.as_ref() != Some(&next) {
        send(&next).await?;
        *previous = Some(next)
    }
    Ok(())
}
async fn tick(base: &Path, previous: &mut Option<String>) -> Result<()> {
    let raw = execute(
        Command::new(base.join("penelope")).args(["--json", "--timeout", "12", "schedule", "list"]),
        &[],
        18,
    )
    .await?;
    let rows: Vec<Value> = serde_json::from_slice(&raw)?;
    let value = snapshot(&rows, resumed(base).unwrap_or_default())?;
    publish(previous, value, async |body| {
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).map_err(|_| anyhow::anyhow!("aléa"))?;
        let id = format!("ui-{:032x}", u128::from_be_bytes(bytes));
        execute(
            Command::new(base.join("mac.sh")).args([
                "note",
                "--session",
                "ui-runtime-v1",
                "--id",
                &id,
                "snapshot",
                body,
            ]),
            &[],
            20,
        )
        .await?;
        Ok(())
    })
    .await
}
pub async fn run() -> Result<()> {
    let base = mac()?;
    let _lock = lock(&base, "runtime.lock")?;
    let mut previous = None;
    loop {
        if tick(&base, &mut previous).await.is_err() {
            eprintln!("Projection indisponible");
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
#[tokio::test]
async fn failed_publish_is_retried_and_duplicates_are_skipped() -> Result<()> {
    let mut previous = None;
    let next = snapshot(&[], vec![])?;
    assert_eq!(next, r#"{"rules":[]}"#);
    assert!(
        publish(&mut previous, next.clone(), async |_| bail!("timeout"))
            .await
            .is_err()
    );
    assert_eq!(previous, None);
    publish(&mut previous, next.clone(), async |_| Ok(())).await?;
    assert_eq!(previous.as_ref(), Some(&next));
    publish(&mut previous, next, async |_| bail!("doublon")).await
}
#[test]
fn only_bound_leased_chats_and_public_reminders() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path().join("sync");
    fs::create_dir(&base)?;
    fs::create_dir(tmp.path().join("Penelope"))?;
    let db = Connection::open(tmp.path().join("Penelope/penelope.db"))?;
    db.execute_batch("create table turn_queue(session_id,kind,state);insert into turn_queue values('private','resume','leased')")?;
    for key in ["ui-main", "ui-runtime-v1"] {
        fs::write(base.join(key), "private")?
    }
    assert_eq!(resumed(&base)?, ["ui-main"]);
    db.execute_batch("update turn_queue set state='done'")?;
    assert!(resumed(&base)?.is_empty());
    let items = [
        json!({"target":{"type":"notify","template":"private"}}),
        json!({"target":{"type":"workflow","workflowId":"x","companion":true}}),
        json!({"id":"s","state":"active","target":{"type":"notify","template":"private","companion":true}}),
    ];
    assert_eq!(
        serde_json::from_str::<Value>(&snapshot(&items, vec![])?)?,
        json!({"rules":[{"id":"s","name":"Notification","active":true,"expr":""}]})
    );
    Ok(())
}
