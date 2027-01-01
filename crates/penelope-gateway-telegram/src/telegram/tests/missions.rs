use super::*;

/// #165 : la session technique d'un run n'a pas de sujet ; la destination de la
/// carte doit survivre au clic, même si le callback ne répète pas le thread id.
#[tokio::test]
async fn mission_approval_confirmation_stays_in_the_cards_topic() {
    let (dir, g, t, _p) = gateway().await;
    let s = &g.daemon.services;
    let group = -100_165;
    let topic = 1558;
    let origin = Origin::Telegram {
        chat_id: group,
        topic_id: Some(topic),
        message_id: None,
    };
    let run = mission(s, &origin).await;
    let session = s.sessions.get(&run.session_id).await.unwrap().unwrap();
    assert_eq!((session.tg_chat_id, session.tg_topic_id), (None, None));
    let approval = fs_write_approval(
        s,
        "note.txt",
        "ok",
        &run.session_id,
        &run.public_id().unwrap(),
    )
    .await;
    g.send_approval_card(group, Some(topic), &approval)
        .await
        .unwrap();
    g.flush_outbox().await.unwrap();
    let card = t.calls_to(tg::SEND_MESSAGE).await.pop().unwrap();
    assert_eq!(card["message_thread_id"], topic);
    let token = inline_buttons(&card)
        .into_iter()
        .find(|(label, _)| label.contains("Autoriser"))
        .unwrap()
        .1;
    // Nouveau daemon sur le même store : la destination de la carte et l'action
    // survivent ensemble au redémarrage.
    let reopened = Arc::new(
        penelope_app::services::Services::for_tests(
            dir.path().to_path_buf(),
            Arc::new(TestClock::default()),
        )
        .await
        .unwrap(),
    );
    let d2 = Arc::new(Daemon::from_services(reopened));
    let t2 = MockTransport::new();
    let g2 = TelegramGateway::with_transport(d2.core.clone(), t2.clone());
    g2.callback("cb165", &token, group, None, 1001, OWNER)
        .await
        .unwrap();
    g2.flush_outbox().await.unwrap();
    let replies = t2.calls_to(tg::SEND_MESSAGE).await;
    let confirmation = replies
        .iter()
        .find(|m| m["text"].as_str().is_some_and(|x| x.contains("Autoriser")))
        .expect("confirmation du clic");
    assert_eq!(confirmation["chat_id"], group);
    assert_eq!(confirmation["message_thread_id"], topic);
    g2.daemon
        .services
        .kv_set(
            &format!("tg.approval_destination.{}", approval.id.as_str()),
            "",
        )
        .await
        .unwrap();
    assert_eq!(
        g2.recorded_approval_destination(&approval).await,
        Some((group, Some(topic))),
        "sans destination de carte, l'origine du run prend le relais"
    );

    // Un second run dans le même groupe garde son propre sujet, y compris pour
    // Refuser puis « Déjà tranché » sur l'autre bouton de la carte.
    let second_topic = 1559;
    let second_origin = Origin::Telegram {
        chat_id: group,
        topic_id: Some(second_topic),
        message_id: None,
    };
    let second = mission(&g2.daemon.services, &second_origin).await;
    let second_approval = fs_write_approval(
        &g2.daemon.services,
        "other.txt",
        "x",
        &second.session_id,
        &second.public_id().unwrap(),
    )
    .await;
    t2.clear().await;
    g2.send_approval_card(group, Some(second_topic), &second_approval)
        .await
        .unwrap();
    g2.flush_outbox().await.unwrap();
    let second_card = t2.calls_to(tg::SEND_MESSAGE).await.pop().unwrap();
    let buttons = inline_buttons(&second_card);
    let deny = buttons
        .iter()
        .find(|(label, _)| label.contains("Refuser"))
        .unwrap()
        .1
        .clone();
    let approve = buttons
        .iter()
        .find(|(label, _)| label.contains("Autoriser"))
        .unwrap()
        .1
        .clone();
    t2.clear().await;
    g2.callback("cb166", &deny, group, None, 1002, OWNER)
        .await
        .unwrap();
    g2.callback("cb167", &approve, group, None, 1002, OWNER)
        .await
        .unwrap();
    g2.flush_outbox().await.unwrap();
    let replies = t2.calls_to(tg::SEND_MESSAGE).await;
    assert!(
        replies
            .iter()
            .any(|m| m["text"].as_str().is_some_and(|x| x.contains("Refusé")))
    );
    assert!(replies.iter().any(|m| {
        m["text"]
            .as_str()
            .is_some_and(|x| x.contains("Déjà tranché"))
    }));
    assert!(
        replies
            .iter()
            .all(|m| m["message_thread_id"] == second_topic),
        "{replies:?}"
    );
    assert_eq!(
        g2.daemon
            .services
            .approvals
            .get(second_approval.id.as_str())
            .await
            .unwrap()
            .unwrap()
            .state,
        ApprovalState::Denied
    );

    let reason_approval = fs_write_approval(
        &g2.daemon.services,
        "reason.txt",
        "x",
        &second.session_id,
        &second.public_id().unwrap(),
    )
    .await;
    t2.clear().await;
    g2.send_approval_card(group, Some(second_topic), &reason_approval)
        .await
        .unwrap();
    g2.flush_outbox().await.unwrap();
    let reason_card = t2.calls_to(tg::SEND_MESSAGE).await.pop().unwrap();
    let reason = inline_buttons(&reason_card)
        .into_iter()
        .find(|(label, _)| label.contains("raison"))
        .unwrap()
        .1;
    g2.callback("cb-reason", &reason, group, None, 1003, OWNER)
        .await
        .unwrap();
    assert_eq!(
        g2.daemon
            .services
            .kv_get(&approval_reason_key(group, Some(second_topic)))
            .await
            .unwrap(),
        Some(reason_approval.id.as_str().to_string())
    );
    assert_eq!(
        g2.daemon
            .services
            .kv_get(&approval_reason_key(group, Some(topic)))
            .await
            .unwrap(),
        None
    );
}

