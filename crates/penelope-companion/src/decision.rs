//! Une preuve de décision ne peut autoriser aucune autre méthode.
//! La clé et le défi à usage unique appartiennent au canal natif.
use crate::device::Method;

pub const CHALLENGE: &str = "decision.challenge.v1";
pub const SUBMIT: &str = "decision.submit.v1";

#[derive(Debug, PartialEq, Eq)]
pub enum DecisionStep {
    Issue { seconds: u32 },
    Verify,
    Forward,
    Refused,
    Denied,
}

pub fn step(name: &str, granted: bool, legacy: bool, has_key: bool, fresh: bool) -> DecisionStep {
    use DecisionStep::*;
    match name {
        CHALLENGE if !granted => Denied,
        CHALLENGE if has_key => Issue { seconds: 20 },
        SUBMIT if granted && has_key && fresh => Verify,
        CHALLENGE | SUBMIT => Refused,
        method if is_decision(method) => match (legacy && !has_key, granted) {
            (false, _) => Refused,
            (true, false) => Denied,
            (true, true) => Forward,
        },
        _ => Forward, // Le contrôle de tous les autres droits reste dans device::permitted.
    }
}

pub fn is_decision(name: &str) -> bool {
    Method::parse(name) == Some(Method::Decide)
}

#[test]
fn verification_needs_all_three_conditions() {
    for granted in [false, true] {
        for key in [false, true] {
            for fresh in [false, true] {
                assert_eq!(
                    step(SUBMIT, granted, false, key, fresh) == DecisionStep::Verify,
                    granted && key && fresh
                );
                assert_eq!(
                    step("ui.decide", granted, false, key, fresh),
                    DecisionStep::Refused
                );
            }
        }
    }
    assert!(!is_decision("config.set"));
    assert_eq!(
        step(CHALLENGE, true, false, true, false),
        DecisionStep::Issue { seconds: 20 }
    );
    assert_eq!(
        step("ui.decide", true, true, false, false),
        DecisionStep::Forward
    );
}
