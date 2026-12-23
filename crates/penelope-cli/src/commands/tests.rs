use super::*;

#[test]
fn model_list_shows_the_routing_in_force() {
    let v = json!({
        "aliases": [{"alias": "main", "model": "openrouter:z-ai/glm-5.3"},
                    {"alias": "fast", "model": "openrouter:deepseek/deepseek-v4-flash"}],
        "routing": {
            "classifier": true,
            "default": {"alias": "main", "model": "openrouter:z-ai/glm-5.3"},
            "low": {"alias": "fast", "model": "openrouter:deepseek/deepseek-v4-flash"},
            "medium": {"alias": "main", "model": "openrouter:z-ai/glm-5.3"},
            "high": {"alias": "reasoning", "model": "openrouter:z-ai/glm-5.2"},
            "classifier_model": "openrouter:deepseek/deepseek-v4-flash",
            "fallback": {"main": ["fast"]}
        },
        "models": [],
        "note": ""
    });
    let out = render_model_list(&v);
    assert!(
        out.contains("simple    → fast (openrouter:deepseek/deepseek-v4-flash)"),
        "{out}"
    );
    assert!(out.contains("models.routing.classifier false"), "{out}");
    assert!(out.contains("main → fast"), "{out}");
}

/// #334 : `model list` dit d'abord le profil actif, puis rôle par rôle le modèle qui
/// tourne et pourquoi, la garde appliquée et les écarts en cours.
#[test]
fn model_list_shows_the_profile_and_each_role() {
    let v = json!({
        "profile": "defaut",
        "primary": {"label": "main", "model": "codex:gpt-5.6-sol"},
        "codex_background": "deny",
        "profiles": [
            {"name": "defaut", "active": true, "derived": true},
            {"name": "Codex (crédits)", "active": false, "derived": false}
        ],
        "roles": [
            {"role": "chat_default", "model": "codex:gpt-5.6-sol", "icon": "✓",
             "why": "suit le principal", "guarded": null},
            {"role": "dream", "model": "codex:gpt-5.6-sol", "icon": "⛔",
             "why": "garde Codex", "guarded": "openrouter:deepseek/deepseek-v4.1-flash"}
        ],
        "deviations": [{"text": "⚠️ `rêve` part sur `deepseek-v4.1-flash` : garde Codex"}],
        "aliases": [],
        "models": [],
        "note": ""
    });
    let out = render_model_list(&v);
    assert!(
        out.starts_with("Profil actif : « defaut » · principal main"),
        "{out}"
    );
    assert!(
        out.contains("● defaut (déduit") && out.contains("○ Codex (crédits)"),
        "{out}"
    );
    assert!(out.contains("✓ chat_default"), "{out}");
    assert!(
        out.contains("⛔ dream")
            && out.contains("→ openrouter:deepseek/deepseek-v4.1-flash sous la garde"),
        "{out}"
    );
    assert!(out.contains("Écarts en cours (24 h)"), "{out}");
}
use clap::CommandFactory;

fn parse(args: &[&str]) -> Cli {
    Cli::parse_from(std::iter::once("penelope").chain(args.iter().copied()))
}

#[test]
fn the_cli_definition_is_coherent() {
    Cli::command().debug_assert();
}

#[test]
fn global_flags_work_anywhere() {
    let c = parse(&["--json", "status"]);
    assert!(c.json);
    let c = parse(&["status", "--json"]);
    assert!(c.json);
    let c = parse(&["--home", "/srv/pen", "status"]);
    assert_eq!(c.home, Some(PathBuf::from("/srv/pen")));
}