/// Une demande d'écriture `fs_write` rattachée à un run, boutons Autoriser et Refuser.
async fn fs_write_approval(
    s: &penelope_app::services::Services,
    path: &str,
    content: &str,
    session_id: &str,
    run_id: &str,
) -> penelope_hitl::ApprovalRequest {
    s.approvals
        .create(
            penelope_hitl::ApprovalKind::ToolCall,
            "fs_write",
            penelope_kernel::risk::RiskClass::Write,
            json!({"tool": "fs_write", "arguments": {"path": path, "content": content}}),
            vec!["Autoriser".into(), "Refuser".into()],
            Some(session_id),
            Some(run_id),
            false,
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn mission_budget_and_destructive_cards_keep_the_topic() {
    let (_dir, g, t, _p) = gateway().await;
    let group = -100_166;
    let topic = 1660;
    let run = mission(
        &g.daemon.services,
        &Origin::Telegram {
            chat_id: group,
            topic_id: Some(topic),
            message_id: None,
        },
    )
    .await;
    let s = &g.daemon.services;
    let budget = s
        .approvals
        .create(
            penelope_hitl::ApprovalKind::BudgetExceeded,
            "budget",
            penelope_kernel::risk::RiskClass::Write,
            json!({"budget": true, "scope": "session", "run_id": run.public_id(), "spent": 21.0, "limit": 20.0}),
            vec!["Arrêter".into()],
            Some(&run.session_id),
            Some(&run.public_id().unwrap()),
            false,
        )
        .await
        .unwrap();
    g.send_approval_card(group, Some(topic), &budget)
        .await
        .unwrap();
    g.flush_outbox().await.unwrap();
    let card = t.calls_to(tg::SEND_MESSAGE).await.pop().unwrap();
    let stop = inline_buttons(&card)
        .into_iter()
        .find(|(label, _)| label.contains("Arrêter"))
        .unwrap()
        .1;
    t.clear().await;
    g.callback("cb-budget", &stop, group, None, 2001, OWNER)
        .await
        .unwrap();
    g.flush_outbox().await.unwrap();
    assert!(
        t.calls_to(tg::SEND_MESSAGE)
            .await
            .iter()
            .all(|m| m["message_thread_id"] == topic)
    );

    let destructive = s
        .approvals
        .create(
            penelope_hitl::ApprovalKind::ToolCall,
            "shell_exec",
            penelope_kernel::risk::RiskClass::Destructive,
            json!({"tool": "shell_exec", "arguments": {"command": "rm note.txt"}, "double": true}),
            vec!["Autoriser".into(), "Refuser".into()],
            Some(&run.session_id),
            Some(&run.public_id().unwrap()),
            false,
        )
        .await
        .unwrap();
    t.clear().await;
    g.send_approval_card(group, Some(topic), &destructive)
        .await
        .unwrap();
    g.flush_outbox().await.unwrap();
    let card = t.calls_to(tg::SEND_MESSAGE).await.pop().unwrap();
    let approve = inline_buttons(&card)
        .into_iter()
        .find(|(label, _)| label.contains("Autoriser"))
        .unwrap()
        .1;
    t.clear().await;
    g.callback("cb-double", &approve, group, None, 2002, OWNER)
        .await
        .unwrap();
    g.flush_outbox().await.unwrap();
    let next = t.calls_to(tg::SEND_MESSAGE).await;
    assert!(
        next.iter().any(|m| m["text"]
            .as_str()
            .is_some_and(|x| x.contains("Seconde confirmation"))),
        "{next:?}"
    );
    assert!(
        next.iter().all(|m| m["message_thread_id"] == topic),
        "{next:?}"
    );

    // Une carte d'effet incertain renvoyée après redémarrage lit l'origine du
    // run, car sa session technique ne porte ni chat ni sujet.
    let uncertain = s
        .approvals
        .create(
            penelope_hitl::ApprovalKind::EffectUnknown,
            "git_push",
            penelope_kernel::risk::RiskClass::External,
            json!({"effect_id":"test-push","request": {"branch": "fix/165"}}),
            vec!["C'est fait".into(), "Relancer".into(), "Ignorer".into()],
            Some(&run.session_id),
            Some(&run.public_id().unwrap()),
            false,
        )
        .await
        .unwrap();
    t.clear().await;
    assert_eq!(g.announce_uncertain_effects().await.unwrap(), 1);
    g.flush_outbox().await.unwrap();
    let card = t.calls_to(tg::SEND_MESSAGE).await.pop().unwrap();
    assert_eq!(card["message_thread_id"], topic);
    assert!(card["text"].as_str().unwrap().contains("git_push"));
    assert_eq!(
        s.approvals
            .get(uncertain.id.as_str())
            .await
            .unwrap()
            .unwrap()
            .state,
        ApprovalState::Pending
    );
}

/// #124 : la passerelle nomme les conversations où livrent les planifications (titre du
/// groupe et nom du sujet quand elle les a vus passer, identifiants sinon) et refuse
/// d'en déplacer une vers une conversation non autorisée. Le cœur ne fait que relayer
/// (`ChannelDelivery::describe_origin`, `destination_for`, T36).
#[tokio::test]
async fn schedules_are_named_and_moved_by_the_telegram_channel() {
    let (_dir, g, _t, _p) = gateway().await;
    let s = &g.daemon.services;
    g.daemon
        .publish_config("test", |c| {
            c.telegram.allowed_chats = vec![-100_777];
            Ok(vec!["telegram.allowed_chats".into()])
        })
        .unwrap();
    let sched = s
        .schedules
        .create(
            penelope_kernel::schedules::TriggerKind::Cron,
            json!({"expr": "0 9 * * *"}),
            json!({"type": "notify", "template": "🧭 Veille", "label": "Veille du matin",
                   "origin": {"channel": "telegram", "chat_id": OWNER, "message_id": 99}}),
            json!({}),
        )
        .await
        .unwrap();
    let other = s
        .schedules
        .create(
            penelope_kernel::schedules::TriggerKind::Cron,
            json!({"expr": "0 9 1 6 *"}),
            json!({"type": "notify", "template": "☀️ Été"}),
            json!({}),
        )
        .await
        .unwrap();
    let to_of = |list: &[Value], id: &str| {
        list.iter().find(|v| v["id"] == id).unwrap()["destination"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let list = penelope_orchestrator::scheduler::listing(s).await.unwrap();
    assert_eq!(to_of(&list, &sched.id), "conversation privée");
    assert_eq!(to_of(&list, &other.id), "conversation privée (par défaut)");

    let group = |chat_id, topic_id| Origin::Telegram {
        chat_id,
        topic_id,
        message_id: Some(5),
    };
    let refused =
        penelope_orchestrator::scheduler::retarget(s, &sched.id, &group(-100_999, Some(1)))
            .await
            .unwrap_err();
    assert!(refused.contains("telegram.allowed_chats"), "{refused}");
    let to = penelope_orchestrator::scheduler::retarget(s, &sched.id, &group(-100_777, Some(12)))
        .await
        .unwrap();
    assert_eq!(to, "sujet 12, groupe -100777");
    let moved = s.schedules.get(&sched.id).await.unwrap().unwrap();
    assert_eq!(moved.target["origin"]["message_id"], Value::Null);

    s.kv_set(&chat_title_key(-100_777), "Équipe").await.unwrap();
    s.kv_set(&topic_name_key(-100_777, 12), "Veille")
        .await
        .unwrap();
    let list = penelope_orchestrator::scheduler::listing(s).await.unwrap();
    assert_eq!(
        to_of(&list, &sched.id),
        "sujet « Veille », groupe « Équipe »"
    );
}

async fn mission(
    s: &penelope_app::services::Services,
    origin: &Origin,
) -> penelope_app::mission::Mission {
    let sess = s
        .sessions
        .create(penelope_kernel::session::SessionKind::Chat, None)
        .await
        .unwrap();
    penelope_app::mission::start(
        s,
        sess.id.as_str(),
        penelope_app::mission::Request {
            goal: "vérifier".into(),
            ..Default::default()
        },
        origin,
    )
    .await
    .unwrap()
    .0
}

#[tokio::test]
async fn a_stale_mission_card_cannot_grant_permission_to_its_successor() {
    let (_dir, g, _t, _p) = gateway().await;
    let s = &g.daemon.services;
    let first = mission(s, &Origin::Cli).await;
    let sid = &first.session_id;
    let ask = fs_write_approval(s, "note.txt", "ok", sid, &first.public_id().unwrap()).await;
    assert!(
        penelope_orchestrator::withdrawn::gone(s, &ask)
            .await
            .unwrap()
            .is_none()
    );
    penelope_app::mission::stop(s, sid).await.unwrap();
    let (next, _) = penelope_app::mission::start(
        s,
        sid,
        penelope_app::mission::Request {
            goal: first.goal,
            ..Default::default()
        },
        &Origin::Cli,
    )
    .await
    .unwrap();
    let reason = penelope_orchestrator::withdrawn::nothing_to_decide(s, None, &ask)
        .await
        .unwrap();
    assert!(reason.unwrap().contains("remplacée"));
    assert_eq!(
        s.approvals
            .get(ask.id.as_str())
            .await
            .unwrap()
            .unwrap()
            .state,
        ApprovalState::Expired
    );
    assert_eq!(
        penelope_app::mission::read(s, sid)
            .await
            .unwrap()
            .unwrap()
            .public_id(),
        next.public_id()
    );
    assert_eq!(s.turns.pending_count().await.unwrap(), 0);
}
