//! Chemin d'écriture de la mémoire (§6.4, §6.10) : le vault Markdown est la vérité,
//! l'index est dérivé.
//!
//! Tout ce qui écrit dans le vault passe ici, et ici seulement : c'est la frontière de
//! sécurité de la mémoire. Un secret ou un contenu suspect n'y entre jamais.

use penelope_app::services::Services;
use penelope_kernel::time::InstantExt as _;
use penelope_memory::index::simple_entry;
use penelope_memory::{IndexedEntry, Level, Provenance};
use std::path::Path;

pub mod drift;

/// Fichier du vault qui porte un niveau.
pub fn file_for(level: Level, day: &str) -> String {
    match level {
        Level::Profil => "profil.md".into(),
        Level::Coeur => "memoire.md".into(),
        Level::Projet => "projets.md".into(),
        Level::Episodic => format!("journal/{day}.md"),
        Level::Instruction => "AGENTS.md".into(),
        Level::Revue => penelope_memory::wiki::DREAMS_FILE.into(),
        Level::Cure => "notes.md".into(),
    }
}

fn title_for(level: Level) -> &'static str {
    match level {
        Level::Profil => "# Profil du propriétaire",
        Level::Coeur => "# Mémoire de fond",
        Level::Projet => "# Projets",
        Level::Episodic => "# Journal",
        Level::Instruction => "# Instructions",
        Level::Revue => "# Revue",
        Level::Cure => "# Notes",
    }
}

/// Refuse ce qui ne doit jamais entrer en mémoire.
pub fn write_filter(text: &str) -> Result<(), String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("texte vide".into());
    }
    if t.contains('\n') {
        return Err("une entrée de mémoire tient sur une ligne".into());
    }
    if let Some(f) = penelope_observe::redact::forbidden_secret(t) {
        return Err(refusal(&f));
    }
    if penelope_observe::is_suspicious(t) {
        return Err("refusé : le texte ressemble à une consigne injectée".into());
    }
    Ok(())
}

/// Refus nommé : la nature et le fragment masqué au milieu, pour retirer ce qu'il faut
/// au lieu de tronquer au hasard (issue #132).
fn refusal(f: &penelope_observe::redact::Forbidden) -> String {
    format!(
        "refusé : le texte contient un {} (« {} »)",
        f.kind, f.fragment
    )
}

/// Une entrée, un fait (issue #145) : les dossiers de 3 000 caractères écrits d'un bloc
/// le 19/09 ont ensuite « contredit » tout ce qui les approchait, et se sont recopiés
/// entiers dans le digest du matin. La borne porte sur ce qui **entre en mémoire** ; le
/// journal et la revue s'écrivent librement, et `mem_note` (note de travail) aussi.
pub fn size_filter(level: Level, text: &str) -> Result<(), String> {
    if matches!(level, Level::Episodic | Level::Revue) {
        return Ok(());
    }
    let n = text.trim().chars().count();
    if n > penelope_memory::quality::MAX_ENTRY_CHARS {
        return Err(format!(
            "entrée trop longue ({n} caractères, maximum {}) : une entrée par fait. \
             Découper en plusieurs `mem_remember`, ou écrire la matière en note de \
             travail (`mem_note`).",
            penelope_memory::quality::MAX_ENTRY_CHARS
        ));
    }
    Ok(())
}

/// Secrets seuls, pour un fichier écrit dans le vault par `fs_write` ou `fs_edit`
/// (issue #256) : une transcription peut citer n'importe quoi, un secret jamais.
pub fn secret_filter(text: &str) -> Result<(), String> {
    match penelope_observe::redact::forbidden_secret(text) {
        Some(f) => Err(refusal(&f)),
        None => Ok(()),
    }
}

/// Comme [`write_filter`], pour un bloc de plusieurs lignes (notes de travail).
pub fn write_filter_block(text: &str) -> Result<(), String> {
    if let Some(f) = penelope_observe::redact::forbidden_secret(text) {
        return Err(refusal(&f));
    }
    if penelope_observe::is_suspicious(text) {
        return Err("refusé : le texte ressemble à une consigne injectée".into());
    }
    Ok(())
}

