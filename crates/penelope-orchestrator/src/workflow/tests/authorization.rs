//! #545 : une étape qui demande attend l'accord, elle ne se transforme ni en refus ni en
//! exécution, et ce qui a déjà eu lieu ne se redemande pas.

use super::*;
use penelope_app::hook_gate::{HookGate, PreToolGate};
use penelope_hitl::{ApprovalRequest, Decision, RuleScope};
use penelope_kernel::effects::EffectState;
use penelope_kernel::risk::PolicyWindow;

pub(super) fn outcomes() -> Value {
    json!([
        {"goto": "$done", "condition": {"type": "step_result", "result": "success"}},
        {"goto": "$blocked"}
    ])
}

pub(super) async fn rule(s: &Services, tool: &str, decision: PolicyDecision) -> String {
    s.policies
        .create_rule(
            RuleScope::Tool,
            Some(tool),
            None,
            None,
            decision,
            PolicyWindow::Always,
            None,
        )
        .await
        .unwrap()
        .id
}

/// La seule carte en attente.
pub(super) async fn only_card(s: &Services) -> ApprovalRequest {
    let mut cards = s.approvals.pending(10).await.unwrap();
    assert_eq!(cards.len(), 1, "{cards:?}");
    cards.remove(0)
}

pub(super) async fn decide(e: &Env, a: &ApprovalRequest, d: Decision) {
    penelope_agent::decide_approval(&e.d.agent, a.id.as_str(), &d)
        .await
        .unwrap();
}

/// Un hook du propriétaire qui demande une carte, ou refuse, à chaque appel.
struct Gatekeeper(PreToolGate);

#[async_trait::async_trait]
impl HookGate for Gatekeeper {
    async fn pre_tool(&self, _: &str, _: Option<&str>, _: &str, _: &Value) -> PreToolGate {
        self.0.clone()
    }
}

fn hook(e: &mut Env, gate: PreToolGate) {
    Arc::make_mut(&mut e.d.cx.agent).hooks = Arc::new(Gatekeeper(gate));
}

fn asks() -> PreToolGate {
    PreToolGate::Ask {
        hook: "garde".into(),
        reason: "à relire".into(),
    }
}

async fn started(e: &Env, id: &str, step: Value) -> Run {
    install(&e.d, wf(id, "etape", json!([step]))).await;
    start_run(&e.d, id, json!({}), &owner(), None, 0)
        .await
        .unwrap()
}

fn piece(run: &Run) -> String {
    let path = std::path::Path::new(run.workdir.as_deref().unwrap()).join("piece");
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Tout ce que la validation du plan ne couvre pas devient une carte : mode « demander
/// tout », réseau ouvert globalement sans être déclaré, règle ou hook qui demande, gabarit
/// brut. Rien ne part avant l'accord, une seule exécution après ; un refus bloque.
#[tokio::test]
async fn a_shell_step_the_plan_does_not_cover_waits_for_the_owner() {
    for case in ["mode", "reseau", "regle", "hook", "hook-autonome", "brut"] {
        for approve in [true, false] {
            let mut e = env().await;
            let s = e.d.services.clone();
            let config = |f: fn(&mut penelope_kernel::config::Config)| {
                s.config
                    .mutate("test", |c| {
                        f(c);
                        Ok(vec!["test".into()])
                    })
                    .unwrap();
            };
            match case {
                "mode" => config(|c| c.tools.approval_mode = "ask".into()),
                "reseau" => config(|c| c.sandbox.shell_network = true),
                "regle" => drop(rule(&s, "shell_exec", PolicyDecision::Ask).await),
                "hook" | "hook-autonome" => hook(&mut e, asks()),
                _ => {}
            }
            let command = match case {
                "brut" => "echo {{run.id}} >> piece",
                _ => "echo fait >> piece",
            };
            let run = started(
                &e,
                "carte",
                json!({"id": "etape", "type": "shell", "command": command,
                       "quote": case != "brut", "transitions": outcomes()}),
            )
            .await;
            penelope_app::autonomy::set(&s, &run.id, case == "hook-autonome")
                .await
                .unwrap();
            // Repasser sans décision n'ajoute ni carte ni envoi.
            for _ in 0..2 {
                assert_eq!(
                    drive(&e.d, &run.id).await.unwrap(),
                    RunState::Running,
                    "{case}"
                );
            }
            assert_eq!(piece(&run), "", "{case}");
            let card = only_card(&s).await;
            assert_eq!(e.r.approvals(), vec![card.id.to_string()], "{case}");
            assert_eq!(card.subject, "shell_exec");
            assert_eq!(card.payload["arguments"]["network"], case == "reseau");
            let decision = match approve {
                true => Decision::approve_once("test"),
                false => Decision::deny("test", None),
            };
            decide(&e, &card, decision).await;
            let state = drive(&e.d, &run.id).await.unwrap();
            if approve {
                assert_eq!(state, RunState::Done, "{case}");
                assert_eq!(piece(&run).lines().count(), 1, "{case}");
            } else {
                assert_eq!(state, RunState::Blocked, "{case}");
                assert_eq!(piece(&run), "", "{case}");
            }
        }
    }
}

/// Un hook qui demande, pendant un run autonome : l'étape `tool` attend l'accord au lieu
/// d'échouer sans que le propriétaire n'ait rien vu.
#[tokio::test]
async fn a_hook_asking_during_an_autonomous_run_sends_a_card() {
    let mut e = env().await;
    hook(&mut e, asks());
    let s = e.d.services.clone();
    rule(&s, "fs_write", PolicyDecision::Auto).await;
    let run = started(
        &e,
        "hook",
        json!({"id": "etape", "type": "tool", "tool": "fs_write",
               "args": {"path": "{{workdir}}/piece", "content": "fait"},
               "transitions": outcomes()}),
    )
    .await;
    penelope_app::autonomy::set(&s, &run.id, true)
        .await
        .unwrap();
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Running);
    let card = only_card(&s).await;
    assert!(penelope_agent::asked_by_hook(&card), "{:?}", card.payload);
    assert_eq!(piece(&run), "");
    decide(&e, &card, Decision::approve_once("test")).await;
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Done);
    assert_eq!(piece(&run), "fait");
}

