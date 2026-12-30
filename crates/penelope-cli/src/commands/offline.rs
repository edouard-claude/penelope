//! Les commandes hors daemon : elles marchent sans socket, pour l'édition en SSH et la
//! CI (`paths`, `doctor`, `config validate`, `eval`, `eval`, `secret set`) et pour
//! le service lui-même (`install`, `start`, `stop`, `uninstall`). `secret set` confie
//! toutefois la valeur au daemon quand il répond (#252).

use super::*;

/// Suite d'évaluation depuis les sources : `cargo test` avec le filtre de la suite.
pub(super) async fn eval_local(suite: &str) -> CliResult<()> {
    let Some((sub, args)) = penelope_evals::suites::cargo_filter(suite) else {
        let known: Vec<String> = penelope_evals::suites::all_suites()
            .into_iter()
            .map(|s| s.name.to_string())
            .collect();
        return Err(CliError::Usage(format!(
            "suite inconnue : `{suite}` (suites : {})",
            known.join(", ")
        )));
    };
    let needed = penelope_evals::suites::required_env(suite);
    if !needed.is_empty() {
        let missing: Vec<&str> = needed
            .iter()
            .copied()
            .filter(|v| {
                std::env::var(v)
                    .map(|x| x.trim().is_empty())
                    .unwrap_or(true)
            })
            .collect();
        if !missing.is_empty() {
            return Err(CliError::Usage(format!(
                "suite réseau `{suite}` : variable(s) à exporter d'abord : {}",
                missing.join(", ")
            )));
        }
        eprintln!("⚠️ suite réseau `{suite}` : services réels, appels facturés.");
    }
    let root = std::env::var("PENELOPE_SOURCE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_default());
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    if !manifest.contains("[workspace]") || !root.join("crates/penelope-evals").exists() {
        return Err(CliError::Usage(
            "à lancer depuis le dépôt de Pénélope (ou `PENELOPE_SOURCE_DIR`)".into(),
        ));
    }
    let status = tokio::process::Command::new("cargo")
        .arg(sub)
        .args(&args)
        .current_dir(&root)
        .status()
        .await
        .map_err(|e| CliError::Io(format!("cargo : {e}")))?;
    if status.success() {
        println!("✅ suite `{suite}` verte");
        Ok(())
    } else {
        Err(CliError::Validation(format!("suite `{suite}` en échec")))
    }
}

pub(super) fn paths(cli: &Cli) -> CliResult<()> {
    let dirs = penelope_platform::resolve_directories(cli.home.clone())
        .map_err(|e| CliError::Io(e.to_string()))?;
    let v = json!({
        "config": dirs.config(),
        "data": dirs.data(),
        "state": dirs.state(),
        "logs": dirs.logs(),
        "cache": dirs.cache(),
        "db": dirs.db_path(),
        "socket": dirs.socket_path(),
        "vault": dirs.vault(),
        "skills": dirs.skills(),
        "templates": dirs.templates(),
        "mcp.d": dirs.mcp_d(),
    });
    output::print(&v, cli.json);
    Ok(())
}

/// `penelope secret set <nom>` : la valeur vient de l'entrée standard, jamais d'un
/// argument, et n'est **jamais** réaffichée.
pub(super) async fn set_secret(cli: &Cli, name: String) -> CliResult<()> {
    penelope_platform::validate_secret_name(&name).map_err(|e| CliError::Usage(e.to_string()))?;

    let raw = penelope_platform::terminal::read_secret(&format!(
        "Colle la valeur de `{name}` puis Entrée (rien ne s'affiche) : "
    ))
    .map_err(|e| CliError::Io(format!("lecture de la valeur : {e}")))?;
    // Un copier-coller traîne presque toujours un retour à la ligne ou une espace.
    let value = raw.trim();
    if value.is_empty() {
        return Err(CliError::Usage(format!(
            "valeur vide : relancer `penelope secret set {name}` et coller la valeur à \
             l'invite"
        )));
    }

    let dirs = penelope_platform::resolve_directories(cli.home.clone())
        .map_err(|e| CliError::Io(e.to_string()))?;
    let out = store_secret(&dirs.socket_path(), &name, value, || {
        dirs.ensure_all().map_err(|e| CliError::Io(e.to_string()))?;
        penelope_platform::backend::secret_store(dirs.as_ref())
            .map_err(|e| CliError::Io(e.to_string()))
    })
    .await?;
    output::print(&out, cli.json);
    Ok(())
}

/// `penelope secret import <projet>` (#350) : un bloc collé, découpé sans modèle, rangé
/// nom par nom ; seuls les noms et les numéros de lignes illisibles sont affichés.
pub(super) async fn import_secrets(cli: &Cli, project: String) -> CliResult<()> {
    let raw = penelope_platform::terminal::read_secret_block(&format!(
        "Colle le bloc de `{project}` puis Ctrl-D (rien ne s'affiche) :\n"
    ))
    .map_err(|e| CliError::Io(format!("lecture du bloc : {e}")))?;
    let parsed =
        penelope_platform::secrets::import::parse_block(&project, &raw).map_err(CliError::Usage)?;
    drop(raw);
    let dirs = penelope_platform::resolve_directories(cli.home.clone())
        .map_err(|e| CliError::Io(e.to_string()))?;
    let mut stored = Vec::new();
    for (name, value) in &parsed.entries {
        store_secret(&dirs.socket_path(), name, value, || {
            dirs.ensure_all().map_err(|e| CliError::Io(e.to_string()))?;
            penelope_platform::backend::secret_store(dirs.as_ref())
                .map_err(|e| CliError::Io(e.to_string()))
        })
        .await?;
        stored.push(name.clone());
    }
    output::print(
        &json!({"project": project, "stored": stored, "unread_lines": parsed.unread}),
        cli.json,
    );
    Ok(())
}

/// Enregistre un secret par le daemon s'il répond, sinon directement (#252).
///
/// En SSH, le Trousseau de connexion est verrouillé pour la CLI ; le daemon, lancé par
/// launchd dans la session graphique, y a accès. La valeur ne passe que par la socket
/// locale (0600, jeton de session). Un daemon qui répond mais refuse n'entraîne pas
/// d'écriture directe : son erreur est rendue telle quelle.
pub(super) async fn store_secret(
    socket: &std::path::Path,
    name: &str,
    value: &str,
    direct: impl FnOnce() -> CliResult<Box<dyn penelope_platform::SecretStore>>,
) -> CliResult<Value> {
    match call(socket, m::SECRET_SET, json!({"name": name, "value": value})).await {
        Ok(_) => {
            let backend = call(socket, m::SECRET_BACKEND, json!({}))
                .await
                .ok()
                .and_then(|v| v["backend"].as_str().map(str::to_string));
            return Ok(json!({
                "name": name,
                "via": "daemon",
                "backend": backend,
                "bytes": value.len(),
                "stored": true,
            }));
        }
        Err(CliError::DaemonUnreachable(_)) => {}
        Err(e) => return Err(e),
    }
    let store = direct()?;
    store.set(name, value).map_err(|e| match e {
        penelope_platform::PlatformError::SecretLocked(_) => CliError::Io(format!(
            "{e}\n→ le Trousseau est verrouillé pour cette session (SSH) : démarrer le \
             daemon (`penelope start`), qui y a accès, puis relancer \
             `penelope secret set {name}`\n→ ou le déverrouiller pour cette session : \
             `{}`, puis relancer",
            penelope_platform::KEYCHAIN_UNLOCK_COMMAND
        )),
        e => CliError::Io(e.to_string()),
    })?;
    Ok(json!({
        "name": name,
        "via": "direct",
        "backend": store.backend(),
        "bytes": value.len(),
        "stored": true,
    }))
}

/// `doctor` en deux temps (issue #99) : ce qui se vérifie sans le daemon d'abord, puis
/// ses propres contrôles. Un daemon muet ou absent est un contrôle en échec, en tête du
/// rapport, pas une commande qui pend.
pub(super) async fn doctor(cli: &Cli) -> CliResult<()> {
    use penelope_kernel::api::DoctorCheck;
    let dirs = penelope_platform::resolve_directories(cli.home.clone())
        .map_err(|e| CliError::Io(e.to_string()))?;
    let socket = dirs.socket_path();
    let mut checks: Vec<DoctorCheck> = Vec::new();

    let remote = call(&socket, m::DOCTOR, json!({})).await;
    checks.push(match &remote {
        Ok(_) => DoctorCheck::ok("daemon", "Daemon", "répond"),
        Err(e @ CliError::DaemonUnresponsive(_)) => DoctorCheck::fail(
            "daemon",
            "Daemon",
            e.to_string(),
            Some("penelope restart".into()),
        )
        .critical(),
        Err(e) => DoctorCheck::fail(
            "daemon",
            "Daemon",
            e.to_string(),
            Some("penelope start".into()),
        )
        .critical(),
    });
    checks.push(DoctorCheck::ok(
        "binary",
        "Binaire",
        format!("penelope {}", env!("CARGO_PKG_VERSION")),
    ));
    let config = dirs.config_file();
    checks.push(match std::fs::read_to_string(&config) {
        // Les clés ignorées sont dites par le contrôle du daemon, pas par le journal (#469).
        Ok(raw) => match penelope_kernel::Config::read(&raw) {
            Ok((cfg, _)) => match cfg.validate() {
                Ok(()) => DoctorCheck::ok("config.file", "Fichier de configuration", "valide"),
                Err(e) => DoctorCheck::fail(
                    "config.file",
                    "Fichier de configuration",
                    e.to_string(),
                    Some("penelope config validate".into()),
                ),
            },
            Err(e) => DoctorCheck::fail(
                "config.file",
                "Fichier de configuration",
                e.to_string(),
                Some("penelope config validate".into()),
            )
            .critical(),
        },
        Err(e) => DoctorCheck::fail(
            "config.file",
            "Fichier de configuration",
            format!("{} : {e}", config.display()),
            None,
        ),
    });
    if let Ok(v) = remote {
        let from_daemon: Vec<DoctorCheck> = serde_json::from_value(v).unwrap_or_default();
        checks.extend(from_daemon);
    }
    if cli.json {
        output::print(&json!(checks), true);
    } else {
        print!("{}", penelope_ops::doctor::render(&checks));
    }
    if checks.iter().any(|c| !c.ok && c.severity == "error") {
        return Err(CliError::Validation(
            "des contrôles critiques sont en échec".into(),
        ));
    }
    Ok(())
}

pub(super) fn validate_config(cli: &Cli, file: Option<PathBuf>) -> CliResult<()> {
    let path = match file {
        Some(p) => p,
        None => penelope_platform::resolve_directories(cli.home.clone())
            .map_err(|e| CliError::Io(e.to_string()))?
            .config_file(),
    };
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| CliError::Io(format!("{} : {e}", path.display())))?;
    // Tolérant comme le daemon (#76) : une clé inconnue est nommée, pas fatale.
    let (cfg, ignored) =
        penelope_kernel::Config::read(&raw).map_err(|e| CliError::Validation(e.to_string()))?;
    cfg.validate()
        .map_err(|e| CliError::Validation(e.to_string()))?;
    for k in &ignored.retired {
        let why = penelope_kernel::config::retired(k).unwrap_or_default();
        println!("⚠️ clé retirée : {why}. Pour l'ôter : `penelope config unset {k}`");
    }
    for k in &ignored.unknown {
        println!(
            "⚠️ clé ignorée par cette version : {k} (écrite par une version plus récente, ou \
             faute de frappe)"
        );
    }
    let found = penelope_kernel::coherence::contradictions(&cfg);
    let refusals: Vec<String> = found
        .iter()
        .filter(|c| c.gravity == penelope_kernel::coherence::Gravity::Refus)
        .map(|c| format!("{} ({})", c.message, c.keys.join(", ")))
        .collect();
    if !refusals.is_empty() {
        return Err(CliError::Validation(format!(
            "réglages qui s'annulent :\n- {}",
            refusals.join("\n- ")
        )));
    }
    for c in &found {
        println!("⚠️ {} ({})", c.message, c.keys.join(", "));
    }
    output::ok(&format!("{} est valide", path.display()), cli.json);
    Ok(())
}

