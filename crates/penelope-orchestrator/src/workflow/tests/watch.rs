//! Suivre un run de loin (#346) : autonomie héritée par les sous-runs, état lisible avec
//! la liste et ce qui retient, destination déplacée avec les sous-runs.

use super::*;
use penelope_app::autonomy;

/// Une liste de trois éléments dont chaque sous-run attend une réponse du propriétaire :
/// le premier reste en cours.
async fn waiting_list(e: &Env, autonomous: bool) -> Run {
    install(
        &e.d,
        json!({
            "metadata": {"id": "attente", "name": "Attente",
                         "parameters": [{"id": "item", "type": "object", "required": true}]},
            "entryStep": "choisir",
            "settings": {"maxIterations": 5, "budget": {"maxUsd": 1.0}},
            "steps": [{"id": "choisir", "name": "On y va ?", "type": "user",
                       "template": "question", "choices": ["Oui"],
                       "transitions": [{"goto": "$done"}]}]
        }),
    )
    .await;
    let mut list = wf(
        "serie",
        "liste",
        json!([{
            "id": "liste", "type": "foreach", "workflowId": "attente",
            "items": [{"title": "1.1 Socle"}, {"title": "1.2 PWA"}, {"title": "1.3 Écran"}],
            "transitions": [
                {"goto": "$done", "condition": {"type": "step_result", "result": "success"}},
                {"goto": "$blocked"}]
        }]),
    );
    list["settings"]["autonomous"] = json!(autonomous);
    list["settings"]["budget"]["maxWallMs"] = json!(0);
    install(&e.d, list).await;
    let run = start_run(&e.d, "serie", json!({}), &owner(), None, 0)
        .await
        .unwrap();
    for _ in 0..5 {
        for r in
            e.d.services
                .runs
                .list(Some(RunState::Running), 50)
                .await
                .unwrap()
        {
            drive(&e.d, &r.id).await.unwrap();
        }
    }
    run
}

async fn child_of(s: &Services, run: &Run) -> Run {
    s.runs
        .list(None, 50)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.parent_run.as_deref() == Some(run.id.as_str()))
        .unwrap()
}

/// Un workflow déclaré autonome l'est avec ses sous-runs ; le propriétaire peut le
/// remettre sous supervision, ou rendre autonome un run qui ne l'était pas, sous-runs
/// compris, sans relance.
#[tokio::test]
async fn autonomy_comes_from_the_workflow_or_the_owner_and_reaches_sub_runs() {
    let e = env().await;
    let s = &e.d.services;
    let run = waiting_list(&e, true).await;
    let child = child_of(s, &run).await;
    assert!(autonomy::is_autonomous(s, &run.id).await);
    assert!(autonomy::is_autonomous(s, &child.id).await);
    // Une mise à jour de la définition sur disque ne requalifie ni le run
    // ni sa descendance. Seul un choix explicite modifie le mode à chaud.
    let mut changed: Value = serde_json::from_str(run.definition.as_ref().unwrap()).unwrap();
    changed["settings"]["autonomous"] = json!(false);
    install(&e.d, changed).await;
    assert!(!s.workflows.get("serie").unwrap().settings.autonomous);
    assert!(autonomy::is_autonomous(s, &child.id).await);
    autonomy::set(s, &run.id, false).await.unwrap();
    assert!(!autonomy::is_autonomous(s, &child.id).await);

    let e = env().await;
    let s = &e.d.services;
    let run = waiting_list(&e, false).await;
    let child = child_of(s, &run).await;
    assert!(!autonomy::is_autonomous(s, &child.id).await);
    autonomy::set(s, &run.id, true).await.unwrap();
    assert!(autonomy::is_autonomous(s, &child.id).await);
    s.approvals
        .create(
            penelope_hitl::ApprovalKind::EffectUnknown,
            "shell_exec",
            penelope_kernel::risk::RiskClass::Unknown,
            json!({"effect_id":"unresolved"}),
            vec!["Relancer".into()],
            Some(child.session_id.as_str()),
            Some(child.id.as_str()),
            false,
        )
        .await
        .unwrap();
    assert_eq!(
        pending_for_run(s, &run.id).await.unwrap(),
        Vec::<String>::new()
    );
}