#[test]
fn commands_route_to_rpc_methods() {
    for (args, expected) in [
        (vec!["status"], m::STATUS),
        (vec!["doctor"], m::DOCTOR),
        (vec!["approvals"], m::APPROVALS),
        (vec!["policies"], m::POLICIES),
        (vec!["audit-verify"], m::AUDIT_VERIFY),
        (vec!["history", "verify"], m::HISTORY_VERIFY),
        (vec!["history", "reindex"], m::HISTORY_REINDEX),
        (vec!["backup"], m::BACKUP),
        (vec!["session", "list"], m::SESSION_LIST),
        (vec!["session", "budget", "s_01", "20"], m::SESSION_BUDGET),
        (vec!["session", "model", "main"], m::SESSION_MODEL),
        (vec!["session", "compact"], m::SESSION_COMPACT),
        (vec!["session", "mode", "ask"], m::SESSION_MODE),
        (vec!["session", "project", "fidelatoo"], m::SESSION_PROJECT),
        (vec!["session", "fork"], m::SESSION_FORK),
        (vec!["session", "rewind", "2"], m::SESSION_REWIND),
        (vec!["export", "run", "r_1"], m::EXPORT),
        (vec!["store", "rebuild"], m::STORE_REBUILD),
        (vec!["skill", "rollback", "revue"], m::SKILL_ROLLBACK),
        (
            vec!["wf", "run", "build-verify", "--param", "objectif=x"],
            m::WF_RUN,
        ),
        (vec!["schedule", "run", "sch_1"], m::SCHEDULE_RUN_NOW),
        (
            vec![
                "schedule",
                "add",
                "cron",
                "--spec",
                "{\"expr\":\"0 9 * * 1\"}",
                "--target",
                "{\"type\":\"notify\",\"template\":\"revue\"}",
            ],
            m::SCHEDULE_ADD,
        ),
        (
            vec!["session", "title", "s_1", "Refonte", "du", "site"],
            m::SESSION_TITLE,
        ),
        (vec!["session", "close", "s_1"], m::SESSION_CLOSE),
        (vec!["mcp", "list"], m::MCP_LIST),
        (vec!["mcp", "show", "redmine"], m::MCP_SHOW),
        (vec!["mcp", "rm", "redmine"], m::MCP_RM),
        (vec!["mcp", "enable", "redmine"], m::MCP_ENABLE),
        (vec!["mcp", "disable", "redmine"], m::MCP_DISABLE),
        (vec!["mcp", "restart", "redmine"], m::MCP_RESTART),
        (vec!["mcp", "auth", "github"], m::MCP_AUTH),
        (vec!["mcp", "test", "redmine"], m::MCP_TEST),
        (vec!["mcp", "logs", "redmine"], m::MCP_LOGS),
        (
            vec!["mcp", "edit", "redmine", "timeout", "60s"],
            m::MCP_EDIT,
        ),
        (vec!["config", "get"], m::CONFIG_GET),
        (vec!["secret", "list"], m::SECRET_LIST),
        (vec!["model", "list"], m::MODEL_LIST),
        (vec!["model", "set", "classifier", "fast"], m::MODEL_SET),
        (vec!["model", "unset", "classifier"], m::MODEL_UNSET),
        (vec!["model", "profile", "use", "defaut"], m::MODEL_PROFILE),
        (vec!["model", "auth", "codex"], m::MODEL_AUTH),
        (vec!["wf", "list"], m::WF_LIST),
        (vec!["schedule", "list"], m::SCHEDULE_LIST),
        (vec!["mem", "search", "x"], m::MEM_SEARCH),
        (vec!["mem", "audit"], m::MEM_AUDIT),
        (vec!["context"], m::CONTEXT),
        (vec!["context", "s_1"], m::CONTEXT),
        (vec!["mem", "retry-rejected"], m::MEM_RETRY_REJECTED),
        (
            vec![
                "mem",
                "reclaim",
                "--source",
                "sources/export.md",
                "--dry-run",
            ],
            m::MEM_RECLAIM,
        ),
        (vec!["mem", "diff", "--since", "dream"], m::MEM_DIFF),
        (vec!["mem", "dream", "--dry-run"], m::MEM_DREAM),
        (vec!["mem", "restore", "12"], m::MEM_RESTORE),
        (vec!["vault", "check"], m::VAULT_CHECK),
        (vec!["vault", "lint"], m::VAULT_LINT),
        (vec!["skill", "list"], m::SKILL_LIST),
    ] {
        let c = parse(&args);
        let (method, _) = route(&c.command).unwrap();
        assert_eq!(method, expected, "{args:?}");
    }
}

#[test]
fn every_routed_method_exists_in_the_contract() {
    for args in [
        vec!["status"],
        vec!["doctor"],
        vec!["restart"],
        vec!["upgrade", "--check"],
        vec!["import", "hermes", "--dry-run"],
        vec!["upgrade", "--rollback"],
        vec!["approvals"],
        vec!["metrics"],
        vec!["approve", "a_1"],
        vec!["approve", "a_1", "--effect", "done"],
        vec!["deny", "a_1"],
        vec!["policies"],
        vec!["usage"],
        vec!["context"],
        vec!["audit-verify"],
        vec!["audit", "show", "--turn", "t_1"],
        vec!["history", "verify", "--session", "s_1"],
        vec!["history", "reindex", "--session", "s_1"],
        vec!["backup"],
        vec!["session", "list"],
        vec!["session", "new"],
        vec!["session", "export", "s_1"],
        vec!["config", "get"],
        vec!["config", "status"],
        vec!["config", "reload"],
        vec!["config", "set", "budget.daily_usd", "50"],
        vec!["secret", "list"],
        vec!["secret", "backend"],
        vec!["secret", "rm", "x"],
        vec!["model", "list"],
        vec!["model", "set", "main", "a/b"],
        vec!["wf", "list"],
        vec!["wf", "show", "demo"],
        vec!["wf", "runs"],
        vec!["wf", "trace", "r_1"],
        vec!["wf", "control", "r_1", "pause"],
        vec!["schedule", "list"],
        vec!["schedule", "pause", "s_1"],
        vec!["mem", "search", "x"],
        vec!["mem", "show", "u1"],
        vec!["skill", "list"],
        vec!["jobs"],
    ] {
        let c = parse(&args);
        let (method, _) = route(&c.command).unwrap();
        assert!(
            penelope_kernel::api::method::ALL.contains(&method),
            "{args:?} → méthode hors contrat : {method}"
        );
    }
}

