//! Portée de l’authentification locale, pour un seul canal ouvert.
//! Chaque décision signée exige son propre défi, même pendant une session de lecture.
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Upload {
    pub id: String,
    pub thread: String,
    pub size: i64,
    pub extension: String,
}

#[derive(Default)]
pub struct Session {
    admin: Option<SystemTime>,
    upload: Option<Upload>,
}

impl Session {
    pub fn admin_active(&self, now: SystemTime) -> bool {
        self.admin
            .and_then(|start| now.duration_since(start).ok())
            .is_some_and(|age| age < Duration::from_secs(180))
    }

    pub fn requires_auth(&self, limited: bool, upload: Option<&Upload>, now: SystemTime) -> bool {
        match upload {
            Some(file) => self.upload.as_ref() != Some(file),
            None => limited || !self.admin_active(now),
        }
    }

    pub fn start_upload(&mut self) {
        self.upload = None;
    }

    pub fn authenticated(&mut self, limited: bool, upload: Option<Upload>, now: SystemTime) {
        if !limited && upload.is_none() {
            self.admin = Some(now);
        }
        self.upload = upload;
    }
}

#[test]
fn grants_do_not_cross_methods_or_files() {
    let now = SystemTime::now();
    let mut session = Session::default();
    let file = Upload {
        id: "one".into(),
        thread: "ui-main".into(),
        size: 7,
        extension: "txt".into(),
    };
    assert!(session.requires_auth(false, None, now));
    session.authenticated(true, Some(file.clone()), now);
    assert!(!session.requires_auth(true, Some(&file), now));
    assert!(session.requires_auth(
        true,
        Some(&Upload {
            size: 8,
            ..file.clone()
        }),
        now
    ));
    assert!(!session.admin_active(now));
    session.start_upload();
    assert!(session.requires_auth(true, Some(&file), now));
    session.authenticated(false, None, now);
    assert!(session.requires_auth(true, None, now));
    assert!(session.requires_auth(true, Some(&file), now));
    assert!(!session.requires_auth(false, None, now + Duration::from_secs(179)));
    assert!(!session.admin_active(now + Duration::from_secs(180)));
    assert!(!session.admin_active(now - Duration::from_secs(1)));
}

/// Seule la consultation peut survivre à la fermeture normale du canal de commande.
/// Ce délai fixe ne remplace ni les droits du Mac ni la signature d'une décision.
#[derive(Default)]
pub struct ReadWindow {
    grant: Option<(Vec<u8>, std::time::Instant)>,
}

impl ReadWindow {
    pub fn record(&mut self, method: &str, peer: &[u8], now: std::time::Instant) {
        use crate::device::Method;
        if peer.len() == 32
            && matches!(
                Method::parse(method),
                Some(Method::Read | Method::Approvals | Method::Decide)
            )
        {
            self.grant = Some((peer.to_vec(), now));
        }
    }

    pub fn permits(&mut self, method: &str, peer: &[u8], now: std::time::Instant) -> bool {
        use crate::device::Method;
        if !self.grant.as_ref().is_some_and(|(key, start)| {
            key == peer
                && now
                    .checked_duration_since(*start)
                    .is_some_and(|age| age < Duration::from_secs(600))
        }) {
            self.grant = None;
            return false;
        }
        matches!(
            Method::parse(method),
            Some(Method::Read | Method::Approvals)
        )
    }
}

#[test]
fn foreground_read_window_is_fixed_and_never_authorizes_a_write() {
    use crate::device::Method;
    let now = std::time::Instant::now();
    let mut window = ReadWindow::default();
    let peer = [7; 32];
    for method in Method::ALL {
        let mut fresh = ReadWindow::default();
        fresh.record(method.wire(), &peer, now);
        assert_eq!(
            fresh.permits("ui.read", &peer, now),
            matches!(method, Method::Read | Method::Approvals | Method::Decide)
        );
    }
    window.record("ui.decide", &peer, now);
    for method in Method::ALL {
        assert_eq!(
            window.permits(method.wire(), &peer, now),
            matches!(method, Method::Read | Method::Approvals)
        );
    }
    assert!(window.permits("ui.read", &peer, now + Duration::from_secs(599)));
    assert!(!window.permits("ui.read", &peer, now + Duration::from_secs(600)));
    assert!(!window.permits("ui.read", &peer, now));
    window.record("ui.read", &peer, now);
    assert!(!window.permits("ui.read", &[8; 32], now));
    assert!(!window.permits("ui.read", &peer, now));
    window.record("ui.read", &[], now);
    assert!(!window.permits("ui.read", &[], now));
}
