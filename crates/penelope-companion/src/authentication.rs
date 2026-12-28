//! Portée de l’authentification locale, pour un seul canal ouvert.
//! Une décision signée suit son propre défi et ne crée jamais de session.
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