#[test]
fn scalars_are_typed_from_the_command_line() {
    assert_eq!(parse_scalar("50"), json!(50));
    assert_eq!(parse_scalar("0.7"), json!(0.7));
    assert_eq!(parse_scalar("true"), json!(true));
    assert_eq!(parse_scalar("Indian/Reunion"), json!("Indian/Reunion"));
    assert_eq!(parse_scalar("[\"a\",\"b\"]"), json!(["a", "b"]));
}

/// #99 : sans daemon, `doctor` rend quand même ses contrôles locaux et nomme le
/// daemon absent en tête, en contrôle critique.
#[tokio::test]
async fn doctor_reports_local_checks_without_a_daemon() {
    let dir = tempfile::Builder::new()
        .prefix("pnl")
        .tempdir_in("/tmp")
        .unwrap();
    let home = dir.path().to_string_lossy().to_string();
    let cli = parse(&["--json", "--home", &home, "doctor"]);
    let e = doctor(&cli).await.unwrap_err();
    assert_eq!(
        e.exit_code(),
        penelope_kernel::api::exit_code::VALIDATION_FAILED,
        "{e}"
    );
}

/// #103 : `penelope logs --turn` ne garde que les lignes du tour, par le span ou par
/// le champ de l'événement.
#[test]
fn logs_are_filtered_by_turn_and_session() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("penelope-2026-09-18.jsonl");
    std::fs::write(
        &f,
        concat!(
            r#"{"fields":{"message":"modèle choisi"},"span":{"name":"turn","turn":"t_1","session":"s_1"}}"#,
            "\n",
            r#"{"fields":{"message":"autre tour"},"span":{"name":"turn","turn":"t_2","session":"s_1"}}"#,
            "\n",
            r#"{"fields":{"message":"lease perdu","turn":"t_1"}}"#,
            "\n",
            "pas du json\n",
        ),
    )
    .unwrap();
    let files = vec![f];
    let t1 = filter_log_lines(&files, Some("t_1"), None, 100);
    assert_eq!(t1.len(), 2, "{t1:?}");
    assert!(t1.iter().all(|l| l.contains("t_1")));
    assert_eq!(filter_log_lines(&files, None, Some("s_1"), 100).len(), 2);
    assert_eq!(filter_log_lines(&files, None, None, 1), vec!["pas du json"]);
}

#[test]
fn config_validate_works_without_a_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        penelope_kernel::Config::sample(42).to_toml().unwrap(),
    )
    .unwrap();
    let cli = parse(&["--json", "config", "validate"]);
    validate_config(&cli, Some(path)).unwrap();

    let bad = dir.path().join("bad.toml");
    std::fs::write(&bad, "[owner]\ntelegram_user_id = 0\n").unwrap();
    let e = validate_config(&cli, Some(bad)).unwrap_err();
    assert_eq!(
        e.exit_code(),
        penelope_kernel::api::exit_code::VALIDATION_FAILED
    );

    // #76 : un fichier écrit par une version plus récente reste valide.
    let futur = dir.path().join("futur.toml");
    std::fs::write(
        &futur,
        "[owner]\ntelegram_user_id = 42\n\n[futur]\nactif = true\n",
    )
    .unwrap();
    validate_config(&cli, Some(futur)).unwrap();
}

/// #469 : `penelope config unset` ôte du fichier les clés que `doctor` nomme, sans
/// daemon ; une clé absente est refusée et rien n'est écrit.
#[tokio::test]
async fn config_unset_removes_keys_without_a_daemon() {
    let home = tempfile::tempdir().unwrap();
    let home_arg = home.path().to_string_lossy().to_string();
    let file = penelope_platform::resolve_directories(Some(home.path().to_path_buf()))
        .unwrap()
        .config_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let raw = "[owner]\ntelegram_user_id = 42\n\n[tools]\nci_hosts = [\"ci.exemple\"]\n";
    std::fs::write(&file, raw).unwrap();

    let cli = parse(&[
        "--home",
        &home_arg,
        "config",
        "unset",
        "tools.ci_hosts",
        "tools.absente",
    ]);
    let Command::Config(ConfigCmd::Unset { keys }) = &cli.command else {
        panic!("{:?}", cli.command);
    };
    let e = unset_config(&cli, keys).await.unwrap_err();
    assert_eq!(
        e.exit_code(),
        penelope_kernel::api::exit_code::VALIDATION_FAILED
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), raw);

    unset_config(&cli, &keys[..1]).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "[owner]\ntelegram_user_id = 42\n\n[tools]\n"
    );
    // Sans clé, la commande ne se lit pas.
    assert!(Cli::try_parse_from(["penelope", "config", "unset"]).is_err());
}

