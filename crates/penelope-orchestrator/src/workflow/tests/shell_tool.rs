//! Étapes `shell` et `tool` : les issues autres que le succès.

use super::*;

async fn run_one(e: &Env, id: &str, step: Value) -> Run {
    install(&e.d, wf(id, "etape", json!([step]))).await;
    let run = start_run(&e.d, id, json!({}), &owner(), None, 0)
        .await
        .unwrap();
    drive(&e.d, &run.id).await.unwrap();
    e.d.services.runs.get(&run.id).await.unwrap().unwrap()
}

fn outcomes() -> Value {
    json!([
        {"goto": "$done", "condition": {"type": "step_result", "result": "success"}},
        {"goto": "$blocked"}
    ])
}

#[tokio::test]
async fn a_shell_step_without_a_command_for_this_os_is_an_error() {
    let e = env().await;
    let run = run_one(
        &e,
        "ailleurs",
        json!({"id": "etape", "type": "shell", "command": {"plan9": "true"},
               "transitions": outcomes()}),
    )
    .await;
    assert_eq!(run.state, RunState::Blocked);
    let err = run.step_outputs["etape"]["error"].as_str().unwrap();
    assert!(err.starts_with("pas de commande pour"), "{err}");
}

/// #106 : sous un profil qui coupe le réseau, un échec qui ressemble à une panne réseau
/// le dit ; sans bac à sable (profil `full` des tests hors macOS), rien n'est ajouté.
#[tokio::test]
async fn a_network_failure_under_the_sandbox_says_so() {
    let e = env().await;
    let run = run_one(
        &e,
        "reseau",
        json!({"id": "etape", "type": "shell",
               "command": "echo 'curl: (6) Could not resolve host: exemple.invalid' >&2; exit 6",
               "transitions": outcomes()}),
    )
    .await;
    let out = &run.step_outputs["etape"];
    assert_eq!(out["exitCode"], 6);
    assert!(
        out["stderr"]
            .as_str()
            .unwrap()
            .contains("Could not resolve")
    );
    let sandboxed = e.d.services.config.config().sandbox.default_profile != "full";
    assert_eq!(
        out["note"]
            .as_str()
            .is_some_and(|n| n.contains("network: true")),
        sandboxed,
        "{out}"
    );
}

/// Un refus du propriétaire est un échec de l'étape, et l'outil ne tourne pas.
#[tokio::test]
async fn a_denied_tool_step_fails_without_running() {
    let e = env().await;
    install(
        &e.d,
        wf(
            "refus",
            "ecrire",
            json!([
                {"id": "ecrire", "type": "tool", "tool": "fs_write",
                 "args": {"path": "{{workdir}}/note.txt", "content": "non"},
                 "transitions": outcomes()}
            ]),
        ),
    )
    .await;
    let run = start_run(&e.d, "refus", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    drive(&e.d, &run.id).await.unwrap();
    let approvals = e.r.approvals();
    penelope_agent::decide_approval(
        &e.d.agent,
        &approvals[0],
        &penelope_hitl::Decision::deny("test", None),
    )
    .await
    .unwrap();
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Blocked);
    let run = e.d.services.runs.get(&run.id).await.unwrap().unwrap();
    assert_eq!(
        run.step_outputs["ecrire"]["error"],
        "appel refusé par le propriétaire"
    );
    assert!(
        !std::path::Path::new(run.workdir.as_deref().unwrap())
            .join("note.txt")
            .exists()
    );
}

