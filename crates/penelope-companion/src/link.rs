//! Politique du lien WebRTC. L’hôte garde la socket, les preuves cryptographiques
//! et les secrets. Seuls les faits issus de la vérification entrent ici.

#[derive(Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    AwaitingReceipt,
    Comparing,
    Connected,
}

/// Métadonnées d’une enveloppe déjà ouverte et authentifiée par l’adaptateur.
#[derive(Default)]
pub struct Signal<'a> {
    pub phase: Option<&'a str>,
    pub initial: bool,
    pub same_challenge: bool,
    pub same_call: bool,
    pub has_call: bool,
    pub has_sdp: bool,
    pub paired: bool,
    pub pending: bool,
    pub has_peer: bool,
    pub valid_receipt: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Ignore,
    Compare,
    Offer,
    Request,
    Challenge,
    Display,
    Accepted,
    Answer,
}

pub struct Link {
    host: bool,
    legacy: bool,
    active: bool,
    phase: Phase,
    route: Option<String>,
    attempts: u8,
    malformed: u8,
}

impl Link {
    pub const HEARTBEAT_SECS: u32 = 4;
    pub const NEGOTIATION_SECS: u32 = 23;

    pub fn new(host: bool, legacy: bool) -> Self {
        Self {
            host,
            legacy,
            active: false,
            phase: Phase::Idle,
            route: None,
            attempts: 0,
            malformed: 0,
        }
    }

