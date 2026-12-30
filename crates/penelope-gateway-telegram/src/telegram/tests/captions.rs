use super::*;

#[tokio::test]
async fn captions_locales_livrees_une_fois_sans_exposer_le_lien() {
    let (_dir, g, t, _p) = gateway().await;
    let mut u = updates::text_message(72, OWNER, OWNER, "/youtube https://youtu.be/abcdefghijk");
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
    t.reply("readPublicCaptions", json!({"body":"[00:03] Un essai."}))
        .await;
    g.process_update(&u).await.unwrap();
    g.process_update(&u).await.unwrap();
    for _ in 0..100 {
        if !t.calls_to("sendDocument").await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        t.calls_to("readPublicCaptions").await,
        vec![json!({"update_id":72})]
    );
    assert_eq!(t.calls_to("sendDocument").await.len(), 1);
}