/// Arguments invalides : l'étape échoue avant toute carte (#117) ; un outil qui répond
/// en erreur donne un échec qui porte son texte.
#[tokio::test]
async fn tool_step_errors_are_reported_in_the_step_output() {
    let e = env().await;
    let run = run_one(
        &e,
        "sans-args",
        json!({"id": "etape", "type": "tool", "tool": "fs_read", "args": {},
               "transitions": outcomes()}),
    )
    .await;
    assert_eq!(run.state, RunState::Blocked);
    assert!(run.step_outputs["etape"]["error"].is_string());
    assert!(
        e.r.approvals().is_empty(),
        "aucune carte pour un appel invalide"
    );

    let run = run_one(
        &e,
        "absent",
        json!({"id": "etape", "type": "tool", "tool": "fs_read",
               "args": {"path": "{{workdir}}/absent.txt"},
               "transitions": outcomes()}),
    )
    .await;
    assert_eq!(run.state, RunState::Blocked, "{:?}", run.step_outputs);
    let out = &run.step_outputs["etape"];
    assert_eq!(out["error"], out["text"], "{out}");
    assert!(!out["text"].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn a_shell_plan_does_not_authorize_an_unrelated_directory_or_raw_substitution() {
    for step in [
        json!({"command":"true","cwd":"../ailleurs"}),
        json!({"command":"echo {{run.id}} > resultat","quote":false}),
    ] {
        let e = env().await;
        let run = run_one(
            &e,
            "portee",
            json!({
                "id":"etape", "type":"shell","command":step["command"],
                "quote":step["quote"].as_bool().unwrap_or(true),
                "cwd":step["cwd"].as_str().unwrap_or(""),"transitions":outcomes()
            }),
        )
        .await;
        assert_eq!(run.state, RunState::Blocked, "{:?}", run.step_outputs);
        assert!(run.step_outputs["etape"]["exitCode"].is_null());
    }
}

#[tokio::test]
async fn workflow_and_chat_cover_the_same_effective_arguments() {
    for alias in [false, true] {
        let e = env().await;
        let args = json!({"path":"{{workdir}}/piece","content":"attendu"});
        let run = run_one(
            &e,
            "portee",
            json!({
                "id":"etape","type":"tool","tool":"fs_write","args":args,"transitions":outcomes()
            }),
        )
        .await;
        let file = std::path::Path::new(run.workdir.as_deref().unwrap()).join("piece");
        assert!(!file.exists());
        let cards = e.d.services.approvals.pending(3).await.unwrap();
        assert_eq!(cards.len(), 1, "{:?}", run.step_outputs);
        let card = &cards[0];
        let effective = json!({"path":file,"content":"attendu"});
        assert_eq!(card.subject, "fs_write");
        assert_eq!(card.payload["arguments"], effective);
        assert_eq!(
            card.payload["args_digest"],
            penelope_agent::args_digest(&effective)
        );
        let wf = e.d.services.workflows.get("portee").unwrap();
        let spec = TurnSpec {
            session_id: run.session_id.as_str().into(),
            run_id: Some(run.id.as_str().into()),
            turn_id: None,
            model_id: "mock/model".into(),
            fallback_models: vec![],
            tools: vec![],
            allowed_tools: vec![],
            cancel: CancelToken::new(),
        };
        let ctx = StepCtx {
            d: &e.d,
            run: &run,
            wf: &wf,
            step: &wf.steps[0],
            attempt: 0,
            cancel: &spec.cancel,
        };
        let (tool, arguments) = if alias {
            ("tool_call", json!({"name":"fs_write","args":effective}))
        } else {
            ("fs_write", effective)
        };
        e.p.push(Scripted::ToolCalls(
            String::new(),
            vec![ToolCall {
                id: "test".into(),
                name: tool.into(),
                arguments,
            }],
        ));
        let result = AgentLoop::new(e.d.agent.clone(), e.p.clone())
            .run_conversation(
                &spec,
                &MemoryConversation::new("Test", "Écris."),
                &ctx.executor().await,
                &NullSink,
            )
            .await
            .unwrap();
        let TurnOutcome::AwaitingApproval { approval_id } = result else {
            panic!("{result:?}")
        };
        let chat =
            e.d.services
                .approvals
                .get(&approval_id)
                .await
                .unwrap()
                .unwrap();
        for field in [
            "tool",
            "arguments",
            "args_digest",
            "double",
            "every_time",
            "reason",
        ] {
            assert_eq!(chat.payload[field], card.payload[field], "{field}");
        }
        assert!(!file.exists());
        penelope_agent::decide_approval(
            &e.d.agent,
            &card.id.0,
            &penelope_hitl::Decision::approve_once("test"),
        )
        .await
        .unwrap();
        assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Done);
        assert_eq!(std::fs::read_to_string(file).unwrap(), "attendu");
    }
}

#[tokio::test]
async fn a_denial_after_approval_blocks_the_resumed_workflow_before_dispatch() {
    let e = env().await;
    let run = run_one(
        &e,
        "revoque",
        json!({
            "id":"etape", "type":"tool", "tool":"fs_write",
            "args":{"path":"{{workdir}}/piece","content":"interdit"},
            "transitions":outcomes()
        }),
    )
    .await;
    let s = &e.d.services;
    let cards = s.approvals.pending(2).await.unwrap();
    assert_eq!(cards.len(), 1);
    penelope_agent::decide_approval(
        &e.d.agent,
        &cards[0].id.0,
        &penelope_hitl::Decision::approve_once("test"),
    )
    .await
    .unwrap();
    s.policies
        .create_rule(
            penelope_hitl::RuleScope::Tool,
            Some("fs_write"),
            None,
            None,
            PolicyDecision::Deny,
            penelope_kernel::risk::PolicyWindow::Always,
            None,
        )
        .await
        .unwrap();
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Blocked);
    assert!(
        !std::path::Path::new(run.workdir.as_deref().unwrap())
            .join("piece")
            .exists()
    );
    assert!(s.approvals.pending(1).await.unwrap().is_empty());
}