    pub fn start(&mut self) {
        self.active = true;
    }
    pub fn stop(&mut self) {
        self.active = false;
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn connected(&self) -> bool {
        self.phase == Phase::Connected
    }
    pub fn ready(&mut self) {
        if self.active {
            self.phase = Phase::Connected;
            self.attempts = 0;
        }
    }
    pub fn reset_peer(&mut self) -> bool {
        let notify = self.connected();
        self.phase = Phase::Idle;
        notify
    }
    pub fn timed_out(&self) -> bool {
        self.active && !self.host && self.phase == Phase::Idle
    }
    pub fn handover(&mut self, route: String, satisfied: bool) -> bool {
        if !self.active || !satisfied {
            return false;
        }
        let changed = self.route.as_ref().is_some_and(|old| old != &route);
        self.route = Some(route);
        changed
    }
    pub fn renew_lease(&self, allowed: bool, paired: bool) -> bool {
        self.active && self.host && allowed && paired
    }
    pub fn credentials_received(&mut self) {
        // Le Mac reste à l’écoute même sans appel. Sur mobile, seul un
        // canal de données ouvert remet à zéro les essais de connexion.
        if self.host {
            self.attempts = 0;
        }
    }
    pub fn retry_seconds(&mut self) -> Option<u32> {
        if !self.active {
            return None;
        }
        self.attempts = (self.attempts + 1).min(10);
        (self.host || self.attempts <= 5).then_some(self.attempts.into())
    }
    pub fn read_delay_ms(&mut self, valid: bool) -> u32 {
        if valid {
            self.malformed = 0;
            return 0;
        }
        self.malformed = (self.malformed + 1).min(6);
        25 << self.malformed
    }

    pub fn incoming(&self, msg: Signal<'_>) -> Action {
        if !self.active || msg.phase.is_none() != self.legacy {
            return Action::Ignore;
        }
        if self.host {
            if !msg.same_challenge || !msg.has_call || msg.has_peer {
                return Action::Ignore;
            }
            return match msg.phase {
                Some("request") if !msg.paired && !msg.pending && !msg.has_sdp => Action::Compare,
                Some("offer") | None if msg.paired && msg.same_call && msg.has_sdp => Action::Offer,
                _ => Action::Ignore,
            };
        }
        if msg.initial && !msg.has_call && !msg.has_sdp {
            return match msg.phase {
                Some("pair") => Action::Request,
                Some("challenge") | None => Action::Challenge,
                _ => Action::Ignore,
            };
        }
        if !msg.same_challenge || !msg.same_call || !msg.has_call {
            return Action::Ignore;
        }
        match msg.phase {
            Some("compare") if self.phase == Phase::AwaitingReceipt && msg.valid_receipt => {
                Action::Display
            }
            Some("accepted") if self.phase == Phase::Comparing => Action::Accepted,
            Some("answer") | None if msg.has_sdp && msg.has_peer => Action::Answer,
            _ => Action::Ignore,
        }
    }

    // Transitions après signature et vérification réussies côté système.
    pub fn requested(&mut self) {
        self.phase = Phase::AwaitingReceipt;
    }
    pub fn compared(&mut self) {
        self.phase = Phase::Comparing;
    }
    pub fn accepted(&mut self) {
        self.phase = Phase::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(host: bool, legacy: bool) -> Link {
        let mut link = Link::new(host, legacy);
        link.start();
        link
    }

    #[test]
    fn mobile_waits_for_the_data_channel_and_host_for_credentials() {
        let mut phone = running(false, false);
        for n in 1..=5 {
            phone.credentials_received();
            assert_eq!(phone.retry_seconds(), Some(n));
        }
        assert_eq!(phone.retry_seconds(), None);
        phone.ready();
        assert!(!phone.timed_out());
        assert!(phone.reset_peer());
        assert!(!phone.reset_peer());
        assert_eq!(phone.retry_seconds(), Some(1));
        let mut host = running(true, false);
        for n in 1..=300 {
            assert_eq!(host.retry_seconds(), Some(n.min(10)));
        }
        host.credentials_received();
        assert_eq!(host.retry_seconds(), Some(1));
        assert!(!host.timed_out());
    }

    #[test]
    fn lease_requires_active_paired_host_and_local_grant() {
        let mut host = running(true, false);
        assert!(host.renew_lease(true, true));
        assert!(!host.renew_lease(false, true));
        assert!(!host.renew_lease(true, false));
        assert!(!running(false, false).renew_lease(true, true));
        host.stop();
        assert!(!host.renew_lease(true, true));
        assert_eq!(host.retry_seconds(), None);
    }

    #[test]
    fn only_valid_routes_trigger_handover_and_bad_frames_back_off() {
        let mut link = running(false, false);
        assert!(!link.handover("wifi".into(), true));
        assert!(!link.handover("cell".into(), false));
        assert!(link.handover("cell".into(), true));
        assert!(!link.handover("cell".into(), true));
        for delay in [50, 100, 200, 400, 800, 1600, 1600] {
            assert_eq!(link.read_delay_ms(false), delay);
        }
        assert_eq!(link.read_delay_ms(true), 0);
        assert_eq!(link.read_delay_ms(false), 50);
    }

    fn message(phase: Option<&str>) -> Signal<'_> {
        Signal {
            phase,
            has_call: true,
            same_challenge: true,
            same_call: true,
            ..Default::default()
        }
    }

    #[test]
    fn confirmation_requires_the_exact_receipt_then_acceptance() {
        let mut phone = running(false, false);
        assert_eq!(
            phone.incoming(Signal {
                initial: true,
                phase: Some("pair"),
                ..Default::default()
            }),
            Action::Request
        );
        assert!(phone.timed_out());
        phone.requested();
        assert!(!phone.timed_out());
        let accepted = || message(Some("accepted"));
        assert_eq!(phone.incoming(accepted()), Action::Ignore);
        assert_eq!(phone.incoming(message(Some("compare"))), Action::Ignore);
        let comparison = || Signal {
            valid_receipt: true,
            ..message(Some("compare"))
        };
        assert_eq!(
            phone.incoming(Signal {
                same_challenge: false,
                ..comparison()
            }),
            Action::Ignore
        );
        assert_eq!(phone.incoming(comparison()), Action::Display);
        phone.compared();
        assert_eq!(phone.incoming(comparison()), Action::Ignore);
        assert_eq!(
            phone.incoming(Signal {
                same_call: false,
                ..accepted()
            }),
            Action::Ignore
        );
        assert_eq!(phone.incoming(accepted()), Action::Accepted);
        phone.accepted();
        assert!(phone.timed_out());
        assert_eq!(phone.incoming(accepted()), Action::Ignore);
    }

    #[test]
    fn peer_must_match_challenge_version_and_pinning() {
        let host = running(true, false);
        assert_eq!(host.incoming(message(Some("request"))), Action::Compare);
        assert_eq!(
            host.incoming(Signal {
                pending: true,
                ..message(Some("request"))
            }),
            Action::Ignore
        );
        let offer = || Signal {
            paired: true,
            has_sdp: true,
            ..message(Some("offer"))
        };
        assert_eq!(host.incoming(offer()), Action::Offer);
        assert_eq!(
            host.incoming(Signal {
                paired: false,
                ..offer()
            }),
            Action::Ignore
        );
        assert_eq!(
            host.incoming(Signal {
                has_peer: true,
                ..offer()
            }),
            Action::Ignore
        );
        assert_eq!(
            host.incoming(Signal {
                same_call: false,
                ..offer()
            }),
            Action::Ignore
        );
        assert_eq!(
            host.incoming(Signal {
                same_challenge: false,
                ..offer()
            }),
            Action::Ignore
        );
        assert_eq!(
            host.incoming(Signal {
                phase: None,
                ..offer()
            }),
            Action::Ignore
        );
        let legacy = running(true, true);
        assert_eq!(legacy.incoming(offer()), Action::Ignore);
        assert_eq!(
            legacy.incoming(Signal {
                phase: None,
                ..offer()
            }),
            Action::Offer
        );
        for old in [false, true] {
            let phone = running(false, old);
            assert_eq!(
                phone.incoming(Signal {
                    initial: true,
                    phase: (!old).then_some("challenge"),
                    ..Default::default()
                }),
                Action::Challenge
            );
            assert_eq!(
                phone.incoming(Signal {
                    has_peer: true,
                    has_sdp: true,
                    ..message((!old).then_some("answer"))
                }),
                Action::Answer
            );
        }
    }
}
