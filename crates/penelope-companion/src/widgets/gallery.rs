//! Projection du catalogue et préparation des commandes du studio.
//! Le journal reste l’unique autorité sur les versions publiées.
use super::{rows, text};
use crate::live::{Link, id};
use serde_json::{Value, json};

pub const BRIEF_LIMIT: usize = 1000;
pub fn valid_brief(brief: &str) -> bool {
    let brief = brief.trim();
    !brief.is_empty() && brief.chars().count() <= BRIEF_LIMIT
}

#[derive(Clone, Copy, PartialEq)]
pub enum Stage {
    Pending,
    Started,
    Ready,
    Failed,
}

#[derive(Clone, PartialEq)]
pub struct Revision {
    pub id: String,
    pub number: u64,
    pub name: String,
    pub brief: String,
}
#[derive(Clone, PartialEq)]
pub struct Entry {
    pub number: u64,
    pub history: Vec<Revision>,
    pub id: String,
    pub name: String,
    pub usage: String,
    pub brief: String,
    pub kind: String,
    pub published: bool,
    pub stage: Stage,
    pub preview: Value,
}
impl Entry {
    fn from_item(v: &Value) -> Self {
        let spec = &v["spec"];
        let brief = text(&v["brief"]);
        Self {
            number: v["number"].as_u64().unwrap_or_default(),
            history: rows(&v["history"])
                .iter()
                .filter_map(|r| {
                    Some(Revision {
                        id: r["id"].as_str()?.to_owned(),
                        number: r["number"].as_u64()?,
                        name: text(&r["name"]),
                        brief: text(&r["brief"]),
                    })
                })
                .collect(),
            id: text(&v["id"]),
            name: spec["name"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| brief.chars().take(66).collect()),
            usage: text(&spec["usage"]),
            kind: text(&spec["blocks"][0]["kind"]),
            preview: spec["preview"].clone(),
            brief,
            published: v["key"].is_string(),
            stage: match v["state"].as_str() {
                Some("ready") => Stage::Ready,
                Some("started") => Stage::Started,
                Some("failed") => Stage::Failed,
                _ => Stage::Pending,
            },
        }
    }
    pub fn ready(&self) -> bool {
        self.stage == Stage::Ready
    }
    pub fn failed(&self) -> bool {
        self.stage == Stage::Failed
    }
    pub fn publishable(&self) -> bool {
        self.ready() && !self.published
    }
    pub fn removable(&self) -> bool {
        self.ready() || self.failed()
    }
}
pub enum Collection {
    Published,
    Drafts,
}
impl Link {
    pub fn gallery_ready(&self) -> bool {
        self.library["version"] == 1
    }
    pub fn gallery_items(&self, collection: Collection) -> impl Iterator<Item = Entry> {
        let key = match collection {
            Collection::Published => "published",
            Collection::Drafts => "drafts",
        };
        rows(&self.library[key]).iter().map(Entry::from_item)
    }
    pub fn gallery_entry(&self, key: &str) -> Option<Entry> {
        rows(&self.library["published"])
            .iter()
            .chain(rows(&self.library["drafts"]))
            .find(|v| !key.is_empty() && (v["id"] == key || v["key"] == key))
            .map(Entry::from_item)
    }
    pub fn designing(&self, id: &str) -> bool {
        self.queue.iter().any(|q| q["id"] == id)
    }
    pub fn changing(&self, revision: &str) -> bool {
        self.queue.iter().any(|q| q["revision"] == revision)
    }
    pub fn design_widget(&mut self, brief: &str, base: Option<&str>) -> Option<String> {
        if !self.gallery_ready()
            || !valid_brief(brief)
            || base.is_some_and(|rev| {
                self.changing(rev)
                    || !self
                        .gallery_entry(rev)
                        .is_some_and(|e| e.id == rev && e.removable())
            })
        {
            self.widget_error = "Vérifie la description ou actualise la galerie.".into();
            return None;
        }
        let id = id();
        self.queue
            .push(json!({"op":"design","id":id,"brief":brief.trim(),"base":base}));
        self.widget_error.clear();
        Some(id)
    }
    pub fn restore_widget(&mut self, revision: &str, target: &str) -> bool {
        if !self.gallery_ready()
            || self.changing(revision)
            || !self.gallery_entry(revision).is_some_and(|e| {
                e.published && e.id == revision && e.history.iter().any(|v| v.id == target)
            })
        {
            self.widget_error = "Version indisponible. Actualise puis réessaie.".into();
            return false;
        }
        self.queue
            .push(json!({"op":"restore","id":id(),"revision":revision,"target":target}));
        self.widget_error.clear();
        true
    }
    pub fn change_widget(&mut self, revision: &str, remove: bool) -> bool {
        if !self.gallery_ready()
            || self.changing(revision)
            || !self.gallery_entry(revision).is_some_and(|entry| {
                entry.id == revision
                    && if remove {
                        entry.removable()
                    } else {
                        entry.publishable()
                    }
            })
        {
            self.widget_error = "Version indisponible. Actualise puis réessaie.".into();
            return false;
        }
        self.queue
            .push(json!({"op":"publish","id":id(),"revision":revision,"remove":remove}));
        self.widget_error.clear();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_only_the_current_revision_once() {
        let mut link = Link::default();
        assert!(link.design_widget("carte", None).is_none());
        link.library =
            json!({"version":1,"published":[{"id":"ui-old","key":"ui-first","state":"ready"}]});
        assert!(!link.change_widget("ui-first", true));
        assert!(!link.change_widget("ui-old", false));
        assert!(link.design_widget("  ", None).is_none());
        assert!(
            link.design_widget(&"a".repeat(BRIEF_LIMIT + 1), None)
                .is_none()
        );
        let id = link.design_widget("  carte  ", Some("ui-old")).unwrap();
        assert!(link.designing(&id));
        assert_eq!(
            link.queue[0],
            json!({"op":"design","id":id,"brief":"carte","base":"ui-old"})
        );
        link.queue.clear();
        link.library["drafts"] = json!([{"id":id,"state":"started"}]);
        assert!(!link.change_widget(&id, false));
        link.library["drafts"][0]["state"] = json!("ready");
        assert!(link.change_widget(&id, false));
        assert!(!link.change_widget(&id, false));
        assert!(!link.change_widget(&id, true));
        assert_eq!(link.queue.len(), 1);
        assert_eq!(link.queue[0]["revision"], id);
        assert_eq!(link.queue[0]["remove"], false);
    }

    #[test]
    fn failed_draft_can_be_edited_or_removed() {
        let mut link = Link {
            library: json!({"version":1,"drafts":[{"id":"ui-test","state":"failed","brief":"Résumé"}]}),
            ..Default::default()
        };
        assert_eq!(link.gallery_entry("ui-test").unwrap().name, "Résumé");
        assert!(!link.change_widget("ui-test", false));
        assert!(link.design_widget("Synthèse", Some("ui-test")).is_some());
        assert!(link.change_widget("ui-test", true));
    }
}