/// `workflow_status` d'une liste en cours : sa place, le décompte, l'autonomie, et
/// l'approbation qu'attend le sous-run, avec sa durée ; celle-ci reste en attente
/// quand le run est autonome.
#[tokio::test]
async fn the_status_says_where_the_list_is_and_what_holds_it() {
    let e = env().await;
    let s = &e.d.services;
    let run = waiting_list(&e, false).await;
    let child = child_of(s, &run).await;

    let v = run_status(s, &run.id).await.unwrap();
    assert_eq!(
        v["progress"], "élément 1/3 · 1.1 Socle · étape choisir",
        "{v}"
    );
    assert_eq!(v["list"]["total"], 3, "{v}");
    assert_eq!(v["list"]["done"], 0);
    assert_eq!(v["list"]["todo"], 3);
    assert_eq!(v["autonomous"], false);
    assert!(v["waiting"].is_null(), "{v}");

    let a = s
        .approvals
        .create(
            penelope_hitl::ApprovalKind::ToolCall,
            "shell_exec",
            penelope_kernel::risk::RiskClass::Write,
            json!({"tool": "shell_exec"}),
            vec!["Autoriser".into(), "Refuser".into()],
            Some(child.session_id.as_str()),
            Some(child.id.as_str()),
            false,
        )
        .await
        .unwrap();
    e.clock.advance_ms(100 * 60 * 1000);
    let v = run_status(s, &run.id).await.unwrap();
    let waiting = v["waiting"].as_str().unwrap();
    assert!(
        waiting.starts_with("bloqué : en attente d'approbation `shell_exec` depuis 1 h 40"),
        "{waiting}"
    );
    assert!(waiting.contains(child.id.as_str()), "{waiting}");

    let other = s
        .runs
        .create(
            &s.workflows.get(&run.workflow_id).unwrap(),
            "independant",
            json!({}),
            None,
            None,
            0,
        )
        .await
        .unwrap();
    autonomy::set(s, &other.id, true).await.unwrap();
    assert!(pending_for_run(s, &other.id).await.unwrap().is_empty());
    autonomy::set(s, &run.id, true).await.unwrap();
    assert_eq!(
        pending_for_run(s, &run.id).await.unwrap(),
        vec![a.id.to_string()]
    );
    assert_eq!(run_status(s, &run.id).await.unwrap()["autonomous"], true);
}

/// Un run lancé hors de Telegram parle dans le fil privé ; `move` le déplace dans un
/// sujet, avec son sous-run en cours.
#[tokio::test]
async fn moving_a_run_moves_its_sub_runs() {
    let e = env().await;
    let s = &e.d.services;
    let run = waiting_list(&e, false).await;
    let child = child_of(s, &run).await;
    let topic = Origin::Telegram {
        chat_id: 42,
        topic_id: Some(5869),
        message_id: None,
    };
    let moved = retarget(s, &run.id, &topic).await.unwrap();
    assert_eq!(moved, vec![run.id.clone(), child.id.clone()]);
    for id in [&run.id, &child.id] {
        assert_eq!(origin_of(s, id).await.to_value(), topic.to_value(), "{id}");
    }
}

