//! Réponses incomplètes (#548) : un arrêt après le premier fragment et une coupure par le
//! plafond de jetons restent identifiables, sans nouvel appel.

use super::*;
use penelope_kernel::event::EventDraft;
use penelope_llm::provider::ChunkStream;

/// Demande un outil, puis écrit un fragment et se tait jusqu'à l'annulation, comme le
/// flux d'un fournisseur réel.
#[derive(Default)]
struct Held(AtomicUsize);

#[async_trait::async_trait]
impl Provider for Held {
    fn name(&self) -> &str {
        "mock"
    }
    async fn fetch_models(&self) -> penelope_llm::Result<Vec<penelope_llm::ModelInfo>> {
        Ok(Vec::new())
    }
    async fn chat_stream(
        &self,
        _req: ChatRequest,
        cancel: CancelToken,
    ) -> penelope_llm::Result<ChunkStream> {
        let first = self.0.fetch_add(1, Ordering::SeqCst) == 0;
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            let started = StreamChunk::Started {
                id: "g1".into(),
                model: "mock/model".into(),
            };
            let _ = tx.send(started).await;
            let finish = if first {
                let read = call("c1", "fs_read", json!({"path": "a.rs"}));
                let _ = tx.send(StreamChunk::ToolCall(read)).await;
                FinishReason::ToolCalls
            } else {
                let text = "Voici le début".into();
                let _ = tx.send(StreamChunk::Delta { text }).await;
                while !cancel.is_cancelled() {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
                FinishReason::Cancelled
            };
            let _ = tx.send(StreamChunk::Done { finish }).await;
        });
        Ok(rx)
    }
}

/// Le client part au premier fragment reçu.
struct LeaveOnText(CancelToken);

impl TurnSink for LeaveOnText {
    fn emit(&self, event: TurnEvent) {
        if matches!(event, TurnEvent::Delta(_)) {
            self.0.cancel();
        }
    }
}

/// Transcript rangé dans le journal de la session, avec ce que la boucle dit de l'appel.
struct Journaled<'a> {
    s: &'a AgentServices,
    sid: &'a str,
}

impl Journaled<'_> {
    async fn rows(&self) -> anyhow::Result<Vec<Value>> {
        let events = self
            .s
            .events
            .session_events_of_kind(self.sid, "test.message")
            .await?;
        Ok(events.into_iter().map(|e| e.payload).collect())
    }
}

#[async_trait::async_trait]
impl Conversation for Journaled<'_> {
    async fn request_messages(&self) -> anyhow::Result<Vec<ChatMessage>> {
        self.tail().await
    }
    async fn record(&self, message: &ChatMessage, eager: bool) -> anyhow::Result<()> {
        self.record_as(message, eager, &Provenance::default()).await
    }
    async fn record_as(
        &self,
        message: &ChatMessage,
        _eager: bool,
        prov: &Provenance,
    ) -> anyhow::Result<()> {
        let call = prov.call.as_ref();
        let payload = json!({
            "message": message,
            "interrupted": call.is_some_and(|c| c.interrupted),
            "finish": call.and_then(|c| c.finish.clone()),
        });
        let draft = EventDraft::new("test.message", payload).session(self.sid);
        self.s.events.append(draft).await?;
        Ok(())
    }
    async fn tail(&self) -> anyhow::Result<Vec<ChatMessage>> {
        self.rows()
            .await?
            .into_iter()
            .map(|mut row| Ok(serde_json::from_value(row["message"].take())?))
            .collect()
    }
    async fn pending_anchor(&self) -> anyhow::Result<Option<String>> {
        Ok(None)
    }
}

#[tokio::test]
async fn a_stop_after_the_first_fragment_keeps_the_partial_text_without_a_replay() {
    let (_d, s, _) = setup().await;
    let sid = session(&s).await;
    let conv = Journaled { s: &s, sid: &sid };
    conv.record(&ChatMessage::user("lis puis explique"), false)
        .await
        .unwrap();
    let provider = Arc::new(Held::default());
    let tool = exec(false);
    let sp = spec(&sid);
    let meta = TurnMeta {
        turn_id: "q_1".into(),
        kind: "message".into(),
        ..Default::default()
    };
    let run = AgentLoop::new(s.clone(), provider.clone());
    let sink = LeaveOnText(sp.cancel.clone());
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        run.run_conversation_as(&sp, Some(&meta), &conv, &tool, &sink),
    )
    .await
    .expect("le tour s'arrête")
    .unwrap();
    assert_eq!(out, TurnOutcome::Cancelled);

    // Réouverture : tout vient du journal, rien de la boucle qui a tourné.
    let reopened = Journaled { s: &s, sid: &sid };
    let last = reopened.rows().await.unwrap().pop().unwrap();
    assert_eq!(last["interrupted"], true);
    assert_eq!(last["finish"], "cancelled");
    let messages = reopened.tail().await.unwrap();
    assert_eq!(messages.last().unwrap().text(), "Voici le début");
    assert!(pending_calls(&messages).is_empty());
    let events = s.events.session_events(&sid, 0).await.unwrap();
    let finished: Vec<_> = events
        .iter()
        .filter(|e| e.kind == "turn.finished")
        .collect();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].payload["reason"], "cancelled");
    assert_eq!(
        provider.0.load(Ordering::SeqCst),
        2,
        "aucun rejeu du modèle"
    );
    assert_eq!(
        tool.calls.load(Ordering::SeqCst),
        1,
        "aucun rejeu de l'outil"
    );
}

#[tokio::test]
async fn a_reply_cut_by_the_token_limit_says_so_once_and_outside_the_history() {
    let (_d, s, p) = setup().await;
    let sid = session(&s).await;
    for (cut, sub_agent) in [(true, false), (false, false), (true, true)] {
        p.push(Scripted::Written {
            text: "def total(".into(),
            completion: 4096,
            cut,
        });
        let conv = Journaled { s: &s, sid: &sid };
        conv.record(&ChatMessage::user("écris"), false)
            .await
            .unwrap();
        let sp = if sub_agent { request(&sid) } else { spec(&sid) };
        let before = p.call_count();
        let out = AgentLoop::new(s.clone(), p.clone())
            .run_conversation(&sp, &conv, &exec(false), &NullSink)
            .await
            .unwrap();
        let TurnOutcome::Answered { text, .. } = out else {
            panic!("{out:?}")
        };
        assert!(text.starts_with("def total("));
        assert_eq!(
            text.contains("Réponse incomplète"),
            cut && !sub_agent,
            "{text}"
        );
        assert_eq!(p.call_count(), before + 1, "aucun rejeu");
        let row = conv.rows().await.unwrap().pop().unwrap();
        assert_eq!(row["finish"], if cut { "length" } else { "stop" });
        let kept = conv.tail().await.unwrap().pop().unwrap();
        assert_eq!(kept.text(), "def total(");
    }
}
