//! Adaptateur de la file 1.0.139. Les clés réservées distinguent les sources.
//! Les extensions restent dans le JSON original, jamais réécrit à la lecture.
//! Le contenu des cartes et des outils appartient à leurs propres protocoles.
use crate::bus::Origin;
use penelope_kernel::turn::{Turn, TurnKind, TurnMessage};
use serde_json::Value;
use std::path::PathBuf;

pub enum Source<'a> {
    Message(Vec<PathBuf>),
    Trigger(&'a str),
    Nudge(&'a str),
    Retry,
    Approval(&'a str),
}

pub struct Input<'a> {
    pub source: Source<'a>,
    pub origin: Origin,
    pub text: &'a str,
    pub merged: Vec<(&'a TurnMessage, &'a str)>,
}

fn required<'a>(value: &'a Value, key: &str) -> Result<&'a str, &'static str> {
    value[key]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or("champ de tour absent ou vide")
}

impl<'a> TryFrom<&'a Turn> for Input<'a> {
    type Error = &'static str;
    fn try_from(turn: &'a Turn) -> Result<Self, Self::Error> {
        let p = &turn.payload;
        let has = |key: &str| p.get(key).is_some();
        let origin = match p.get("origin") {
            None => Origin::Internal {
                source: "inconnu".into(),
            },
            Some(v) => {
                serde::Deserialize::deserialize(v).map_err(|_| "origine de tour invalide")?
            }
        };
        let text = match p.get("text") {
            Some(v) => v.as_str().ok_or("texte de tour invalide")?,
            None => "",
        };
        let source = match turn.kind {
            TurnKind::Message => {
                let images = match p.get("images") {
                    None => Vec::new(),
                    Some(v) => v
                        .as_array()
                        .ok_or("liste de photos invalide")?
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .filter(|s| !s.trim().is_empty())
                                .map(PathBuf::from)
                                .ok_or("chemin de photo invalide")
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                };
                if text.trim().is_empty() && images.is_empty() {
                    return Err("message vide");
                }
                Source::Message(images)
            }
            TurnKind::Trigger => Source::Trigger(required(p, "schedule")?),
            TurnKind::Nudge => Source::Nudge(required(p, "job")?),
            TurnKind::Resume if p["retry"] == true && !has("approval_id") => Source::Retry,
            TurnKind::Resume if !has("retry") => Source::Approval(required(p, "approval_id")?),
            TurnKind::Resume => return Err("reprise ambiguë"),
        };
        if (turn.kind != TurnKind::Message && (has("images") || !turn.merged_messages.is_empty()))
            || (turn.kind != TurnKind::Trigger && has("schedule"))
            || (turn.kind != TurnKind::Nudge && has("job"))
            || (turn.kind != TurnKind::Resume && (has("retry") || has("approval_id")))
            || (turn.kind == TurnKind::Resume && has("text"))
            || (turn.kind.unattended() && text.trim().is_empty())
        {
            return Err("contenu incompatible avec le type de tour");
        }
        let merged = turn
            .merged_messages
            .iter()
            .map(|m| Ok((m, required(&m.payload, "text")?)))
            .collect::<Result<_, Self::Error>>()?;
        Ok(Self {
            source,
            origin,
            text,
            merged,
        })
    }
}

impl Input<'_> {
    pub fn images(&self) -> &[PathBuf] {
        match &self.source {
            Source::Message(paths) => paths,
            _ => &[],
        }
    }
    pub fn parts(&self) -> Vec<String> {
        std::iter::once(self.text)
            .chain(self.merged.iter().map(|(_, s)| *s))
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests;
