use super::*;
use serde_json::json;

fn turn(kind: &str, payload: Value) -> Turn {
    serde_json::from_value(json!({"id":"t1","session_id":"s","kind":kind,"attempts":1,
        "payload":payload,"enqueued_at":"2026-10-01T00:00:00Z"}))
    .unwrap()
}

#[test]
fn historical_inputs_keep_extensions_and_their_discriminant() {
    for (kind, mut payload) in [
        ("message", json!({"images":["/a.png"]})),
        ("message", json!({"text":"abc","origin":{"channel":"cli"}})),
        ("trigger", json!({"schedule":"sch","text":"go","lane":"q"})),
        ("nudge", json!({"text":"go","job":"j"})),
        ("resume", json!({"retry":true})),
        ("resume", json!({"approval_id":"a"})),
    ] {
        payload["extra"] = json!({"mcp":[1,2]});
        let t = turn(kind, payload.clone());
        let rebuilt: Turn = serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
        assert_eq!(rebuilt.payload, payload);
        let input = Input::try_from(&rebuilt).unwrap();
        match input.source {
            Source::Message(paths) => {
                assert!(input.text == "abc" || paths == [PathBuf::from("/a.png")])
            }
            Source::Nudge(id) => assert_eq!(id, "j"),
            Source::Trigger(id) => assert_eq!(id, "sch"),
            Source::Retry => assert_eq!(payload["retry"], true),
            Source::Approval(id) => assert_eq!(id, "a"),
        }
    }
}
#[test]
fn no_defaults_for_invalid_input() {
    for (kind, payload) in [
        ("message", json!({})),
        ("message", json!({"text":true})),
        ("message", json!({"text":"a","images":[null]})),
        ("message", json!({"text":"a","images":{}})),
        ("message", json!({"text":"a","retry":true})),
        ("message", json!({"text":"a","origin":"cli"})),
        ("resume", json!({})),
        ("resume", json!({"retry":false})),
        ("resume", json!({"approval_id":"a","text":"invalid"})),
        ("nudge", json!({"job":"j"})),
        ("trigger", json!({"text":"x"})),
    ] {
        assert!(Input::try_from(&turn(kind, payload)).is_err())
    }
}

#[tokio::test]
async fn approvals_are_scoped_and_only_legacy_cards_omit_the_turn() {
    use penelope_hitl::{ApprovalKind, ApprovalStore};
    use penelope_kernel::{clock::TestClock, risk::RiskClass};
    let store = ApprovalStore::new(
        penelope_store::Store::open_memory().unwrap(),
        std::sync::Arc::new(TestClock::default()),
    );
    let t = turn("resume", json!({"approval_id":"a"}));
    for (sid, payload, want) in [
        ("s", json!({}), Some("t1")),
        ("s", json!({"turn_id":"old"}), Some("old")),
        ("other", json!({"turn_id":"old"}), None),
        ("s", json!({"turn_id":42}), None),
    ] {
        let card = store
            .create(
                ApprovalKind::ToolCall,
                "x",
                RiskClass::External,
                payload,
                vec![],
                Some(sid),
                None,
                false,
            )
            .await
            .unwrap();
        let got = super::super::origin_turn(&store, &t, &Source::Approval(card.id.as_str())).await;
        assert_eq!(got.ok().as_ref().map(|v| v.as_str()), want);
    }
    assert!(
        super::super::origin_turn(&store, &t, &Source::Approval("absent"))
            .await
            .is_err()
    );
}
