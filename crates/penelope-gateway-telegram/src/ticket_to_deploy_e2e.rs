//! CA 12. Les effets sont simulés par le test, le cœur ne pilote aucun déploiement.
//! La mission conserve sa preuve indépendante et les reçus survivent à deux redémarrages.
use crate::telegram::{TelegramChat, TelegramGateway};
use penelope_app::bus::Origin;
use penelope_app::services::Services;
use penelope_app::{engine::TurnIntake, mission};
use penelope_daemon::runtime::Daemon;
use penelope_kernel::clock::TestClock;
use penelope_kernel::effects::{EffectKind, EffectSpec, Planned};
use penelope_llm::mock::{MockProvider, Scripted};
use penelope_llm::types::ToolCall;
use penelope_mcp_host::testing::{FakeConnector, declare, server, tool};
use penelope_telegram::mock::{MockTransport, updates};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const OWNER: i64 = 42;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Essai",
            "-c",
            "user.email=essai@example.org",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?} : {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Dépôt d'origine : un Makefile qui teste, déploie et vérifie, et `.penelope/deploy.toml`.
fn origin_repo(root: &Path) -> PathBuf {
    let source = root.join("source");
    std::fs::create_dir_all(source.join(".penelope")).unwrap();
    std::fs::write(
        source.join("Makefile"),
        "test:\n\t@test -f fixed.txt && echo tests verts\n\
         lint:\n\t@echo lint propre\n\
         deploy:\n\t@echo \"deploy $(ENV)\" >> deployed.txt\n\
         smoke:\n\t@test -f deployed.txt && echo en ligne\n\
         rollback:\n\t@echo rollback >> rolledback.txt\n",
    )
    .unwrap();
    std::fs::write(
        source.join(".penelope/deploy.toml"),
        "[environments.prod]\ndeploy = \"make deploy ENV=prod\"\n",
    )
    .unwrap();
    std::fs::write(source.join("README.md"), "Service à corriger\n").unwrap();
    git(&source, &["init", "-q", "-b", "main"]);
    git(&source, &["add", "."]);
    git(&source, &["commit", "-q", "-m", "initial"]);
    let bare = root.join("origin.git");
    git(
        root,
        &[
            "clone",
            "-q",
            "--bare",
            source.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    bare
}

fn call(id: &str, name: &str, args: Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: args,
    }
}

struct World {
    _dir: tempfile::TempDir,
    home: PathBuf,
    clock: TestClock,
    p: Arc<MockProvider>,
    fake: Arc<FakeConnector>,
    t: Arc<MockTransport>,
    comments: Arc<Mutex<Vec<Value>>>,
    prs: Arc<AtomicUsize>,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let comments: Arc<Mutex<Vec<Value>>> = Arc::default();
        let prs: Arc<AtomicUsize> = Arc::default();
        let fake = Arc::new(FakeConnector::default());

        let tracker = server(Arc::new(Mutex::new(vec![
            tool("get_issue", json!({"readOnlyHint": true})),
            tool("search_issues", json!({"readOnlyHint": true})),
            tool(
                "update_issue",
                json!({"readOnlyHint": false, "destructiveHint": false, "openWorldHint": true}),
            ),
        ])));
        let seen = comments.clone();
        fake.serve(
            "redmine",
            Arc::new(move |m, p| match (m, p["name"].as_str()) {
                ("tools/call", Some("search_issues")) => Ok(json!({
                    "content": [{"type": "text", "text": "#42 Le service renvoie 500 (Yobbu)\n#43 Export CSV lent (Yobbu)"}]
                })),
                ("tools/call", Some("get_issue")) => Ok(json!({
                    "content": [{"type": "text", "text": "#42 Le service renvoie 500"}],
                    "structuredContent": {"id": 42, "subject": "Le service renvoie 500"}
                })),
                ("tools/call", Some("update_issue")) => {
                    seen.lock().unwrap().push(p["arguments"].clone());
                    Ok(json!({"content": [{"type": "text", "text": "commentaire ajouté"}]}))
                }
                _ => tracker(m, p),
            }),
        );
        let forge = server(Arc::new(Mutex::new(vec![tool(
            "create_pull_request",
            json!({"readOnlyHint": false, "destructiveHint": false, "openWorldHint": true}),
        )])));
        let opened = prs.clone();
        fake.serve(
            "github",
            Arc::new(move |m, p| match (m, p["name"].as_str()) {
                ("tools/call", Some("create_pull_request")) => {
                    opened.fetch_add(1, Ordering::SeqCst);
                    Ok(json!({
                        "content": [{"type": "text", "text": "PR #12 ouverte"}],
                        "structuredContent": {"number": 12}
                    }))
                }
                _ => forge(m, p),
            }),
        );
        World {
            home,
            clock: TestClock::new(1_789_516_800_000),
            p: Arc::new(MockProvider::new()),
            fake,
            t: MockTransport::new(),
            comments,
            prs,
            _dir: dir,
        }
    }

    /// Un daemon neuf sur le même état : ce que voit un redémarrage après `kill -9`.
    async fn boot(&self) -> (Arc<Daemon>, Arc<TelegramGateway>) {
        let shared: penelope_kernel::clock::SharedClock = Arc::new(self.clock.clone());
        // La vie précédente libère la base de façon asynchrone (fil écrivain).
        let mut attempt = 0;
        let s = loop {
            match Services::for_tests(self.home.clone(), shared.clone()).await {
                Ok(s) => break Arc::new(s),
                Err(e) if attempt < 100 => {
                    attempt += 1;
                    let _ = e;
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                Err(e) => panic!("redémarrage impossible : {e}"),
            }
        };
        let d = Arc::new(Daemon::from_services(s));
        d.publish_config("test", |c| {
            c.telegram.rate_per_chat_per_s = 1_000.0;
            Ok(vec!["telegram.rate_per_chat_per_s".into()])
        })
        .unwrap();
        d.set_provider_override(self.p.clone());
        let g = TelegramGateway::with_transport(d.core.clone(), self.t.clone());
        g.register();
        d.slots
            .set_orchestrator(Arc::new(penelope_daemon::runtime::orchestrator_of(&d.core)));
        let sup = penelope_mcp_host::testing::supervisor(d.services.clone(), self.fake.clone());
        declare(&sup, "redmine", "");
        declare(&sup, "github", "");
        d.slots.set_mcp(sup.clone());
        sup.reload().await;
        d.recover().await.unwrap();
        (d, g)
    }
}

/// Fin brutale d'une vie : plus rien ne tient le daemon (les hooks forment des cycles
/// avec la passerelle et l'orchestrateur), la base se libère.
fn kill(d: Arc<Daemon>, g: Arc<TelegramGateway>) {
    *d.slots.messenger.write().unwrap() = None;
    *d.slots.delivery.write().unwrap() = None;
    *d.slots.orchestrator.write().unwrap() = None;
    *d.slots.mcp.write().unwrap() = None;
    *d.slots.mcp_supervisor.write().unwrap() = None;
    d.handle.shutdown();
    drop(g);
    drop(d);
}

async fn click(
    g: &Arc<TelegramGateway>,
    t: &MockTransport,
    label: &str,
    clicked: &mut BTreeSet<String>,
    update: &mut i64,
) -> bool {
    let calls = t.calls().await;
    let token = calls.iter().rev().find_map(|(_, body)| {
        body["reply_markup"]["inline_keyboard"]
            .as_array()?
            .iter()
            .flat_map(|row| row.as_array().cloned().unwrap_or_default())
            .find_map(|b| {
                let data = b["callback_data"].as_str()?.to_string();
                (b["text"].as_str()? == label && !clicked.contains(&data)).then_some(data)
            })
    });
    let Some(token) = token else {
        return false;
    };
    clicked.insert(token.clone());
    *update += 1;
    g.process_update(&updates::callback(*update, OWNER, &token, 7000 + *update))
        .await
        .unwrap();
    true
}

#[tokio::test]
async fn ca_12_1_ticket_to_deploy_runs_end_to_end_and_survives_restarts() {
    let w = World::new();
    let origin = origin_repo(w._dir.path());

    let (d, g) = w.boot().await;
    let s = &d.services;
    let sid = d.chat_session_for(&Origin::Cli).await.unwrap();
    let repo = penelope_executor::executor::default_workspaces(s)
        .remove(0)
        .join("repo");
    std::fs::create_dir_all(repo.parent().unwrap()).unwrap();
    git(
        w._dir.path(),
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            repo.to_str().unwrap(),
        ],
    );
    let (m, _) = mission::start(
        s,
        &sid,
        mission::Request {
            goal: "Corrige le ticket 42".into(),
            cwd: Some(repo.display().to_string()),
            check: Some("make test smoke".into()),
            ..Default::default()
        },
        &Origin::Cli,
    )
    .await
    .unwrap();
    let id = m.public_id().unwrap();
    let card = s
        .approvals
        .create(
            penelope_hitl::ApprovalKind::ToolCall,
            "fs_write",
            penelope_kernel::risk::RiskClass::Write,
            json!({"path":"fixed.txt","content":"corrigé"}),
            vec!["Autoriser".into()],
            Some(&sid),
            Some(&id),
            false,
        )
        .await
        .unwrap();
    g.send_approval_card(OWNER, None, &card).await.unwrap();
    g.flush_outbox().await.unwrap();
    kill(d, g);
    let (d, g) = w.boot().await;
    let s = &d.services;
    assert_eq!(
        mission::load(s, &sid).await.unwrap().public_id().as_ref(),
        Some(&id)
    );
    let answered_plan = click(&g, &w.t, "✅ Autoriser", &mut BTreeSet::new(), &mut 0).await;
    assert!(answered_plan, "{:?}", w.t.calls().await);
    assert_eq!(
        s.approvals
            .get(card.id.as_str())
            .await
            .unwrap()
            .unwrap()
            .state,
        penelope_hitl::ApprovalState::Approved
    );
    git(&repo, &["checkout", "-q", "-b", "penelope/42"]);
    std::fs::write(repo.join("fixed.txt"), "corrigé").unwrap();
    git(&repo, &["add", "fixed.txt"]);
    git(&repo, &["commit", "-qm", "Corrige le ticket 42"]);
    let mut receipts = Vec::new();
    for (tool, kind, args) in [
        ("git_push", EffectKind::Git, json!({"branch":"penelope/42"})),
        (
            "mcp__github__create_pull_request",
            EffectKind::Mcp,
            json!({"head":"penelope/42","base":"main"}),
        ),
        ("deploy", EffectKind::Shell, json!({"env":"prod"})),
        (
            "mcp__redmine__update_issue",
            EffectKind::Mcp,
            json!({"id":42,"status":"resolved"}),
        ),
    ] {
        let spec = EffectSpec::new(kind, tool, args.clone())
            .session(&sid)
            .run(&id);
        let Planned::Fresh(key) = s.effects.plan(spec.clone()).await.unwrap() else {
            panic!("effet déjà vu")
        };
        s.effects.dispatching(&key).await.unwrap();
        let receipt = match tool {
            "git_push" => {
                // Copie locale dans le dépôt nu jetable, aucune publication.
                git(
                    &origin,
                    &[
                        "fetch",
                        "-q",
                        repo.to_str().unwrap(),
                        "penelope/42:penelope/42",
                    ],
                );
                json!({"branch":"penelope/42"})
            }
            "deploy" => {
                let status = Command::new("make")
                    .args(["test", "deploy", "ENV=prod", "smoke"])
                    .current_dir(&repo)
                    .status()
                    .unwrap();
                assert!(status.success());
                json!({"smoke":true})
            }
            _ => d
                .slots
                .mcp()
                .unwrap()
                .call_tool(tool, &args, Default::default())
                .await
                .unwrap(),
        };
        s.effects.complete(&key, receipt.clone()).await.unwrap();
        receipts.push((spec, receipt));
    }
    kill(d, g);
    let (d, g) = w.boot().await;
    for (spec, expected) in receipts {
        let Planned::Replayed(v) = d.services.effects.plan(spec).await.unwrap() else {
            panic!("rejeu interdit")
        };
        assert_eq!(v, expected);
    }
    w.p.set_responder(Some(Arc::new(|req| {
        if req.messages.iter().any(|m| m.text().contains("complexity")) {
            Scripted::Text(r#"{"complexity":"medium"}"#.into())
        } else {
            Scripted::Text("MISSION TERMINÉE".into())
        }
    })));
    d.enqueue_message(&sid, "vérifie la livraison", &Origin::Cli, None)
        .await
        .unwrap();
    drain(&d, &g).await;
    let state = mission::load(&d.services, &sid).await.unwrap();
    assert_eq!(state.public_id(), Some(id));
    assert_eq!(state.state, mission::State::Done, "{state:?}");
    assert!(answered_plan, "le plan a été approuvé par Telegram");

    // Push unique : la branche existe sur l'origine, avec le commit de l'agent.
    let out = Command::new("git")
        .args(["log", "--oneline", "penelope/42"])
        .current_dir(&origin)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stdout);
    assert!(log.contains("Corrige le ticket 42"), "{log}");

    assert_eq!(w.prs.load(Ordering::SeqCst), 1, "une seule PR");
    let comments = w.comments.lock().unwrap().clone();
    assert_eq!(comments.len(), 1, "un seul commentaire : {comments:?}");
    assert_eq!(comments[0]["status"], "resolved");

    let deployed = std::fs::read_to_string(repo.join("deployed.txt")).unwrap();
    assert_eq!(deployed, "deploy prod\n", "un seul déploiement");
    assert!(!repo.join("rolledback.txt").exists());

    // Les effets externes passés par le ledger sont chacun complétés une fois.
    let pushes: i64 = d
        .services
        .store
        .read(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM effects WHERE tool = 'git_push' AND state = 'completed'",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(pushes, 1);
}

/// Exécute les tours de conversation en file, comme le pool de runners.
async fn drain(d: &Arc<Daemon>, g: &Arc<TelegramGateway>) {
    while let Some(turn) = d.services.turns.claim("test").await.unwrap() {
        penelope_daemon::runner::process(d, turn, std::time::Duration::from_secs(30)).await;
    }
    g.flush_outbox().await.unwrap();
}

/// Issue #35 : « on traite des tickets Yobbu » en conversation. Pénélope cherche dans le

#[tokio::test]
async fn a_conversation_keeps_the_ticket_in_its_own_mission() {
    let w = World::new();
    let (d, g) = w.boot().await;
    d.services
        .kv_set("tg.onboard.proposed", "test")
        .await
        .unwrap();

    // 1. Le propriétaire parle ; Pénélope cherche ses tickets dans le tracker.
    w.p.reply(r#"{"complexity":"medium"}"#);
    w.p.push(Scripted::ToolCalls(
        String::new(),
        vec![call(
            "s1",
            "tool_call",
            json!({"name": "mcp__redmine__search_issues", "args": {"project": "yobbu", "assigned_to": "me"}}),
        )],
    ));
    w.p.reply("Tes tickets ouverts sur Yobbu : #42 Le service renvoie 500, #43 Export CSV lent.");
    g.process_update(&updates::text_message(
        1,
        OWNER,
        OWNER,
        "on traite quelques tickets Yobbu",
    ))
    .await
    .unwrap();
    drain(&d, &g).await;
    let sent: Vec<String> =
        w.t.calls()
            .await
            .iter()
            .filter_map(|(_, b)| b["text"].as_str().map(String::from))
            .collect();
    assert!(sent.iter().any(|m| m.contains("#42")), "{sent:?}");

    // 2. Un échange, puis la proposition de lancement.
    let brief = "Ticket #42 (Yobbu) : le service renvoie 500 sur /health. Constat : la \
                 sonde lit une variable absente. Décision : corriger sans toucher l'API.";

    let origin = Origin::Telegram {
        chat_id: OWNER,
        topic_id: None,
        message_id: None,
    };
    let sid = d.chat_session_for(&origin).await.unwrap();
    let (first, _) = mission::start(
        &d.services,
        &sid,
        mission::Request {
            goal: brief.into(),
            ..Default::default()
        },
        &origin,
    )
    .await
    .unwrap();
    kill(d, g);
    let (d, _) = w.boot().await;
    let m = mission::read(&d.services, &sid).await.unwrap().unwrap();
    assert_eq!(m.public_id(), first.public_id());
    assert_eq!(m.goal, brief);
    assert_eq!(m.origin().telegram_chat(), Some((OWNER, None)));
    assert_eq!(d.services.turns.pending_count().await.unwrap(), 0);
}
