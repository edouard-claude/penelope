use super::*;
use penelope_kernel::Config;
use penelope_platform::archive;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
};
use tempfile::TempDir;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAX_BYTES: u64 = 64 << 30;
const MAX_FILES: usize = 100_000;

fn password(key: &Path) -> Result<String> {
    private(key)?;
    let info = key.metadata()?;
    ensure!(
        info.is_file() && info.len() == 32 && info.nlink() == 1,
        "Clé privée de 32 octets requise"
    );
    use base64::Engine;
    Ok(base64::engine::general_purpose::STANDARD.encode(fs::read(key)?))
}

fn database(path: &Path) -> bool {
    path == Path::new(DB) || path == Path::new(LEDGER)
}

#[derive(PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: std::time::SystemTime,
    inode: u64,
    mode: u32,
}
type Files = BTreeMap<PathBuf, Stamp>;
fn inventory(root: &Path, exclusions: &[PathBuf]) -> Result<Files> {
    let mut files = Files::new();
    let mut stack = vec![PathBuf::from("")];
    let dev = root.metadata()?.dev();
    let mut bytes = 0;
    while let Some(dir) = stack.pop() {
        for item in fs::read_dir(root.join(&dir))? {
            let item = item?;
            let p = dir.join(item.file_name());
            if ["logs", "state", "cache", "backups"]
                .iter()
                .any(|s| p.starts_with(s))
                || exclusions.iter().any(|e| p.starts_with(e))
            {
                continue;
            }
            let meta = item.metadata()?;
            ensure!(!meta.is_symlink(), "Lien refusé");
            if meta.dev() != dev {
                continue;
            }
            if meta.is_dir() {
                ensure!(p.components().count() < 64);
                stack.push(p);
                continue;
            }
            let name = p.to_str().context("Chemin non UTF-8")?;
            if name.ends_with(".lock")
                || [DB, LEDGER].iter().any(|d| {
                    name.strip_prefix(d)
                        .is_some_and(|s| matches!(s, "-shm" | "-wal" | "-journal"))
                })
            {
                continue;
            }
            ensure!(
                meta.is_file() && meta.nlink() == 1 && !name.contains('\\'),
                "Fichier spécial ou partagé"
            );
            ensure!(
                meta.len() <= MAX_BYTES - bytes && files.len() < MAX_FILES,
                "Limite de sauvegarde"
            );
            bytes += meta.len();
            files.insert(
                p,
                Stamp {
                    size: meta.len(),
                    modified: meta.modified()?,
                    inode: meta.ino(),
                    mode: meta.mode() & 0o700,
                },
            );
        }
    }
    Ok(files)
}

fn snapshot(path: &Path, dest: &Path) -> Result<Connection> {
    let db = read_database(path)?;
    db.execute_batch("PRAGMA query_only=OFF;")?;
    db.execute("VACUUM INTO ?1", [dest.to_str().context("destination")?])?;
    integrity(dest)?;
    Ok(db)
}

fn seal(root: &Path, stage: &Path, out: &Path, pass: &str) -> Result<()> {
    let cfg = root.join("config/config.toml");
    ensure!(cfg.canonicalize()? == cfg);
    let config = Config::from_toml(&fs::read_to_string(cfg)?)
        .map_err(|_| anyhow::anyhow!("Configuration incompatible"))?;
    let exclusions: Vec<_> = config
        .backup
        .exclude
        .iter()
        .filter_map(|s| s.strip_prefix("mcp-data/")?.strip_suffix("/**"))
        .map(|s| Path::new("data/mcp-data").join(s))
        .collect();
    let files = inventory(root, &exclusions)?;
    let plain = stage.join("snapshot.zip");
    let mut zip = ZipWriter::new(File::create(&plain)?);
    let mut databases = vec![];
    for (relative, stamp) in &files {
        let src = root.join(relative);
        let source = if database(relative) {
            let dest = stage.join(relative.file_name().context("base")?);
            let db = read_database(&src)?;
            let version = db.query_row("pragma data_version", [], |r| r.get::<_, i64>(0))?;
            databases.push((db, version));
            snapshot(&src, &dest)?;
            dest
        } else {
            src
        };
        zip.start_file(
            relative.to_str().context("nom")?,
            SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .large_file(true)
                .unix_permissions(0o600 | stamp.mode),
        )?;
        let mut input = File::open(source)?;
        ensure!(input.metadata()?.ino() == stamp.inode || database(relative));
        io::copy(&mut input, &mut zip)?;
    }
    zip.finish()?.sync_all()?;
    for (db, version) in databases {
        ensure!(
            version == db.query_row("pragma data_version", [], |r| r.get::<_, i64>(0))?,
            "Écritures concurrentes, recommencer"
        );
    }
    ensure!(
        files == inventory(root, &exclusions)?,
        "Profil modifié pendant la copie"
    );
    archive::seal(&plain, out, pass)?;
    File::open(out)?.sync_all()?;
    Ok(())
}

