//! Entretien et administration : inactifs arrêtés, santé, plafond de processus,
//! prompts, refus de l'édition.

use super::*;
use penelope_app::ports::McpAdmin;

fn with_prompts(tools: Arc<Mutex<Vec<Value>>>) -> Handler {
    let base = server(tools);
    Arc::new(move |m, p| match m {
        "prompts/list" => Ok(json!({"prompts": [{"name": "resume", "description": "Résumé"}]})),
        "prompts/get" => Ok(json!({"messages": [{"role": "user",
            "content": {"type": "text", "text": format!("résume {}", p["arguments"]["sujet"])}}]})),
        _ => base(m, p),
    })
}

/// L'entretien comme en production : un passage toutes les quinze secondes.
async fn tick(clock: &TestClock, sup: &McpSupervisor, ms: i64) {
    for _ in 0..ms / 15_000 {
        clock.advance_ms(15_000);
        sup.maintenance().await;
    }
}

async fn running(sup: &McpSupervisor) -> Vec<String> {
    sup.statuses()
        .await
        .into_iter()
        .filter(|s| s.running)
        .map(|s| s.name)
        .collect()
}

async fn status(sup: &McpSupervisor, name: &str) -> ServerStatus {
    sup.statuses()
        .await
        .into_iter()
        .find(|s| s.name == name)
        .unwrap()
}

async fn pings(fake: &FakeConnector, name: &str) -> usize {
    fake.last_transport(name)
        .call_log()
        .await
        .iter()
        .filter(|(m, _)| m == "ping")
        .count()
}

async fn use_once(sup: &McpSupervisor, name: &str) {
    sup.call(
        &format!("mcp__{name}__list_issues"),
        &json!({}),
        Default::default(),
    )
    .await
    .unwrap();
}

/// #457 : chaque sonde rendue remettait l'inactivité à zéro, et aucun serveur paresseux
/// ne s'arrêtait jamais (cinq vivaient depuis deux à six jours). L'ancien test sautait
/// onze minutes d'un coup, ce que la production ne fait pas : ici l'horloge avance par
/// pas de quinze secondes. Le serveur répond à ses sondes et s'arrête quand même au bout
/// de `idle_timeout` ; `"0"` et `eager_schemas` le gardent ; l'appel suivant le relance.
#[tokio::test]
async fn an_idle_lazy_server_stops_although_it_answers_the_probe() {
    let (_d, _s, clock, fake, sup) = setup().await;
    for name in ["expose", "garde", "lent"] {
        fake.serve(name, server(two_tools()));
    }
    declare(
        &sup,
        "expose",
        "idle_timeout = \"10m\"\neager_schemas = true\n",
    );
    declare(&sup, "garde", "");
    declare(&sup, "lent", "idle_timeout = \"10m\"\n");
    sup.reload().await;
    // `penelope mcp edit garde idle_timeout 0` : le zéro arrive en nombre.
    sup.edit("garde", &json!({"idle_timeout": 0}))
        .await
        .unwrap();
    for name in ["expose", "garde", "lent"] {
        use_once(&sup, name).await;
    }
    let kept = fake.opened("garde");

    tick(&clock, &sup, 9 * 60_000 + 45_000).await;
    assert_eq!(running(&sup).await, vec!["expose", "garde", "lent"]);
    assert_eq!(pings(&fake, "lent").await, 9, "une sonde par minute");

    tick(&clock, &sup, 15_000).await;
    assert_eq!(running(&sup).await, vec!["expose", "garde"]);
    let lent = status(&sup, "lent").await;
    assert_eq!(lent.state, ServerState::Configured, "{lent:?}");
    assert!(lent.last_error.is_none(), "{lent:?}");

    use_once(&sup, "lent").await;
    assert_eq!(fake.opened("lent"), 2, "relancé à la demande");
    tick(&clock, &sup, 20 * 60_000).await;
    assert_eq!(running(&sup).await, vec!["expose", "garde"]);
    assert_eq!(fake.opened("garde"), kept, "jamais relancé");
}

