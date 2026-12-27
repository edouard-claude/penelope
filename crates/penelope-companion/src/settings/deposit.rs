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
    let dir = std::path::PathBuf::from(std::env::var_os("HOME").ok_or(FAIL)?)
        .join("Library/Application Support/PenelopeSync/attachments");
    save(&dir, p)
}
fn save(root: &Path, p: &Value) -> Reply {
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
    let data = STANDARD
        .decode(p["data"].as_str().ok_or(FAIL)?)
        .map_err(|_| FAIL)?;
    let next = offset + data.len() as u64;
    if data.is_empty() || data.len() > crate::attachments::BLOCK || next > size {
        return Err(FAIL);
    }
    let dir = root.join(thread);
    for path in [root, &dir] {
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
    if offset == 0 {
        let mut total = 0;
        for file in fs::read_dir(&dir).map_err(|_| FAIL)?.flatten() {
            if let Ok(m) = file.metadata() {
                if file.path().extension().is_some_and(|s| s == "part")
                    && m.modified()
                        .ok()
                        .and_then(|v| v.elapsed().ok())
                        .is_some_and(|v| v.as_secs() > 3600)
                {
                    let _ = fs::remove_file(file.path());
                }
                total += m.len();
            }
        }
        if total + size > 512 * 1024 * 1024 || target.exists() {
            return Err(FAIL);
        }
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
    assert_eq!(save(&dir, &p).unwrap()["next"], 2);
    let target = dir
        .join("ui-main")
        .join(format!("{}.txt", p["id"].as_str().unwrap()));
    assert!(!target.exists());
    assert!(save(&dir, &p).is_err());
    p["offset"] = json!(2);
    assert_eq!(save(&dir, &p).unwrap()["next"], 4);
    assert_eq!(fs::read(target).unwrap(), b"abab");
    p["thread"] = json!("../");
    assert!(save(&dir, &p).is_err());
    fs::remove_dir_all(dir).unwrap();
}
