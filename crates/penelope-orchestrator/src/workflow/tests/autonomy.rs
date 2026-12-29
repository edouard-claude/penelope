//! #546 : passer un run en autonomie ne lève que ce qu'une règle du propriétaire autorise
//! déjà, et l'inventaire montré au lancement n'autorise rien.

use super::authorization::{decide, only_card, outcomes, rule};
use super::delivery::restarted;
use super::*;
use penelope_hitl::{ApprovalRequest, ApprovalState, Decision};
use penelope_kernel::risk::RiskClass;

/// Un run arrêté sur la carte de son écriture.
async fn asking(e: &Env, id: &str, parent: Option<&str>) -> (Run, ApprovalRequest) {
    let step = json!({"id": "etape", "type": "tool", "tool": "fs_write",
        "args": {"path": "{{workdir}}/piece", "content": "fait"}, "transitions": outcomes()});
    install(&e.d, wf(id, "etape", json!([step]))).await;
    let depth = u32::from(parent.is_some());
    let run = start_run(&e.d, id, json!({}), &owner(), parent, depth)
        .await
        .unwrap();
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Running);
    let cards = e.d.services.approvals.pending(20).await.unwrap();
    let card = cards
        .into_iter()
        .find(|a| a.run_id.as_deref() == Some(run.id.as_str()))
        .expect("une carte");
    (run, card)
}

fn written(run: &Run) -> bool {
    std::path::Path::new(run.workdir.as_deref().unwrap())
        .join("piece")
        .exists()
}

async fn state_of(e: &Env, id: &str) -> ApprovalState {
    let a = e.d.services.approvals.get(id).await.unwrap().unwrap();
    a.state
}

/// Deux runs indépendants, un enfant et une mission attendent la même permission. Le
/// propriétaire la donne par une règle, puis rend l'un des runs autonome : seules les cartes
/// de ce run et de ses descendants sont levées, et chaque effet n'a lieu qu'une fois.
#[tokio::test]
async fn a_rule_releases_the_cards_of_the_targeted_run_only() {
    let e = env().await;
    let s = &e.d.services;
    let (target, a) = asking(&e, "cible", None).await;
    let (child, b) = asking(&e, "enfant", Some(&target.id)).await;
    let (other, c) = asking(&e, "autre", None).await;
    // La mission demande dans sa propre session, sans nommer de run.
    let session = s.sessions.create(SessionKind::Chat, None).await.unwrap();
    let key = super::super::step_mission::current_key(&target.id);
    s.kv_set(&key, session.id.as_str()).await.unwrap();
    let m = s
        .approvals
        .create(
            ApprovalKind::ToolCall,
            "fs_write",
            a.risk,
            a.payload.clone(),
            a.choices.clone(),
            Some(session.id.as_str()),
            None,
            false,
        )
        .await
        .unwrap();

    // Sans règle, l'autonomie ne lève rien.
    let v = set_autonomy(&e.d, &target.id, true).await.unwrap();
    assert_eq!(v["released"], json!([]));
    assert_eq!(v["pending"].as_array().unwrap().len(), 3, "{v}");

    let id = rule(s, "fs_write", PolicyDecision::Auto).await;
    // Revenir sous supervision ne lève rien non plus, règle ou pas.
    let v = set_autonomy(&e.d, &target.id, false).await.unwrap();
    assert_eq!(v["released"], json!([]));
    assert_eq!(v["pending"].as_array().unwrap().len(), 3, "{v}");

    let v = set_autonomy(&e.d, &target.id, true).await.unwrap();
    let mut released: Vec<_> = v["released"].as_array().unwrap().clone();
    released.sort_by_key(|x| x.to_string());
    let mut expected = vec![json!(a.id.0), json!(b.id.0), json!(m.id.0)];
    expected.sort_by_key(|x| x.to_string());
    assert_eq!(released, expected, "{v}");
    assert_eq!(v["pending"], json!([]));
    assert_eq!(state_of(&e, c.id.as_str()).await, ApprovalState::Pending);
    let seen = s.approvals.get(a.id.as_str()).await.unwrap().unwrap();
    assert_eq!(seen.decided_via, Some(format!("rule:{id}")));
    // Seul le tour de la mission est à reprendre : le pilote reprend les étapes.
    assert_eq!(s.turns.pending_count().await.unwrap(), 1);

    assert!(
        !written(&target) && !written(&child),
        "rien avant la reprise"
    );
    for run in [&target, &child] {
        assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Done);
        assert!(written(run));
    }
    assert!(!written(&other));
    // Un run terminé ne change plus de mode.
    assert!(set_autonomy(&e.d, &target.id, true).await.is_err());
}

