//! Le journal peut être à jour pendant une inférence, y compris après une approbation.
use crate::Workspace;

/// Motif fermé, conservé dans le journal même si le flux n’a pas rendu de réponse.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatTimeout {
    FirstProgress,
    Idle,
    Limit,
}

impl ChatTimeout {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::FirstProgress => {
                "Aucune progression reçue dans le délai initial. Vérifie les actions avant de réessayer. Aucun renvoi automatique."
            }
            Self::Idle => {
                "Réponse incomplète après trois minutes sans progression. Vérifie les actions avant de réessayer. Aucun renvoi automatique."
            }
            Self::Limit => {
                "Réponse incomplète après trente minutes de traitement. Vérifie les actions avant de réessayer. Aucun renvoi automatique."
            }
        }
    }
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Delivery {
    #[default]
    Unknown,
    Pending,
    Started,
    Answered,
    Uncertain,
    Expired,
}

impl Delivery {
    pub fn from_state(state: Option<&str>) -> Self {
        match state {
            Some("pending") => Self::Pending,
            Some("started") => Self::Started,
            Some("answered") => Self::Answered,
            Some("uncertain") => Self::Uncertain,
            Some("expired") => Self::Expired,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ChatStatus {
    Offline,
    Connecting,
    CatchingUp,
    Sending,
    Waiting,
    Running,
    Resuming,
    BusyElsewhere,
    Unconfirmed,
    Expired,
    Ready,
}

impl ChatStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Offline => "Hors ligne",
            Self::Connecting => "Connexion…",
            Self::CatchingUp => "Synchronisation…",
            Self::Sending => "Envoi…",
            Self::Waiting => "En attente",
            Self::Running => "En cours",
            Self::Resuming => "Reprise en cours",
            Self::BusyElsewhere => "Autre fil actif",
            Self::Unconfirmed => "À vérifier",
            Self::Expired => "Expiré",
            Self::Ready => "À jour",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Offline => "Connexion indisponible. Vérifie le réseau et l’association.",
            Self::Connecting => "Vérification de la connexion au moteur.",
            Self::CatchingUp => {
                "Le Mac rattrape le journal. Le libellé « Mac actif » reviendra automatiquement."
            }
            Self::Sending => "Le journal n’a pas encore confirmé l’envoi.",
            Self::Waiting => "Message reçu. Il attend son tour dans la file.",
            Self::Running => "Le moteur traite le message. Tu peux continuer à écrire.",
            Self::Resuming => {
                "Le Mac poursuit une demande après approbation. Les messages suivants de ce fil attendent leur tour."
            }
            Self::BusyElsewhere => {
                "Une demande est en cours dans un autre fil. Tu peux envoyer un message."
            }
            Self::Unconfirmed => {
                "Le dernier tour s’est arrêté sans réponse confirmée. Vérifie les actions avant de réessayer. Aucun renvoi automatique."
            }
            Self::Expired => {
                "Le dernier envoi a expiré ou son accès a été révoqué. Aucun renvoi automatique."
            }
            Self::Ready => "Journal à jour. Tu peux envoyer un message.",
        }
    }
}

impl Workspace {
    pub fn chat_status(&self, now: u64) -> ChatStatus {
        use ChatStatus::*;
        match self.link.presence["state"].as_str() {
            Some("offline") => return Offline,
            Some("catchup") => return CatchingUp,
            None if matches!(self.link.status.as_str(), "Hors ligne" | "À associer") => {
                return Offline;
            }
            None => return Connecting,
            _ if self.link.status == "Retard" => return CatchingUp,
            _ => {}
        }
        let thread = &self.threads[self.ti];
        if self
            .link
            .queue
            .iter()
            .any(|q| q["op"] == "ask" && q["session"] == thread.session)
        {
            return Sending;
        }
        let snapshot = self.runtime("snapshot");
        let mut other = false;
        if self.link.presence["state"] == "mac"
            && snapshot["observed"]
                .as_u64()
                .is_some_and(|at| now.abs_diff(at) < 125)
            && let Some(resumed) = snapshot["resumed"].as_array()
        {
            if resumed.iter().any(|s| s == &thread.session) {
                return Resuming;
            }
            other = !resumed.is_empty();
        }
        let last = thread.posts.last().map(|p| p.delivery);
        match last {
            Some(Delivery::Started) => Running,
            Some(Delivery::Pending) => Waiting,
            Some(Delivery::Uncertain) => Unconfirmed,
            Some(Delivery::Expired) => Expired,
            _ if other || self.link.chat_busy => BusyElsewhere,
            _ => Ready,
        }
    }
}

#[test]
fn delivery_survives_deltas_and_is_scoped_to_the_selected_chat() {
    use ChatStatus::*;
    use serde_json::json;
    let mut w = Workspace::new();
    let mut packet = json!({"seq":1,"presence":{"state":"mac"},"turns":[]});
    w.receive(packet.clone(), false);
    assert_eq!(w.chat_status(600), Ready);
    w.enqueue("bonjour".into());
    assert_eq!(w.chat_status(600), Sending);
    packet["queue"] = json!("started");
    packet["turns"] =
        json!([{"id":"one","session":"ui-main","question":"bonjour","result":{"state":"started"}}]);
    w.receive(packet.clone(), true);
    assert_eq!(w.chat_status(600), Running);
    packet["notes"] = json!([{"session":"ui-runtime-v1","name":"snapshot","value":json!({"observed":600,"resumed":["ui-main"]}).to_string()}]);
    let mut delta = packet.clone();
    delta["turns"] = json!([]);
    w.receive(delta, false);
    assert_eq!(w.chat_status(600), Resuming);
    assert_eq!(w.chat_status(730), Running);
    packet["notes"] = json!([]);
    packet["queue"] = json!(null);
    for (state, expected) in [
        ("pending", Waiting),
        ("uncertain", Unconfirmed),
        ("expired", Expired),
        ("answered", Ready),
    ] {
        packet["turns"][0]["result"]["state"] = json!(state);
        w.receive(packet.clone(), false);
        assert_eq!(w.chat_status(600), expected);
    }
    packet["turns"][0]["session"] = json!("ui-other");
    packet["queue"] = json!("started");
    packet["turns"][0]["result"]["state"] = json!("started");
    w.receive(packet.clone(), false);
    assert_eq!(w.chat_status(600), BusyElsewhere);
    packet["presence"]["state"] = json!("catchup");
    w.receive(packet, false);
    assert_eq!(w.chat_status(600), CatchingUp);
}
