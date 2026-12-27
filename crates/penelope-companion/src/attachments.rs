//! Dépôt par blocs. Seule la référence au fichier rejoint le journal.
use crate::Workspace;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
pub const MAX: u64 = 25_000_000;

pub const BLOCK: usize = 180_000;

const DOCUMENTS: &[&str] = &["pdf", "txt", "md", "csv", "json", "rtf", "docx"];
const MEDIA: &[&str] = &[
    "jpg", "jpeg", "heic", "heif", "png", "webp", "gif", "mov", "mp4", "m4v",
];
pub fn supported(ext: &str) -> bool {
    DOCUMENTS.contains(&ext) || MEDIA.contains(&ext)
}
pub fn file_filter(include_media: bool) -> String {
    DOCUMENTS
        .iter()
        .chain(if include_media { MEDIA } else { &[] })
        .map(|ext| format!(".{ext}"))
        .collect::<Vec<_>>()
        .join(",")
}
pub fn display(text: &str) -> &str {
    if let Some((label, key)) = text.rsplit_once(" [file:")
        && label.contains("\n\n📎 ")
        && key.ends_with(']')
        && key
            .split_once('.')
            .is_some_and(|(id, _)| uuid::Uuid::parse_str(id).is_ok())
    {
        return label;
    }
    text
}

pub const FAIL: &str = "Transfert interrompu. Pièce jointe conservée dans le brouillon.";
const BAD_FILE: &str = "Fichier vide, format non pris en charge ou taille supérieure à 25 Mo.";
pub fn filename(raw: &str, size: u64) -> Result<String, &'static str> {
    let name: String = raw
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | '[' | ']'))
        .collect();
    if !(1..=MAX).contains(&size)
        || name.len() > 255
        || !name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| supported(&ext.to_ascii_lowercase()))
    {
        return Err(BAD_FILE);
    }
    Ok(name)
}

