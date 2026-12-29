//! Références relatives conservées uniquement jusqu'à l'effacement.
use super::*;
use penelope_store::{Result, rusqlite::Transaction};
use std::path::{Component, Path};

fn eligible(sid: &str, path: &Path) -> bool {
    if !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    let owner = penelope_app::media::safe_file_name(sid);
    parent.starts_with("artifacts")
        || parent == Path::new("media/photos")
        || parent == Path::new("media/generated")
        || parent == Path::new("media/voice")
        || parent == Path::new("media/voice/out").join(&owner)
        || parent == Path::new("media/mcp").join(&owner)
}

// La référence a pu être réutilisée par une autre session, y compris après l'arrêt.
fn referenced(
    tx: &Transaction<'_>,
    data: &Path,
    path: &Path,
    except: Option<&str>,
) -> Result<bool> {
    let full = data.join(path);
    let absolute = full.to_string_lossy();
    if let Ok(relative) = path.strip_prefix("artifacts") {
        return Ok(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM artifacts WHERE path IN (?1,?2)
            AND (?3 IS NULL OR session_id IS NOT ?3))",
            params![relative.to_string_lossy(), absolute, except],
            |r| r.get(0),
        )?);
    }
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE instr(content,?1)>0
        AND (?2 IS NULL OR session_id IS NOT ?2))",
        params![absolute, except],
        |r| r.get(0),
    )?)
}

pub(super) fn enqueue(tx: &Transaction<'_>, sid: &str, data: &Path) -> Result<()> {
    let root = data.join("media");
    let mut files = std::collections::BTreeSet::new();
    let mut messages = tx.prepare("SELECT content FROM messages WHERE session_id=?1")?;
    for row in messages.query_map([sid], |r| r.get::<_, String>(0))? {
        for path in media_paths(&row?, &root.to_string_lossy()) {
            if let Ok(name) = Path::new(&path).strip_prefix(data)
                && name.starts_with("media")
            {
                files.insert(name.to_owned());
            }
        }
    }
    let mut artifacts =
        tx.prepare("SELECT path FROM artifacts WHERE session_id=?1 AND path IS NOT NULL")?;
    for row in artifacts.query_map([sid], |r| r.get::<_, String>(0))? {
        let absolute = data.join("artifacts").join(row?);
        if let Ok(name) = absolute.strip_prefix(data)
            && name.starts_with("artifacts")
        {
            files.insert(name.to_owned());
        }
    }
    for file in files {
        if eligible(sid, &file) && !referenced(tx, data, &file, Some(sid))? {
            tx.execute(
                "INSERT OR IGNORE INTO purge_files VALUES(?1,?2)",
                params![sid, file.to_string_lossy()],
            )?;
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Counts {
    pub removed: usize,
    pub absent: usize,
    pub pending: usize,
}

pub(super) async fn drain(s: &Services, session: Option<&str>) -> Result<Counts> {
    let data = s.platform.dirs.data();
    let session = session.map(str::to_owned);
    s.store
        .write(move |tx| {
            let mut counts = Counts::default();
            let mut st = tx.prepare(
                "SELECT session_id,path FROM purge_files WHERE ?1 IS NULL OR session_id=?1",
            )?;
            let tasks = st
                .query_map([session], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (sid, name) in tasks {
                let path = Path::new(&name);
                if !eligible(&sid, path) || referenced(tx, &data, path, None)? {
                    counts.pending += 1;
                    continue;
                }
                match penelope_platform::dirs::unlink_beneath(&data, path) {
                    Ok(()) => counts.removed += 1,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => counts.absent += 1,
                    Err(_) => {
                        counts.pending += 1;
                        continue;
                    }
                }
                tx.execute(
                    "DELETE FROM purge_files WHERE session_id=?1 AND path=?2",
                    params![sid, name],
                )?;
            }
            Ok(counts)
        })
        .await
}