/// #463 : le canal dit qu'une conversation a disparu (ici le sujet 21, supprimé). Le run
/// qui y parlait et son sous-run sont rattachés là où il dit de livrer, la planification
/// aussi ; ce qui livre ailleurs ne bouge pas, et un run fini garde sa destination.
#[tokio::test]
async fn a_lost_destination_moves_live_runs_and_schedules() {
    let e = env().await;
    let s = &e.d.services;
    let place = |topic_id: Option<i64>, message_id: Option<i64>| Origin::Telegram {
        chat_id: -100,
        topic_id,
        message_id,
    };
    // La réponse du canal : il ne regarde pas le message, seulement la conversation.
    let moved = |origin: &Origin| match origin {
        Origin::Telegram {
            chat_id: -100,
            topic_id: Some(21),
            ..
        } => Some(place(None, None)),
        _ => None,
    };
    let run = waiting_list(&e, false).await;
    let child = child_of(s, &run).await;
    retarget(s, &run.id, &place(Some(21), None)).await.unwrap();
    let mut schedules = Vec::new();
    for origin in [
        Some(place(Some(21), Some(7))),
        Some(place(Some(22), None)),
        None,
    ] {
        let mut target = json!({"type": "notify", "template": "🧭 Veille"});
        if let Some(origin) = origin {
            target["origin"] = origin.to_value();
        }
        let kind = penelope_kernel::schedules::TriggerKind::Cron;
        let spec = json!({"expr": "0 9 * * *"});
        let created = s.schedules.create(kind, spec, target, json!({})).await;
        schedules.push(created.unwrap().id);
    }

    let done = crate::destinations::relocate(s, &moved).await.unwrap();
    assert_eq!(done.schedules, vec![schedules[0].clone()]);
    let mut runs = done.runs.clone();
    runs.sort();
    let mut family = vec![run.id.clone(), child.id.clone()];
    family.sort();
    assert_eq!(runs, family);
    for id in [&run.id, &child.id] {
        assert_eq!(origin_of(s, id).await, place(None, None), "{id}");
    }
    let target = |i: usize| {
        let id = schedules[i].clone();
        async move { s.schedules.get(&id).await.unwrap().unwrap().target }
    };
    assert_eq!(target(0).await["origin"], place(None, None).to_value());
    assert_eq!(target(1).await["origin"], place(Some(22), None).to_value());
    assert!(target(2).await["origin"].is_null());
    // Rien ne pointe plus le sujet disparu : un second passage ne touche rien.
    assert!(
        crate::destinations::relocate(s, &moved)
            .await
            .unwrap()
            .is_empty()
    );

    // Un run fini ne parle plus : sa destination reste ce qu'elle était.
    retarget(s, &run.id, &place(Some(21), None)).await.unwrap();
    control(&e.d, &run.id, &penelope_workflow::Control::Cancel)
        .await
        .unwrap();
    let done = crate::destinations::relocate(s, &moved).await.unwrap();
    assert!(!done.runs.contains(&run.id), "{done:?}");
    assert_eq!(origin_of(s, &run.id).await, place(Some(21), None));
}

/// #358 : un sous-agent lancé depuis l'étape d'un run autonome (`sub_agent_spawn`) travaille
/// pour ce run sans obtenir de droit d’écriture supplémentaire.
#[tokio::test]
async fn a_sub_agent_cannot_inherit_unapproved_writes() {
    let e = env().await;
    let s = &e.d.services;
    let run = waiting_list(&e, true).await;
    // « Tout demander » : hors run autonome, l'écriture attend forcément le propriétaire.
    s.config
        .mutate("test", |c| {
            c.tools.approval_mode = "ask".into();
            Ok(vec!["tools.approval_mode".into()])
        })
        .unwrap();
    let o = WorkflowOrchestrator {
        context: e.d.cx.clone(),
    };
    let write = || {
        Scripted::ToolCalls(
            String::new(),
            vec![ToolCall {
                id: "w1".into(),
                name: "shell_exec".into(),
                arguments: json!({"command": "touch essai-sous-agent", "pourquoi": "essai"}),
            }],
        )
    };
    let chat = s
        .sessions
        .create(penelope_kernel::session::SessionKind::Chat, None)
        .await
        .unwrap();
    for session in [run.session_id.as_str(), chat.id.as_str()] {
        e.p.push(write());
        let (origin, cancel) = (owner(), penelope_llm::CancelToken::new());
        let sub = penelope_executor::executor::Orchestrator::spawn_sub_agent(
            &o,
            session,
            penelope_app::ports::SubAgentRequest {
                prompt: "crée le fichier d'essai".into(),
                tools: vec!["shell_exec".into()],
                ..Default::default()
            },
            &origin,
            &cancel,
        );
        // Il attend sa carte (#545) : rien n'est écrit, il ne conclut pas sans elle.
        tokio::select! {
            out = sub => panic!("il devait attendre : {out:?}"),
            a = super::authorization::sent_card(&e) => {
                assert_eq!(a.session_id.as_deref(), Some(session));
                s.approvals.withdraw(a.id.as_str(), "fin du cas").await.unwrap();
            }
        }
        let done = penelope_kernel::effects::EffectState::Completed;
        assert_eq!(s.effects.count_by_state(done).await.unwrap(), 0);
    }
}

#[tokio::test]
async fn an_unreadable_parent_mode_cannot_fall_back_to_auto() {
    let e = env().await;
    let s = &e.d.services;
    let run = waiting_list(&e, true).await;
    let child = child_of(s, &run).await;
    s.config
        .mutate("test", |c| {
            c.tools.approval_mode = "auto".into();
            Ok(vec!["tools.approval_mode".into()])
        })
        .unwrap();
    s.kv_set(&autonomy::key(&run.id), "?").await.unwrap();
    assert_eq!(
        e.d.agent
            .modes
            .of_turn(&child.session_id, Some(&child.id))
            .await,
        penelope_agent::ApprovalMode::Ask
    );
}