pub struct Draft {
    thread: String,
    name: String,
    bytes: Vec<u8>,
    progress: Option<usize>,
}
pub struct Transfer {
    id: String,
    thread: String,
    question: String,
    name: String,
    ext: String,
    offset: usize,
    size: usize,
}
impl Draft {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn size(&self) -> usize {
        self.bytes.len()
    }
    pub fn progress(&self) -> Option<usize> {
        self.progress
    }
    pub fn belongs_to(&self, thread: &str) -> bool {
        self.thread == thread
    }
    pub fn attach(
        slot: &mut Option<Draft>,
        current: &str,
        thread: String,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<(), &'static str> {
        if slot.is_some() || current != thread {
            return Err("Impossible de joindre ce fichier au fil.");
        }
        let name = filename(name, bytes.len() as u64)?;
        *slot = Some(Self {
            thread,
            name,
            bytes,
            progress: None,
        });
        Ok(())
    }
    pub fn begin(
        slot: &mut Option<Draft>,
        workspace: &Workspace,
    ) -> Result<Option<Transfer>, &'static str> {
        let t = &workspace.threads[workspace.ti];
        let Some(f) = slot.as_mut().filter(|f| f.belongs_to(&t.session)) else {
            return Ok(None);
        };
        if f.progress.is_some() {
            return Err("Transfert en cours.");
        }
        let q = t.draft.trim();
        if q.starts_with('/') || q.len() > 31400 || workspace.link.presence["state"] != "mac" {
            return Err(
                "Pièce jointe · envoie un message court sans commande quand le Mac est actif.",
            );
        }
        let ext = f
            .name
            .rsplit_once('.')
            .ok_or(BAD_FILE)?
            .1
            .to_ascii_lowercase();
        f.progress = Some(0);
        Ok(Some(Transfer {
            id: uuid::Uuid::new_v4().to_string(),
            thread: t.session.clone(),
            question: t.draft.clone(),
            name: f.name.clone(),
            ext,
            offset: 0,
            size: f.size(),
        }))
    }
}
impl Transfer {
    fn end(&self) -> usize {
        self.size.min(self.offset + BLOCK)
    }
    pub fn packet(&self, slot: &Option<Draft>) -> Result<Value, &'static str> {
        let f = slot
            .as_ref()
            .filter(|f| {
                f.thread == self.thread
                    && f.name == self.name
                    && f.size() == self.size
                    && f.progress.is_some()
            })
            .ok_or(FAIL)?;
        if self.offset >= self.size {
            return Err(FAIL);
        }
        Ok(
            json!({"id":self.id,"thread":self.thread,"ext":self.ext,"offset":self.offset,"size":self.size,"data":STANDARD.encode(&f.bytes[self.offset..self.end()])}),
        )
    }
    pub fn acknowledge(
        &mut self,
        slot: &mut Option<Draft>,
        ack: &Value,
    ) -> Result<bool, &'static str> {
        let f = slot.as_mut().ok_or(FAIL)?;
        let end = self.end();
        if self.offset >= self.size || ack["next"] != end {
            return Err(FAIL);
        }
        self.offset = end;
        f.progress = Some(100 * self.offset / self.size);
        Ok(self.offset == self.size)
    }
    pub fn finish(
        self,
        slot: &mut Option<Draft>,
        w: &mut Workspace,
        result: Result<(), &'static str>,
    ) {
        if let Some(f) = slot.as_mut() {
            f.progress = None
        }
        if let Err(e) = result {
            w.error = e.into();
            return;
        }
        if self.offset != self.size || slot.is_none() {
            w.error = FAIL.into();
            return;
        }
        let t = &w.threads[w.ti];
        if t.session != self.thread || t.draft != self.question || w.link.presence["state"] != "mac"
        {
            w.error = "Le fil ou le Mac a changé. Aucun message envoyé.".into();
            return;
        }
        let q = if self.question.trim().is_empty() {
            "Analyse cette pièce jointe."
        } else {
            self.question.trim()
        };
        let before = w.link.queue.len();
        w.enqueue(format!(
            "{q}\n\n📎 {} [file:{}.{}]",
            self.name, self.id, self.ext
        ));
        if w.link.queue.len() > before {
            *slot = None;
            w.threads[w.ti].draft.clear();
            w.error.clear();
        } else {
            w.threads[w.ti].draft = self.question
        }
    }
}

#[test]
fn upload_only_sends_after_exact_ack_and_same_context() {
    let mut w = Workspace::new();
    let mut f = None;
    let key = w.threads[0].session.clone();
    Draft::attach(&mut f, &key, key.clone(), "[a].PDF", vec![0; BLOCK + 1]).unwrap();
    assert!(Draft::begin(&mut f, &w).is_err());
    w.link.presence = json!({"state":"mac"});
    w.threads[0].draft = "/title a".into();
    assert!(Draft::begin(&mut f, &w).is_err());
    for change in [true, false] {
        w.threads[0].draft = "Test".into();
        let mut tx = Draft::begin(&mut f, &w).unwrap().unwrap();
        assert_eq!(tx.packet(&f).unwrap()["ext"], "pdf");
        assert!(tx.acknowledge(&mut f, &json!({"next":1})).is_err());
        assert!(!tx.acknowledge(&mut f, &json!({"next":BLOCK})).unwrap());
        assert_eq!(tx.packet(&f).unwrap()["offset"], BLOCK);
        assert!(tx.acknowledge(&mut f, &json!({"next":BLOCK+1})).unwrap());
        if change {
            w.threads[0].draft.clear();
        }
        tx.finish(&mut f, &mut w, Ok(()));
        assert_eq!(f.is_some(), change);
        assert_eq!(w.link.queue.is_empty(), change);
    }
    assert_eq!(
        display(w.link.queue[0]["text"].as_str().unwrap()),
        "Test\n\n📎 a.PDF"
    );
    assert!(filename("a.pdf", MAX + 1).is_err());
    assert!(filename("a.sh", 1).is_err());
}