#[test]
fn workflow_validate_works_without_a_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("build-verify.workflow.json");
    std::fs::write(&good, penelope_workflow::bundled::build_verify().to_json()).unwrap();
    let cli = parse(&["--json", "wf", "validate", "x"]);
    validate_workflow(&cli, good).unwrap();

    let bad = dir.path().join("casse.workflow.json");
    std::fs::write(&bad, "{ pas du json").unwrap();
    let e = validate_workflow(&cli, bad).unwrap_err();
    assert_eq!(
        e.exit_code(),
        penelope_kernel::api::exit_code::VALIDATION_FAILED
    );
}

/// `secret set` ne passe pas par la table de routage : une installation neuve se
/// configure avant le premier démarrage du daemon, et la commande choisit elle-même
/// entre le daemon et l'écriture directe (#252).
#[test]
fn setting_a_secret_never_goes_through_the_rpc() {
    let c = parse(&["secret", "set", "openrouter_api_key"]);
    assert!(
        route(&c.command).is_err(),
        "`secret set` ne doit pas être routé vers une méthode RPC"
    );
    // Les autres sous-commandes, elles, passent bien par le daemon.
    assert!(route(&parse(&["secret", "list"]).command).is_ok());
    assert!(route(&parse(&["secret", "rm", "x"]).command).is_ok());
}

#[tokio::test]
async fn a_secret_value_on_the_command_line_is_refused_with_guidance() {
    let cli = parse(&["secret", "set", "telegram_bot_token", "123:AAH-secret"]);
    let e = run(cli).await.unwrap_err();
    let msg = e.to_string();
    assert!(msg.contains("jamais en argument"), "{msg}");
    assert!(
        msg.contains("penelope secret set telegram_bot_token"),
        "{msg}"
    );
    assert!(
        !msg.contains("123:AAH-secret"),
        "la valeur ne doit pas être réaffichée"
    );
}

#[tokio::test]
async fn a_secret_name_must_be_a_slug() {
    let cli = parse(&["--home", "/srv/pen", "secret", "set", "pas un nom"]);
    let name = match &cli.command {
        Command::Secret(SecretCmd::Set { name, .. }) => name.clone(),
        other => panic!("{other:?}"),
    };
    let e = set_secret(&cli, name).await.unwrap_err();
    assert!(e.to_string().contains("nom de secret invalide"), "{e}");
}

/// Magasin de test pour `secret set` : garde les noms écrits, ou refuse comme un
/// Trousseau verrouillé (`security` en code 36).
struct FakeStore {
    locked: bool,
    written: std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
}

impl penelope_platform::SecretStore for FakeStore {
    fn backend(&self) -> String {
        "faux magasin".into()
    }
    fn get(&self, _: &str) -> penelope_platform::Result<Option<String>> {
        Ok(None)
    }
    fn set(&self, name: &str, value: &str) -> penelope_platform::Result<()> {
        if self.locked {
            return Err(penelope_platform::PlatformError::SecretLocked(
                "écriture dans le Trousseau refusée (security, code 36)".into(),
            ));
        }
        self.written
            .lock()
            .unwrap()
            .push((name.into(), value.into()));
        Ok(())
    }
    fn delete(&self, _: &str) -> penelope_platform::Result<()> {
        Ok(())
    }
    fn list(&self) -> penelope_platform::Result<Vec<String>> {
        Ok(vec![])
    }
}

/// Faux daemon : répond à chaque requête reçue sur la socket et la garde.
fn fake_daemon(
    sock: &std::path::Path,
) -> (
    tokio::task::JoinHandle<()>,
    std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::UnixListener::bind(sock).unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let task = tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            let (read, mut write) = s.into_split();
            let Ok(Some(line)) = BufReader::new(read).lines().next_line().await else {
                continue;
            };
            let req: Value = serde_json::from_str(&line).unwrap();
            let result = match req["method"].as_str() {
                Some(m::SECRET_SET) => json!({"name": req["params"]["name"], "stored": true}),
                Some(m::SECRET_BACKEND) => json!({"backend": "Trousseau du daemon"}),
                other => panic!("méthode inattendue : {other:?}"),
            };
            log.lock().unwrap().push(req.clone());
            let resp = json!({"jsonrpc": "2.0", "id": req["id"], "result": result});
            write
                .write_all(format!("{resp}\n").as_bytes())
                .await
                .unwrap();
        }
    });
    (task, seen)
}

