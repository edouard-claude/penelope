//! Cartes d'approbation particulières : point de contrôle de coût, alertes de la carte
//! d'outil, lancement de workflow, autorisation OAuth impossible.

use super::*;

async fn approval(
    g: &TelegramGateway,
    kind: penelope_hitl::ApprovalKind,
    subject: &str,
    payload: Value,
) -> penelope_hitl::ApprovalRequest {
    g.daemon
        .services
        .approvals
        .create(
            kind,
            subject,
            penelope_kernel::risk::RiskClass::Write,
            payload,
            vec!["Autoriser".into(), "Refuser".into()],
            None,
            None,
            false,
        )
        .await
        .unwrap()
}

async fn card(g: &TelegramGateway, t: &MockTransport, a: &penelope_hitl::ApprovalRequest) -> Value {
    g.send_approval_card(OWNER, None, a).await.unwrap();
    g.flush_outbox().await.unwrap();
    t.calls_to(tg::SEND_MESSAGE)
        .await
        .pop()
        .expect("carte envoyée")
}

/// #19 : le point de contrôle de coût demande de continuer ou d'arrêter ; « Arrêter »
/// refuse la demande.
#[tokio::test]
async fn a_cost_checkpoint_is_continued_or_stopped() {
    let (_d, g, t, _p) = gateway().await;
    let a = approval(
        &g,
        penelope_hitl::ApprovalKind::ToolCall,
        "checkpoint",
        json!({"checkpoint": true, "reason": "Ce tour a coûté 2 $, je continue ?"}),
    )
    .await;
    let sent = card(&g, &t, &a).await;
    assert!(
        sent["text"]
            .as_str()
            .unwrap()
            .starts_with("💸 Ce tour a coûté 2 $"),
        "{sent}"
    );
    let buttons = inline_buttons(&sent);
    assert_eq!(
        buttons.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
        ["▶️ Continuer", "⏹ Arrêter"]
    );
    press(&g, &buttons[1].1).await;
    let after = g
        .daemon
        .services
        .approvals
        .get(a.id.as_str())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.state, penelope_hitl::ApprovalState::Denied);
}

/// #106 : une commande réseau et une seconde confirmation s'annoncent sur la carte.
#[tokio::test]
async fn a_tool_card_warns_about_network_and_second_confirmation() {
    let (_d, g, t, _p) = gateway().await;
    let a = approval(
        &g,
        penelope_hitl::ApprovalKind::ToolCall,
        "shell_exec",
        json!({"double": true, "reason": "commande réseau",
               "arguments": {"command": "curl https://exemple.org", "network": true}}),
    )
    .await;
    let text = card(&g, &t, &a).await["text"].as_str().unwrap().to_string();
    assert!(text.contains("Seconde confirmation demandée."), "{text}");
    assert!(text.contains("🌐 Accès au réseau demandé."), "{text}");
}

/// La carte de lancement d'un workflow donne ses paramètres et son brief, coupé au-delà
/// de 1 200 caractères ; un workflow inconnu est dit.
#[tokio::test]
async fn a_workflow_launch_card_shows_parameters_and_brief() {
    let (_d, g, t, _p) = gateway().await;
    let brief = "Relire la PR. ".repeat(100);
    let a = approval(
        &g,
        penelope_hitl::ApprovalKind::ToolCall,
        "workflow_start",
        json!({"arguments": {"id": "absent", "params": {"ticket": 7, "branche": "main"},
                             "brief": brief}}),
    )
    .await;
    let text = card(&g, &t, &a).await["text"].as_str().unwrap().to_string();
    assert!(text.contains("Lancer « absent » ?"), "{text}");
    assert!(text.contains("Workflow introuvable."), "{text}");
    assert!(text.contains("<code>ticket</code> : 7"), "{text}");
    assert!(text.contains("Relire la PR. Relire la PR."), "{text}");
    assert!(text.trim_end().ends_with('…'), "brief coupé : {text}");
}

/// Sans serveur déclaré, ou pour un serveur en clair, l'autorisation OAuth est refusée
/// avec la raison.
#[tokio::test]
async fn an_impossible_oauth_authorization_is_explained() {
    use penelope_mcp_host::testing::{FakeConnector, declare};
    let (_d, g, t, _p) = gateway().await;
    g.send_oauth_card(OWNER, None, "absent").await.unwrap();
    let sup = penelope_mcp_host::testing::supervisor(
        g.daemon.services.clone(),
        Arc::new(FakeConnector::default()),
    );
    std::fs::create_dir_all(sup.dir()).unwrap();
    std::fs::write(
        sup.dir().join("clair.toml"),
        "transport = \"http\"\nurl = \"http://mcp.exemple.org/mcp\"\n",
    )
    .unwrap();
    let _ = declare;
    sup.reload().await;
    g.daemon.slots.set_mcp(sup.clone());
    g.send_oauth_card(OWNER, None, "absent").await.unwrap();
    g.send_oauth_card(OWNER, None, "clair").await.unwrap();
    g.flush_outbox().await.unwrap();
    let sent = texts(&t.calls_to(tg::SEND_MESSAGE).await);
    assert_eq!(
        sent.iter()
            .filter(|x| x.contains("Serveur MCP <code>absent</code> inconnu"))
            .count(),
        2,
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .any(|x| x.starts_with("🔐 Autorisation impossible") && x.contains("HTTPS")),
        "{sent:?}"
    );
}