/// #545 : même run, même session, mêmes arguments effectifs. L’étape appelle
/// directement l’outil et la conversation passe par son enveloppe `tool_call`.
mod parity {
    use super::*;
    use penelope_agent::{CallScope, Gated, ToolExecutor, VerdictLayer};
    use penelope_app::hook_gate::{HookGate, PreToolGate};
    use penelope_mcp_host::testing::{FakeConnector, server, supervisor, tool};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Case {
        ServerDenial,
        Sensitive,
        Autonomous,
        Rewritten,
        ChangedAfterApproval,
    }

    struct Rewrite(AtomicBool);

    #[async_trait::async_trait]
    impl HookGate for Rewrite {
        async fn pre_tool(&self, _: &str, _: Option<&str>, _: &str, _: &Value) -> PreToolGate {
            let project = if self.0.load(Ordering::SeqCst) {
                "autre"
            } else {
                "corrige"
            };
            PreToolGate::Args {
                hook: "projet".into(),
                args: json!({"project":project}),
            }
        }
    }

    async fn serve(e: &Env, deny: bool) -> Arc<Mutex<Vec<Value>>> {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        let fake = Arc::new(FakeConnector::default());
        let base = server(Arc::new(Mutex::new(vec![tool(
            "modifier",
            json!({"readOnlyHint":false}),
        )])));
        fake.serve(
            "banc",
            Arc::new(move |method, params| {
                if method == "tools/call" {
                    seen.lock().unwrap().push(params["arguments"].clone());
                }
                base(method, params)
            }),
        );
        let sup = supervisor(e.d.services.clone(), fake);
        let mut cfg = penelope_mcp::config::ServerConfig::stdio("banc", "/opt/banc/simule", &[]);
        cfg.tool_policy
            .insert("modifier".into(), if deny { "deny" } else { "ask" }.into());
        sup.add(cfg, false).await.unwrap();
        e.d.set_mcp(sup);
        calls
    }

    #[tokio::test]
    async fn chat_and_workflow_apply_the_same_policy_before_dispatch_and_on_resume() {
        for case in [
            Case::ServerDenial,
            Case::Sensitive,
            Case::Autonomous,
            Case::Rewritten,
            Case::ChangedAfterApproval,
        ] {
            compare(case).await;
        }
    }