pub fn create(root: &Path, out: &Path, key: &Path) -> Result<()> {
    profile(root)?;
    let parent = out.parent().context("dépôt")?;
    private(parent)?;
    ensure!(
        !parent.starts_with(root)
            && !out.try_exists()?
            && !out.is_symlink()
            && !key.starts_with(root)
    );
    let stage = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)?;
    let sealed = stage.path().join("sealed");
    seal(root, stage.path(), &sealed, &password(key)?)?;
    extract(&sealed, key)?;
    fs::hard_link(&sealed, out)?;
    Ok(())
}

pub fn extract(src: &Path, key: &Path) -> Result<TempDir> {
    let parent = src.parent().context("dépôt")?;
    private(parent)?;
    ensure!(src.canonicalize()? == src && src.is_file());
    let stage = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)?;
    let plain = stage.path().join("profile.zip");
    archive::open(src, &plain, &password(key)?)?;
    let mut zip = ZipArchive::new(File::open(plain)?)?;
    ensure!(zip.len() <= MAX_FILES);
    let dest = tempfile::Builder::new()
        .prefix("restore-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)?;
    fs::set_permissions(dest.path(), fs::Permissions::from_mode(0o700))?;
    let mut remaining = MAX_BYTES;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        let rel = entry.enclosed_name().context("entrée non relative")?;
        ensure!(entry.is_file() && !entry.is_symlink() && entry.size() <= remaining);
        let mode = entry.unix_mode().unwrap_or(0o600) & 0o700;
        let path = dest.path().join(rel);
        fs::create_dir_all(path.parent().context("parent")?)?;
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .mode(mode | 0o600)
            .open(path)?;
        let size = entry.size();
        ensure!(io::copy(&mut entry.take(size + 1), &mut file)? == size);
        remaining -= size;
    }
    profile(dest.path())?;
    for p in [DB, LEDGER] {
        let path = dest.path().join(p);
        if path.exists() {
            integrity(&path)?
        }
    }
    Ok(dest)
}

#[test]
fn authenticated_snapshot_survives_wal_and_rejects_links_and_damage() -> Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().canonicalize()?;
    let root = dir.join("profile");
    for p in ["data", "companion", "config", "state"] {
        fs::create_dir_all(root.join(p))?;
    }
    for p in [&dir, &root] {
        fs::set_permissions(p, fs::Permissions::from_mode(0o700))?;
    }
    fs::write(root.join(".penelope-v2"), "2\n")?;
    fs::write(
        root.join("config/config.toml"),
        "[backup]\nexclude=['mcp-data/private/**']",
    )?;
    fs::create_dir_all(root.join("data/mcp-data/private"))?;
    fs::write(root.join("data/mcp-data/private/file"), "excluded")?;
    let key = dir.join("key");
    fs::write(&key, [1; 32])?;
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600))?;
    let database = Connection::open(root.join(DB))?;
    database.execute_batch(
        "PRAGMA journal_mode=wal; create table test(id);insert into test values(42)",
    )?;
    Connection::open(root.join(LEDGER))?.execute_batch("create table receipts(id)")?;
    let out = dir.join("backup.enc");
    symlink(&key, root.join("link"))?;
    assert!(create(&root, &out, &key).is_err());
    fs::remove_file(root.join("link"))?;
    create(&root, &out, &key)?;
    let copy = extract(&out, &key)?;
    assert!(!copy.path().join("data/mcp-data/private").exists());
    assert!(copy.path().join(LEDGER).exists());
    assert_eq!(
        read_database(&copy.path().join(DB))?
            .query_row("select id from test", [], |r| r.get::<_, i64>(0))?,
        42
    );
    assert!(create(&root, &out, &key).is_err());
    File::options().write(true).open(&out)?.set_len(100)?;
    assert!(extract(&out, &key).is_err());
    Ok(())
}
