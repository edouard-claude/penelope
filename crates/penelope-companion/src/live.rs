//! Même projection du journal sur Mac et iPhone. Un envoi garde son identifiant.
use super::*;
use serde_json::{Value, json};

pub fn id() -> String {
    format!("ui-{}", uuid::Uuid::new_v4())
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Link {
    #[serde(skip)]
    pub chat_busy: bool,
    #[serde(skip)]
    pub context_updates:
        std::collections::HashMap<String, (String, Option<crate::context::Sample>)>,
    #[serde(default)]
    pub titles: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub removed: std::collections::HashSet<String>,
    #[serde(default)]
    pub models: std::collections::HashMap<String, String>,
    #[serde(skip)]
    pub routing: bool,
    #[serde(skip)]
    pub library: Value,
    #[serde(skip)]
    pub widget_error: String,
    #[serde(skip)]
    pub presence: Value,
    pub seq: u64,
    pub queue: Vec<Value>,
    pub status: String,
    pub detail: String,
    pub notes: Vec<Value>,
    pub open: bool,
}
impl Workspace {
    pub fn fallback(&mut self, model: Option<String>) {
        let name = self.threads[self.ti].session.clone();
        self.link.queue.push(
            json!({"op":"note","session":"ui-fallback-v1","id":id(),"name":name,"value":model}),
        );
        if let Some(value) = model {
            self.link.models.insert(name, value);
        } else {
            self.link.models.remove(&name);
        }
        self.link.status = "Envoi…".into();
    }
    pub fn enqueue(&mut self, text: String) {
        if text.len() > 32000 {
            self.error = "Message trop long".into();
            self.threads[self.ti].draft = text;
            return;
        }
        let session = self.threads[self.ti].session.clone();
        let mut item = json!({"op":"ask","id":id(),"session":session,"text":text});
        if let Some(model) = self.link.models.get(&session) {
            if !self.link.routing {
                self.error = "En attente de la sync compatible. Message conservé.".into();
                self.threads[self.ti].draft = text;
                return;
            }
            item["model"] = json!(model);
        }
        self.link.queue.push(item);
        self.link.status = "Envoi…".into();
    }
    pub fn share_note(&mut self, index: usize) {
        let n = &self.notes[index];
        if n.name.trim().is_empty() || n.name.len() > 128 || n.body.len() > 4096 {
            self.error = "Vérifie le titre et la taille de la note".into();
            return;
        }
        self.link.queue.push(json!({"op":"note","id":id(),"session":self.threads[self.ti].session,"name":n.name,"value":n.enabled.then_some(&n.body)}));
        self.link.status = "Envoi…".into()
    }
    pub fn receive(&mut self, v: Value, sent: bool) -> bool {
        self.link.presence = v["presence"].clone();
        if v["unpaired"] == true {
            self.link.status = "À associer".into();
            self.link.detail = "Voix → Scanner le QR du Mac".into();
            return false;
        }
        let Some(seq) = v["seq"].as_u64() else {
            self.link.status = "Hors ligne".into();
            self.link.detail = "Nouvelle tentative automatique".into();
            return false;
        };
        if sent && !self.link.queue.is_empty() {
            self.link.queue.remove(0);
        }
        if seq < self.link.seq {
            self.link.status = "Retard".into();
            return false;
        }
        self.link.routing = v["routing"] == 1;
        self.link.seq = seq;
        self.link.library = v["widgets"].clone();
        if let Some(e) = v["widget_error"].as_str() {
            self.link.widget_error = e.into();
        }
        self.link.notes = v["notes"].as_array().cloned().unwrap_or_default();
        if self.link.routing {
            self.link.models.clear();
            for entry in self.link.notes.iter().chain(self.link.queue.iter()) {
                if entry["session"] != "ui-fallback-v1" {
                    continue;
                }
                if let Some(name) = entry["name"].as_str() {
                    if let Some(value) = entry["value"].as_str() {
                        self.link.models.insert(name.into(), value.into());
                    } else {
                        self.link.models.remove(name);
                    }
                }
            }
        }
        // Le dernier renommage non acquitté prime sur un ancien instantané.
        let mut changed = false;
        for entry in self.link.notes.iter().chain(&self.link.queue) {
            if entry["session"] != "ui-titles-v1" {
                continue;
            }
            let (Some(key), Some(value)) = (entry["name"].as_str(), entry["value"].as_str()) else {
                continue;
            };
            if self.link.removed.contains(key) || !actions::valid_title(value) {
                continue;
            }
            if let Some(t) = self.threads.iter_mut().find(|t| t.session == key)
                && t.name != value
            {
                t.name = value.to_owned();
                changed = true;
            }
            if self.link.titles.get(key).is_none_or(|old| old != value) {
                self.link.titles.insert(key.into(), value.into());
                changed = true;
            }
        }
        self.project(&v, seq);
        changed
    }
    fn project(&mut self, v: &Value, seq: u64) {
        let mut status = if self.link.library["drafts"].as_array().is_some_and(|d| {
            d.iter()
                .any(|w| matches!(w["state"].as_str(), Some("started" | "pending")))
        }) {
            "En cours"
        } else {
            "À jour"
        };
        let mut source = "";
        for t in v["turns"].as_array().into_iter().flatten() {
            let Some(session) = t["session"].as_str() else {
                continue;
            };
            if self.link.removed.contains(session) {
                continue;
            }
            let question = t["question"].as_str().unwrap_or_default().to_owned();
            let i = self
                .threads
                .iter()
                .position(|d| d.session == session)
                .unwrap_or_else(|| {
                    self.threads.push(Thread {
                        session: session.into(),
                        name: String::new(),
                        draft: String::new(),
                        posts: vec![],
                    });
                    self.threads.len() - 1
                });
            let d = &mut self.threads[i];
            if d.posts.is_empty() {
                d.name = self
                    .link
                    .titles
                    .get(session)
                    .cloned()
                    .unwrap_or_else(|| question.chars().take(36).collect());
            }
            let result = &t["result"];
            let via = match result["host"].as_str() {
                Some("mac") => "Mac",
                Some("vps") => "VPS · OpenRouter",
                _ => "Journal",
            };
            source = via;
            let via = if result["host"] == "vps" {
                format!(
                    "{} · {}",
                    via,
                    t["model"].as_str().unwrap_or("Modèle par défaut du VPS")
                )
            } else {
                via.to_string()
            };
            let answer = match result["state"].as_str() {
                Some("answered") => result["text"].as_str().unwrap_or_default(),
                Some("expired") => {
                    "Demande expirée ou accès révoqué. Aucun envoi automatique. Vérifie le message avant de le renvoyer."
                }
                Some("uncertain") => serde_json::from_value::<crate::chat_status::ChatTimeout>(
                    result["timeout"].clone(),
                ).map(|reason| reason.message()).unwrap_or(
                    "Tour interrompu sans réponse confirmée. Vérifie les actions avant de réessayer. Aucun renvoi automatique."
                ),
                Some("started") => {
                    status = "En cours";
                    "En cours…"
                }
                _ => {
                    status = "En attente";
                    "En attente de prise en charge…"
                }
            };
            // Les anciens relais ne projettent pas les métadonnées du Mac.
            let envelope = answer
                .strip_prefix("\u{1e}penelope.v1:")
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                .unwrap_or_default();
            let approval = result["approval_id"]
                .as_str()
                .or_else(|| envelope["approval_id"].as_str())
                .filter(|id| approvals::valid(id) && via == "Mac")
                .map(str::to_owned);
            let key = t["id"].as_str().unwrap_or_default();
            let index = d.posts.iter().position(|p| p.key == key);
            if index.is_some_and(|j| d.posts[j].widget.is_some() || d.posts[j].flow.is_some()) {
                continue;
            }
            {
                let mut flow = None;
                let mut widget = None;
                let mut answer = if approval.is_some() {
                    "Approbation requise"
                } else {
                    answer
                }
                .to_owned();
                let raw = answer.trim();
                let parsed = serde_json::from_str::<Value>(
                    raw.strip_prefix("```json")
                        .and_then(|v| v.strip_suffix("```"))
                        .unwrap_or(raw),
                )
                .unwrap_or_default();
                let artifact = if result["artifact"].is_object() {
                    &result["artifact"]
                } else {
                    &parsed
                };
                if let Some(view) = widgets::presentation(&result["view"]) {
                    widget = Some(view);
                } else if let Some((text, view)) = widgets::display::embedded(&answer, |key| {
                    self.link.library["published"]
                        .as_array()?
                        .iter()
                        .find(|item| item["key"] == key)
                        .map(|item| &item["spec"])
                }) && let Some(card) = widgets::presentation(&view)
                {
                    answer = text;
                    widget = Some(card);
                } else if matches!(artifact["kind"].as_str(), Some("workflow" | "widget")) {
                    match artifacts::decode(artifact, i) {
                        Some(artifacts::Draft::History(text)) => {
                            flow = Some(self.titles.len());
                            self.titles.push(Title {
                                name: text.lines().next().unwrap_or_default().into(),
                            });
                            answer = text;
                        }
                        Some(artifacts::Draft::Widget(w)) => {
                            widget = Some(w);
                            answer = "Visualisation".into();
                        }
                        None => {
                            answer =
                                "Proposition invalide. Demande à Pénélope de corriger le format."
                                    .into()
                        }
                    }
                }
                let post = Post {
                    delivery: crate::chat_status::Delivery::from_state(result["state"].as_str()),
                    expired: result["state"] == "expired",
                    active: result["state"] == "started",
                    metrics: if result["state"] == "answered" {
                        serde_json::from_value(result["metrics"].clone()).ok()
                    } else {
                        None
                    },
                    key: key.into(),
                    via,
                    question,
                    answer,
                    flow,
                    widget,
                    approval,
                };
                if let Some(j) = index {
                    d.posts[j] = post
                } else {
                    d.posts.push(post)
                }
            }
        }
        self.link.chat_busy = matches!(v["queue"].as_str(), Some("started" | "pending"));
        self.link.status = if self.link.queue.is_empty() {
            match v["queue"].as_str() {
                Some("started") => "En cours",
                Some("pending") => "En attente",
                _ => status,
            }
        } else {
            "Envoi…"
        }
        .into();
        let origin = if source.is_empty() {
            String::new()
        } else {
            format!(" · dernière réponse : {source}")
        };
        self.link.detail = format!(
            "{} · journal nº {seq}{origin} · {} à envoyer",
            host(self),
            self.link.queue.len()
        );
    }
}
impl Workspace {
    pub fn runtime(&self, key: &str) -> Value {
        self.link
            .notes
            .iter()
            .find(|v| v["session"] == "ui-runtime-v1" && v["name"] == key)
            .and_then(|v| serde_json::from_str(v["value"].as_str()?).ok())
            .unwrap_or_default()
    }
}

fn engine(state: Option<&str>, status: &str) -> &'static str {
    match state {
        Some("mac") => "Mac actif",
        Some("vps") => "VPS · OpenRouter",
        Some("catchup") => "Mac en reprise",
        Some("offline") => "Moteurs hors ligne",
        _ if status == "À associer" => "À associer",
        _ if status == "Hors ligne" => "Hors ligne",
        _ => "Connexion…",
    }
}
pub fn host(s: &State) -> &'static str {
    engine(s.link.presence["state"].as_str(), &s.link.status)
}