/// Arrêt entre la fin de l'effet et l'avancée du run : à la reprise, une règle de refus
/// posée depuis, ou un hook qui refuse, ne transforme pas un effet fait en échec. Le
/// résultat est rejoué, l'effet n'a lieu qu'une fois.
#[tokio::test]
async fn an_effect_done_before_a_crash_is_replayed_without_asking_again() {
    for kind in ["shell", "tool"] {
        for refusal in ["regle", "hook"] {
            let mut e = env().await;
            let shell = json!({"id": "etape", "type": "shell",
                "command": "echo fait >> piece", "transitions": outcomes()});
            let tool = json!({"id": "etape", "type": "tool", "tool": "fs_write",
                "args": {"path": "{{workdir}}/piece", "content": "fait"},
                "transitions": outcomes()});
            let name = if kind == "shell" {
                "shell_exec"
            } else {
                "fs_write"
            };
            let auto = rule(&e.d.services, name, PolicyDecision::Auto).await;
            let run = started(&e, "reprise", if kind == "shell" { shell } else { tool }).await;
            async fn step(e: &Env, run: &Run) -> StepOutcome {
                let wf = e.d.services.workflows.get("reprise").unwrap();
                let cancel = CancelToken::new();
                let ctx = StepCtx {
                    d: &e.d,
                    run,
                    wf: &wf,
                    step: &wf.steps[0],
                    attempt: 0,
                    cancel: &cancel,
                };
                execute_step(&ctx).await.unwrap()
            }
            let first = step(&e, &run).await;
            assert_eq!(piece(&run).lines().count(), 1, "{kind} : {first:?}");
            // Une seconde exécution la recréerait.
            let path = std::path::Path::new(run.workdir.as_deref().unwrap()).join("piece");
            std::fs::remove_file(&path).unwrap();

            let Env { d, p: _, clock, r } = e;
            let d = Harness::open(d.dir, Arc::new(clock.clone())).await;
            d.set_messenger(r.clone());
            let p = d.provider.clone();
            e = Env { d, p, clock, r };
            e.d.services.effects.recover_on_boot().await.unwrap();
            if refusal == "regle" {
                e.d.services.policies.revoke(&auto).await.unwrap();
                rule(&e.d.services, name, PolicyDecision::Deny).await;
            } else {
                hook(
                    &mut e,
                    PreToolGate::Deny {
                        hook: "garde".into(),
                        reason: "plus maintenant".into(),
                    },
                );
            }
            assert_eq!(
                drive(&e.d, &run.id).await.unwrap(),
                RunState::Done,
                "{kind} {refusal}"
            );
            assert!(!path.exists(), "{kind} {refusal}");
            assert!(e.r.approvals().is_empty());
        }
    }
}

fn touch(id: &str) -> Scripted {
    Scripted::ToolCalls(
        String::new(),
        vec![ToolCall {
            id: id.into(),
            name: "shell_exec".into(),
            arguments: json!({"command": "echo fait >> piece"}),
        }],
    )
}

fn write_request() -> penelope_app::ports::SubAgentRequest {
    penelope_app::ports::SubAgentRequest {
        prompt: "écris la pièce".into(),
        tools: vec!["shell_exec".into()],
        ..Default::default()
    }
}

