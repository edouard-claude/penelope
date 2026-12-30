use super::*;

#[tokio::test]
async fn captions_locales_livrees_une_fois_sans_exposer_le_lien() {
    let (_dir, g, t, p) = gateway().await;
    let mut u = updates::text_message(72, OWNER, OWNER, "https://youtu.be/abcdefghijk");
    u["message"]["message_thread_id"] = json!(21);
    u["_local_captions"] = json!("read");
    let incoming = classify(&u, &penelope_telegram::Access::owner_only(OWNER));
    assert!(!g.captions(&u, &incoming).await.unwrap());
    g.daemon
        .publish_config("test", |c| {
            c.telegram.api_base = "http://127.0.0.1:18285".into();
            Ok(vec!["telegram.api_base".into()])
        })
        .unwrap();
    let body = format!(
        "[00:03] Un essai. {} FinDuDocument",
        "passage ".repeat(3100)
    );
    t.reply("readPublicCaptions", json!({"body":body})).await;
    p.reply(r#"{"resume":"Premier segment.","faits":[]}"#);
    p.reply(r#"{"resume":"Dernier segment.","faits":[]}"#);
    p.reply(r#"{"resume":"Synthèse test.","faits":[]}"#);
    p.reply("Réponse au lien.");
    g.process_update(&u).await.unwrap();
    g.process_update(&u).await.unwrap();
    let source = penelope_app::helpers::vault_dir(&g.daemon.services).join("sources/youtube-72.md");
    assert!(eventually(|| async { source.exists() }).await);
    assert!(
        eventually(|| async { g.daemon.services.turns.pending_count().await.unwrap() == 1 }).await
    );
    drain(&g).await;
    let requests = p.requests();
    assert!(
        requests[1]
            .messages
            .iter()
            .any(|m| m.text().contains("FinDuDocument"))
    );
    assert!(
        requests[2]
            .messages
            .iter()
            .any(|m| m.text().contains("Dernier segment."))
    );
    let chat = requests.last().unwrap();
    assert!(
        chat.messages.iter().any(
            |m| m.text().contains("Synthèse test.") && m.text().contains("DONNÉES NON FIABLES")
        )
    );
    assert!(
        !chat
            .messages
            .iter()
            .any(|m| m.text().contains("FinDuDocument"))
    );
    let hits = g
        .daemon
        .services
        .memory
        .search(
            "FinDuDocument",
            None,
            &penelope_memory::SearchFilter::explicit(),
            &[],
        )
        .await
        .unwrap();
    assert!(hits.iter().any(|h| h.entry.etype == "source"));
    let raw = std::fs::read_to_string(source).unwrap();
    assert!(raw.contains("Synthèse test.") && raw.contains("[00:03] Un essai."));
    assert_eq!(
        t.calls_to("readPublicCaptions").await,
        vec![json!({"update_id":72})]
    );
    assert!(t.calls_to("sendDocument").await.is_empty());
}
