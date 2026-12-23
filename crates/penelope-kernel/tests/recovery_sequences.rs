//! Séquences déterministes de perte de bail et de clôture concurrente.
#![forbid(unsafe_code)]
use penelope_kernel::{
    clock::TestClock,
    turn::{TurnKind, TurnQueue},
};
use penelope_store::Store;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn recovery_sequences() {
    for seed in [502_u32, 513, 516] {
        let q = TurnQueue::new(
            Store::open_memory().unwrap(),
            Arc::new(TestClock::default()),
            60000,
        );
        let mut state = seed;
        for i in 0..16 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let step = format!("seed={seed} step={i} state={state}");
            let sid = format!("lane{}", state % 4);
            let key = Some(format!("{seed}/{i}"));
            let payload = json!({"text":"suite","origin":{"channel":"cli"}});
            let id = q
                .enqueue(&sid, TurnKind::Message, payload.clone(), key.clone(), 0)
                .await
                .unwrap()
                .unwrap();
            let mut stale = vec![];
            for _ in 0..(state >> 29) {
                let turn = q.claim("same").await.unwrap().unwrap();
                assert_eq!(turn.id, id, "{step}");
                if state & 8 != 0 {
                    q.heartbeat(&turn).await.unwrap();
                }
                stale.push(turn);
                assert_eq!(q.recover_on_boot().await.unwrap(), 1, "{step}");
                assert_eq!(q.recover_on_boot().await.unwrap(), 0, "{step}");
            }
            let owner = q.claim("same").await.unwrap().unwrap();
            assert_eq!(owner.id, id, "{step}");
            for lost in stale {
                let absorbed = q.absorb_pending(&lost).await;
                assert!(absorbed.is_err_and(|e| e.is_lease_lost()), "{step}");
                let rejected = match state % 3 {
                    0 => q.complete(&lost).await,
                    1 => q.fail(&lost, "retard").await,
                    _ => q.cancel_leased(&lost).await,
                };
                assert!(rejected.is_err_and(|e| e.is_lease_lost()), "{step}");
            }
            q.complete(&owner).await.unwrap();
            assert!(
                q.enqueue(&sid, TurnKind::Message, payload, key, 0)
                    .await
                    .unwrap()
                    .is_none(),
                "{step}"
            );
            assert_eq!(q.pending_count().await.unwrap(), 0, "{step}");
        }
    }
}