/// Ce que la sonde faisait déjà : un serveur vivant qui ne répond plus est perdu, avec
/// son erreur, bien avant son délai d'inactivité.
#[tokio::test]
async fn a_mute_server_is_lost_at_its_first_probe() {
    let (_d, _s, clock, fake, sup) = setup().await;
    let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let a2 = alive.clone();
    let base = server(two_tools());
    fake.serve(
        "sonde",
        Arc::new(move |m, p| {
            if m == "ping" && !a2.load(Ordering::SeqCst) {
                return Err(McpError::Transport("plus personne".into()));
            }
            base(m, p)
        }),
    );
    declare(&sup, "sonde", "idle_timeout = \"1h\"\n");
    sup.reload().await;
    use_once(&sup, "sonde").await;

    tick(&clock, &sup, 2 * 60_000).await;
    assert_eq!(running(&sup).await, vec!["sonde"], "sondé, toujours là");
    assert_eq!(pings(&fake, "sonde").await, 2);

    alive.store(false, Ordering::SeqCst);
    tick(&clock, &sup, 60_000).await;
    assert!(running(&sup).await.is_empty());
    let sonde = status(&sup, "sonde").await;
    assert!(sonde.last_error.is_some(), "{sonde:?}");
}

/// #457 : `last_used` n'est écrit qu'à la fin d'un appel. Un outil qui travaille trois
/// minutes passait pour un serveur muet : sondé en plein travail, il perdait sa connexion
/// s'il ne rendait pas le `ping` en dix secondes, et un `idle_timeout` plus court que
/// l'appel l'aurait arrêté. Tant que l'appel tourne : ni sonde, ni arrêt ; l'inactivité
/// compte de sa fin.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_in_progress_is_neither_probed_nor_stopped() {
    let (_d, _s, clock, fake, sup) = setup().await;
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let working = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let base = server(two_tools());
    fake.serve(
        "long",
        Arc::new(move |m, p| {
            if m == "tools/call" {
                working.store(true, Ordering::SeqCst);
                let _ = entered_tx.send(());
                let _ = release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(30));
                working.store(false, Ordering::SeqCst);
            }
            // Un serveur à un seul fil ne rend pas de `ping` pendant qu'il travaille.
            if m == "ping" && working.load(Ordering::SeqCst) {
                return Err(McpError::Timeout {
                    method: "ping".into(),
                    ms: 10_000,
                });
            }
            base(m, p)
        }),
    );
    declare(&sup, "long", "idle_timeout = \"2m\"\n");
    sup.reload().await;

    let call = tokio::spawn({
        let sup = sup.clone();
        async move {
            sup.call("mcp__long__list_issues", &json!({}), Default::default())
                .await
        }
    });
    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(10)))
        .await
        .unwrap()
        .expect("l'appel est parti");

    tick(&clock, &sup, 3 * 60_000).await;
    let long = status(&sup, "long").await;
    assert!(long.running && long.last_error.is_none(), "{long:?}");
    assert_eq!(
        pings(&fake, "long").await,
        0,
        "pas de sonde pendant l'appel"
    );
    assert_eq!(fake.opened("long"), 1);

    release_tx.send(()).unwrap();
    call.await.unwrap().expect("l'appel aboutit");
    tick(&clock, &sup, 105_000).await;
    assert_eq!(
        running(&sup).await,
        vec!["long"],
        "deux minutes après sa fin"
    );
    assert_eq!(pings(&fake, "long").await, 1);
    tick(&clock, &sup, 15_000).await;
    assert!(running(&sup).await.is_empty());
}

