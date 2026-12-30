//! Profil de chantier V2. Les emplacements historiques ne servent qu'au refus.
use super::{Dir, Directories, RootedDirs};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

const MARKER: &str = ".penelope-v2";

fn refuse(path: &Path) -> io::Error {
    io::Error::new(
        ErrorKind::InvalidInput,
        format!("destination V2 non isolée : {}", path.display()),
    )
}

// Conserver le suffixe absent sans rater un lien dans un parent (dont /tmp sur Mac).
fn physical(path: &Path) -> io::Result<PathBuf> {
    let path = std::env::current_dir()?.join(path);
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(refuse(&path));
    }
    for parent in path.ancestors() {
        match fs::symlink_metadata(parent) {
            Ok(_) => {
                return Ok(parent
                    .canonicalize()?
                    .join(path.strip_prefix(parent).unwrap()));
            }
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
    }
    Err(refuse(&path))
}

fn overlaps(root: &Path, legacy: &Path) -> bool {
    // Refuser aussi les variantes de casse pour les destinations encore absentes sur APFS.
    let a = PathBuf::from(root.to_string_lossy().to_lowercase());
    let b = PathBuf::from(legacy.to_string_lossy().to_lowercase());
    a.starts_with(&b) || b.starts_with(&a)
}

// Vérifier aussi les fichiers SQLite auxiliaires et les sous-répertoires avant
// ensure_all : même une création sans rapport ne doit précéder un refus.
fn check_tree(path: &Path, socket: Option<&Path>) -> io::Result<()> {
    for entry in fs::read_dir(path)? {
        let path = entry?.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            check_tree(&path, socket)?;
        } else {
            #[cfg(unix)]
            if socket == Some(path.as_path())
                && std::os::unix::fs::FileTypeExt::is_socket(&meta.file_type())
            {
                continue;
            }
            if !meta.is_file() {
                return Err(refuse(&path));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(refuse(&path));
                }
            }
        }
    }
    Ok(())
}

/// Ouvre une racine dédiée, vide au premier démarrage. Aucun repli sur la V1.
/// Le profil et ses parents doivent rester sous le contrôle de l'appelant :
/// la vérification ne protège pas d'un remplacement concurrent des chemins.
pub fn open_v2(root: &Path) -> crate::Result<RootedDirs> {
    validated(root, false)
}

/// Le seul fichier spécial accepté du profil déjà démarré est la socket RPC.
pub fn connect_v2(root: &Path) -> crate::Result<RootedDirs> {
    if !root.join(MARKER).is_file() {
        return Err(refuse(root).into());
    }
    validated(root, true)
}

fn validated(root: &Path, live: bool) -> crate::Result<RootedDirs> {
    if !root.is_absolute() || root.is_symlink() {
        return Err(refuse(root).into());
    }
    let resolved = physical(root)?;
    let separate = |legacy: &Path| -> io::Result<()> {
        if overlaps(root, legacy) || overlaps(&resolved, &physical(legacy)?) {
            return Err(refuse(root));
        }
        Ok(())
    };
    // Un lien peut aussi partir de la V1, y compris d'un fichier individuel.
    let check_legacy = |dirs: &dyn Directories| -> io::Result<()> {
        for dir in Dir::ALL {
            separate(&dirs.resolve(dir))?;
        }
        separate(&dirs.config_file())?;
        separate(&dirs.socket_path())?;
        separate(&dirs.state().join("locks"))?;
        separate(&dirs.state().join("cursors"))?;
        let db = dirs.db_path();
        separate(&db)?;
        for extension in ["db-wal", "db-shm", "db-journal"] {
            separate(&db.with_extension(extension))?;
        }
        Ok(())
    };
    check_legacy(crate::backend::native_directories()?.as_ref())?;
    if let Some(home) = std::env::var_os("PENELOPE_HOME").filter(|s| !s.is_empty()) {
        let legacy = RootedDirs::new(home);
        separate(legacy.root())?;
        check_legacy(&legacy)?;
    }
    let root = resolved;
    // Une ancienne racine --home peut ne plus être déclarée dans l'environnement.
    for parent in root.ancestors().skip(1) {
        let dirs = RootedDirs::new(parent);
        if dirs.config_file().try_exists()?
            || dirs.db_path().try_exists()?
            || parent.join(MARKER).try_exists()?
        {
            return Err(refuse(&root).into());
        }
    }

    let marker = root.join(MARKER);
    if root.try_exists()? && fs::read_dir(&root)?.next().transpose()?.is_some() {
        if fs::symlink_metadata(&marker).is_err() {
            return Err(refuse(&root).into());
        }
        let socket = RootedDirs::new(root.clone()).socket_path();
        check_tree(&root, live.then_some(&socket))?;
        if fs::read(&marker)? != b"2\n" {
            return Err(refuse(&root).into());
        }
    } else {
        fs::create_dir_all(&root)?;
        use std::io::Write;
        fs::File::create_new(marker)?.write_all(b"2\n")?;
    }
    let dirs = RootedDirs::new(root);
    dirs.ensure_all()?;
    Ok(dirs)
}
