//! Écriture bornée dans un répertoire privé. Aucun chemin fourni par le client.
use super::rpc::Reply;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};

const FAIL: &str =
    "Dépôt impossible. Vérifie la taille du fichier et l’espace disponible sur le Mac.";
pub fn run(p: &Value) -> Reply {
    let dir = super::dispatch::companion_dir()?;
    save(&dir, p)
}
const THREAD_LIMIT: u64 = 512 * 1024 * 1024;
const TOTAL_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

// Chaque bloc est écrit par un processus distinct. Le verrou porte sur tout
// le dépôt et la place restante est vérifiée à chaque reprise, fichiers partiels inclus.
fn check_quota(
    root: &Path,
    thread: &Path,
    remaining: u64,
    new_file: bool,
) -> Result<(), &'static str> {
    let mut global = remaining;
    let mut count = usize::from(new_file);
    for sub in fs::read_dir(root).map_err(|_| FAIL)? {
        let sub = sub.map_err(|_| FAIL)?;
        if !sub.file_type().map_err(|_| FAIL)?.is_dir() {
            continue;
        }
        let mut used = if sub.path() == thread { remaining } else { 0 };
        for item in fs::read_dir(sub.path()).map_err(|_| FAIL)? {
            let file = item.map_err(|_| FAIL)?;
            let m = file.metadata().map_err(|_| FAIL)?;
            if !m.is_file() {
                return Err(FAIL);
            }
            if file.path().extension().is_some_and(|s| s == "part")
                && m.modified()
                    .ok()
                    .and_then(|v| v.elapsed().ok())
                    .is_some_and(|d| d.as_secs() > 3600)
            {
                fs::remove_file(file.path()).map_err(|_| FAIL)?;
                continue;
            }
            count += 1;
            used = used.saturating_add(m.len());
            global = global.saturating_add(m.len());
            if (sub.path() == thread && used > THREAD_LIMIT) || global > TOTAL_LIMIT || count > 8192
            {
                return Err(FAIL);
            }
        }
    }
    Ok(())
}

fn save(base: &Path, p: &Value) -> Reply {
    let thread = p["thread"].as_str().ok_or(FAIL)?;
    let ext = p["ext"].as_str().ok_or(FAIL)?;
    let id = p["id"].as_str().ok_or(FAIL)?;
    let offset = p["offset"].as_u64().ok_or(FAIL)?;
    let size = p["size"].as_u64().ok_or(FAIL)?;
    if !(thread == "ui-main"
        || thread
            .strip_prefix("ui-")
            .is_some_and(|x| uuid::Uuid::parse_str(x).is_ok()))
        || !crate::attachments::supported(ext)
        || uuid::Uuid::parse_str(id).is_err()
        || !(1..=crate::attachments::MAX).contains(&size)
        || offset >= size
    {
        return Err(FAIL);
    }
    super::dispatch::bound_session(&base.join(thread))?;
    let root = base.join("attachments");
    let data = STANDARD
        .decode(p["data"].as_str().ok_or(FAIL)?)
        .map_err(|_| FAIL)?;
    let next = offset + data.len() as u64;
    if data.is_empty() || data.len() > crate::attachments::BLOCK || next > size {
        return Err(FAIL);
    }
    let dir = root.join(thread);
    for path in [&root, &dir] {
        if !path.exists() {
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(path)
                .map_err(|_| FAIL)?;
        }
        if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(FAIL);
        }
    }
    let tmp = dir.join(format!("{id}.{ext}.part"));
    let target = dir.join(format!("{id}.{ext}"));
    let lock = fs::File::open(&root).map_err(|_| FAIL)?;
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).map_err(|_| FAIL)?;
    check_quota(&root, &dir, size - offset, offset == 0)?;
    if target.exists() {
        return Err(FAIL);
    }
    if offset > 0
        && !tmp
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == offset)
    {
        return Err(FAIL);
    }
    let mut f = fs::OpenOptions::new()
        .create_new(offset == 0)
        .append(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|_| FAIL)?;
    f.write_all(&data).map_err(|_| FAIL)?;
    if next == size {
        f.sync_all().map_err(|_| FAIL)?;
        fs::hard_link(&tmp, target).map_err(|_| FAIL)?;
        let _ = fs::remove_file(tmp);
    }
    Ok(json!({"next":next}))
}
#[test]
fn only_complete_files_are_visible() {
    let dir = std::env::temp_dir().join(crate::live::id());
    let mut p = json!({"thread":"ui-main","id":uuid::Uuid::new_v4().to_string(),"ext":"txt","offset":0,"size":4,"data":"YWI="});
    fs::create_dir(&dir).unwrap();
    assert_eq!(save(&dir, &p), Err(super::dispatch::NO_SESSION));
    assert!(!dir.join("attachments").exists());
    fs::write(dir.join("ui-main"), "s_demo").unwrap();
    assert_eq!(save(&dir, &p).unwrap()["next"], 2);
    let target = dir
        .join("attachments")
        .join("ui-main")
        .join(format!("{}.txt", p["id"].as_str().unwrap()));
    assert!(!target.exists());
    assert!(save(&dir, &p).is_err());
    p["offset"] = json!(2);
    let other = dir.join("attachments").join(crate::live::id());
    fs::create_dir(&other).unwrap();
    let large = other.join("large");
    fs::File::create(&large)
        .unwrap()
        .set_len(TOTAL_LIMIT)
        .unwrap();
    assert!(save(&dir, &p).is_err());
    fs::remove_file(&large).unwrap();
    let full = target.with_extension("bin");
    fs::File::create(&full)
        .unwrap()
        .set_len(THREAD_LIMIT)
        .unwrap();
    assert!(save(&dir, &p).is_err());
    fs::remove_file(full).unwrap();
    assert_eq!(save(&dir, &p).unwrap()["next"], 4);
    assert_eq!(fs::read(target).unwrap(), b"abab");
    p["thread"] = json!("../");
    assert!(save(&dir, &p).is_err());
    fs::remove_dir_all(dir).unwrap();
}
