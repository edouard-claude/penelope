use super::*;

#[tokio::test]
async fn voice_does_not_bypass_attention_or_capture_a_proactive_delivery() {
    let f = Fixture::new().await;
    owner(&f);
    f.zone("UTC", "22:00-07:00");
    notifying(&f, "CI", 1, false).await;
    let id = penelope_app::voice::enqueue(
        &f.s,
        &f.sid,
        &Origin::Cli,
        "Mon agenda ?",
        "voice:attention".into(),
        true,
    )
    .await
    .unwrap()
    .unwrap();
    let turn = f.s.turns.claim("dialogue").await.unwrap().unwrap();
    assert_eq!(turn.id, id);
    assert_eq!(turn.payload["voice"]["aloud"], false);
    f.step().await;
    let channel = penelope_app::testing::RecordingMessenger::default();
    deliver(&f.s, &channel).await.unwrap();
    assert!(channel.texts().is_empty());
    assert_eq!(f.board().await["inbox"][0]["state"], "heures silencieuses");
    assert!(f.s.turns.claim("fond").await.unwrap().is_none());
    f.s.turns.complete(&turn).await.unwrap();
    f.zone("UTC", "");
    f.step().await;
    deliver(&f.s, &channel).await.unwrap();
    deliver(&f.s, &channel).await.unwrap();
    assert_eq!(channel.texts().len(), 1);
    assert!(channel.texts()[0].contains("Veille #1 "));
}