/// #252 : en SSH, le Trousseau est verrouillé pour la CLI mais pas pour le daemon lancé
/// par launchd. Quand le daemon répond, c'est lui qui écrit ; rien n'est écrit en direct
/// et la valeur n'apparaît pas dans la sortie.
#[tokio::test]
async fn a_running_daemon_stores_the_secret_itself() {
    let dir = tempfile::Builder::new()
        .prefix("pnl")
        .tempdir_in("/tmp")
        .unwrap();
    let sock = dir.path().join("rpc.sock");
    let (daemon, seen) = fake_daemon(&sock);
    let value = "jeton-tres-secret-0123456789";

    let out = store_secret(&sock, "ent1_identifiant", value, || {
        panic!("le daemon répond : aucune écriture directe")
    })
    .await
    .unwrap();

    let seen = seen.lock().unwrap().clone();
    let set = seen
        .iter()
        .find(|r| r["method"] == m::SECRET_SET)
        .expect("secret.set reçu");
    assert_eq!(set["params"]["name"], "ent1_identifiant");
    assert_eq!(set["params"]["value"], value);
    assert_eq!(out["via"], "daemon");
    assert_eq!(out["backend"], "Trousseau du daemon");
    assert_eq!(out["bytes"], value.len());
    assert!(!out.to_string().contains(value), "{out}");
    daemon.abort();
}

/// Sans daemon (installation neuve, service arrêté), la commande écrit elle-même comme
/// avant #252.
#[tokio::test]
async fn without_a_daemon_the_secret_is_written_directly() {
    let dir = tempfile::tempdir().unwrap();
    let written = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let store = FakeStore {
        locked: false,
        written: written.clone(),
    };
    let value = "jeton-tres-secret-0123456789";

    let out = store_secret(&dir.path().join("rpc.sock"), "essai", value, || {
        Ok(Box::new(store))
    })
    .await
    .unwrap();

    assert_eq!(
        *written.lock().unwrap(),
        vec![("essai".to_string(), value.to_string())]
    );
    assert_eq!(out["via"], "direct");
    assert_eq!(out["backend"], "faux magasin");
    assert!(!out.to_string().contains(value), "{out}");
}

/// #252 : sans daemon et Trousseau verrouillé, le message dit quoi faire au lieu de
/// s'arrêter au code de `security`.
#[tokio::test]
async fn a_locked_keychain_without_daemon_says_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let store = FakeStore {
        locked: true,
        written: Default::default(),
    };
    let value = "jeton-tres-secret-0123456789";

    let e = store_secret(&dir.path().join("rpc.sock"), "essai", value, || {
        Ok(Box::new(store))
    })
    .await
    .unwrap_err();

    let msg = e.to_string();
    assert!(msg.contains("code 36"), "{msg}");
    assert!(msg.contains("penelope start"), "{msg}");
    assert!(
        msg.contains("security unlock-keychain ~/Library/Keychains/login.keychain-db"),
        "{msg}"
    );
    assert!(!msg.contains(value), "{msg}");
}

/// #124 : `penelope schedule move` vise une conversation ou la conversation privée,
/// jamais rien ; `schedule list` dit où livre chaque planification.
#[test]
fn a_schedule_is_moved_and_listed_with_its_destination() {
    let c = parse(&[
        "schedule", "move", "s1", "--chat", "-100777", "--topic", "12",
    ]);
    let (method, params) = route(&c.command).unwrap();
    assert_eq!(method, m::SCHEDULE_MOVE);
    assert_eq!(params["chat_id"], -100777);
    assert_eq!(params["topic_id"], 12);
    let c = parse(&["schedule", "move", "s1", "--private"]);
    assert_eq!(route(&c.command).unwrap().1["private"], true);
    let c = parse(&["schedule", "move", "s1"]);
    assert!(route(&c.command).is_err(), "une destination est exigée");

    let out = render_schedule_list(&json!([{
        "id": "s1", "state": "active", "kind": "cron", "spec": {"expr": "33 8 * * *"},
        "target": {"type": "prompt", "label": "Veille du matin"},
        "destination": "sujet « Veille », groupe « Équipe »",
        "next_run": "2026-09-20T04:33:00Z",
    }]));
    for want in [
        "vers",
        "sujet « Veille », groupe « Équipe »",
        "Veille du matin",
        "33 8 * * *",
    ] {
        assert!(out.contains(want), "{want} :\n{out}");
    }
}

/// #122 : `penelope mcp list` dit quels serveurs joignent le trousseau.
#[test]
fn mcp_list_says_which_servers_reach_the_keychain() {
    let v = json!({"servers": [
        {"name": "mailbridge", "state": "ready", "transport": "stdio", "keychain": true},
        {"name": "notes", "state": "ready", "transport": "stdio", "keychain": false},
        {"name": "forge", "state": "ready", "transport": "http", "keychain": false},
    ]});
    let out = render_mcp_list(&v);
    assert!(out.contains("trousseau"), "{out}");
    let line = |name: &str| out.lines().find(|l| l.contains(name)).unwrap().to_string();
    assert!(line("mailbridge").contains("ouvert"), "{out}");
    assert!(line("notes").contains("fermé"), "{out}");
    assert!(!line("forge").contains("ouvert") && !line("forge").contains("fermé"));
}

