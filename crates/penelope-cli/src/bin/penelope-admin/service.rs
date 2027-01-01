use super::*;
use anyhow::bail;
use penelope_platform::session::{self, checked};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt},
};
use tokio::{
    net::{TcpStream, UnixStream},
    process::Command,
    time::{sleep, timeout},
};
mod models;
mod monitor;

fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("parent")?;
    ensure!(parent.canonicalize()? == parent && !path.is_symlink());
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}
fn document(path: &Path) -> Result<Value> {
    ensure!(path.canonicalize()? == path && path.metadata()?.len() < 4 << 20);
    if path.extension().is_some_and(|s| s == "toml") {
        toml::from_str(&fs::read_to_string(path)?).map_err(|_| anyhow::anyhow!("TOML invalide"))
    } else {
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
}
fn inference_allowed(cfg: &Value, active: bool) -> bool {
    let h = &cfg["models"]["routing"]["hybrid"];
    let providers = &cfg["providers"];
    let cloud = &providers["openrouter"];
    if providers["codex"]["enabled"] == true {
        return false;
    }
    match h["mode"].as_str() {
        Some("offline" | "local_only") => cloud["enabled"] == false,
        Some("balanced") => {
            let plan_only = cloud["enabled"] == false
                && h["cloud"].as_str().unwrap_or_default().is_empty()
                && h["prefer_cloud"] != true
                && h["chatgpt"].as_str().is_some_and(|id| {
                    id.strip_prefix("codex:")
                        .is_some_and(|slug| !slug.is_empty())
                });
            let router = cloud["enabled"] == true
                && cloud["base_url"]
                    .as_str()
                    .unwrap_or("https://openrouter.ai/api/v1")
                    .trim_end_matches('/')
                    == "https://openrouter.ai/api/v1"
                && h["cloud"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("openrouter:"))
                && h["max_usd_per_million"].as_f64().is_some_and(|n| n > 0.);
            active
                && (plan_only || router)
                && h["export_projects"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
        }
        _ => false,
    }
}
fn label(job: &str) -> String {
    format!("local.penelope.v2.{job}")
}
fn port(job: &str) -> u16 {
    match job {
        "mlx" => 18282,
        "audio" => 18283,
        "surface" => 18284,
        "telegram" => 18285,
        _ => 18277,
    }
}
struct Installation {
    home: PathBuf,
    base: PathBuf,
    root: PathBuf,
    active: bool,
    bot: bool,
    cfg: Value,
}
impl Installation {
    fn open(home: PathBuf) -> Result<Self> {
        let base = home.join(".local/penelope-v2");
        let root = home.join(".penelope-v2-local");
        profile(&root)?;
        private(&base)?;
        let owner = home.metadata()?.uid();
        ensure!(base.metadata()?.uid() == owner && root.metadata()?.uid() == owner);
        let active = base.join("activated.json").try_exists()?;
        let bot = base.join("telegram/enabled").is_file();
        let cfg = document(&root.join("config/config.toml"))?;
        Ok(Self {
            home,
            base,
            root,
            active,
            bot,
            cfg,
        })
    }
    fn jobs(&self) -> Vec<&'static str> {
        let mut jobs = vec![];
        for engine in ["mlx", "audio"] {
            if self.base.join(format!("runtime/{engine}")).is_file() {
                jobs.push(engine);
            }
        }
        if self.bot {
            jobs.push("telegram");
        }
        jobs.extend(["daemon", "surface"]);
        jobs
    }
    fn required_denials(&self) -> Vec<String> {
        let legacy = session::legacy(&self.home);
        let mut paths = vec![legacy.clone(), legacy.with_file_name("PenelopeSync")];
        paths.extend(["master", "backups", "telegram", "logs"].map(|p| self.base.join(p)));
        let mut denied: Vec<_> = [
            "{data}/penelope.db",
            "{data}/secrets.enc",
            "{data}/mcp.d",
            "{data}/hooks.d",
            "{config}",
            "{state}",
        ]
        .map(String::from)
        .into();
        for path in [
            ".ssh",
            ".aws",
            ".gnupg",
            ".config/gh",
            ".netrc",
            ".kube",
            ".docker/config.json",
        ] {
            paths.push(self.home.join(path));
            denied.push(format!("~/{path}"));
        }
        denied.extend(paths.into_iter().map(|p| p.display().to_string()));
        denied
    }
    fn environment(&self, job: &str) -> Result<Value> {
        let base = &self.base;
        let root = &self.root;
        let mut env = json!({"HOME":base.join("home"),"TMPDIR":base.join("tmp"),"PATH":"/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin","LANG":"fr_FR.UTF-8","HF_HUB_OFFLINE":"1","TRANSFORMERS_OFFLINE":"1","HF_HUB_DISABLE_TELEMETRY":"1"});
        if job == "telegram" {
            return Ok(json!({}));
        }
        if job == "surface" || job == "daemon" {
            env["PENELOPE_HOME"] = json!(root);
            env["PENELOPE_V2_HOME"] = json!(root);
        }
        if job == "mlx" && self.active {
            env["PENELOPE_MLX_TOOLS"] = json!("1");
        }
        if job != "daemon" {
            return Ok(env);
        }
        if self.base.join("runtime/mlx").is_file() {
            models::arguments(self, "mlx")?;
            env["PENELOPE_MLX_COUNT"] = json!("1");
        }
        env["PENELOPE_SECRETS"] = json!("file");
        env["PENELOPE_MASTER_KEY_FILE"] = json!(base.join("master"));
        let restricted = "git_push,workflow_start,workflow_control,read_terminal";
        env["PENELOPE_DISABLED_TOOLS"] =
            json!(format!("shell_exec,config_set,git_clone,{restricted}"));
        if !self.active {
            return Ok(env);
        }
        let home = self.home.display();
        env["PATH"] = json!(format!(
            "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:{home}/.local/bin:{home}/go/bin:{home}/.cargo/bin"
        ));
        env["npm_config_offline"] = json!("true");
        env["PENELOPE_KEYCHAIN_HOME"] = json!(self.home);
        let parity = base.join("parity.json");
        if !parity.try_exists()? {
            return Ok(env);
        }
        private(&parity)?;
        let report = document(&parity)?;
        let sandbox = &self.cfg["sandbox"];
        ensure!(
            matches!(report["profile"].as_str(), Some("workspace-write" | "full"))
                && sandbox["default_profile"] == report["profile"]
                && sandbox["shell_network"] == false,
            "Droits incompatibles"
        );
        if report["profile"] == "full" {
            let mut hash = Sha256::new();
            std::io::copy(
                &mut fs::File::open(base.join("bin/penelope-v2"))?,
                &mut hash,
            )?;
            ensure!(
                report["network_guard"] == format!("{:x}", hash.finalize()),
                "Empreinte réseau non attestée"
            );
            let legacy = session::legacy(&self.home);
            let mut paths = vec![
                legacy.clone(),
                legacy.with_file_name("PenelopeSync"),
                parity,
            ];
            paths.extend(
                [
                    "master",
                    "backups",
                    "telegram",
                    "logs",
                    "tmp",
                    "bin",
                    "runtime",
                    "whatsapp.sparsebundle",
                ]
                .map(|s| base.join(s)),
            );
            paths.extend(
                [
                    "config",
                    "state",
                    "data/mcp-data",
                    "data/mcp.d",
                    "data/hooks.d",
                    "data/secrets.enc",
                    DB,
                    "data/penelope.db-wal",
                    "data/penelope.db-shm",
                ]
                .map(|s| root.join(s)),
            );
            env["PENELOPE_SHELL_HOME"] = json!(self.home);
            env["PENELOPE_SHELL_PROTECT"] =
                json!(std::env::join_paths(paths)?.to_str().context("chemin")?);
            env["GH_CONFIG_DIR"] = json!(self.home.join(".config/gh"));
        }
        env["PENELOPE_DISABLED_TOOLS"] = json!(restricted);
        Ok(env)
    }
    async fn guard(&self) -> Result<()> {
        let cfg = &self.cfg;
        let file = self.root.join("config/config.toml");
        penelope_kernel::Config::from_toml(&fs::read_to_string(file)?)
            .map_err(|_| anyhow::anyhow!("Configuration invalide"))?;
        ensure!(
            inference_allowed(cfg, self.active)
                && cfg["webhooks"]["listen"] == ""
                && cfg["providers"]["local"]["base_url"] == "http://127.0.0.1:18282/v1"
                && cfg["providers"]["extra"]["audio"]["base_url"] == "http://127.0.0.1:18283/v1"
                && cfg["mcp"]["callback_port"] == 18277,
            "Profil de coexistence incompatible"
        );
        let mcp = self.root.join("data/mcp.d");
        if !mcp.try_exists()? {
            fs::DirBuilder::new().mode(0o700).create(&mcp)?;
        }
        ensure!(mcp.canonicalize()? == mcp);
        let mut files = json!({});
        for entry in fs::read_dir(&mcp)? {
            let file = entry?;
            ensure!(file.file_type()?.is_file() && file.metadata()?.len() <= 4 << 20);
            files[file.file_name().to_str().context("MCP")?] =
                json!(format!("{:x}", Sha256::digest(fs::read(file.path())?)));
        }
        if self.active {
            let manifest = self.base.join("activated.json");
            private(&manifest)?;
            ensure!(
                self.bot && files == document(&manifest)?,
                "Transfert MCP incomplet"
            );
            let sb = &cfg["sandbox"];
            let denied = sb["deny_read"].as_array().context("sandbox")?;
            ensure!(
                self.required_denials()
                    .iter()
                    .all(|s| denied.contains(&json!(s)))
                    && sb["allow_full_for"] == json!(["safaridriver"])
                    && sb["allow_keychain_for"] == json!(["mailbridge"]),
                "Confinement incomplet"
            );
            self.environment("daemon")?;
        } else {
            ensure!(files == json!({}), "MCP en coexistence passive")
        }
        if self.bot {
            ensure!(
                session::disabled("com.penelope.daemon").await?
                    && cfg["telegram"]["token"] == "${SECRET:telegram_local_v2}"
                    && cfg["telegram"]["api_base"] == "http://127.0.0.1:18285",
                "Transfert Telegram absent"
            );
        } else {
            ensure!(
                cfg["telegram"]["token"]
                    .as_str()
                    .unwrap_or_default()
                    .is_empty()
            )
        }
        let disk = checked(Command::new("/bin/df").arg("-k").arg(&self.root), 5).await?;
        let free = std::str::from_utf8(&disk)?
            .lines()
            .nth(1)
            .and_then(|s| s.split_whitespace().nth(3))
            .context("disque")?
            .parse::<u64>()?;
        ensure!(free > 41 * 1024 * 1024, "Réserve insuffisante");
        Ok(())
    }
    fn idle(&self) -> Result<()> {
        let db = read_database(&self.root.join(DB))?;
        ensure!(!db.prepare("select 1 from turn_queue where state in ('pending','leased') union all select 1 from llm_requests where state in ('planned','dispatching','response_started') union all select 1 from effects where state in ('planned','dispatching','unknown') union all select 1 from approval_requests where state='pending' limit 1")?.exists([])?,"Opération, approbation ou effet en cours");
        if self.root.join(LEDGER).exists() {
            ensure!(
                !read_database(&self.root.join(LEDGER))?
                    .prepare("select 1 from receipts where state='started' limit 1")?
                    .exists([])?
            );
        }
        Ok(())
    }
    async fn volume(&self, name: &str, action: &str) -> Result<()> {
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                && matches!(action, "attach" | "detach" | "create")
        );
        let root = self.root.join("data/mcp-data").join(name);
        let mount = root.join("private");
        let key = self.base.join("master");
        private(&key)?;
        ensure!(
            key.metadata()?.len() == 32
                && self.cfg["backup"]["exclude"]
                    .as_array()
                    .is_some_and(|a| a.contains(&json!(format!("mcp-data/{name}/private/**"))))
        );
        let master = fs::read(key)?;
        let hash = penelope_kernel::hmac::hmac_sha256(
            &master,
            format!("penelope-v2/volume/{name}/v1").as_bytes(),
        );
        let mut secret = hash
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            .into_bytes();
        secret.push(0);
        session::volume(
            &self.base.join(format!("{name}.sparsebundle")),
            &mount,
            &secret,
            action,
        )
        .await?;
        Ok(())
    }
    async fn prepare_volumes(&self) -> Result<()> {
        let file = self.root.join("data/mcp.d/whatsapp.toml");
        if self.active && file.is_file() {
            let def = document(&file)?;
            if def["enabled"] != false {
                let dir = self.root.join("data/mcp-data/whatsapp");
                ensure!(
                    def["env"]["WA_DATA_DIR"] == json!(dir.join("private"))
                        && self.cfg["sandbox"]["deny_read"]
                            .as_array()
                            .is_some_and(|a| a.contains(&json!(dir))),
                    "Volume non isolé"
                );
                self.volume("whatsapp", "attach").await?;
            }
        }
        Ok(())
    }
    async fn ready(&self, job: &str) -> bool {
        if job == "daemon" {
            return timeout(
                Duration::from_secs(1),
                UnixStream::connect(self.root.join("state/rpc.sock")),
            )
            .await
            .is_ok_and(|s| s.is_ok());
        }
        timeout(
            Duration::from_secs(1),
            TcpStream::connect(("127.0.0.1", port(job))),
        )
        .await
        .is_ok_and(|s| s.is_ok())
    }
    fn sandbox(&self, job: &str) -> Result<String> {
        let legacy = session::legacy(&self.home);
        let quote = |p: &Path| serde_json::to_string(p);
        let mut rules = format!(
            "(version 1)(allow default)(deny network-outbound (remote ip \"*:*\"))(deny file-write* (subpath {}))",
            quote(&self.home)?
        );
        for path in [
            self.base.join("home"),
            self.base.join("tmp"),
            self.base.join("logs"),
            self.root.clone(),
        ] {
            rules += &format!("(allow file-write* (subpath {}))", quote(&path)?)
        }
        for path in [legacy.clone(), legacy.with_file_name("PenelopeSync")] {
            rules += &format!("(deny file-read* file-write* (subpath {}))", quote(&path)?)
        }
        if matches!(job, "surface" | "daemon") {
            rules += "(allow network-outbound (remote ip \"localhost:18282\") (remote ip \"localhost:18283\"))";
        }
        if job == "surface" {
            rules += &format!(
                "(allow file-write* (literal {}))",
                quote(&self.root.with_extension("surface"))?
            )
        }
        if job == "daemon" && self.bot {
            rules += "(allow network-outbound (remote ip \"localhost:18285\"))";
        }
        Ok(rules)
    }
    fn arguments(&self, job: &str) -> Result<Vec<PathBuf>> {
        let base = &self.base;
        let args = match job {
            "telegram" => vec![
                base.join("bin/penelope-telegram-bridge"),
                base.join("telegram"),
            ],
            "daemon" => vec![
                base.join("bin/penelope-v2"),
                "--home".into(),
                self.root.clone(),
                "daemon".into(),
            ],
            "surface" => vec![
                base.join("bin/penelope-admin"),
                "surface".into(),
                self.root.clone(),
                base.clone(),
            ],
            "mlx" | "audio" => models::arguments(self, job)?,
            _ => bail!("Service inconnu"),
        };
        ensure!(args[0].is_file(), "Binaire absent ({job})");
        Ok(args)
    }
    async fn start(&self, job: &str) -> Result<()> {
        let live = session::pid(&label(job)).await?.is_some();
        if live && self.ready(job).await {
            return Ok(());
        }
        ensure!(live || !self.ready(job).await, "Port occupé ({job})");
        if !live {
            let mut args = self.arguments(job)?;
            let env = self.environment(job)?;
            if job == "daemon" {
                self.prepare_volumes().await?;
            }
            if !(job == "telegram" || job == "daemon" && self.active) {
                let path = self.base.join(format!("{job}.sb"));
                replace(&path, self.sandbox(job)?.as_bytes())?;
                args.splice(..0, ["/usr/bin/sandbox-exec".into(), "-f".into(), path]);
            }
            let log = self.base.join(format!("logs/{job}.log"));
            ensure!(
                !log.is_symlink()
                    && log.parent().context("log")?.canonicalize()? == self.base.join("logs")
            );
            let wd = self.base.join(if matches!(job, "mlx" | "audio") {
                "models"
            } else {
                "home"
            });
            let plist = json!({"Label":label(job),"ProgramArguments":args,"EnvironmentVariables":env,"WorkingDirectory":wd,"StandardOutPath":log,"StandardErrorPath":log,"RunAtLoad":true,"KeepAlive":self.bot,"Umask":63});
            let path = self.base.join(format!("{job}.plist"));
            let xml = session::plist(&plist).await?;
            session::bootout(&label(job)).await?;
            replace(&path, &xml)?;
            session::bootstrap(&path).await?;
        }
        for _ in 0..180 {
            if self.ready(job).await && session::pid(&label(job)).await?.is_some() {
                return Ok(());
            }
            sleep(Duration::from_millis(500)).await;
        }
        bail!("Service non prêt ({job})")
    }
    async fn stop(&self, job: &str) -> Result<()> {
        self.idle()?;
        session::bootout(&label(job)).await?;
        for _ in 0..60 {
            if !self.ready(job).await && session::pid(&label(job)).await?.is_none() {
                let path = self.root.with_extension("surface");
                if job == "surface"
                    && path
                        .symlink_metadata()
                        .is_ok_and(|m| m.file_type().is_socket())
                {
                    fs::remove_file(path)?;
                }
                return Ok(());
            }
            sleep(Duration::from_millis(500)).await;
        }
        bail!("Arrêt non confirmé ({job})")
    }
    async fn agent(&self, kind: &str, enable: bool) -> Result<()> {
        let path = self
            .home
            .join(format!("Library/LaunchAgents/{}.plist", label(kind)));
        ensure!(
            path.parent().context("agent")?.canonicalize()?
                == self.home.join("Library/LaunchAgents")
                && !path.is_symlink()
        );
        let monitor = kind == "monitor";
        let op = if monitor { "sample" } else { "login" };
        let mut spec = json!({"Label":label(kind),"ProgramArguments":[self.base.join("bin/penelope-admin"),"service",op],"RunAtLoad":true,"Umask":63});
        if monitor {
            spec["StartInterval"] = json!(600);
            spec["ProcessType"] = json!("Background");
            spec["LowPriorityIO"] = json!(true);
            spec["Nice"] = json!(10)
        } else {
            spec["KeepAlive"] = json!({"SuccessfulExit":false});
            spec["ThrottleInterval"] = json!(60);
        }
        let xml = session::plist(&spec).await?;
        if path.exists() {
            ensure!(fs::read(&path)? == xml, "Agent inconnu");
            if !enable {
                session::bootout(&label(kind)).await?;
                fs::remove_file(path)?;
            }
        } else if enable {
            if !monitor {
                ensure!(self.bot);
                self.guard().await?;
            }
            let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("agent")?)?;
            tmp.write_all(&xml)?;
            tmp.persist_noclobber(&path)?;
            if monitor {
                session::bootstrap(&path).await?;
            }
        }
        Ok(())
    }
}
pub async fn run(operation: &str, mut targets: Vec<String>) -> Result<()> {
    ensure!(cfg!(target_os = "macos"), "macOS requis");
    let app = Installation::open(PathBuf::from(std::env::var_os("HOME").context("HOME")?))?;
    let jobs = app.jobs();
    if matches!(operation, "sample" | "report") {
        return monitor::run(&app, operation, &targets).await;
    }
    let lock = fs::File::options()
        .mode(0o600)
        .append(true)
        .create(true)
        .open(app.base.join("service.lock"))?;
    ensure!(
        penelope_platform::try_exclusive(&lock),
        "Administration déjà en cours"
    );
    match operation {
        "check" => {
            app.guard().await?;
            for name in jobs {
                app.arguments(name)?;
            }
            return Ok(());
        }
        "enable-login" | "disable-login" => {
            return app.agent("login", operation == "enable-login").await;
        }
        "enable-monitor" | "disable-monitor" => {
            return app.agent("monitor", operation == "enable-monitor").await;
        }
        "model" => {
            app.guard().await?;
            return models::control(&app, &targets).await;
        }
        "volume" => {
            ensure!(targets.len() == 2 && session::pid(&label("daemon")).await?.is_none());
            return app.volume(&targets[1], &targets[0]).await;
        }
        "doctor" => {
            app.guard().await?;
            let mut cmd = Command::new(app.base.join("bin/penelope-v2"));
            cmd.arg("--home").arg(&app.root).arg("doctor").env_clear();
            for (k, v) in app.environment("daemon")?.as_object().context("env")? {
                cmd.env(k, v.as_str().context("env")?);
            }
            ensure!(cmd.status().await?.success());
            return Ok(());
        }
        "disable" => {
            app.idle()?;
            app.agent("login", false).await?;
        }
        "login" => ensure!(app.bot),
        "start" | "stop" | "restart" | "status" | "logs" => {}
        _ => bail!("Opération inconnue"),
    }
    if targets.is_empty() {
        targets = jobs.iter().map(|s| s.to_string()).collect()
    }
    ensure!(
        targets.iter().all(|s| jobs.contains(&s.as_str())),
        "Service non configuré"
    );
    if operation == "logs" {
        let status = Command::new("/usr/bin/tail")
            .arg("-F")
            .args(
                targets
                    .iter()
                    .map(|s| app.base.join(format!("logs/{s}.log"))),
            )
            .status()
            .await?;
        ensure!(status.success());
        return Ok(());
    }
    if matches!(operation, "start" | "restart" | "login") {
        app.guard().await?;
        for name in &targets {
            app.arguments(name)?;
        }
    }
    if matches!(operation, "restart" | "stop" | "disable") {
        for job in targets.iter().rev() {
            app.stop(job).await?
        }
    }
    if matches!(operation, "start" | "restart" | "login") {
        for job in &targets {
            app.start(job).await?
        }
    }
    for job in &targets {
        println!(
            "{job} pid={:?} ready={}",
            session::pid(&label(job)).await?,
            app.ready(job).await
        );
    }
    Ok(())
}
#[test]
fn coexistence_does_not_authorize_exports() {
    let mut cfg: Value = toml::from_str(include_str!(
        "../../../../../scripts/v2/configuration-exemple.toml"
    ))
    .unwrap();
    assert!(inference_allowed(&cfg, false));
    let mut plan = cfg.clone();
    plan["models"]["routing"]["hybrid"] =
        json!({"mode":"balanced","chatgpt":"codex:example","export_projects":["personal"]});
    assert!(inference_allowed(&plan, true));
    assert!(!inference_allowed(&plan, false));
    plan["providers"]["codex"]["enabled"] = json!(true);
    assert!(!inference_allowed(&plan, true));
    cfg["providers"]["openrouter"]["enabled"] = json!(true);
    for mode in ["local_only", "offline", "balanced"] {
        cfg["models"]["routing"]["hybrid"]["mode"] = json!(mode);
        assert!(!inference_allowed(&cfg, true));
    }
    cfg["models"]["routing"]["hybrid"] = json!({"mode":"balanced","cloud":"openrouter:test/model","export_projects":["personal"],"max_usd_per_million":2});
    assert!(!inference_allowed(&cfg, false));
    assert!(inference_allowed(&cfg, true));
    cfg["providers"]["openrouter"]["base_url"] = json!("https://example.invalid");
    assert!(!inference_allowed(&cfg, true));
}
