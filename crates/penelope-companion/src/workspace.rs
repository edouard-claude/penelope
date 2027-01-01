use super::*;
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Thread {
    pub session: String,
    pub name: String,
    pub draft: String,
    pub posts: Vec<Post>,
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Post {
    #[serde(default)]
    pub delivery: crate::chat_status::Delivery,
    #[serde(default)]
    pub expired: bool,
    #[serde(skip)]
    pub active: bool,
    #[serde(default)]
    pub metrics: Option<metrics::Metrics>,
    pub key: String,
    pub via: String,
    pub question: String,
    pub answer: String,
    pub flow: Option<usize>,
    pub widget: Option<Widget>,
    #[serde(default)]
    pub approval: Option<String>,
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Note {
    pub name: String,
    pub body: String,
    pub versions: Vec<String>,
    pub enabled: bool,
}
/// Vue volontairement partielle. Aucun nœud, paramètre ou bouton n'est restauré.
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
pub struct Archive {
    pub name: String,
    pub state: String,
    pub flow: Option<Title>,
}
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
pub struct Title {
    pub name: String,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Workspace {
    pub link: live::Link,
    pub error: String,
    #[serde(default, alias = "runs")]
    pub history: Vec<Archive>,
    #[serde(default, alias = "flows")]
    pub titles: Vec<Title>,
    pub threads: Vec<Thread>,
    pub ti: usize,
    pub tabs: Vec<usize>,
    pub notes: Vec<Note>,
    pub ni: usize,
}
impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}
impl Workspace {
    pub fn new() -> Self {
        let threads = vec![Thread {
            session: "ui-main".into(),
            name: "Conversation".into(),
            draft: String::new(),
            posts: vec![],
        }];
        let notes = vec![Note {
            name: "Nouvelle note".into(),
            body: String::new(),
            versions: vec![],
            enabled: true,
        }];
        Self {
            link: live::Link::default(),
            error: String::new(),
            history: vec![],
            titles: vec![],
            threads,
            ti: 0,
            tabs: vec![0],
            notes,
            ni: 0,
        }
    }
    pub fn has_thread_notes(&self) -> bool {
        self.link
            .notes
            .iter()
            .any(|n| n["session"] == self.threads[self.ti].session && n["value"].is_string())
    }
}
impl Workspace {
    pub fn rename(&mut self, session: &str, title: &str) -> bool {
        let Some(t) = self.threads.iter_mut().find(|t| t.session == session) else {
            return false;
        };
        let title = title.trim();
        if !actions::valid_title(title) {
            self.error = actions::TITLE_HINT.into();
            return false;
        }
        t.name = title.into();
        self.link.titles.insert(session.into(), title.into());

        if self.link.routing {
            // Métadonnée du compagnon, jamais une consigne de chat ni un ordre au Mac.
            self.link.queue.push(serde_json::json!({"op":"note","id":live::id(),"session":"ui-titles-v1","name":session,"value":title}));
            self.link.status = "Envoi…".into();
        }
        true
    }
    fn idle(&self, i: usize) -> bool {
        let d = &self.threads[i];
        d.posts.is_empty()
            && d.draft.trim().is_empty()
            && ["Nouveau fil", "Conversation", ""].contains(&d.name.as_str())
            && !self.link.models.contains_key(&d.session)
            && !self
                .link
                .notes
                .iter()
                .chain(&self.link.queue)
                .any(|e| e["session"] == d.session)
    }
    pub fn fresh(&mut self) -> usize {
        if let Some(i) = std::iter::once(self.ti)
            .chain((0..self.threads.len()).rev())
            .find(|&i| self.idle(i))
        {
            return i;
        }
        self.threads.push(Thread {
            session: live::id(),
            name: "Nouveau fil".into(),
            draft: String::new(),
            posts: vec![],
        });
        self.threads.len() - 1
    }
    pub fn pending_send(&self, i: usize) -> bool {
        self.link
            .queue
            .iter()
            .any(|v| v["session"] == self.threads[i].session)
    }
    pub fn remove_thread(&mut self, i: usize) -> bool {
        if i >= self.threads.len() || self.pending_send(i) {
            return false;
        }
        let d = self.threads.remove(i);
        self.link.titles.remove(&d.session);
        if !d.posts.is_empty() || d.session == "ui-main" {
            self.link.removed.insert(d.session);
        }

        let remap = |j: usize| {
            if j == i {
                None
            } else {
                Some(j - usize::from(j > i))
            }
        };
        self.tabs = self.tabs.iter().copied().filter_map(remap).collect();

        if self.threads.is_empty() {
            self.threads.push(Thread {
                session: live::id(),
                name: "Nouveau fil".into(),
                draft: String::new(),
                posts: vec![],
            });
        }
        self.ti = remap(self.ti).unwrap_or_else(|| self.threads.len() - 1);
        if !self.tabs.contains(&self.ti) {
            self.tabs.push(self.ti)
        }
        true
    }

    pub fn cleanup_empty(&mut self) {
        let mut keep = if self.idle(self.ti) {
            Some(self.ti)
        } else {
            None
        };
        for i in (0..self.threads.len()).rev() {
            if self.idle(i) {
                if keep.is_none() {
                    keep = Some(i)
                } else if keep != Some(i) && self.threads[i].session != "ui-main" {
                    self.remove_thread(i);
                }
            }
        }
    }
}

impl Workspace {
    pub fn create_note(&mut self) {
        self.notes.push(Note {
            name: "Nouvelle note".into(),
            body: String::new(),
            versions: vec![],
            enabled: true,
        });
        self.ni = self.notes.len() - 1;
    }
    pub fn save_note(&mut self, index: usize, body: String) {
        let n = &mut self.notes[index];
        n.body = body;
        if n.versions.last() != Some(&n.body) {
            n.versions.push(n.body.clone())
        }
        self.share_note(index);
    }
}
impl Workspace {
    pub fn restore(&mut self) {
        for t in &mut self.threads {
            t.posts.retain(|p| p.via != "Exemple");
        }
        self.cleanup_empty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_cache_is_read_only() {
        let mut v = serde_json::to_value(Workspace::new()).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("history");
        obj.remove("titles");
        v["runs"] = serde_json::json!([{"state":"Waiting","flow":{"name":"Revue","nodes":[{"prompt":"ordre"}]}}]);
        v["flows"] = serde_json::json!([{"name":"Définition","nodes":[{}]}]);
        let mut w: Workspace = serde_json::from_value(v).unwrap();
        w.restore();
        assert_eq!(w.history[0].flow.as_ref().unwrap().name, "Revue");
        assert_eq!(w.titles[0].name, "Définition");
        assert!(w.link.queue.is_empty());
        assert!(!serde_json::to_string(&w).unwrap().contains("nodes"));
    }
    #[test]
    fn offline_replay_retains_identity_and_only_acknowledges_once() {
        let mut w = Workspace::new();
        w.enqueue("Question".into());
        let mut p = live::Poller::default();
        let (op, sent) = p.next(&w.link).unwrap();
        assert!(sent);
        w.receive(serde_json::Value::Null, true);
        let mut restored: Workspace =
            serde_json::from_value(serde_json::to_value(&w).unwrap()).unwrap();
        restored.restore();
        assert_eq!(p.next(&restored.link).unwrap().0, op);
        restored.receive(serde_json::json!({"seq":2}), true);
        assert!(restored.link.queue.is_empty());
    }
}
