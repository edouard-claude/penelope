use super::{BLOCKED, DONE, TurnOutcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Signal {
    Done,
    Blocked,
    Continue,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    verdict: Signal,
}

impl Signal {
    pub(super) fn read(outcome: &TurnOutcome) -> Self {
        let TurnOutcome::Answered { text, .. } = outcome else {
            return Self::Continue;
        };
        let text = text.trim();
        if text.starts_with('{') {
            return serde_json::from_str::<Report>(text).map_or(Self::Continue, |r| r.verdict);
        }
        let line = text.trim_end_matches(['.', '!', ' ']);
        for (marker, signal) in [(DONE, Self::Done), (BLOCKED, Self::Blocked)] {
            if let Some(prefix) = line.strip_suffix(marker) {
                let before = prefix.trim_end();
                if !before.contains(DONE)
                    && !before.contains(BLOCKED)
                    && (before.is_empty()
                        || before.ends_with(['.', '!', '?'])
                        || (prefix.ends_with('\n') && !before.ends_with(':')))
                {
                    return signal;
                }
            }
        }
        Self::Continue
    }
}