/// La règle est révoquée après la levée, avant la reprise, daemon redémarré ou non : aucun
/// effet, une nouvelle carte, et l'accord du propriétaire sur celle-ci suffit.
#[tokio::test]
async fn a_rule_revoked_before_the_resume_leaves_no_effect() {
    for restart in [false, true] {
        let e = env().await;
        let s = &e.d.services;
        let (run, card) = asking(&e, "revoque", None).await;
        let id = rule(s, "fs_write", PolicyDecision::Auto).await;
        let v = set_autonomy(&e.d, &run.id, true).await.unwrap();
        assert_eq!(v["released"], json!([card.id.0]));
        assert!(s.policies.revoke(&id).await.unwrap());
        let d = if restart {
            restarted(&e)
        } else {
            e.d.cx.clone()
        };
        assert_eq!(drive(&d, &run.id).await.unwrap(), RunState::Running);
        assert!(!written(&run), "redémarrage {restart}");
        let again = only_card(s).await;
        assert_ne!(again.id, card.id);
        decide(&e, &again, Decision::approve_once("test")).await;
        assert_eq!(drive(&d, &run.id).await.unwrap(), RunState::Done);
        assert!(written(&run));
    }
}

/// Levée puis redémarrage, règle toujours là : l'effet a lieu une fois, sans autre carte.
#[tokio::test]
async fn a_released_card_survives_a_restart() {
    let e = env().await;
    let s = &e.d.services;
    let (run, _) = asking(&e, "reprise", None).await;
    rule(s, "fs_write", PolicyDecision::Auto).await;
    set_autonomy(&e.d, &run.id, true).await.unwrap();
    assert_eq!(
        drive(&restarted(&e), &run.id).await.unwrap(),
        RunState::Done
    );
    assert!(written(&run));
    assert!(s.approvals.pending(5).await.unwrap().is_empty());
    let done = s
        .effects
        .count_by_state(penelope_kernel::effects::EffectState::Completed);
    assert_eq!(done.await.unwrap(), 1);
}

/// Ce qu'une règle ne peut pas trancher attend le propriétaire : double confirmation,
/// réglage sensible, hook, arguments masqués, demande sans empreinte, risque différent,
/// demande d'une autre nature qu'un appel d'outil, outil que la règle ne nomme pas.
#[tokio::test]
async fn what_a_rule_cannot_answer_stays_pending() {
    let e = env().await;
    let s = &e.d.services;
    let (run, card) = asking(&e, "reste", None).await;
    let with = |k: &str, v: Value| {
        let mut p = card.payload.clone();
        p[k] = v;
        p
    };
    let cases = [
        ("double", with("double", json!(true))),
        ("réglage", with("every_time", json!(true))),
        ("hook", with("reason", json!("hook `garde` : à relire"))),
        ("masqués", with("arguments", json!({"path": "«secret»"}))),
        ("sans empreinte", with("args_digest", Value::Null)),
        ("risque", card.payload.clone()),
        ("autre nature", card.payload.clone()),
        ("autre outil", card.payload.clone()),
    ];
    let mut left = Vec::new();
    for (case, payload) in cases {
        let kind = match case {
            "autre nature" => ApprovalKind::WorkflowGate,
            _ => ApprovalKind::ToolCall,
        };
        let subject = match case {
            "autre outil" => "shell_exec",
            _ => "fs_write",
        };
        let risk = match case {
            "risque" => RiskClass::Destructive,
            _ => card.risk,
        };
        let a = s
            .approvals
            .create(
                kind,
                subject,
                risk,
                payload,
                card.choices.clone(),
                card.session_id.as_deref(),
                Some(&run.id),
                false,
            )
            .await
            .unwrap();
        left.push((case, a.id.to_string()));
    }
    rule(s, "fs_write", PolicyDecision::Auto).await;
    let v = set_autonomy(&e.d, &run.id, true).await.unwrap();
    // Seule la carte d'origine est couverte : les autres ne le sont pas malgré la règle.
    assert_eq!(v["released"], json!([card.id.0]), "{v}");
    for (case, id) in left {
        assert_eq!(state_of(&e, &id).await, ApprovalState::Pending, "{case}");
    }
}