/// `penelope config unset <clé>…` (#469) : le fichier est réécrit sans ces clés, tout ou
/// rien, puis relu par le daemon s'il tourne. Sans daemon, la commande suffit : c'est ce
/// qu'on lance pour ôter une clé retirée que `doctor` nomme.
pub(super) async fn unset_config(cli: &Cli, keys: &[String]) -> CliResult<()> {
    let dirs = penelope_platform::resolve_directories(cli.home.clone())
        .map_err(|e| CliError::Io(e.to_string()))?;
    let file = dirs.config_file();
    penelope_kernel::config::unset_keys(&file, keys)
        .map_err(|e| CliError::Validation(e.to_string()))?;
    let reloaded = call(&dirs.socket_path(), m::CONFIG_RELOAD, json!({}))
        .await
        .is_ok();
    output::ok(
        &format!(
            "{} retirée(s) de {}{}",
            keys.join(", "),
            file.display(),
            if reloaded {
                ", relu par le daemon"
            } else {
                " (daemon absent : lu au prochain démarrage)"
            }
        ),
        cli.json,
    );
    Ok(())
}

pub(super) fn service(cli: &Cli) -> CliResult<()> {
    let dirs = penelope_platform::resolve_directories(cli.home.clone())
        .map_err(|e| CliError::Io(e.to_string()))?;
    let mgr = penelope_platform::backend::service_manager(dirs.as_ref())
        .map_err(|e| CliError::Io(e.to_string()))?;
    let exe = std::env::current_exe().map_err(|e| CliError::Io(e.to_string()))?;

    let out = match cli.command {
        Command::Install => {
            let p = mgr
                .install(&exe, cli.home.as_deref())
                .map_err(|e| CliError::Io(e.to_string()))?;
            json!({"installed": true, "unit": p, "mechanism": mgr.mechanism()})
        }
        Command::Uninstall => {
            mgr.uninstall().map_err(|e| CliError::Io(e.to_string()))?;
            json!({"uninstalled": true})
        }
        Command::Start => {
            mgr.start().map_err(|e| CliError::Io(e.to_string()))?;
            json!({"started": true})
        }
        Command::Stop => {
            mgr.stop().map_err(|e| CliError::Io(e.to_string()))?;
            json!({"stopped": true})
        }
        _ => unreachable!("routage service"),
    };
    output::print(&out, cli.json);
    Ok(())
}

