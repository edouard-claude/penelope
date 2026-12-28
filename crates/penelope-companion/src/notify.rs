//! Suivi des seuls tours émis sur cet appareil. Un rejeu du journal ne doit ni
//! redéclencher une alerte ni exposer de texte sur l'écran verrouillé.
use crate::chat_status::Delivery;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn valid_id(value: &str) -> bool {
    value
        .strip_prefix("ui-")
        .is_some_and(|id| id.len() == 36 && uuid::Uuid::try_parse(id).is_ok())
}

pub fn valid_thread(value: &str) -> bool {
    value == "ui-main" || valid_id(value)
}

// Compatible avec ChatWatch v1. Date est exprimée en secondes depuis le 01/01/2001.
#[derive(Serialize, Deserialize)]
struct Entry {
    thread: String,
    sent: f64,
    finished: bool,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Watch {
    entries: BTreeMap<String, Entry>,
}

pub struct Turn<'a> {
    pub id: &'a str,
    pub thread: &'a str,
    pub state: &'a str,
    pub host: Option<&'a str>,
    pub has_approval: bool,
    pub text: &'a str,
}

pub struct Notice {
    pub id: String,
    pub thread: String,
    pub status: &'static str,
    pub immediate: bool,
    pub alert: bool,
    pub sound: bool,
}

impl Watch {
    pub fn restore(bytes: &[u8], now: f64) -> Self {
        let mut watch: Self = serde_json::from_slice(bytes).unwrap_or_default();
        watch
            .entries
            .retain(|id, e| valid_id(id) && valid_thread(&e.thread) && now - e.sent < 3600.);
        while watch.entries.len() > 64 {
            watch.evict();
        }
        watch
    }

    fn evict(&mut self) {
        if let Some((key, _)) = self
            .entries
            .iter()
            .min_by(|a, b| a.1.sent.total_cmp(&b.1.sent))
        {
            self.entries.remove(&key.clone());
        }
    }

    pub fn pending(&self) -> impl Iterator<Item = &String> {
        self.entries
            .iter()
            .filter(|(_, e)| !e.finished)
            .map(|(k, _)| k)
    }

    pub fn start(&mut self, op: &str, id: &str, thread: &str, now: f64) -> bool {
        if op != "ask"
            || !valid_id(id)
            || !valid_thread(thread)
            || self.entries.contains_key(id)
            || !now.is_finite()
        {
            return false;
        }
        if self.entries.len() == 64 {
            self.evict();
        }
        self.entries.insert(
            id.into(),
            Entry {
                thread: thread.into(),
                sent: now,
                finished: false,
            },
        );
        true
    }

    pub fn finish(
        &mut self,
        turn: Turn<'_>,
        visible: Option<&str>,
        alerts: bool,
    ) -> Option<Notice> {
        let entry = self.entries.get_mut(turn.id)?;
        if entry.finished || entry.thread != turn.thread {
            return None;
        }
        let (status, important) = match Delivery::from_state(Some(turn.state)) {
            Delivery::Answered if turn.host == Some("mac") && turn.has_approval => {
                ("approval", true)
            }
            Delivery::Answered if turn.text.trim_end().ends_with(['?', '？']) => {
                ("question", true)
            }
            Delivery::Answered => ("reply", false),
            Delivery::Expired | Delivery::Uncertain => ("interrupted", false),
            _ => return None,
        };
        entry.finished = true;
        let immediate = visible == Some(turn.thread);
        let alert = alerts && !immediate;
        Some(Notice {
            id: turn.id.into(),
            thread: entry.thread.clone(),
            status,
            immediate,
            alert,
            sound: alert && important,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "ui-18b677ba-4e32-4b47-aa58-669AE02837FD";
    fn turn(state: &str) -> Turn<'_> {
        Turn {
            id: ID,
            thread: "ui-main",
            state,
            host: None,
            has_approval: false,
            text: "privé？\n",
        }
    }

    #[test]
    fn restores_legacy_watch_and_suppresses_replays() {
        let legacy =
            serde_json::json!({"entries":{(ID):{"sent":100,"thread":"ui-main","finished":false}}});
        let mut watch = Watch::restore(legacy.to_string().as_bytes(), 200.);
        assert!(!watch.start("ask", ID, "ui-main", 201.));
        assert!(watch.finish(turn("started"), None, true).is_none());
        assert!(
            watch
                .finish(
                    Turn {
                        thread: ID,
                        ..turn("answered")
                    },
                    None,
                    true
                )
                .is_none()
        );
        let notice = watch.finish(turn("answered"), None, true).unwrap();
        assert_eq!(notice.status, "question");
        assert!(notice.sound && notice.alert && !notice.immediate);
        let data = serde_json::to_string(&watch).unwrap();
        assert!(!data.contains("privé"));
        let mut restored = Watch::restore(data.as_bytes(), 3699.);
        assert!(restored.finish(turn("answered"), None, true).is_none());
        assert!(!restored.start("ask", ID, "ui-main", 3699.));
        assert!(Watch::restore(data.as_bytes(), 3700.).entries.is_empty());
    }

    #[test]
    fn visibility_and_preferences_control_delivery() {
        for (state, host, visible, alerts, expected, sound) in [
            ("answered", Some("mac"), None, true, "approval", true),
            (
                "answered",
                Some("mac"),
                Some("ui-main"),
                true,
                "approval",
                false,
            ),
            ("answered", Some("mac"), None, false, "approval", false),
            ("answered", Some("vps"), None, true, "reply", false),
            ("uncertain", None, None, true, "interrupted", false),
            ("expired", Some("mac"), None, true, "interrupted", false),
        ] {
            let mut watch = Watch::default();
            assert!(watch.start("ask", ID, "ui-main", 1.));
            let event = watch
                .finish(
                    Turn {
                        host,
                        has_approval: true,
                        text: "ok",
                        ..turn(state)
                    },
                    visible,
                    alerts,
                )
                .unwrap();
            assert_eq!(event.status, expected);
            assert_eq!(event.sound, sound);
            assert_eq!(event.immediate, visible.is_some());
            assert_eq!(event.alert, alerts && visible.is_none());
        }
    }

    #[test]
    fn only_local_opaque_identifiers_are_retained() {
        let mut watch = Watch::restore(b"invalid", 0.);
        assert!(!watch.start("poll", ID, "ui-main", 1.));
        assert!(!watch.start("ask", ID, "ui-runtime-v1", 1.));
        assert!(!watch.start("ask", "ui-18b677ba4e324b47aa58669AE02837FD", "ui-main", 1.));
        assert!(!watch.start("ask", "ui-main", "ui-main", 1.));
        assert!(watch.finish(turn("answered"), None, true).is_none());
        assert!(watch.start("ask", ID, "ui-main", 1.));
        for t in 2..=65 {
            assert!(watch.start("ask", &crate::live::id(), ID, f64::from(t)));
        }
        assert_eq!(watch.pending().count(), 64);
        assert!(!watch.entries.contains_key(ID));
    }
}