/// L'inventaire descend dans les sous-workflows, dit l'état de chaque accès, masque les
/// secrets, et ne compte ni ne crée rien.
#[tokio::test]
async fn the_inventory_shows_every_access_and_grants_none() {
    let e = env().await;
    let s = &e.d.services;
    let secret = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    install(
        &e.d,
        wf(
            "petit",
            "ecrit",
            json!([{"id": "ecrit", "type": "tool", "tool": "fs_write",
                "args": {"path": "piece", "content": secret}, "transitions": outcomes()}]),
        ),
    )
    .await;
    install(
        &e.d,
        wf(
            "grand",
            "ensemble",
            json!([
                {"id": "ensemble", "type": "parallel", "children": [
                    {"id": "construit", "type": "shell", "command": "make", "network": true},
                    {"id": "lit", "type": "tool", "tool": "fs_read", "args": {"path": "a"}}],
                 "transitions": [{"goto": "controle"}]},
                {"id": "controle", "type": "verify",
                 "checks": [{"type": "shell", "command": "make test"}],
                 "transitions": [{"goto": "delegue"}]},
                {"id": "delegue", "type": "workflow", "workflowId": "petit",
                 "transitions": outcomes()}
            ]),
        ),
    )
    .await;
    let wf = s.workflows.get("grand").unwrap();
    let state = |items: &[Declared], step: &str| {
        items
            .iter()
            .find(|d| d.step == step)
            .unwrap_or_else(|| panic!("{step} : {items:?}"))
            .state
            .clone()
    };
    let before = inventory(&e.d, &wf).await.unwrap();
    let write = "delegue › ecrit";
    assert_eq!(state(&before, write), "demandera ton accord");
    assert_eq!(state(&before, "ensemble/lit"), "automatique");
    let covered = "couvert par la validation du workflow";
    assert_eq!(state(&before, "ensemble/construit"), covered);
    assert_eq!(state(&before, "controle"), covered);
    assert!(
        before
            .iter()
            .any(|d| d.step == "ensemble/construit" && d.network)
    );
    assert!(!json!(before).to_string().contains(secret), "{before:?}");
    assert!(!wf.render_graph().contains(secret));

    let id = rule(s, "fs_write", PolicyDecision::Auto).await;
    let after = inventory(&e.d, &wf).await.unwrap();
    assert_eq!(state(&after, write), format!("autorisé par la règle {id}"));
    let text = inventory_text(&after, 2);
    assert!(text.contains("make") && text.contains("autre(s)"), "{text}");

    // Rien n'a été compté ni accordé.
    let rules = s.policies.active_rules().await.unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].hits, 0);
    s.policies.revoke(&id).await.unwrap();
    let run = start_run(&e.d, "petit", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    let v = started(&e.d, &run).await.unwrap();
    assert_eq!(v["access"][0]["state"], "demandera ton accord", "{v}");
    assert_eq!(drive(&e.d, &run.id).await.unwrap(), RunState::Running);
    assert!(!written(&run));
}
