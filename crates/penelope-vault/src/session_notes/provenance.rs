//! Provenance des notes de travail (issue #543, décision 0027).
//!
//! Le fichier de notes vit dans le vault, où l'agent écrit : sa provenance est donc en
//! base, une fiche par session, ligne à ligne. Elle survit à un redémarrage, à la
//! réécriture d'une section et à la copie vers une autre session.
//!
//! ```text
//! ligne déjà connue              ─► garde sa provenance, sauf si le propriétaire la dit
//! ligne nouvelle                 ─► sources externes de la session au moment d'écrire
//! ligne du fichier sans fiche    ─► provenance inconnue : jamais élargie en « propre »
//! ```

use super::{SECTIONS, item, parse};
use crate::turn_trust::TurnTrust;
use penelope_app::services::Services;
use penelope_kernel::canonical::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const UNKNOWN: &str = "notes de provenance inconnue";

/// Fiche d'une session. `sources` ne se vide pas : la session a eu ces notes sous les
/// yeux, même si la ligne est effacée ensuite.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Record {
    sources: BTreeSet<String>,
    /// Empreinte d'une ligne et ses sources externes, vides si elle n'en a pas.
    lines: BTreeMap<String, BTreeSet<String>>,
}

impl Record {
    /// Une fiche illisible ne prouve rien : ses lignes redeviennent inconnues.
    fn parse(raw: Option<&str>) -> Record {
        match raw.map(serde_json::from_str) {
            None => Record::default(),
            Some(Ok(record)) => record,
            Some(Err(_)) => Record {
                sources: BTreeSet::from([UNKNOWN.to_string()]),
                lines: BTreeMap::new(),
            },
        }
    }
}

fn key(session: &str) -> String {
    format!("notes.provenance.{session}")
}

fn digest(line: &str) -> String {
    sha256_hex(item(line).as_bytes())
}

/// Empreintes des lignes écrites d'un fichier de notes, toutes sections confondues.
fn digests(raw: &str) -> BTreeSet<String> {
    let sections = parse(raw);
    SECTIONS
        .iter()
        .filter_map(|sec| sections.get(sec))
        .flat_map(|c| c.lines())
        .filter(|l| !item(l).is_empty())
        .map(digest)
        .collect()
}

async fn load(s: &Services, session: &str) -> anyhow::Result<Record> {
    Ok(Record::parse(s.kv_get(&key(session)).await?.as_deref()))
}

/// Lit, modifie et réécrit la fiche dans une seule transaction.
async fn change(
    s: &Services,
    session: &str,
    f: impl FnOnce(&mut Record) + Send + 'static,
) -> anyhow::Result<()> {
    let key = key(session);
    s.store
        .write(move |tx| {
            let mut record = Record::parse(penelope_store::kv_get(tx, &key)?.as_deref());
            f(&mut record);
            let raw = serde_json::to_string(&record)
                .map_err(|e| penelope_store::StoreError::other(e.to_string()))?;
            penelope_store::kv_set(tx, &key, &raw)
        })
        .await?;
    Ok(())
}

/// Note la provenance des lignes de `content`, qui vont entrer dans les notes `before`.
pub(super) async fn record(
    s: &Services,
    session: &str,
    before: Option<&str>,
    content: &str,
    trust: &TurnTrust,
) -> anyhow::Result<()> {
    let present = before.map(digests).unwrap_or_default();
    let external: BTreeSet<String> = trust.external().iter().cloned().collect();
    let written: Vec<(String, bool)> = content
        .lines()
        .filter(|l| !item(l).is_empty())
        .map(|l| (digest(l), trust.said(item(l), None).is_some()))
        .collect();
    change(s, session, move |r| {
        // Une ligne effacée est oubliée : réécrite, elle prend la provenance du moment.
        r.lines
            .retain(|l, _| present.contains(l) || written.iter().any(|(w, _)| w == l));
        for (line, said) in written {
            if said {
                r.lines.insert(line, BTreeSet::new());
            } else if !r.lines.contains_key(&line) && !present.contains(&line) {
                r.sources.extend(external.iter().cloned());
                r.lines.insert(line, external.clone());
            }
        }
    })
    .await
}

/// Recopie la fiche de `from` avec ses notes `raw`. La session d'arrivée n'a pas le
/// transcript qui témoignerait pour une ligne sans fiche : elle la dit inconnue.
pub(super) async fn inherit(s: &Services, from: &str, to: &str, raw: &str) -> anyhow::Result<()> {
    let source = load(s, from).await?;
    let present = digests(raw);
    change(s, to, move |r| {
        r.sources.extend(source.sources);
        for line in present {
            let sources = source
                .lines
                .get(&line)
                .cloned()
                .unwrap_or_else(|| BTreeSet::from([UNKNOWN.to_string()]));
            r.sources.extend(sources.iter().cloned());
            r.lines.insert(line, sources);
        }
    })
    .await
}

/// Sources externes entrées par les notes de cette session.
pub async fn exposure(s: &Services, session: &str) -> anyhow::Result<Vec<String>> {
    Ok(load(s, session).await?.sources.into_iter().collect())
}

/// Sources externes d'une ligne de notes, `None` si elle a été écrite sans aucune.
pub async fn external_sources(
    s: &Services,
    session: &str,
    line: &str,
) -> anyhow::Result<Option<String>> {
    // Une session purgée ou une fiche absente : la provenance n'est plus prouvée.
    Ok(match load(s, session).await?.lines.get(&digest(line)) {
        Some(sources) if sources.is_empty() => None,
        Some(sources) => Some(sources.iter().cloned().collect::<Vec<_>>().join(", ")),
        None => Some(UNKNOWN.to_string()),
    })
}
