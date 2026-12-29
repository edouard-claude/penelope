//! Deux processus indépendants, sans héritage du profil du développeur.
#![forbid(unsafe_code)]

use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn startup(base: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_penelope"));
    cmd.env_clear()
        .env("HOME", base.join("home"))
        .env("PENELOPE_HOME", base.join("v1"))
        .env("PATH", base.join("bin"))
        .current_dir(base)
        .args(["v2-init", "--json"]);
    cmd
}

fn start(base: &Path, root: &Path) -> Value {
    let out = startup(base).arg("--home").arg(root).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(snapshot(&path));
            files.insert(path, None);
        } else {
            let bytes = fs::read(&path).unwrap();
            files.insert(path, Some(bytes));
        }
    }
    files
}

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    fs::create_dir(base.join("home")).unwrap();
    fs::create_dir(base.join("bin")).unwrap();
    for file in [
        "config/config.toml",
        "state/rpc.sock",
        "state/locks/daemon",
        "state/cursors/mail",
    ] {
        let path = base.join("v1").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("témoin V1 {file}")).unwrap();
    }
    fs::create_dir(base.join("v1/data")).unwrap();
    let db = rusqlite::Connection::open(base.join("v1/data/penelope.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE kv(k TEXT PRIMARY KEY, v TEXT NOT NULL);
         INSERT INTO kv VALUES ('tg.offset', '987');",
    )
    .unwrap();
    tmp
}

#[test]
fn two_offline_starts_keep_v1_intact_and_use_the_v2_cursor() {
    let tmp = fixture();
    let base = tmp.path().canonicalize().unwrap();
    let v1 = base.join("v1");
    let v2 = base.join("v2");
    let before = snapshot(&v1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in ["launchctl", "systemctl", "security", "penelope", "curl"] {
            let path = base.join("bin").join(name);
            fs::write(
                &path,
                "#!/bin/sh\necho \"$0\" >> \"$HOME/started\"\nexit 1\n",
            )
            .unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    for restart in [false, true] {
        let report = start(&base, &v2);
        for (key, relative) in [
            ("config", "config/config.toml"),
            ("data", "data"),
            ("database", "data/penelope.db"),
            ("socket", "state/rpc.sock"),
            ("locks", "state/locks"),
        ] {
            assert_eq!(Path::new(report[key].as_str().unwrap()), v2.join(relative));
        }
        assert_eq!(report["cursor_present"], restart);
        assert_eq!(
            report["messages"],
            serde_json::json!(["Profil V2 prêt hors ligne"])
        );
        assert!(v2.join("config/config.toml").is_file());
        assert!(!v2.join("state/rpc.sock").exists());
        assert!(snapshot(&v2.join("state/locks")).is_empty());
        assert_eq!(snapshot(&v1), before);
        assert!(snapshot(&base.join("home")).is_empty());
        let db = rusqlite::Connection::open(v2.join("data/penelope.db")).unwrap();
        if restart {
            assert_eq!(
                penelope_store::kv_get(&db, "tg.offset").unwrap().as_deref(),
                Some("42")
            );
        } else {
            db.execute("INSERT INTO kv(k, v) VALUES ('tg.offset', '42')", [])
                .unwrap();
        }
    }
}

fn rejected(base: &Path, root: &Path) {
    let out = startup(base).arg("--home").arg(root).output().unwrap();
    assert!(!out.status.success(), "{}", root.display());
    assert!(String::from_utf8_lossy(&out.stderr).contains("destination V2"));
}

#[test]
fn no_fallback_or_adoption_of_a_legacy_profile() {
    let tmp = fixture();
    let base = tmp.path();
    let before = snapshot(base);
    assert!(!startup(base).output().unwrap().status.success());
    rejected(base, &base.join("v1"));
    rejected(base, &base.join("v1/new"));
    rejected(base, &base.join("bin/../v1"));
    let native = if cfg!(target_os = "macos") {
        "home/Library/Application Support/Penelope"
    } else if cfg!(windows) {
        "home/AppData/Local/Penelope"
    } else {
        "home/.local/share/penelope"
    };
    rejected(base, &base.join(native));
    assert_eq!(snapshot(base), before);
    let mut cmd = startup(base);
    let out = cmd
        .env_remove("PENELOPE_HOME")
        .arg("--home")
        .arg(base.join("v1"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(snapshot(base), before);
}

#[cfg(unix)]
#[test]
fn aliases_and_redirected_files_are_rejected_before_any_write() {
    use std::os::unix::fs::symlink;
    let tmp = fixture();
    let base = tmp.path();
    let v1 = base.join("v1");
    let before = snapshot(&v1);
    let alias = base.join("alias");
    symlink(&v1, &alias).unwrap();
    rejected(base, &alias);
    rejected(base, &alias.join("new"));
    for file in [
        "data",
        "config/config.toml",
        "data/penelope.db",
        "data/penelope.db-wal",
        "state/locks",
        "state/rpc.sock",
    ] {
        let profile = tempfile::tempdir_in(base).unwrap();
        let root = profile.path();
        fs::write(root.join(".penelope-v2"), "2\n").unwrap();
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(v1.join(file), &path).unwrap();
        rejected(base, root);
        assert!(!root.join("logs").exists());
        assert!(!root.join("cache").exists());
        assert!(path.is_symlink());
    }
    let root = base.join("linked");
    fs::create_dir_all(root.join("data")).unwrap();
    fs::write(root.join(".penelope-v2"), "2\n").unwrap();
    fs::hard_link(v1.join("data/penelope.db"), root.join("data/penelope.db")).unwrap();
    rejected(base, &root);
    assert!(!root.join("config").exists());
    assert_eq!(snapshot(&v1), before);
}

#[cfg(unix)]
#[test]
fn legacy_database_redirected_into_v2_is_rejected_before_migration() {
    let tmp = fixture();
    let base = tmp.path();
    let root = base.join("v2");
    fs::create_dir_all(root.join("data")).unwrap();
    fs::write(root.join(".penelope-v2"), "2\n").unwrap();
    let legacy = base.join("v1/data/penelope.db");
    let target = root.join("data/penelope.db");
    fs::rename(&legacy, &target).unwrap();
    std::os::unix::fs::symlink(&target, &legacy).unwrap();
    let before = snapshot(base);
    rejected(base, &root);
    assert_eq!(snapshot(base), before);
}