/// Le filtre est hérité par les processus enfants et installé avant les connecteurs.
pub(super) fn isolate_network(path: &std::path::Path) -> crate::client::CliResult<()> {
    use crate::client::CliError;
    if !path.exists() {
        return Ok(());
    }
    let source = std::fs::read_to_string(path).map_err(|e| CliError::Io(e.to_string()))?;
    let (cfg, _) =
        penelope_kernel::Config::read(&source).map_err(|e| CliError::Io(e.to_string()))?;
    if !cfg.offline() {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt;
        const MARK: &str = "PENELOPE_OFFLINE_PID";
        if std::env::var(MARK).ok() == Some(std::process::id().to_string()) {
            return Ok(());
        }
        let exe = std::env::current_exe().map_err(|e| CliError::Io(e.to_string()))?;
        let err=std::process::Command::new("/usr/bin/sandbox-exec")
            .args(["-p",r#"(version 1)(allow default)(deny network-outbound (remote ip "*:*"))(allow network-outbound (remote ip "localhost:*"))(deny network-inbound (local ip "*:*"))"#])
            .arg(exe).args(std::env::args_os().skip(1)).env(MARK,std::process::id().to_string()).exec();
        Err(CliError::Io(err.to_string()))
    }
    #[cfg(not(target_os = "macos"))]
    Err(CliError::Io(
        "isolation réseau indisponible sur ce système".into(),
    ))
}
