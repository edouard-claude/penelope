use super::harness::Harness;
use super::*;
use penelope_app::testing::RecordingMessenger;
use penelope_kernel::clock::TestClock;
use penelope_llm::mock::{MockProvider, Scripted};
use penelope_llm::types::ToolCall;
use std::sync::Arc;

struct Env {
    d: Harness,
    p: Arc<MockProvider>,
    r: Arc<RecordingMessenger>,
}

async fn env() -> Env {
    let clock = TestClock::new(1_789_516_800_000);
    let d = Harness::new(Arc::new(clock.clone())).await;
    let p = d.provider.clone();
    let r = RecordingMessenger::with_cards();
    d.set_messenger(r.clone());
    Env { d, p, r }
}

mod children;
mod sub_agent_wait;