#[test]
fn paths_works_without_a_daemon() {
    let cli = parse(&["--home", "/srv/pen", "--json", "paths"]);
    paths(&cli).unwrap();
}

/// `penelope session list` : le titre et la date d'abord, un titre vide se dit, la date
/// de création remplace une activité absente.
#[test]
fn session_list_reads_title_date_and_state() {
    assert_eq!(render_session_list(&json!([])), "Aucune session.");
    let out = render_session_list(&json!([
        {"id": "s-1", "title": "Courses", "last_activity": "2026-09-20T08:15:42Z", "state": "active"},
        {"id": "s-2", "title": "  ", "created_at": "2026-09-19T21:00:00Z", "state": "archived"},
    ]));
    let line = |id: &str| out.lines().find(|l| l.contains(id)).unwrap().to_string();
    assert!(line("s-1").contains("Courses"), "{out}");
    assert!(line("s-1").contains("2026-09-20 08:15"), "{out}");
    assert!(line("s-2").contains("(sans titre)"), "{out}");
    assert!(line("s-2").contains("2026-09-19 21:00"), "{out}");
}

/// `penelope mcp list` sans serveur nomme le répertoire lu, et signale chaque
/// déclaration invalide.
#[test]
fn mcp_list_without_servers_names_the_directory_and_the_invalid_files() {
    let out = render_mcp_list(&json!({
        "servers": [], "dir": "/srv/pen/mcp.d",
        "invalid": [{"file": "casse.toml", "error": "clé inconnue"}]
    }));
    assert!(
        out.starts_with("Aucun serveur MCP déclaré dans /srv/pen/mcp.d"),
        "{out}"
    );
    assert!(out.contains("⚠️ casse.toml : clé inconnue"), "{out}");
}

/// #124 : chaque sorte de planification dit quand elle tourne.
#[test]
fn schedule_list_says_when_each_kind_runs() {
    assert_eq!(render_schedule_list(&json!([])), "Aucune planification.");
    let out = render_schedule_list(&json!([
        {"id": "p-1", "kind": "interval", "spec": {"every_ms": 900_000}, "target": {"prompt": "relève"}},
        {"id": "p-2", "kind": "watch_file", "spec": {"path": "/tmp/boîte"}, "target": {"template": "tri"}},
        {"id": "p-3", "kind": "event", "spec": {"event": "mail.received"}, "target": {"workflowId": "wf-1"}},
    ]));
    let line = |id: &str| out.lines().find(|l| l.contains(id)).unwrap().to_string();
    assert!(line("p-1").contains("toutes les 15 min"), "{out}");
    assert!(line("p-2").contains("/tmp/boîte"), "{out}");
    assert!(line("p-3").contains("mail.received"), "{out}");
    assert!(line("p-3").contains("wf-1"), "{out}");
}

/// Routage fixe : tout passe par l'alias par défaut, et la commande pour l'adapter est
/// donnée.
#[test]
fn a_fixed_routing_says_how_to_become_adaptive() {
    let out = render_model_list(&json!({
        "aliases": [],
        "routing": {"classifier": false, "default": {"alias": "main", "model": "openrouter:a/b"}},
        "models": [{"id": "a/b", "fenêtre": 128000}],
        "note": "catalogue vieux de 3 jours",
    }));
    assert!(out.contains("fixe : tout passe par"), "{out}");
    assert!(out.contains("models.routing.classifier true"), "{out}");
    assert!(out.contains("Catalogue"), "{out}");
    assert!(out.ends_with("catalogue vieux de 3 jours"), "{out}");
}

