//! Démarrage hors ligne, sans composition du daemon ni résolution de secrets.
use super::{Cli, CliError, CliResult, json, output};
use penelope_app::{bus::Origin, ports::Messenger, testing::RecordingMessenger};
use penelope_kernel::{Config, SharedClock, TestClock, clock::system_clock, time::Timestamp};
use penelope_platform::dirs::{Directories, RootedDirs, open_v2};
use penelope_store::Store;
use std::fs;
use std::io::Write;
use std::sync::Arc;

pub(super) struct Profile {
    dirs: RootedDirs,
    pub cfg: Config,
    pub store: Store,
    pub channel: RecordingMessenger,
}

pub(super) fn clock(now: Option<Timestamp>) -> SharedClock {
    match now {
        Some(now) => Arc::new(TestClock::new(now.as_millisecond())),
        None => system_clock(),
    }
}

pub(super) fn profile(cli: &Cli) -> CliResult<Profile> {
    let root = cli
        .home
        .as_deref()
        .ok_or_else(|| CliError::Usage("V2 exige --home avec une racine V2 absolue".into()))?;
    let dirs = open_v2(root).map_err(|e| CliError::Io(e.to_string()))?;
    let config = dirs.config_file();
    if !config
        .try_exists()
        .map_err(|e| CliError::Io(e.to_string()))?
    {
        fs::File::create_new(&config)
            .and_then(|mut file| file.write_all(b"# Profil V2 hors ligne\n"))
            .map_err(|e| CliError::Io(e.to_string()))?;
    }
    let raw = fs::read_to_string(&config).map_err(|e| CliError::Io(e.to_string()))?;
    let cfg = Config::from_toml(&raw).map_err(|e| CliError::Validation(e.to_string()))?;
    let store = Store::open(dirs.db_path()).map_err(|e| CliError::Io(e.to_string()))?;
    Ok(Profile {
        dirs,
        cfg,
        store,
        channel: RecordingMessenger::default(),
    })
}

pub(super) async fn run(cli: &Cli) -> CliResult<()> {
    let Profile {
        dirs,
        store,
        channel,
        ..
    } = profile(cli)?;
    let config = dirs.config_file();
    let cursor = store
        .read_blocking(|conn| penelope_store::kv_get(conn, "tg.offset"))
        .map_err(|e| CliError::Io(e.to_string()))?;

    channel
        .send_text(&Origin::Cli, "Profil V2 prêt hors ligne")
        .await
        .map_err(CliError::Io)?;
    output::print(
        &json!({
            "messages": channel.texts(),
            "config": config,
            "data": dirs.data(),
            "database": dirs.db_path(),
            "socket": dirs.socket_path(),
            "locks": dirs.state().join("locks"),
            "cursor_present": cursor.is_some(),
        }),
        cli.json,
    );
    Ok(())
}
