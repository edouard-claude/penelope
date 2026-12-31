use super::{
    Mission, Next, Signal, TurnOutcome, Verdict,
    decision::{self, Command},
};

use penelope_kernel::{budget::BudgetLedger, clock::Clock};

pub(super) async fn run(
    budget: &BudgetLedger,
    clock: &dyn Clock,
    m: &mut Mission,
    outcome: &TurnOutcome,
    signal: Signal,
    verify: impl AsyncFnOnce(&Mission, &str) -> Verdict,
) -> Next {
    let spent = budget.spent_session(&m.session_id).await.map_err(|error| {
        let reason = match error {
            penelope_kernel::error::KernelError::InvalidState(_) => "dépense incohérente",
            _ => "dépense illisible",
        };
        tracing::error!(session=%m.session_id,reason,"budget de mission indisponible");

        reason
    });
    match decision::turn(m, outcome, signal, clock.now_ms(), spent) {
        Command::Publish(next) => next,
        Command::Verify(request) => {
            let verdict = verify(m, &request.check).await;
            decision::checked(m, &request, verdict)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use penelope_kernel::clock::TestClock;
    use std::sync::Arc;

    #[tokio::test]
    async fn controlled_check_without_composition_root() {
        let clock = Arc::new(TestClock::default());
        let budget =
            BudgetLedger::new(penelope_store::Store::open_memory().unwrap(), clock.clone());
        let mut m = decision::tests::fixture();
        let outcome = TurnOutcome::Answered {
            text: super::super::DONE.into(),
            iterations: 1,
            cost_usd: 0.0,
        };
        let next = run(
            &budget,
            clock.as_ref(),
            &mut m,
            &outcome,
            Signal::read(&outcome),
            async |mission, cmd| {
                assert_eq!(mission.turns, 1);
                assert_eq!(cmd, "true");
                Verdict::Green(None)
            },
        )
        .await;
        assert!(matches!(next, Next::Finish(super::super::State::Done, _)));
    }
}