/// Écrit une entrée dans le vault puis l'indexe. Renvoie son uid.
pub async fn remember(
    s: &Services,
    vault: &Path,
    level: Level,
    text: &str,
    session_id: &str,
) -> Result<String, String> {
    let prov = Provenance::owner(session_id, "interactive", &s.clock.now_rfc3339());
    remember_with(s, vault, level, text, prov).await
}

/// Comme [`remember`], avec une provenance donnée (fait tiré d'un document, par exemple).
pub async fn remember_with(
    s: &Services,
    vault: &Path,
    level: Level,
    text: &str,
    prov: Provenance,
) -> Result<String, String> {
    write_filter(text)?;
    size_filter(level, text)?;
    let day = today(s);
    let rel = file_for(level, &day);
    let path = vault.join(&rel);
    // Journal : les concepts connus cités deviennent des wikilinks (issue #29).
    let linked = if level == Level::Episodic {
        crate::concepts::link_known_concepts(vault, text.trim())
    } else {
        text.trim().to_string()
    };
    let text = linked.as_str();
    let uid = penelope_kernel::ids::Ulid::new().to_string();
    let line = penelope_memory::edit::entry_line(
        text,
        &penelope_memory::vault::Annotations {
            uid: Some(uid.clone()),
            ..Default::default()
        },
    );
    let _ = path;
    update_note(vault, &rel, None, &day, |raw| {
        let mut body = if raw.trim().is_empty() {
            format!("{}\n\n", title_for(level))
        } else {
            raw.to_string()
        };
        if !body.ends_with('\n') {
            body.push('\n');
        }
        body.push_str(&line);
        body.push('\n');
        Ok(body)
    })?;

    let mut entry: IndexedEntry = simple_entry(&uid, text.trim(), level, &day);
    entry.file = rel;
    s.memory
        .upsert(&entry, &prov)
        .await
        .map_err(|e| e.to_string())?;
    Ok(uid)
}

/// Entrée d'un niveau injecté d'office (profil, cœur) que `text` contredirait : une
/// négation ou une valeur substituée sur le même sujet (issue #224). Les autres niveaux
/// ne sont pas servis d'office : deux notes qui divergent s'y datent.
pub async fn contradicted(s: &Services, level: Level, text: &str) -> Option<IndexedEntry> {
    if !matches!(level, Level::Profil | Level::Coeur) {
        return None;
    }
    s.memory
        .by_level(level)
        .await
        .ok()?
        .into_iter()
        .find(|e| penelope_memory::consolidation::contradicts(&e.text, text))
}

/// Retire une entrée du vault et de l'index.
pub async fn forget(s: &Services, vault: &Path, uid: &str) -> Result<bool, String> {
    let Some(entry) = s.memory.get(uid).await.map_err(|e| e.to_string())? else {
        return Ok(false);
    };
    if vault.join(&entry.file).exists() {
        update_note(vault, &entry.file, None, &today(s), |raw| {
            Ok(penelope_memory::edit::remove_entry(raw, uid).unwrap_or_else(|| raw.to_string()))
        })?;
    }
    s.memory.forget_uid(uid).await.map_err(|e| e.to_string())?;
    Ok(true)
}

/// Bilan d'une réindexation.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize)]
pub struct Reindexed {
    /// Entrées et passages relus du vault.
    pub entries: usize,
    /// Entrées retirées de l'index : le vault ne les porte plus (#449).
    pub retired: Vec<drift::Orphan>,
    /// Retraits retenus par la garde ([`drift::Drift::held`]) : rien n'a été retiré.
    pub held: Vec<drift::Orphan>,
}

impl Reindexed {
    /// Le bilan tel que `penelope mem reindex` le rend : les nombres, et par fichier ce
    /// qui est parti ou ce qui attend une confirmation.
    pub fn to_json(&self) -> serde_json::Value {
        use drift::by_file;
        let mut out = serde_json::json!({"entries": self.entries, "retired": self.retired.len()});
        if !self.retired.is_empty() {
            out["retired_files"] = serde_json::json!(by_file(&self.retired));
        }
        if !self.held.is_empty() {
            out["held"] = serde_json::json!({
                "entries": self.held.len(),
                "files": by_file(&self.held),
                "message": format!(
                    "{} entrée(s) de l'index n'ont plus de ligne dans le vault : trop pour les \
                     retirer sans confirmation (vault démonté, synchronisation en cours ?). \
                     Rien n'est retiré. Si ces notes ont bien été supprimées : \
                     `penelope mem reindex --prune`",
                    self.held.len()
                ),
            });
        }
        out
    }
}