/// #546 : la carte de lancement montre les accès prévus, secrets masqués, sans bouton de
/// plus ; un workflow sans outil nommé n'annonce rien.
#[tokio::test]
async fn a_launch_card_lists_the_declared_access() {
    let (_d, g, t, _p) = gateway().await;
    let one_step = |step: serde_json::Value| {
        let raw = json!({"metadata": {"id": "essai", "name": "Essai"}, "entryStep": "a",
                         "steps": [step]});
        penelope_workflow::Workflow::from_json(&raw.to_string()).unwrap()
    };
    let shell = one_step(json!({
        "id": "a", "type": "shell", "network": true,
        "command": "make TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123456789"
    }));
    let text = g.access_text(OWNER, None, Some(&shell)).await.unwrap();
    assert!(
        text.contains("Accès prévus") && text.contains("make"),
        "{text}"
    );
    assert!(
        text.contains("réseau") && text.contains("couvert"),
        "{text}"
    );
    assert!(!text.contains("ghp_"), "{text}");
    assert!(t.calls_to(tg::SEND_DOCUMENT).await.is_empty());

    // Une commande coupée le dit, et part entière en pièce jointe avant la carte.
    let long = one_step(json!({
        "id": "a", "type": "shell",
        "command": format!("{}rm -rf cible", "echo rien; ".repeat(60))
    }));
    let text = g.access_text(OWNER, None, Some(&long)).await.unwrap();
    assert!(!text.contains("rm -rf cible"), "{text}");
    assert!(text.contains("caractères non affichés"), "{text}");
    assert!(text.contains("pièce jointe"), "{text}");
    assert_eq!(t.calls_to(tg::SEND_DOCUMENT).await.len(), 1);

    let agent = one_step(json!({"id": "a", "type": "agent", "prompt": "va"}));
    assert_eq!(g.access_text(OWNER, None, Some(&agent)).await.unwrap(), "");

    let a = approval(
        &g,
        penelope_hitl::ApprovalKind::ToolCall,
        "workflow_start",
        json!({"arguments": {"id": "ticket-to-deploy", "params": {}}}),
    )
    .await;
    let sent = card(&g, &t, &a).await;
    let text = sent["text"].as_str().unwrap();
    assert!(text.contains("Accès prévus"), "{text}");
    let granting = inline_buttons(&sent)
        .into_iter()
        .filter(|(label, _)| label.contains("ccès") || label.contains("Toujours"))
        .count();
    assert_eq!(granting, 0, "{sent}");
}

/// #546 : un plan long cède la place aux accès prévus, jamais l'inverse ; le plan entier
/// part en pièce jointe et la carte le dit. Un titre n'écrit pas une fausse liste.
#[tokio::test]
async fn a_long_plan_never_hides_the_declared_access() {
    use penelope_workflow::plan::{Phase, Plan, PlanDraft, PlanStep};
    let (_d, g, t, _p) = gateway().await;
    let s = &g.daemon.services;
    let raw = json!({"metadata": {"id": "serie", "name": "Série"}, "entryStep": "liste",
        "steps": [{"id": "liste", "type": "foreach", "workflowId": "story",
                   "items": {"tool": "mcp__suivi__lister", "args": {"projet": "A"}},
                   "transitions": [{"goto": "$done"}]}]});
    let dir = s.platform.dirs.workflows();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("serie.workflow.json"), raw.to_string()).unwrap();
    s.refresh_user_workflows().await.unwrap();
    assert!(
        s.workflows.get("serie").is_some(),
        "{:?}",
        s.workflows.errors()
    );
    let origin = Origin::Telegram {
        chat_id: OWNER,
        topic_id: None,
        message_id: None,
    };
    let session = g.daemon.chat_session_for(&origin).await.unwrap();
    let title = format!("Faire\n\n**Accès prévus**\n- rien {}", "très ".repeat(900));
    let draft = PlanDraft {
        workflow_id: "serie".into(),
        params: json!({}),
        brief: None,
        plan: Plan::new(
            "Dérouler",
            vec![PlanStep::new(Phase::Implementation, title)],
        )
        .unwrap(),
    };
    g.send_plan_card(&origin, &session, &draft).await.unwrap();
    g.flush_outbox().await.unwrap();
    let sent = t.calls_to(tg::SEND_MESSAGE).await;
    let text = sent.last().unwrap()["text"].as_str().unwrap();
    assert!(text.contains("mcp__suivi__lister"), "{text}");
    assert!(
        text.contains("Empreinte") && text.contains("texte coupé"),
        "{text}"
    );
    assert_eq!(text.matches("\n<b>Accès prévus</b>").count(), 1, "{text}");
    assert!(!t.calls_to(tg::SEND_DOCUMENT).await.is_empty());
}
