//! A lease protects the session for the whole turn. Execution permits, in
//! contrast, are returned while the model is queued or streaming.
use crate::{bus::Bus, ports::Handle};
use penelope_kernel::turn::{Turn, TurnQueue};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{sync::Semaphore, task::JoinSet};
#[derive(Clone)]
pub struct Pool {
    permits: Arc<Semaphore>,
    limit: usize,
    queue: TurnQueue,
    bus: Arc<Bus>,
    handle: Handle,
}

impl Pool {
    pub fn new(limit: usize, queue: TurnQueue, bus: Arc<Bus>, handle: Handle) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(limit)),
            limit,
            queue,
            bus,
            handle,
        }
    }

    pub async fn run<F, Fut>(self, holder: String, execute: F)
    where
        F: Fn(Turn) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let mut turns = JoinSet::new();
        let mut seq = 0u64;
        while !self.handle.is_shutting_down() {
            while let Some(ended) = turns.try_join_next() {
                if let Err(e) = ended {
                    tracing::error!(%e, "tour interrompu");
                }
            }
            let permit = self
                .permits
                .clone()
                .acquire_owned()
                .await
                .expect("private pool");
            if self.handle.is_shutting_down() {
                break;
            }
            seq += 1;
            // An older turn can still be waiting on the GPU. Never reuse
            // its holder name for the next claim.
            match self
                .queue
                .claim_bounded(&format!("{holder}-{seq}"), self.limit)
                .await
            {
                Ok(Some(turn)) => {
                    turns.spawn(crate::worker::execute(permit, execute(turn)));
                }
                result => {
                    drop(permit);
                    if let Err(e) = result {
                        tracing::warn!(runner=%holder, error=%e, "réclamation impossible");
                    }
                    self.bus.wait_enqueued(Duration::from_millis(500)).await;
                }
            }
        }
        while turns.join_next().await.is_some() {}
    }
}

#[tokio::test]
async fn one_worker_resumes_after_a_parallel_codex_turn() {
    use penelope_kernel::{clock::SystemClock, turn::TurnKind};
    use serde_json::json;
    let queue = TurnQueue::new(
        penelope_store::Store::open_memory().unwrap(),
        Arc::new(SystemClock),
        60000,
    );
    for (sid, mode) in [("slow", "mlx"), ("fast", "codex")] {
        queue
            .enqueue(
                sid,
                TurnKind::Message,
                json!({"text":"question","inference":{"mode":mode}}),
                None,
                0,
            )
            .await
            .unwrap();
    }
    let stop = Handle::new(0);
    let pool = Pool::new(1, queue.clone(), Arc::new(Bus::new()), stop.clone());
    let signal = Arc::new(tokio::sync::Notify::new());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let work = pool.run("test".into(), move |turn| {
        let (tx, signal, q, stop) = (tx.clone(), signal.clone(), queue.clone(), stop.clone());
        async move {
            tx.send(turn.session_id.clone()).unwrap();
            if turn.session_id == "slow" {
                crate::worker::inference(signal.notified()).await;
                tx.send("resumed".into()).unwrap();
                stop.shutdown();
            } else {
                signal.notify_one();
                tokio::task::yield_now().await;
                tx.send("done".into()).unwrap();
            }
            q.complete(&turn).await.unwrap();
        }
    });
    tokio::time::timeout(Duration::from_secs(5), work)
        .await
        .unwrap();
    for expected in ["slow", "fast", "done", "resumed"] {
        assert_eq!(rx.recv().await.unwrap(), expected);
    }
}
