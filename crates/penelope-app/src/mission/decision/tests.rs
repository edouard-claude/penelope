use super::*;

pub(in crate::mission) fn fixture() -> Mission {
    serde_json::from_value(serde_json::json!({
        "generation":"g1","session_id":"s","goal":"test","check":"true",
        "budget_usd":2.0,"started_ms":0,"deadline_ms":100,"origin":"Cli",
        "state":"running","turns":0,"idle":0,"failures":0,"note":""
    }))
    .unwrap()
}

fn answer() -> TurnOutcome {
    TurnOutcome::Answered {
        text: DONE.into(),
        iterations: 1,
        cost_usd: 0.,
    }
}

#[test]
fn replay_is_deterministic_and_checks_are_correlated() {
    fn trace() -> (serde_json::Value, Vec<Command>) {
        let mut m = fixture();
        let cap = TurnOutcome::call_limit(24);
        let first = turn(&mut m, &cap, Signal::Continue, 10, Ok(0.1));
        assert!(matches!(first, Command::Publish(Next::Continue(_))));
        let second = turn(&mut m, &answer(), Signal::Done, 20, Ok(0.2));
        let Command::Verify(ref check) = second else {
            panic!()
        };
        let mut stale = m.clone();
        stale.generation = "g2".into();
        assert_eq!(
            checked(&mut stale, check, Verdict::Green(None)),
            Next::Ignore
        );
        stale = m.clone();
        stale.state = State::Stopped;
        assert_eq!(
            checked(&mut stale, check, Verdict::Green(None)),
            Next::Ignore
        );
        let correction = checked(&mut m, check, Verdict::Red("x".into()));
        assert!(matches!(correction, Next::Continue(_)));
        assert_eq!(m.red, 1);
        let budget = turn(&mut m, &cap, Signal::Continue, 30, Ok(2.0));
        assert!(matches!(
            budget,
            Command::Publish(Next::Finish(State::Budget, _))
        ));
        (
            serde_json::to_value(m).unwrap(),
            vec![first, second, Command::Publish(correction), budget],
        )
    }
    assert_eq!(trace(), trace());
}

#[test]
fn stop_budget_and_repeated_failures_have_distinct_end_states() {
    let mut m = fixture();
    let step = |m: &mut Mission, outcome: &TurnOutcome| {
        turn(m, outcome, Signal::read(outcome), 10, Ok(0.))
    };
    let repeat = TurnOutcome::LoopAborted {
        report: "r".into(),
        answer: "a".into(),
        choices: vec![],
    };
    assert!(matches!(
        step(&mut m, &repeat),
        Command::Publish(Next::Continue(_))
    ));
    m.idle = IDLE_MAX;
    assert!(matches!(
        step(&mut m, &repeat),
        Command::Publish(Next::Finish(State::Waiting, _))
    ));
    let mut m = fixture();
    m.failures = FAILURES_MAX - 1;
    let failure = TurnOutcome::Failed {
        error: "indisponible".into(),
    };
    assert!(matches!(
        step(&mut m, &failure),
        Command::Publish(Next::Finish(State::Failed, _))
    ));
    let mut m = fixture();
    m.red = RED_MAX - 1;
    let rejected = TurnOutcome::Answered {
        text: REJECTED.into(),
        iterations: 1,
        cost_usd: 0.,
    };
    assert!(matches!(
        step(&mut m, &rejected),
        Command::Publish(Next::Finish(State::Waiting, _))
    ));
    let budget = TurnOutcome::BudgetExceeded {
        scope: "jour".into(),
        spent_usd: 1.,
        limit_usd: 1.,
    };
    assert!(matches!(
        step(&mut fixture(), &budget),
        Command::Publish(Next::Finish(State::Budget, _))
    ));
    assert!(matches!(
        step(&mut fixture(), &TurnOutcome::Cancelled),
        Command::Publish(Next::Finish(State::Stopped, _))
    ));
    let mut m = fixture();
    let Command::Verify(request) = turn(&mut m, &answer(), Signal::Done, 100, Ok(0.)) else {
        panic!()
    };
    assert!(matches!(
        checked(&mut m, &request, Verdict::Red("x".into())),
        Next::Finish(State::Budget, _)
    ));
}