    async fn check_gate(
        case: Case,
        ctx: &StepCtx<'_>,
        spec: &TurnSpec,
        calls: [ToolCall; 2],
        effective: &Value,
    ) -> String {
        let (decision, layer) = match case {
            Case::ServerDenial => (PolicyDecision::Deny, VerdictLayer::ServerDeclaration),
            Case::Sensitive => (PolicyDecision::AskTwice, VerdictLayer::SensitiveConfig),
            Case::Autonomous => (PolicyDecision::Ask, VerdictLayer::ServerDeclaration),
            _ => (
                PolicyDecision::Ask,
                VerdictLayer::Hook {
                    name: "projet".into(),
                },
            ),
        };
        let mut reasons = Vec::new();
        let exec = ctx.executor().await;
        for call in calls {
            let info = exec.describe_call(&call.name, &call.arguments).await;
            let Gated::Go { verdict, args, .. } = CallScope::from(spec)
                .authorize(&ctx.d.agent, &exec, call, info)
                .await
                .unwrap()
            else {
                panic!("{case:?} : refus inattendu du hook")
            };
            assert_eq!(&args, effective, "{case:?}");
            assert_eq!(verdict.decision, decision, "{case:?}");
            assert_eq!(verdict.layer, layer, "{case:?}");
            reasons.push(verdict.reason);
        }
        assert_eq!(reasons[0], reasons[1]);
        reasons.remove(0)
    }