/// Attend qu'une carte soit posée et envoyée.
pub(super) async fn sent_card(e: &Env) -> ApprovalRequest {
    for _ in 0..200 {
        if !e.r.approvals().is_empty()
            && let Some(a) = e.d.services.approvals.pending(5).await.unwrap().pop()
        {
            return a;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("aucune carte envoyée")
}

/// Un sous-agent attendu par son étape pose sa carte au propriétaire et l'attend : accordé,
/// il agit une fois et rend son résultat ; arrêté ou abandonné, sa demande est retirée.
#[tokio::test]
async fn a_sub_agent_without_a_job_waits_for_its_card() {
    let e = env().await;
    let s = &e.d.services;
    let run = started(
        &e,
        "delegue",
        json!({"id": "etape", "type": "sub_agent", "subAgentType": "general",
               "prompt": "écris la pièce", "tools": ["shell_exec"],
               "transitions": outcomes()}),
    )
    .await;
    e.p.push(touch("s1"));
    e.p.reply("pièce écrite");
    let decided = async {
        let a = sent_card(&e).await;
        assert_eq!(a.run_id.as_deref(), Some(run.id.as_str()));
        assert_eq!(a.payload["why_from"], "enfant");
        assert!(
            crate::withdrawn::sweep(s, Some(&*e.r))
                .await
                .unwrap()
                .is_empty(),
            "il attend encore"
        );
        decide(&e, &a, Decision::approve_once("test")).await;
    };
    let (state, ()) = tokio::join!(drive(&e.d, &run.id), decided);
    assert_eq!(state.unwrap(), RunState::Done);
    let done = s.effects.count_by_state(EffectState::Completed);
    assert_eq!(done.await.unwrap(), 1);

    // Étape abandonnée (délai) ou processus mort : plus personne n'attend la décision.
    let e = env().await;
    let s = &e.d.services;
    let o = WorkflowOrchestrator {
        context: e.d.cx.clone(),
    };
    let chat = s.sessions.create(SessionKind::Chat, None).await.unwrap();
    e.p.push(touch("s2"));
    let (origin, cancel) = (owner(), CancelToken::new());
    let asked = {
        let sub = penelope_executor::executor::Orchestrator::spawn_sub_agent(
            &o,
            chat.id.as_str(),
            write_request(),
            &origin,
            &cancel,
        );
        tokio::select! {
            out = sub => panic!("il devait attendre : {out:?}"),
            a = sent_card(&e) => a,
        }
    };
    let gone = crate::withdrawn::sweep(s, Some(&*e.r)).await.unwrap();
    assert_eq!(gone, vec![asked.id.to_string()]);
    assert!(s.approvals.pending(5).await.unwrap().is_empty());
}

/// Le sous-agent d'une étape `context: fresh` parle dans la session neuve de l'étape : sa
/// carte est quand même celle du run, et part là où le run parle.
#[tokio::test]
async fn a_sub_agent_of_a_fresh_step_still_belongs_to_its_run() {
    let e = env().await;
    let s = &e.d.services;
    let run = started(
        &e,
        "neuf",
        json!({"id": "etape", "type": "agent", "prompt": "délègue", "context": "fresh",
               "transitions": outcomes()}),
    )
    .await;
    let wf = s.workflows.get("neuf").unwrap();
    let cancel = CancelToken::new();
    let ctx = StepCtx {
        d: &e.d,
        run: &run,
        wf: &wf,
        step: &wf.steps[0],
        attempt: 0,
        cancel: &cancel,
    };
    let session = fresh_session(&ctx).await.unwrap();
    let o = WorkflowOrchestrator {
        context: e.d.cx.clone(),
    };
    e.p.push(touch("s1"));
    let origin = owner();
    let sub = penelope_executor::executor::Orchestrator::spawn_sub_agent(
        &o,
        &session,
        write_request(),
        &origin,
        &cancel,
    );
    let decided = async {
        let a = sent_card(&e).await;
        assert_eq!(a.run_id.as_deref(), Some(run.id.as_str()));
        assert_eq!(
            pending_for_run(s, &run.id).await.unwrap(),
            vec![a.id.to_string()]
        );
        cancel.cancel();
    };
    let (out, ()) = tokio::join!(sub, decided);
    assert!(out.is_err());
    assert!(s.approvals.pending(5).await.unwrap().is_empty(), "retirée");
}

/// La mission d'un run demande dans sa propre session, sans nommer de run : `waiting` et
/// `pending` la voient ; une session sans lien avec le run n'y entre pas.
#[tokio::test]
async fn the_cards_of_a_mission_are_those_of_its_run() {
    let e = env().await;
    let s = &e.d.services;
    let run = started(
        &e,
        "mandat",
        json!({"id": "etape", "type": "mission", "prompt": "travaille",
               "cwd": super::mission_step::depot(&e).to_string_lossy(),
               "transitions": outcomes()}),
    )
    .await;
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Running);
    let key = super::super::step_mission::current_key(&run.id);
    let mission = s.kv_get(&key).await.unwrap().unwrap();
    let ask = |session: String| async move {
        s.approvals
            .create(
                ApprovalKind::ToolCall,
                "fs_write",
                penelope_kernel::risk::RiskClass::Write,
                json!({"tool": "fs_write"}),
                vec!["Autoriser".into(), "Refuser".into()],
                Some(&session),
                None,
                false,
            )
            .await
            .unwrap()
            .id
            .to_string()
    };
    let other = s.sessions.create(SessionKind::Chat, None).await.unwrap();
    ask(other.id.to_string()).await;
    assert!(run_status(s, &run.id).await.unwrap()["waiting"].is_null());
    let card = ask(mission).await;
    assert_eq!(
        pending_for_run(s, &run.id).await.unwrap(),
        vec![card.clone()]
    );
    let status = run_status(s, &run.id).await.unwrap();
    assert!(
        status["waiting"].as_str().unwrap().contains(&card),
        "{status}"
    );
}