/// #289 : `restore-all` lit une source S3 : `s3` prend la configuration locale,
/// `s3://bucket/prefixe` la remplace, et les options priment ; ce qui manque est nommé.
#[test]
fn restore_all_resolves_its_s3_source() {
    let c = parse(&[
        "restore-all",
        "s3",
        "--list",
        "--archive",
        "penelope-2026-10-01.tar.gz.enc",
        "--endpoint",
        "https://s3.exemple.net",
        "--region",
        "fr-par",
    ]);
    let Command::Restore {
        source,
        list,
        archive,
        endpoint,
        region,
        ..
    } = c.command
    else {
        panic!("{c:?}");
    };
    assert_eq!(source.as_deref(), Some("s3"));
    assert!(list);
    assert_eq!(archive.as_deref(), Some("penelope-2026-10-01.tar.gz.enc"));

    let mut local = penelope_kernel::config::BackupS3::default();
    let e = restore::resolve_s3("s3", &local, None, None).unwrap_err();
    assert!(e.contains("--endpoint"), "{e}");
    let s3 = restore::resolve_s3("s3", &local, endpoint.as_deref(), region.as_deref()).unwrap_err();
    assert!(s3.contains("bucket"), "{s3}");
    local.endpoint = "https://minio.local:9000".into();
    local.bucket = "sauvegardes".into();
    let s3 = restore::resolve_s3("s3", &local, None, None).unwrap();
    assert_eq!(
        (s3.bucket.as_str(), s3.prefix.as_str()),
        ("sauvegardes", "penelope/")
    );
    assert_eq!(s3.region, "us-east-1");
    let s3 = restore::resolve_s3(
        "s3://autre/archives/2026",
        &local,
        endpoint.as_deref(),
        region.as_deref(),
    )
    .unwrap();
    assert_eq!(s3.bucket, "autre");
    assert_eq!(s3.prefix, "archives/2026");
    assert_eq!(s3.endpoint, "https://s3.exemple.net");
    assert_eq!(s3.region, "fr-par");
    assert!(restore::resolve_s3("git@github.com:moi/x.git", &local, None, None).is_err());
}

/// #295 : le serveur d'agenda est une commande hors daemon, sans argument ; sa
/// configuration vient de l'environnement de `mcp.d/agenda.toml`.
#[test]
fn agenda_mcp_is_an_offline_command() {
    let c = parse(&["agenda-mcp"]);
    assert!(matches!(c.command, Command::AgendaMcp));
    assert!(
        route(&c.command).is_err(),
        "pas de méthode RPC : la commande sert le protocole MCP elle-même"
    );
}

/// #327 : `penelope backup` envoie l'archive complète au fournisseur ; sans `--media`, la
/// CLI laisse `backup.include_media` décider (elle envoyait toujours `false`) ; `--db`
/// ne prend que la base ; les anciennes options `--push` et `--full` restent admises.
#[test]
fn backup_lets_the_configuration_decide_on_media() {
    let params = |args: &[&str]| {
        let mut v = vec!["penelope", "backup"];
        v.extend_from_slice(args);
        route(&Cli::try_parse_from(v).unwrap().command).unwrap().1
    };
    assert_eq!(params(&[]), json!({"push": true, "media": null}));
    assert_eq!(
        params(&["--push", "--full"]),
        json!({"push": true, "media": null})
    );
    assert_eq!(params(&["--media"]), json!({"push": true, "media": true}));
    assert_eq!(params(&["--local"]), json!({"push": false, "media": null}));
    assert_eq!(params(&["--db"]), json!({"snapshot": true}));
    assert!(Cli::try_parse_from(["penelope", "backup", "--local", "--db"]).is_err());
}

/// #329 : `penelope restore` trouve sa source : l'argument d'abord, sinon le fournisseur
/// de la configuration locale ; rien de configuré, la question se posera. Un `.db` garde
/// l'ancienne restauration de la base ; `restore-all` reste un alias ; un dépôt git est
/// refusé avec la marche à suivre.
#[test]
fn restore_finds_its_source() {
    use restore::{Source, source_of};
    let dirs = penelope_platform::RootedDirs::new("/srv/p");
    let home = std::path::Path::new("/Users/moi");
    let mut b = penelope_kernel::config::Backup::default();
    assert_eq!(source_of(None, &b, &dirs, Some(home)), Ok(None));
    b.provider = "dir".into();
    b.dir = "/mnt/nas/penelope".into();
    assert_eq!(
        source_of(None, &b, &dirs, Some(home)),
        Ok(Some(Source::Dir(PathBuf::from("/mnt/nas/penelope"))))
    );
    assert_eq!(
        source_of(Some("s3://b/p"), &b, &dirs, Some(home)),
        Ok(Some(Source::S3("s3://b/p".into())))
    );
    assert_eq!(
        source_of(Some("x.tar.gz.enc"), &b, &dirs, Some(home)),
        Ok(Some(Source::File(PathBuf::from("x.tar.gz.enc"))))
    );
    assert_eq!(
        source_of(Some("icloud"), &b, &dirs, Some(home)),
        Ok(Some(Source::Dir(home.join(
            "Library/Mobile Documents/com~apple~CloudDocs/mnt/nas/penelope"
        ))))
    );
    let e = source_of(Some("git@github.com:moi/x.git"), &b, &dirs, Some(home)).unwrap_err();
    assert!(e.contains("GitHub n'est plus"), "{e}");
    let c = parse(&["restore-all", "--no-start", "--dry-run"]);
    assert!(matches!(
        c.command,
        Command::Restore {
            no_start: true,
            dry_run: true,
            ..
        }
    ));
    let c = parse(&["restore", "avant.db"]);
    assert!(matches!(c.command, Command::Restore { source: Some(ref s), .. } if s == "avant.db"));
}

