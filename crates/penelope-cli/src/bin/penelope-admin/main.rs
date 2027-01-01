#![forbid(unsafe_code)]
use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use penelope_store::rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};
mod migrate;
mod service;
mod snapshot;
mod surface;

#[derive(Parser)]
struct Args {
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Reconcile an offline V1 database. Dry run unless an encrypted backup is requested.
    Migrate {
        source: PathBuf,
        profile: PathBuf,
        #[arg(long, requires = "key")]
        apply: Option<PathBuf>,
        #[arg(long, requires = "apply")]
        key: Option<PathBuf>,
    },
    Service {
        operation: String,
        targets: Vec<String>,
    },
    Surface {
        profile: PathBuf,
        base: PathBuf,
    },
    /// Capture an encrypted profile including the companion receipt ledger.
    Backup {
        profile: PathBuf,
        archive: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    /// Verify authentication, extraction and SQLite integrity in a private copy.
    Verify {
        archive: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    /// Extract to a fresh private directory. Never start services.
    Restore {
        archive: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
}

const DB: &str = "data/penelope.db";
const LEDGER: &str = "companion/local.sqlite";
fn private(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute() && path.canonicalize()? == path && path.metadata()?.mode() & 0o077 == 0,
        "Chemin privé absolu requis"
    );
    Ok(())
}
fn profile(root: &Path) -> Result<()> {
    private(root)?;
    let marker = root.join(".penelope-v2");
    ensure!(
        !marker.is_symlink()
            && marker.metadata()?.len() == 2
            && fs::read(marker)? == b"2\n"
            && root.join(DB).canonicalize()? == root.join(DB),
        "Profil V2 requis"
    );
    Ok(())
}
fn read_database(path: &Path) -> Result<Connection> {
    ensure!(path.is_file() && path.canonicalize()? == path);
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_secs(3))?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    Ok(db)
}
fn integrity(path: &Path) -> Result<()> {
    let db = read_database(path)?;
    ensure!(
        db.query_row("pragma integrity_check", [], |r| r.get::<_, String>(0))? == "ok"
            && !db.prepare("pragma foreign_key_check")?.exists([])?,
        "Intégrité SQLite"
    );
    Ok(())
}
fn main() -> Result<()> {
    match Args::parse().action {
        Action::Migrate {
            source,
            profile,
            apply,
            key,
        } => migrate::run(&source, &profile, apply.zip(key))?,
        Action::Service { operation, targets } => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(service::run(&operation, targets))?,
        Action::Surface { profile, base } => tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?
            .block_on(surface::serve(profile, base))?,
        Action::Backup {
            profile,
            archive,
            key,
        } => snapshot::create(&profile, &archive, &key)?,
        Action::Verify { archive, key } => {
            snapshot::extract(&archive, &key)?;
            println!("OK");
        }
        Action::Restore { archive, key } => {
            let dir = snapshot::extract(&archive, &key)?;
            println!("{}", dir.keep().display());
        }
    }
    Ok(())
}