#[test]
fn engine_follows_presence_only() {
    for (state, expected) in [
        ("mac", "Mac actif"),
        ("vps", "VPS · OpenRouter"),
        ("catchup", "Mac en reprise"),
        ("mac", "Mac actif"),
        ("offline", "Moteurs hors ligne"),
    ] {
        assert_eq!(engine(Some(state), "À jour"), expected);
    }
    assert_eq!(engine(None, "À associer"), "À associer");
    assert_eq!(engine(None, "Hors ligne"), "Hors ligne");
    assert_eq!(engine(None, ""), "Connexion…");
}

/// Cadence de lecture du journal et priorité des écritures en attente.
#[derive(Default)]
pub struct Poller {
    wait: u8,
}
impl Poller {
    pub fn next(&mut self, link: &Link) -> Option<(Value, bool)> {
        let action = link.queue.first();
        if self.wait > 0
            && (action.is_none() || matches!(link.status.as_str(), "Hors ligne" | "À associer"))
        {
            self.wait -= 1;
            return None;
        }
        Some((
            action.cloned().unwrap_or_else(|| {
                if link.routing && link.seq > 0 {
                    json!({"op":"poll","since":link.seq})
                } else {
                    json!({"op":"poll"})
                }
            }),
            action.is_some(),
        ))
    }
    pub fn observed(&mut self, link: &Link) {
        self.wait = match link.status.as_str() {
            "En cours" | "En attente" => 3,
            "Hors ligne" => 10,
            _ => 8,
        };
    }
}
impl Link {
    pub fn changed(&self, v: &Value, sent: bool) -> bool {
        sent || v["presence"] != self.presence
            || v["widgets"] != self.library
            || (v["routing"] == 1 && !self.routing)
            || v["seq"].as_u64() != Some(self.seq)
            || matches!(self.status.as_str(), "" | "Hors ligne" | "À associer")
    }
    pub fn fallback_ready(&self) -> bool {
        self.routing && !self.presence.is_null()
    }
}

#[test]
fn an_interrupted_turn_keeps_its_reason_and_draft_without_a_retry() {
    for (reason, phrase) in [
        ("first_progress", "délai initial"),
        ("idle", "sans progression"),
        ("limit", "trente minutes"),
        ("inconnu", "sans réponse confirmée"),
    ] {
        let mut w = Workspace::new();
        w.threads[0].draft = "brouillon".into();
        w.receive(
            json!({"seq":1,"turns":[{"id":"one","session":"ui-main",
            "question":"calcul","result":{"host":"mac","state":"uncertain","timeout":reason,
            "text":"fragment"}}]}),
            false,
        );
        let reopened: Workspace = serde_json::from_slice(&serde_json::to_vec(&w).unwrap()).unwrap();
        let thread = &reopened.threads[0];
        let post = &thread.posts[0];
        assert_eq!(post.delivery, crate::chat_status::Delivery::Uncertain);
        assert!(post.answer.contains(phrase));
        assert!(!post.answer.contains("fragment"));
        assert_eq!(thread.draft, "brouillon");
        assert!(reopened.link.queue.is_empty());
    }
}
