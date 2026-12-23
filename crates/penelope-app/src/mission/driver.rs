use super::{
    Mission, Next, Services, Signal, TurnOutcome, check,
    decision::{self, Command},
};

pub(super) async fn decide_with(
    s: &Services,
    m: &mut Mission,
    outcome: &TurnOutcome,
    signal: Signal,
) -> Next {
    let spent = s
        .budget
        .spent_session(&m.session_id)
        .await
        .map_err(|error| {
            let reason = match error {
                penelope_kernel::error::KernelError::InvalidState(_) => "dépense incohérente",
                _ => "dépense illisible",
            };
            tracing::error!(session=%m.session_id,reason,"budget de mission indisponible");

            reason
        });
    match decision::turn(m, outcome, signal, s.clock.now_ms(), spent) {
        Command::Publish(next) => next,
        Command::Verify(request) => {
            let verdict = check::verify(s, m, &request.check).await;
            decision::checked(m, &request, verdict)
        }
    }
}
