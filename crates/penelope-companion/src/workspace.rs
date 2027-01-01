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
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Rule {
    pub name: String,
    pub when: String,
    pub time: String,
    pub flow: usize,
    pub on: bool,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Workspace {
    pub link: live::Link,
    pub error: String,
    pub flows: Vec<Flow>,
    pub fi: usize,
    pub runs: Vec<Run>,
    pub ri: usize,
    pub node: usize,
    pub pending: Option<(usize, usize)>,
    pub undo: Vec<Flow>,
    pub redo: Vec<Flow>,
    pub threads: Vec<Thread>,
    pub ti: usize,
    pub tabs: Vec<usize>,
    pub notes: Vec<Note>,
    pub ni: usize,
    pub rules: Vec<Rule>,
    pub ai: usize,
}
impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}
impl Workspace {
    pub fn new() -> Self {
        let flows = MODELS
            .iter()
            .enumerate()
            .map(|(i, (slug, title, steps))| Flow::new(title, slug, steps, i == 2 || i == 4))
            .collect::<Vec<_>>();
        let runs = vec![];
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
        let rules = vec![];
        Self {
            link: live::Link::default(),
            error: String::new(),
            flows,
            fi: 0,
            runs,
            ri: 0,
            node: 1,
            pending: None,
            undo: vec![],
            redo: vec![],
            threads,
            ti: 0,
            tabs: vec![0],
            notes,
            ni: 0,
            rules,
            ai: 0,
        }
    }
    pub fn has_thread_notes(&self) -> bool {
        self.link
            .notes
            .iter()
            .any(|n| n["session"] == self.threads[self.ti].session && n["value"].is_string())
    }
    pub fn editable(&mut self, i: usize) -> usize {
        if i < MODELS.len() {
            let mut f = self.flows[i].clone();
            f.slug.push_str(&format!("-{}", self.flows.len()));
            f.name.push_str(" · copie");
            self.flows.push(f);
            self.flows.len() - 1
        } else {
            i
        }
    }
    pub fn snapshot(&mut self) {
        if self.undo.len() >= 60 {
            self.undo.remove(0);
        }
        self.undo.push(self.flows[self.fi].clone());
        self.redo.clear()
    }
    pub fn flow_mut(&mut self) -> &mut Flow {
        &mut self.flows[self.fi]
    }
    pub fn selected(&mut self) -> &mut Node {
        let id = self.node;
        self.flow_mut().edit(id)
    }
    pub fn select(&mut self, id: usize) {
        if let Some((src, k)) = self.pending.take() {
            self.connect(src, k, id);
        } else {
            self.node = id
        }
    }
    pub fn message(q: String, force: bool) -> String {
        if force {
            format!("Crée un brouillon de workflow modifiable pour cette demande : {q}")
        } else {
            q
        }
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
        self.link.receipts.remove(&d.session);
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
        for f in self
            .flows
            .iter_mut()
            .chain(&mut self.undo)
            .chain(&mut self.redo)
            .chain(self.runs.iter_mut().map(|r| &mut r.flow))
        {
            f.thread = f.thread.and_then(remap);
        }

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

pub fn history(x: &mut Workspace, reverse: bool) {
    let previous = if reverse { x.redo.pop() } else { x.undo.pop() };
    if let Some(f) = previous {
        let old = std::mem::replace(x.flow_mut(), f);
        if reverse {
            x.undo.push(old)
        } else {
            x.redo.push(old)
        }
        x.node = x.flows[x.fi].entry;
        x.pending = None;
    }
}
impl Workspace {
    pub fn assign_rule(&mut self, index: usize, raw: &str) {
        if let Ok(flow) = raw.parse::<usize>()
            && flow < self.flows.len()
            && let Some(rule) = self.rules.get_mut(index)
        {
            rule.flow = flow
        }
    }
    pub fn plan(&mut self, f: usize) {
        self.rules.push(Rule {
            name: self.flows[f].name.clone(),
            flow: f,
            when: "En semaine".into(),
            time: "09:00".into(),
            on: false,
        });
        self.ai = self.rules.len() - 1;
    }
    pub fn create_flow(&mut self) -> usize {
        let i = self.flows.len();
        self.flows.push(Flow::new(
            "Nouveau workflow",
            &format!("workflow-{}", i + 1),
            &["Première étape"],
            false,
        ));
        i
    }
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
    pub fn restore(&mut self) -> bool {
        let missing = self.ri >= self.runs.iter().filter(|r| !r.id.is_empty()).count();
        self.runs.retain(|r| !r.id.is_empty());
        if self.ri >= self.runs.len() {
            self.ri = 0;
        }
        for t in &mut self.threads {
            t.posts
                .retain(|p| p.via != "Exemple" && !(p.via == "Atelier local" && p.flow.is_some()));
        }
        self.cleanup_empty();
        missing
    }
    pub fn activities(&self) -> Vec<serde_json::Value> {
        self
            .runs
            .iter()
            .enumerate()
            .map(|(id, r)| {
                serde_json::json!({
                    "id":id,"status":r.state,"count":r.history.len(),"total":r.flow.nodes.len().saturating_sub(1)
                })
            })
            .collect::<Vec<_>>()
    }
    pub fn set_entry(&mut self, id: usize) {
        if id != 0 && self.flows[self.fi].nodes.iter().any(|n| n.id == id) {
            self.snapshot();
            self.flow_mut().entry = id;
        }
    }
    pub fn connect(&mut self, src: usize, k: usize, dest: usize) {
        let f = &self.flows[self.fi];
        if f.nodes.iter().any(|n| n.id == dest)
            && f.nodes.iter().any(|n| n.id == src && k < n.edges.len())
        {
            self.snapshot();
            self.flow_mut().edit(src).edges[k] = dest;
            self.node = src;
        }
    }
    pub fn change_destination(&mut self, k: usize, value: &str) {
        if let Ok(id) = value.parse() {
            self.connect(self.node, k, id)
        }
    }
    pub fn delete_node(&mut self, id: usize) {
        self.snapshot();
        if self.flow_mut().remove(id) {
            self.node = self.flow_mut().entry
        } else {
            self.error = "Impossible de retirer cette étape".into()
        }
    }
    pub fn add_node(&mut self, kind: usize) {
        self.snapshot();
        let id = self.node;
        self.node = self.flow_mut().insert(id, 0, kind);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editing_and_replay() {
        let mut w = Workspace::new();
        w.fi = w.create_flow();
        w.node = w.flows[w.fi].entry;
        w.add_node(0);
        let id = w.node;
        w.change_destination(0, "999");
        assert_eq!(w.undo.len(), 1);
        w.change_destination(0, "1");
        assert_eq!(w.flows[w.fi].node(id).edges, [1]);
        history(&mut w, false);
        assert_eq!(w.flows[w.fi].node(id).edges, [0]);
        history(&mut w, true);
        assert_eq!(w.flows[w.fi].node(id).edges, [1]);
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