/// #328 : `backup setup` et `backup kit` sont des sous-commandes hors RPC direct ; elles
/// ne se mêlent pas aux options de la sauvegarde.
#[test]
fn backup_setup_and_kit_parse() {
    let c = parse(&["backup", "setup", "--provider", "dir", "--own-passphrase"]);
    assert!(matches!(
        c.command,
        Command::Backup {
            cmd: Some(BackupCmd::Setup {
                provider: Some(ref p),
                own_passphrase: true
            }),
            ..
        } if p == "dir"
    ));
    let c = parse(&["backup", "kit"]);
    assert!(matches!(
        c.command,
        Command::Backup {
            cmd: Some(BackupCmd::Kit),
            ..
        }
    ));
    assert!(Cli::try_parse_from(["penelope", "backup", "--local", "kit"]).is_err());
    assert_eq!(
        backup_setup::secret_name("${SECRET:cle_scw}", "s3_access_key_id"),
        "cle_scw"
    );
    assert_eq!(
        backup_setup::secret_name("", "s3_access_key_id"),
        "s3_access_key_id"
    );
}

/// #344 : chaque `--param` est pris entier, espaces comprises (le chemin du dépôt sous
/// « Application Support ») ; un nombre reste un nombre ; un `--param` sans `=` est une
/// erreur d'usage, jamais ignoré.
#[test]
fn wf_run_params_keep_their_spaces() {
    let c = parse(&[
        "wf",
        "run",
        "backlog",
        "--param",
        "depot=/Users/e/Library/Application Support/Penelope/workspace/app",
        "--param",
        "source=liste ClickUp 1201260000001868",
        "--param",
        "n=3",
        "--param",
        "egal=a=b",
    ]);
    let (method, p) = route(&c.command).unwrap();
    assert_eq!(method, "wf.run");
    assert_eq!(
        p["params"],
        json!({
            "depot": "/Users/e/Library/Application Support/Penelope/workspace/app",
            "source": "liste ClickUp 1201260000001868",
            "n": 3,
            "egal": "a=b",
        })
    );
    for bad in ["sans-egal", "=valeur"] {
        let c = parse(&["wf", "run", "backlog", "--param", bad]);
        let e = route(&c.command).unwrap_err().to_string();
        assert!(e.contains("clé=valeur"), "{bad} : {e}");
    }
}

/// #350 : `penelope secret import <projet>` lit un bloc, sans argument de valeur.
#[test]
fn importing_a_block_takes_only_a_project() {
    let c = parse(&["secret", "import", "mentaleco"]);
    assert!(
        matches!(&c.command, Command::Secret(SecretCmd::Import { project }) if project == "mentaleco"),
        "{:?}",
        c.command
    );
}

/// L'index `docs/README.md` cite chaque commande visible et chacune de ses
/// sous-commandes, et ne cite aucune commande disparue.
#[test]
fn the_command_index_matches_the_cli() {
    use std::collections::{BTreeMap, BTreeSet};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/README.md");
    let doc = std::fs::read_to_string(path).unwrap();
    let (_, rest) = doc
        .split_once("\n## Commandes en ligne\n")
        .expect("section");
    let section = rest.split("\n## ").next().unwrap();
    // Première colonne seulement ; `\|` y sépare des sous-commandes, pas des cellules.
    let mut cited: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for row in section.lines().filter(|l| l.starts_with("| `")) {
        let row = row.replace("\\|", " ");
        let cell = row.split('|').nth(1).unwrap();
        for span in cell.split('`').skip(1).step_by(2) {
            let mut words = span
                .split(|c: char| !(c.is_alphanumeric() || c == '-'))
                .filter(|w| !w.is_empty())
                .map(str::to_string);
            let name = words.next().unwrap();
            cited.entry(name).or_default().extend(words);
        }
    }
    let cli = Cli::command();
    let (mut missing, mut known) = (Vec::new(), BTreeSet::new());
    for c in cli.get_subcommands() {
        known.insert(c.get_name().to_string());
        known.extend(c.get_all_aliases().map(str::to_string));
        if c.is_hide_set() || c.get_name() == "help" {
            continue;
        }
        let words = cited.get(c.get_name()).cloned().unwrap_or_default();
        if !cited.contains_key(c.get_name()) {
            missing.push(c.get_name().to_string());
        }
        for sub in c.get_subcommands().filter(|s| !s.is_hide_set()) {
            if sub.get_name() != "help" && !words.contains(sub.get_name()) {
                missing.push(format!("{} {}", c.get_name(), sub.get_name()));
            }
        }
    }
    let unknown: Vec<_> = cited.keys().filter(|c| !known.contains(*c)).collect();
    assert!(
        missing.is_empty() && unknown.is_empty(),
        "docs/README.md, « Commandes en ligne » : absentes {missing:?}, inconnues {unknown:?}"
    );
}