/// Le serveur MCP de Slack répond `-32601 Method not found` à `ping` (#276). La sonde
/// d'entretien comptait ce refus comme une panne : à chaque minute de silence le serveur
/// repassait en `connecting` avec cette erreur, et `doctor` avertissait alors que ses
/// outils répondaient. Il reste `ready`, et `ping` n'est envoyé qu'une fois par session.
#[tokio::test]
async fn a_server_that_refuses_ping_stays_ready_through_maintenance() {
    let (_d, _s, clock, fake, sup) = setup().await;
    let base = server(two_tools());
    fake.serve(
        "slack",
        Arc::new(move |m, p| {
            if m == "ping" {
                return Err(McpError::Rpc {
                    code: penelope_mcp::protocol::METHOD_NOT_FOUND,
                    message: "Method not found: ping".into(),
                    data: None,
                });
            }
            base(m, p)
        }),
    );
    declare(&sup, "slack", "idle_timeout = \"1h\"\n");
    sup.reload().await;
    sup.call("mcp__slack__list_issues", &json!({}), Default::default())
        .await
        .unwrap();

    for _ in 0..2 {
        clock.advance_ms(2 * 60_000);
        sup.maintenance().await;
    }
    let st = sup
        .statuses()
        .await
        .into_iter()
        .find(|s| s.name == "slack")
        .unwrap();
    assert_eq!(st.state, ServerState::Ready, "{st:?}");
    assert!(st.running && st.last_error.is_none(), "{st:?}");
    let pings = fake
        .last_transport("slack")
        .call_log()
        .await
        .iter()
        .filter(|(m, _)| m == "ping")
        .count();
    assert_eq!(pings, 1, "le refus est retenu pour la session");
    sup.call("mcp__slack__list_issues", &json!({}), Default::default())
        .await
        .unwrap();
}

/// Au-delà de `mcp.max_processes`, les serveurs lazy les moins récemment utilisés
/// s'arrêtent.
#[tokio::test]
async fn the_process_cap_stops_the_least_recently_used() {
    let (_d, s, clock, fake, sup) = setup().await;
    s.config
        .mutate("test", |c| {
            c.mcp.max_processes = 1;
            Ok(vec!["mcp.max_processes".into()])
        })
        .unwrap();
    for name in ["ancien", "recent"] {
        fake.serve(name, server(two_tools()));
        declare(&sup, name, "");
    }
    sup.reload().await;
    for name in ["ancien", "recent"] {
        sup.call(
            &format!("mcp__{name}__list_issues"),
            &json!({}),
            Default::default(),
        )
        .await
        .unwrap();
        clock.advance_ms(1_000);
    }
    sup.maintenance().await;
    let running: Vec<String> = sup
        .statuses()
        .await
        .into_iter()
        .filter(|s| s.running)
        .map(|s| s.name)
        .collect();
    assert_eq!(running, vec!["recent"]);
}

/// `/p` : prompts listés et rendus par leur serveur, via le port d'administration.
#[tokio::test]
async fn prompts_are_listed_and_rendered_through_the_admin_port() {
    let (_d, _s, _c, fake, sup) = setup().await;
    fake.serve("docs", with_prompts(two_tools()));
    declare(&sup, "docs", "");
    sup.reload().await;
    let admin: Arc<dyn McpAdmin> = sup.clone();
    let prompts = admin.prompts("docs").await.unwrap();
    assert_eq!(prompts[0]["name"], "resume");
    let rendered = admin
        .get_prompt("docs", "resume", json!({"sujet": "la veille"}))
        .await
        .unwrap();
    assert!(
        rendered.to_string().contains("résume \\\"la veille\\\""),
        "{rendered}"
    );
    for err in [
        admin.prompts("absent").await.unwrap_err(),
        admin
            .get_prompt("absent", "x", json!({}))
            .await
            .unwrap_err(),
        admin.logs("absent", 5).await.unwrap_err(),
    ] {
        assert!(err.contains("penelope mcp list"), "{err}");
    }
}

/// Les modifications refusées le disent sans toucher à la déclaration.
#[tokio::test]
async fn invalid_edits_and_removals_are_refused() {
    let (_d, _s, _c, fake, sup) = setup().await;
    fake.serve("a", server(two_tools()));
    declare(&sup, "a", "");
    sup.reload().await;
    let before = std::fs::read_to_string(sup.dir().join("a.toml")).unwrap();
    for (patch, why) in [
        (json!(["enabled"]), "objet JSON"),
        (json!({"name": "b"}), "ne change pas"),
        (json!({"couleur": "bleu"}), "champ inconnu"),
    ] {
        let err = sup.edit("a", &patch).await.unwrap_err();
        assert!(err.contains(why), "{patch} : {err}");
    }
    assert_eq!(
        std::fs::read_to_string(sup.dir().join("a.toml")).unwrap(),
        before
    );
    assert!(
        sup.remove("absent")
            .await
            .unwrap_err()
            .contains("penelope mcp list")
    );

    sup.set_enabled("a", false).await.unwrap();
    let err = sup.restart("a").await.unwrap_err();
    assert!(err.contains("penelope mcp enable a"), "{err}");
}