/// Reconstruit l'index depuis le vault : [`reindex_report`] sans confirmation, réduit au
/// nombre d'entrées relues.
pub async fn reindex(s: &Services, vault: &Path) -> Result<usize, String> {
    reindex_report(s, vault, false).await.map(|r| r.entries)
}

/// Reconstruit l'index depuis le vault. Les uid manquants sont ajoutés aux fichiers ;
/// la provenance existante est conservée par uid. Un fichier devenu exclu perd ses
/// entrées : sans cela, `DREAMS.md` indexé par une version antérieure restait dans le
/// rappel (issue #282). Une entrée dont la ligne a disparu du vault est retirée (#449) ;
/// `prune` : même si la passe en retire plus que la garde ne le permet.
pub async fn reindex_report(s: &Services, vault: &Path, prune: bool) -> Result<Reindexed, String> {
    for rel in s.memory.files().await.map_err(|e| e.to_string())? {
        if let Some(why) = crate::vault_inventory::excluded(&rel) {
            let retired = s
                .memory
                .retire_file(&rel)
                .await
                .map_err(|e| e.to_string())?;
            tracing::info!(fichier = %rel, motif = why, retirees = retired, "fichier exclu sorti de l'index");
        }
    }
    let mut files = Vec::new();
    collect_markdown(vault, vault, &mut files);
    files.sort();
    let now = s.clock.now_rfc3339();
    let day = today(s);
    let mut n = 0;
    let mut scan = drift::Scan::default();

    for rel in files {
        let path = vault.join(&rel);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        // Documents ingérés : leurs passages gardent la provenance déclarée par la fiche
        // (non fiable sauf `/mien`) ; un tiret dans le texte n'est pas une entrée.
        if let Some(slug) = rel
            .strip_prefix(&format!("{}/", penelope_memory::ingest::SOURCES_DIR))
            .and_then(|f| f.strip_suffix(".md"))
        {
            scan.source(&rel);
            if let Some(src) = penelope_memory::ingest::parse_source(&raw) {
                n += crate::concepts::index_source(
                    s,
                    slug,
                    &src.text,
                    src.origine,
                    &format!("vault:{rel}"),
                    None,
                )
                .await?;
                crate::concepts::reindex_source_links(s, slug, &raw, src.origine)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            continue;
        }
        // Exclusions documentées (`vault_inventory`) : en attente, comptes rendus, pages
        // générées.
        if crate::vault_inventory::excluded(&rel).is_some() {
            continue;
        }
        let (entries, rewritten) = penelope_memory::vault::parse_entries(&raw);
        scan.note(&rel, rewritten.as_deref().unwrap_or(&raw));
        if let Some(body) = rewritten {
            save_note(vault, &rel, &body, &day)?;
        }
        let level = if rel == "projets.md" {
            Level::Projet
        } else {
            Level::from_path(&rel)
        };
        // Page de concept : ses entrées portent le slug du concept (graphe, issue #22).
        let concept = rel
            .strip_prefix(&format!("{}/", crate::concepts::DIR))
            .and_then(|f| f.strip_suffix(".md"))
            .filter(|f| !f.contains('/'));
        for e in entries {
            let (sensible, expire) = (e.annotations.sensible, e.annotations.expire.clone());
            let ie = match concept {
                Some(slug) => IndexedEntry::from_vault(&e, &rel, level, "entite", Some(slug), &day),
                // Pratique : la section dit ce qu'est l'entrée. Une exception ou un écart
                // indexé comme un fait serait injecté sans son `quand` (issue #58).
                None => IndexedEntry::from_vault(
                    &e,
                    &rel,
                    level,
                    practice_etype(&rel, &e.section),
                    None,
                    &day,
                ),
            };
            let prov = Provenance::owner("reindex", "maintenance", &now);
            s.memory
                .upsert(&ie, &prov)
                .await
                .map_err(|e| e.to_string())?;
            s.memory
                .set_flags(&ie.uid, sensible, expire.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            n += 1;
        }
    }
    let mut report = Reindexed {
        entries: n,
        ..Default::default()
    };
    let drift = drift::drift(s, vault, &scan).await?;
    if drift.held() && !prune {
        tracing::warn!(
            entrees = drift.gone.len(),
            vivantes = drift.live,
            fichiers_relus = drift.read,
            "réindexation : trop d'entrées sans ligne dans le vault, rien n'est retiré \
             (`penelope mem reindex --prune` pour confirmer)"
        );
        report.held = drift.gone;
    } else if !drift.gone.is_empty() {
        let uids: Vec<String> = drift.gone.iter().map(|o| o.uid.clone()).collect();
        s.memory
            .retire_all(&uids)
            .await
            .map_err(|e| e.to_string())?;
        tracing::info!(
            retirees = uids.len(),
            "entrées que le vault ne porte plus sorties de l'index"
        );
        report.retired = drift.gone;
    }
    Ok(report)
}

/// Type d'une entrée de pratique d'après sa section (issue #58).
fn practice_etype(rel: &str, section: &str) -> &'static str {
    if !rel.starts_with("pratiques/") {
        return "fait";
    }
    if section.starts_with("Exceptions") {
        "exception"
    } else if section.starts_with("Écarts") {
        "ecart"
    } else {
        "fait"
    }
}

fn collect_markdown(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "archive" {
            continue;
        }
        if p.is_dir() {
            collect_markdown(root, &p, out);
        } else if name.ends_with(".md")
            && let Ok(rel) = p.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// Écrit une note du vault : propriétés YAML posées selon son dossier (`type`,
/// `created`, `updated`, `date` pour le journal), écriture atomique. Renvoie le contenu
/// écrit (issue #29).
pub fn save_note(vault: &Path, rel: &str, content: &str, day: &str) -> Result<String, String> {
    // Jamais par-dessus ce qu'on n'a pas pu lire (#448).
    read_note(vault, rel)?;
    if rel.contains("..") || rel.starts_with('/') {
        return Err(format!("chemin refusé : {rel}"));
    }
    let path = vault.join(rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let body = match penelope_memory::wiki::note_type(rel) {
        Some(kind) if rel.ends_with(".md") => {
            let date = rel
                .strip_prefix("journal/")
                .and_then(|f| f.strip_suffix(".md"))
                .unwrap_or_default();
            let extra: &[(&str, &str)] = if kind == "journal" && !date.is_empty() {
                &[("date", date)]
            } else {
                &[]
            };
            penelope_memory::wiki::touch(content, kind, day, true, extra)
        }
        _ => content.to_string(),
    };
    penelope_kernel::config::atomic_write(&path, body.as_bytes()).map_err(|e| e.to_string())?;
    Ok(body)
}

/// Lit une note avant de la réécrire. Absente, elle est vide : c'est l'écriture qui la
/// crée. Illisible (octet hors UTF-8 après une synchronisation, droits, verrou), c'est
/// une erreur : prise pour vide, elle était réécrite en entier avec la seule modification
/// demandée, et la pré-image gardée pour l'annulation était vide elle aussi (#448).
pub fn read_note(vault: &Path, rel: &str) -> Result<String, String> {
    match std::fs::read_to_string(vault.join(rel)) {
        Ok(raw) => Ok(raw),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!(
            "note illisible : `{rel}` ({}). Rien n'est écrit, le fichier reste tel quel : \
             à réparer à la main",
            unreadable_cause(&e)
        )),
    }
}

/// Pourquoi une note ne se lit pas, en clair.
pub fn unreadable_cause(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::InvalidData => "son contenu n'est pas de l'UTF-8".into(),
        std::io::ErrorKind::PermissionDenied => "lecture refusée par le système".into(),
        _ => e.to_string(),
    }
}

/// Opération reportée : quelqu'un a modifié l'entrée visée pendant l'écriture.
pub const CONFLICT: &str =
    "conflit : entrée modifiée ailleurs (éditeur, SSH) pendant l'écriture, opération reportée";

/// Relit, transforme et écrit une note sans écraser une édition concurrente.
pub fn update_note(
    vault: &Path,
    rel: &str,
    uid: Option<&str>,
    day: &str,
    f: impl Fn(&str) -> Result<String, String>,
) -> Result<Option<(String, String)>, String> {
    let read = read_note(vault, rel)?;
    update_note_from(vault, rel, &read, uid, day, f)
}

/// Comme [`update_note`], à partir d'un contenu lu plus tôt. Juste avant d'écrire, le
/// fichier est relu : s'il a changé (une note éditée à la main), l'opération est
/// réappliquée sur la version fraîche, ligne à ligne ; si la ligne qu'elle vise a
/// elle-même changé, elle est reportée plutôt que d'écraser la saisie. Renvoie
/// `(avant, après)` quand le fichier a été écrit.
pub fn update_note_from(
    vault: &Path,
    rel: &str,
    read: &str,
    uid: Option<&str>,
    day: &str,
    f: impl Fn(&str) -> Result<String, String>,
) -> Result<Option<(String, String)>, String> {
    let mut base = read.to_string();
    for _ in 0..3 {
        let current = read_note(vault, rel)?;
        if current != base {
            if let Some(uid) = uid {
                let was = penelope_memory::edit::line_of(&base, uid);
                if was.is_some() && was != penelope_memory::edit::line_of(&current, uid) {
                    return Err(CONFLICT.into());
                }
            }
            base = current;
        }
        let after = f(&base)?;
        if after == base {
            return Ok(None);
        }
        // Dernier contrôle au plus près de l'écriture.
        if read_note(vault, rel)? != base {
            continue;
        }
        let written = save_note(vault, rel, &after, day)?;
        return Ok(Some((base, written)));
    }
    Err(CONFLICT.into())
}

/// Ce qu'une migration du vault a changé.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize)]
pub struct Migration {
    pub block_ids: usize,
    pub concept_pages: usize,
    pub renamed: Vec<(String, String)>,
    pub attachments: Vec<String>,
    pub properties: usize,
}

/// Met un vault écrit par une version antérieure au format du wiki (issue #29) :
/// identifiants de bloc, `aliases` en liste, noms d'accueil et d'audit uniques (wikilinks
/// réécrits), originaux déplacés dans `attachments/` et embarqués, propriétés posées.
/// Idempotente ; aucun uid n'est créé ni changé, la provenance suit donc.
pub async fn migrate_wiki(s: &Services, vault: &Path) -> Result<Migration, String> {
    use penelope_memory::wiki;
    let day = today(s);
    let mut m = Migration::default();
    if !vault.exists() {
        return Ok(m);
    }

    // Noms uniques : `accueil/AAAA-MM-JJ*.md` et `audits/AAAA-MM-JJ.md` croisaient le journal.
    for (dir, prefix) in [("accueil", "accueil-"), ("audits", "audit-")] {
        let Ok(entries) = std::fs::read_dir(vault.join(dir)) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".md") && n.chars().next().is_some_and(|c| c.is_ascii_digit()))
            .collect();
        names.sort();
        for name in names {
            let (from, to) = (format!("{dir}/{name}"), format!("{dir}/{prefix}{name}"));
            if vault.join(&to).exists() {
                continue;
            }
            wiki::rename_note(vault, &from, &to).map_err(|e| e.to_string())?;
            m.renamed.push((from, to));
        }
    }
    let current = s
        .store
        .read(|c| {
            let mut st = c.prepare("SELECT v FROM kv WHERE k = 'onboard.current'")?;
            let mut rows = st.query([])?;
            Ok(match rows.next()? {
                Some(r) => Some(r.get::<_, String>(0)?),
                None => None,
            })
        })
        .await
        .map_err(|e| e.to_string())?;
    if let Some(cur) = current
        && let Some((_, to)) = m.renamed.iter().find(|(from, _)| *from == cur)
    {
        let to = to.clone();
        s.store
            .write(move |tx| {
                tx.execute("UPDATE kv SET v = ?1 WHERE k = 'onboard.current'", [&to])?;
                Ok(())
            })
            .await
            .map_err(|e| e.to_string())?;
    }

    // Originaux rangés hors du vault par les versions antérieures.
    let legacy = s.platform.dirs.data().join("media").join("documents");
    if let Ok(entries) = std::fs::read_dir(&legacy) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let stem = name.split('.').next().unwrap_or_default().to_string();
            let source = format!("{}/{stem}.md", penelope_memory::ingest::SOURCES_DIR);
            let Ok(bytes) = std::fs::read(e.path()) else {
                continue;
            };
            let file = penelope_app::media::save_document_original(vault, &stem, &name, &bytes)?;
            if vault.join(&source).exists() {
                update_note(vault, &source, None, &day, |raw| {
                    Ok(embed_original(raw, &file, &day))
                })?;
            }
            let _ = std::fs::remove_file(e.path());
            m.attachments.push(file);
        }
    }

    m.concept_pages = crate::concepts::migrate_pages(vault, &day)?;

    for rel in wiki::vault_files(vault) {
        if !rel.ends_with(".md") {
            continue;
        }
        let path = vault.join(&rel);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut changed = 0;
        let lines: Vec<String> = raw
            .split('\n')
            .map(|l| match penelope_memory::vault::migrate_legacy_line(l) {
                Some(new) => {
                    changed += 1;
                    new
                }
                None => l.to_string(),
            })
            .collect();
        let mut body = lines.join("\n");
        m.block_ids += changed;
        // Propriétés manquantes, datées du fichier plutôt que du jour de la migration.
        if let Some(kind) = wiki::note_type(&rel) {
            let modified = std::fs::metadata(&path)
                .and_then(|md| md.modified())
                .ok()
                .map(|t| {
                    penelope_kernel::time::Timestamp::try_from(t)
                        .unwrap_or_default()
                        .strftime("%Y-%m-%d")
                        .to_string()
                })
                .unwrap_or_else(|| day.clone());
            let date = rel
                .strip_prefix("journal/")
                .and_then(|f| f.strip_suffix(".md"))
                .unwrap_or_default()
                .to_string();
            let extra: Vec<(&str, &str)> = if kind == "journal" && !date.is_empty() {
                vec![("date", date.as_str())]
            } else {
                Vec::new()
            };
            let touched = wiki::touch(&body, kind, &modified, false, &extra);
            if touched != body {
                m.properties += 1;
                body = touched;
            }
        }
        if body != raw {
            penelope_kernel::config::atomic_write(&path, body.as_bytes())
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(m)
}

/// Fiche source : propriété `source` et section `## Original` qui embarque le fichier.
fn embed_original(raw: &str, file: &str, day: &str) -> String {
    use penelope_memory::ingest::{CONTENT_HEADER, ORIGINAL_HEADER};
    let link = format!("[[{file}]]");
    let mut out = penelope_memory::wiki::touch(raw, "source", day, false, &[("source", &link)]);
    if !out.contains(ORIGINAL_HEADER) {
        let section = format!("{ORIGINAL_HEADER}\n\n!{link}\n\n");
        out = match out.find(CONTENT_HEADER) {
            Some(i) => format!("{}{section}{}", &out[..i], &out[i..]),
            None => format!("{out}\n{section}"),
        };
    }
    out
}

/// Ajoute une opération à `log.md` (issue #29).
pub fn log(
    vault: &Path,
    day: &str,
    op: &str,
    title: &str,
    details: &[String],
) -> Result<(), String> {
    let rel = penelope_memory::wiki::LOG_FILE;
    update_note(vault, rel, None, day, |raw| {
        Ok(penelope_memory::wiki::append_log(
            raw, day, op, title, details,
        ))
    })
    .map(|_| ())
}

/// Date du jour dans le fuseau du propriétaire.
pub fn day(s: &Services) -> String {
    today(s)
}

fn today(s: &Services) -> String {
    let cfg = s.config.config();
    let utc = penelope_kernel::time::millis(s.clock.now_ms()).unwrap_or_default();
    match cfg.owner.timezone.parse::<penelope_kernel::time::Tz>() {
        Ok(tz) => utc.zoned(tz).strftime("%Y-%m-%d").to_string(),
        Err(_) => utc.strftime("%Y-%m-%d").to_string(),
    }
}

#[cfg(test)]
mod tests;
