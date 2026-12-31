//! Offline import. No scheduler, credential, tool grant or channel is activated.
use super::*;
use penelope_context::journal::legacy;
use penelope_store::rusqlite::{OptionalExtension, TransactionBehavior, types::ValueRef};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
mod audit;
mod rows;
#[cfg(test)]
mod tests;

fn digest(mut value: Value) -> String {
    value.sort_all_objects();
    format!("{:x}", Sha256::digest(value.to_string()))
}
fn lookup(db: &Connection, kind: &str, target: &str) -> Result<Option<Value>> {
    let (table, col) = match kind {
        "sessions" => ("sessions", "id"),
        "messages" => ("messages", "id"),
        "projects" => ("personal_projects", "id"),
        "bindings" => ("kv", "k"),
        "observations" => ("observations", "fingerprint"),
        _ => ("v1_preview", "id"),
    };
    let mut stmt = db.prepare(&format!("select * from {table} where {col}=?"))?;
    let mut cursor = stmt.query([target])?;
    let Some(row) = cursor.next()? else {
        return Ok(None);
    };
    let mut value = json!({});
    for (i, key) in row.as_ref().column_names().enumerate() {
        if matches!(key, "vector" | "model") {
            continue;
        }
        value[key] = match row.get_ref(i)? {
            ValueRef::Null => Value::Null,
            ValueRef::Integer(n) => json!(n),
            ValueRef::Real(n) => json!(n),
            ValueRef::Text(s) => json!(std::str::from_utf8(s)?),
            ValueRef::Blob(_) => anyhow::bail!("Valeur binaire inattendue"),
        };
    }
    Ok(Some(value))
}
fn fingerprint(mut row: Value) -> String {
    if row["sealed"] == 1 {
        row["sealed"] = json!(0)
    }
    digest(row)
}
#[derive(Default, serde::Serialize, Debug)]
struct Counts {
    added: usize,
    changed: usize,
    removed: usize,
    identical: usize,
    conflicts: usize,
    excluded: usize,
    continuations: usize,
}
struct Import<'a> {
    db: &'a Connection,
    version: String,
    now: i64,
    seen: HashSet<String>,
    children: HashMap<String, String>,
    counts: Counts,
}
impl Import<'_> {
    fn record(&self, kind: &str, key: &str, hash: &str, target: &str) -> Result<()> {
        let state = lookup(self.db, kind, target)?.context("Destination absente")?;
        self.db.execute(
            "insert or replace into v1_import values(?,?,?,1,?,?,?,?)",
            (
                kind,
                key,
                &self.version,
                hash,
                fingerprint(state),
                target,
                self.now,
            ),
        )?;
        Ok(())
    }
    fn conflict(&mut self) -> Result<bool> {
        self.counts.conflicts += 1;
        Ok(false)
    }
    fn put(&mut self, kind: &str, id: Value, v: Value) -> Result<bool> {
        let key = digest(json!([kind, id]));
        ensure!(self.seen.len() < 1_000_000);
        if !self.seen.insert(key.clone()) {
            return Ok(true);
        }
        let db = self.db;
        let prev = db
            .query_row(
                "select source_hash,target_hash,target from v1_import where kind=? and source_id=?",
                (kind, &key),
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        let mut target = prev.as_ref().map(|p| p.2.clone()).unwrap_or_else(|| {
            v["id"]
                .as_str()
                .or(v["k"].as_str())
                .unwrap_or(&key)
                .to_owned()
        });
        let hash = digest(v.clone());
        let current = lookup(db, kind, &target)?;
        if let Some((source, old, _)) = &prev {
            let Some(row) = current else {
                return self.conflict();
            };
            if fingerprint(row.clone()) != *old {
                return self.conflict();
            }
            if *source == hash {
                self.counts.identical += 1;
                return Ok(true);
            }
            if matches!(kind, "projects" | "bindings" | "messages")
                || kind == "observations"
                    && (row["scope"] != v["scope"]
                        || row["pending"] != 0
                        || db
                            .prepare("select 1 from observation_links where parent=?")?
                            .exists([row["id"].as_i64()])?)
            {
                return self.conflict();
            }
        } else if current.is_some() {
            return self.conflict();
        }
        let text = |field: &str| v[field].as_str().context("Champ texte V1");
        match kind {
            "projects" => {
                if db.execute(
                    "insert or ignore into personal_projects(id,name) values(?,?)",
                    (&target, text("name")?),
                )? == 0
                {
                    return self.conflict();
                }
            }
            "bindings" => {
                db.execute("insert into kv(k,v) values(?,?)", (&target, text("v")?))?;
            }
            "sessions" => {
                db.execute("insert into sessions(id,kind,title,created_at,updated_at,parent_id,state,closed_at) values(?,'chat',?,?,?,?,?,?) on conflict(id) do update set title=excluded.title,updated_at=excluded.updated_at,state=excluded.state,closed_at=excluded.closed_at",(&target,text("title")?,text("created_at")?,text("updated_at")?,v["parent_id"].as_str(),text("state")?,v["closed_at"].as_str()))?;
            }
            "messages" => {
                let mut session = text("session_id")?;
                let time = text("ts")?;
                if db
                    .prepare("select 1 from events where session_id=? and kind like 'conv.%'")?
                    .exists([session])?
                {
                    if !self.children.contains_key(session) {
                        let child = format!("s_0{}", key[..25].to_uppercase());
                        db.execute("insert into sessions(id,kind,title,created_at,updated_at,parent_id) values(?,'chat','Suite V1',?,?,?)",(&child,time,time,session))?;
                        self.record(
                            "sessions",
                            &digest(json!(["continuation", key])),
                            &key,
                            &child,
                        )?;
                        self.children.insert(session.to_string(), child);
                        self.counts.continuations += 1;
                    }
                    session = &self.children[session];
                }
                let seq = v["seq"].as_i64().context("seq")?;
                if db
                    .prepare("select 1 from messages where session_id=? and seq=?")?
                    .exists((session, seq))?
                {
                    return self.conflict();
                }
                let msg = legacy::Text {
                    session,
                    seq,
                    role: text("role")?,
                    text: text("text")?,
                    tokens: v["tokens_est"].as_i64().unwrap_or(0),
                    time,
                    episode: v["episode"].as_i64().unwrap_or(0),
                };
                target = legacy::index(db, msg)?.to_string();
            }
            "observations" => {
                if db
                    .prepare("select 1 from personal_tombstones where fingerprint=?")?
                    .exists([&key])?
                {
                    self.counts.excluded += 1;
                    return Ok(false);
                }
                let scope = text("scope")?;
                db.execute(
                    "insert or ignore into personal_sources values(?,'v1','local',365,1,1)",
                    [scope],
                )?;
                db.execute("insert into observations(fingerprint,scope,source,account,conversation,reference,version,origin,category,entity,observed_ms,saved_ms,checked_ms,confidence,excerpt,state) values(?,?,'v1','local',?,?,?,'external','fact',?,?,?,?,40,?,'fresh') on conflict(fingerprint) do update set version=excluded.version,entity=excluded.entity,observed_ms=excluded.observed_ms,excerpt=excluded.excerpt,checked_ms=excluded.checked_ms,revision=revision+1,vector=null,model=null",(&key,scope,text("conversation")?,text("reference")?,text("version")?,text("entity")?,v["observed_ms"].as_i64(),self.now,self.now,text("excerpt")?))?;
                if prev.is_some() {
                    db.execute("delete from obs_fts where rowid=(select id from observations where fingerprint=?)",[&key])?;
                    db.execute("insert into obs_fts(rowid,excerpt,entity) select id,excerpt,entity from observations where fingerprint=?",[&key])?;
                }
            }
            _ => {
                db.execute("insert into v1_preview(id,kind,payload) values(?,?,?) on conflict(id) do update set payload=excluded.payload",(&key,kind,v.to_string()))?;
            }
        }
        self.record(kind, &key, &hash, &target)?;
        if prev.is_some() {
            self.counts.changed += 1
        } else {
            self.counts.added += 1
        }
        Ok(true)
    }
    fn missing(&mut self) -> Result<()> {
        let db = self.db;
        let mut stmt=db.prepare("select kind,source_id,target,target_hash from v1_import where kind in ('messages','observations','bindings','projects')")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let (kind, key, target, hash): (String, String, String, String) =
                (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
            if self.seen.contains(&key) {
                continue;
            }
            let Some(current) = lookup(db, &kind, &target)? else {
                continue;
            };
            if current["pending"] == 1 {
                continue;
            }
            if fingerprint(current) != hash {
                self.conflict()?;
                continue;
            }
            if kind == "observations" {
                db.execute(
                    "insert or ignore into personal_tombstones values(?)",
                    [&key],
                )?;
                db.execute(
                    "update observations set pending=1 where fingerprint=?",
                    [&key],
                )?;
            } else if kind != "messages" || !legacy::remove(db, target.parse()?)? {
                self.conflict()?;
                continue;
            }
            self.counts.removed += 1;
        }
        Ok(())
    }
}
fn reconcile(src: &Connection, target: &mut Connection, commit: bool) -> Result<Counts> {
    let version = |db: &Connection| {
        db.query_row("select max(version) from schema_migrations", [], |row| {
            row.get::<_, String>(0)
        })
    };
    let version1 = version(src)?;
    ensure!(
        matches!(
            version1.as_str(),
            "0032_memory_evidence" | "0033_purge_files"
        ) && version(target)? == "0038_reservations",
        "Schéma incompatible"
    );
    target.execute_batch("pragma foreign_keys=on")?;
    let db = target.transaction_with_behavior(TransactionBehavior::Immediate)?;
    db.execute_batch(include_str!("../../../../../scripts/v2/import.sql"))?;
    let now = i64::try_from(std::time::UNIX_EPOCH.elapsed()?.as_millis())?;
    db.execute("insert or ignore into autonomy_stops values('*',?)", [now])?;
    let mut import = Import {
        db: &db,
        version: version1,
        now,
        seen: HashSet::new(),
        children: HashMap::new(),
        counts: Counts::default(),
    };
    import.rows(src)?;
    import.missing()?;
    ensure!(
        !db.prepare("pragma foreign_key_check")?.exists([])?
            && db.query_row("pragma integrity_check", [], |r| r.get::<_, String>(0))? == "ok"
    );
    let counts = import.counts;
    if commit {
        ensure!(
            counts.conflicts == 0,
            "Conflits, import annulé ({})",
            counts.conflicts
        );
        db.commit()?
    } else {
        db.rollback()?
    }
    Ok(counts)
}
pub fn run(source: &Path, root: &Path, apply: Option<(PathBuf, PathBuf)>) -> Result<()> {
    profile(root)?;
    ensure!(source.is_absolute() && !source.starts_with(root) && source.metadata()?.nlink() == 1);
    let offline = || -> Result<()> {
        ensure!(
            !root.join("state/rpc.sock").try_exists()?
                && !root.with_extension("surface").try_exists()?,
            "Arrêter les services"
        );
        Ok(())
    };
    offline()?;
    let src = read_database(source)?;
    src.execute_batch("begin")?;
    ensure!(
        src.query_row("pragma integrity_check", [], |r| r.get::<_, String>(0))? == "ok"
            && !src.prepare("pragma foreign_key_check")?.exists([])?
    );
    let path = root.join(DB);
    let report = audit::compare(
        &src,
        &read_database(&path)?,
        source.parent().context("source")?,
        &root.join("data"),
    )?;
    eprintln!("{report}");
    ensure!(path.metadata()?.nlink() == 1);
    let counts = if let Some((archive, key)) = apply {
        snapshot::create(root, &archive, &key)?;
        offline()?;
        reconcile(
            &src,
            &mut Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?,
            true,
        )?
    } else {
        let db = read_database(&path)?;
        db.execute_batch("pragma query_only=off")?;
        let dir = tempfile::tempdir()?;
        let tmp = dir.path().join("plan.db");
        db.execute("vacuum into ?", [tmp.to_str().context("temp")?])?;
        reconcile(&src, &mut Connection::open(tmp)?, false)?
    };
    println!("{}", serde_json::to_string(&counts)?);
    Ok(())
}