/// Une déclaration partagée avec d'autres serveurs ne se réécrit ni ne se retire par
/// nom : il faut la modifier à la main.
#[tokio::test]
async fn a_server_from_a_shared_file_is_edited_by_hand() {
    let (_d, _s, _c, fake, sup) = setup().await;
    fake.serve("x", server(two_tools()));
    fake.serve("y", server(two_tools()));
    std::fs::create_dir_all(sup.dir()).unwrap();
    std::fs::write(
        sup.dir().join("commun.toml"),
        "[servers.x]\ncommand = \"/opt/mcp/x\"\n\n[servers.y]\ncommand = \"/opt/mcp/y\"\n",
    )
    .unwrap();
    let report = sup.reload().await;
    assert_eq!(report.added, vec!["x", "y"], "{report:?}");
    let err = sup.remove("x").await.unwrap_err();
    assert!(err.contains("plusieurs"), "{err}");
    let err = sup.edit("x", &json!({"timeout": "60s"})).await.unwrap_err();
    assert!(err.contains("plusieurs"), "{err}");
}

/// #466, le test de l'issue : le serveur d'autorisation refuse le jeton d'un serveur. Le
/// propriétaire reçoit un seul message pour dix passes, et la reconnexion efface
/// l'alerte. Avant le premier chargement de `mcp.d`, le superviseur le dit : sa liste
/// vide ne veut pas encore dire « aucun serveur ».
#[tokio::test]
async fn a_revoked_token_is_told_once_and_cleared_by_reconnecting() {
    use penelope_app::mcp_watch;
    use penelope_app::ports::McpAdmin;
    let (_d, s, clock, fake, sup) = setup().await;
    // L'horloge de test démarre à 04:00 chez le propriétaire, dans ses heures calmes :
    // midi, pour que l'alerte parte au lieu d'attendre.
    clock.advance_hours(8);
    fake.fail_open.lock().unwrap().insert(
        "agenda".into(),
        "autorisation requise : le renouvellement du jeton de `agenda` est refusé (HTTP 400) ; \
         `penelope mcp auth agenda`, ou `/mcp auth agenda` dans la conversation"
            .into(),
    );
    declare(&sup, "agenda", "");
    assert!(!McpAdmin::loaded(&*sup));
    sup.reload().await;
    assert!(McpAdmin::loaded(&*sup));

    let rec = penelope_app::testing::RecordingMessenger::new();
    for _ in 0..10 {
        mcp_watch::tick(&s, &sup.statuses().await, Some(rec.as_ref())).await;
        clock.advance_secs(60);
    }
    let texts = rec.texts();
    assert_eq!(texts.len(), 1, "{texts:?}");
    assert!(
        texts[0].contains(
            "`agenda` : autorisation requise. Cause : le renouvellement du jeton de `agenda` \
             est refusé (HTTP 400). Pour le rebrancher : `/mcp auth agenda`"
        ),
        "{}",
        texts[0]
    );
    assert!(mcp_watch::digest_line(&s).await.is_some());

    fake.fail_open.lock().unwrap().clear();
    fake.serve("agenda", server(two_tools()));
    sup.restart("agenda").await.unwrap();
    mcp_watch::tick(&s, &sup.statuses().await, Some(rec.as_ref())).await;
    assert!(mcp_watch::standing(&s).await.is_empty());
    assert_eq!(mcp_watch::digest_line(&s).await, None);
    assert_eq!(rec.texts().len(), 1);
}