    async fn compare(case: Case) {
        let mut e = env().await;
        let calls = serve(&e, case == Case::ServerDenial).await;
        let hook = Arc::new(Rewrite(AtomicBool::new(false)));
        let rewritten = matches!(case, Case::Rewritten | Case::ChangedAfterApproval);
        if rewritten {
            Arc::make_mut(&mut e.d.cx.agent).hooks = hook.clone();
        }
        let s = &e.d.services;
        let sensitive = case == Case::Sensitive;
        let (name, args) = if sensitive {
            (
                "config_set",
                json!({"path":"sandbox.default_profile","value":"read-only"}),
            )
        } else {
            ("mcp__banc__modifier", json!({"project":"initial"}))
        };
        // Même une règle « Toujours » ne lève ni un refus du serveur ni le
        // plancher des réglages sensibles.
        if matches!(case, Case::ServerDenial | Case::Sensitive) {
            s.policies
                .create_rule(
                    penelope_hitl::RuleScope::Tool,
                    Some(name),
                    None,
                    None,
                    PolicyDecision::Auto,
                    penelope_kernel::risk::PolicyWindow::Always,
                    None,
                )
                .await
                .unwrap();
        }
        let raw = wf(
            "parite",
            "etape",
            json!([{
                "id":"etape","type":"tool","tool":name,"args":args,"transitions":outcomes()
            }]),
        );
        install(&e.d, raw).await;
        let run = start_run(&e.d, "parite", json!({}), &owner(), None, 0)
            .await
            .unwrap();
        penelope_app::autonomy::set(s, &run.id, case != Case::Rewritten)
            .await
            .unwrap();
        let wf = s.workflows.get("parite").unwrap();
        let spec = TurnSpec {
            session_id: run.session_id.as_str().into(),
            run_id: Some(run.id.as_str().into()),
            turn_id: None,
            model_id: "mock/model".into(),
            fallback_models: vec![],
            tools: vec![],
            allowed_tools: vec![],
            cancel: CancelToken::new(),
        };
        let ctx = StepCtx {
            d: &e.d,
            run: &run,
            wf: &wf,
            step: &wf.steps[0],
            attempt: 0,
            cancel: &spec.cancel,
        };
        let exec = ctx.executor().await;
        let chat_call = ToolCall {
            id: "chat".into(),
            name: "tool_call".into(),
            arguments: json!({"name":name,"args":args}),
        };
        let effective = if rewritten {
            json!({"project":"corrige"})
        } else {
            args.clone()
        };
        let direct = ToolCall {
            id: "direct".into(),
            name: name.into(),
            arguments: args,
        };
        let reason = check_gate(case, &ctx, &spec, [direct, chat_call.clone()], &effective).await;
        let agent = AgentLoop::new(e.d.agent.clone(), e.p.clone());
        let conv = MemoryConversation::new("Test", "Exécute.");
        e.p.push(Scripted::ToolCalls(String::new(), vec![chat_call]));
        e.p.reply("Terminé.");
        let state = drive(&e.d, &run.id).await.unwrap();
        let chat = agent
            .run_conversation(&spec, &conv, &exec, &NullSink)
            .await
            .unwrap();
        assert!(calls.lock().unwrap().is_empty(), "{case:?}");
        let cards = s.approvals.pending(5).await.unwrap();
        if case == Case::ServerDenial {
            assert_eq!(state, RunState::Blocked);
            assert!(matches!(chat, TurnOutcome::Answered { .. }));
            assert!(cards.is_empty());
            let saved = s.runs.get(&run.id).await.unwrap().unwrap();
            assert!(
                saved.step_outputs["etape"]["error"]
                    .as_str()
                    .unwrap()
                    .contains(&reason)
            );
            assert!(conv.messages().iter().any(|m| m.text().contains(&reason)));
            return;
        }
        assert_eq!(state, RunState::Running);
        let TurnOutcome::AwaitingApproval { approval_id } = chat else {
            panic!("{case:?} : {chat:?}")
        };
        assert_eq!(cards.len(), 2, "{case:?}");
        assert!(cards.iter().any(|card| card.id.as_str() == approval_id));
        for card in &cards {
            assert_eq!(card.subject, name);
            assert_eq!(card.session_id.as_ref(), Some(&run.session_id));
            assert_eq!(card.run_id.as_ref(), Some(&run.id));
            assert_eq!(card.payload["arguments"], effective);
            assert_eq!(
                card.payload["args_digest"],
                penelope_agent::args_digest(&effective)
            );
            assert_eq!(card.payload["reason"], reason);
            assert_eq!(card.payload["double"], sensitive);
            assert_eq!(card.payload["every_time"], sensitive);
        }
        if sensitive {
            assert_eq!(
                s.effects
                    .count_by_state(penelope_kernel::effects::EffectState::Completed)
                    .await
                    .unwrap(),
                0
            );
            return;
        }
        for card in cards {
            penelope_agent::decide_approval(
                &e.d.agent,
                card.id.as_str(),
                &penelope_hitl::Decision::approve_once("test"),
            )
            .await
            .unwrap();
        }
        if case == Case::ChangedAfterApproval {
            hook.0.store(true, Ordering::SeqCst);
        }
        let state = drive(&e.d, &run.id).await.unwrap();
        assert_eq!(
            calls.lock().unwrap().len(),
            usize::from(case != Case::ChangedAfterApproval)
        );
        let chat = agent
            .run_conversation(&spec, &conv, &exec, &NullSink)
            .await
            .unwrap();
        let pending = s.approvals.pending(5).await.unwrap();
        if case == Case::ChangedAfterApproval {
            assert_eq!(state, RunState::Running);
            assert!(matches!(chat, TurnOutcome::AwaitingApproval { .. }));
            assert_eq!(pending.len(), 2);
            assert!(
                pending
                    .iter()
                    .all(|card| card.payload["arguments"] == json!({"project":"autre"}))
            );
            assert!(calls.lock().unwrap().is_empty());
        } else {
            assert_eq!(state, RunState::Done);
            assert!(matches!(chat, TurnOutcome::Answered { .. }));
            assert!(pending.is_empty());
            assert_eq!(*calls.lock().unwrap(), [effective.clone(), effective]);
        }
    }
}

#[tokio::test]
async fn global_network_is_not_implicit_in_a_shell_plan() {
    let e = env().await;
    e.d.services
        .config
        .mutate("test", |c| {
            c.sandbox.shell_network = true;
            Ok(vec!["sandbox.shell_network".into()])
        })
        .unwrap();
    let run = run_one(
        &e,
        "reseau-implicite",
        json!({
            "id":"etape", "type":"shell", "command":"echo resultat > piece",
            "transitions":outcomes()
        }),
    )
    .await;
    assert_eq!(run.state, RunState::Blocked, "{:?}", run.step_outputs);
    assert!(
        !std::path::Path::new(run.workdir.as_deref().unwrap())
            .join("piece")
            .exists()
    );
}