#[tokio::test]
async fn connecting_is_observable_only_during_an_attempt() {
    let (_d, _s, _clock, fake, sup) = setup().await;
    fake.set_open_delay(Duration::from_secs(60));
    declare(&sup, "lent", "");
    let job = sup.boot();
    tokio::time::timeout(Duration::from_secs(3), async {
        while fake.opened("lent") == 0 {
            tokio::task::yield_now().await;
        }
        let current = status(&sup, "lent").await;
        assert_eq!(current.state, ServerState::Connecting);
        assert!(!current.running);
    })
    .await
    .unwrap();
    // La fiche complète répond aussi, avec les lignes gardées du dernier échec (#549).
    let slot = sup.slot("lent").await.unwrap();
    slot.info(|i| i.last_logs = vec!["ligne gardée".into()]);
    let detail = tokio::time::timeout(Duration::from_secs(1), sup.show("lent"))
        .await
        .expect("la fiche attend la fin de la négociation")
        .unwrap();
    assert_eq!(detail["status"]["state"], "connecting");
    assert_eq!(detail["logs"], json!(["ligne gardée"]));
    job.abort();
    let _ = job.await;
    assert_eq!(status(&sup, "lent").await.state, ServerState::Configured);
}

#[tokio::test]
async fn only_scheduled_retries_are_started_by_maintenance() {
    let (_d, _s, clock, fake, sup) = setup().await;
    declare(&sup, "lazy", "");
    declare(&sup, "eager", "lazy_start = false");
    declare(&sup, "schemas", "eager_schemas = true");
    sup.reload().await;
    for name in ["lazy", "eager", "schemas"] {
        let expected = if name == "lazy" {
            ServerState::OnDemand
        } else {
            ServerState::RetryScheduled
        };
        assert_eq!(status(&sup, name).await.state, expected);
        fake.serve(name, server(two_tools()));
    }
    sup.maintenance().await;
    assert_eq!(fake.opened("eager"), 1);
    tick(&clock, &sup, 15_000).await;
    for name in ["eager", "schemas"] {
        let st = status(&sup, name).await;
        assert_eq!(
            (st.state, st.tool_count, st.failures),
            (ServerState::Ready, 2, 0)
        );
        assert!(st.last_error.is_none());
    }
    assert_eq!(fake.opened("lazy"), 1);
    assert_eq!(status(&sup, "lazy").await.state, ServerState::OnDemand);
}

#[tokio::test]
async fn early_exit_persists_only_a_diagnostic_then_restart_refreshes_tools() {
    let (dir, services, clock, _fake, _) = setup().await;
    services
        .config
        .mutate("test", |c| {
            c.sandbox.allow_full_for = vec!["pont".into()];
            Ok(vec!["sandbox.allow_full_for".into()])
        })
        .unwrap();
    let sup = McpSupervisor::new(
        services.clone(),
        Arc::new(ProcessConnector::new(services.clone())),
    );
    let script = dir.path().join("serveur.sh");
    std::fs::write(
        &script,
        "echo 'Bearer secret-synthetique' >&2\necho 'QA_URL is not set' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::create_dir_all(sup.dir()).unwrap();
    std::fs::write(sup.dir().join("pont.toml"), format!(
        "command = \"/bin/sh\"\nargs = [\"{}\"]\nprotocol = \"2025-11-25\"\nsandbox_profile = \"full\"\n",script.display()
    )).unwrap();
    sup.reload().await;
    let (state, error): (String, String) = services
        .store
        .read(|c| {
            Ok(c.query_row(
                "SELECT state, last_error FROM mcp_servers WHERE name='pont'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(state, "on_demand");
    assert!(
        error.contains("code 1") && error.contains("variable d’environnement manquante"),
        "{error}"
    );
    assert!(
        !error.contains("secret-synthetique") && !error.contains("QA_URL"),
        "{error}"
    );
    tick(&clock, &sup, 60_000).await;
    assert_eq!(status(&sup, "pont").await.failures, 1);
    // Même déclaration, le programme a été corrigé sans redémarrage du Core.
    std::fs::write(&script, r#"while IFS= read -r line; do
        id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
        case "$line" in
            *'"initialize"'*) result='{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"pont","version":"1"}}' ;;
            *'"tools/list"'*) result='{"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}' ;;
            *) continue ;;
        esac
        printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
    done"#).unwrap();
    let st = sup.restart("pont").await.unwrap();
    assert_eq!(
        (st.state, st.tool_count, st.failures),
        (ServerState::Ready, 1, 0)
    );
    assert!(st.last_error.is_none());
    sup.stop_all().await;
}
