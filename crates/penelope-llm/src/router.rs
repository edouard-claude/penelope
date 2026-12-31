//! Choix explicite du profil. La permission de départ est distincte.
use crate::catalog::Catalog;
use crate::types::{LlmError, LlmErrorKind, Result};
use penelope_kernel::config::Config;
use serde::{Deserialize, Serialize};

/// Ce que le harnais sait du tour au moment de router.
#[derive(Debug, Clone, Default)]
pub struct RouteInput {
    pub message: String,
    pub wants_image_generation: bool,
    /// Modèle explicitement demandé par une étape de workflow.
    pub step_model: Option<String>,
    /// Rôle de l'étape ou du sous-système (`code`, `compaction`, `classifier`…).
    pub role: Option<String>,
    /// Modèle épinglé sur la session par le propriétaire (`/model`) : il prime sur le
    /// collant et sur le classifieur, pas sur les règles d'image.
    pub pinned: Option<StickyModel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StickyModel {
    pub alias: String,
    pub model_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub alias: String,
    pub model_id: String,
    pub reason: RouteReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteReason {
    LocalOnly,
    LocalTask,
    /// Demande de génération d'image.
    ImageGeneration,
    /// Modèle explicite d'une étape de workflow.
    StepModel,
    /// Rôle d'étape ou de sous-système.
    Role,
    /// Modèle épinglé sur la session par le propriétaire.
    Pinned,
    /// Défaut de configuration.
    Default,
    /// Repli après panne.
    Fallback,
}

/// Demande **explicite** de génération d'image (§10.3 règle 1) : un verbe de création
/// suivi, à trois mots au plus, d'« une image », « un dessin », « une illustration »
/// (ou leur forme anglaise), sur des mots entiers.
///
/// La règle court-circuite le classifieur et envoie le tour entier au modèle d'image :
/// elle ne doit jamais prendre « génère un script », « régénère les tests », « illustre
/// par un exemple » ou « dessine l'architecture en ASCII » (issue #81). Toute autre
/// demande d'image passe par le modèle de conversation et son outil `image_generate`.
pub fn looks_like_image_request(msg: &str) -> bool {
    const VERBS: &[&str] = &[
        "génère",
        "genere",
        "générer",
        "generer",
        "génères",
        "crée",
        "cree",
        "créer",
        "creer",
        "fais",
        "faire",
        "fait",
        "dessine",
        "dessiner",
        "produis",
        "generate",
        "create",
        "make",
        "draw",
    ];
    const OBJECTS: &[[&str; 2]] = &[
        ["une", "image"],
        ["un", "dessin"],
        ["une", "illustration"],
        ["une", "photo"],
        ["an", "image"],
        ["a", "picture"],
        ["a", "drawing"],
        ["an", "illustration"],
    ];
    /// Un mot du logiciel dans la phrase : ce n'est pas une image qu'on attend.
    const SOFTWARE: &[&str] = &[
        "script",
        "test",
        "tests",
        "rapport",
        "fichier",
        "code",
        "ascii",
        "diagramme",
        "schéma",
        "schema",
        "tableau",
        "markdown",
        "mermaid",
        "svg",
        "json",
        "csv",
        "docker",
        "dockerfile",
    ];
    let m = msg.to_lowercase();
    if m.contains('`') || m.contains("://") || (m.contains('/') && m.contains('.')) {
        return false;
    }
    let words: Vec<&str> = m
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.iter().any(|w| SOFTWARE.contains(w)) {
        return false;
    }
    words.iter().enumerate().any(|(i, w)| {
        VERBS.contains(w)
            && (i + 1..(i + 5).min(words.len().saturating_sub(1))).any(|j| {
                OBJECTS
                    .iter()
                    .any(|o| words[j] == o[0] && words[j + 1] == o[1])
            })
    })
}

#[derive(Clone)]
pub struct Router {
    catalog: Catalog,
}

impl Router {
    pub fn new(catalog: Catalog) -> Self {
        Router { catalog }
    }

    /// Le profil local prime sur les anciens alias. Aucune consultation réseau.
    pub fn route_deterministic(&self, cfg: &Config, input: &RouteInput) -> Option<Decision> {
        if let Some(h) = &cfg.models.routing.hybrid {
            return Some(Decision {
                alias: h.local.clone(),
                model_id: h.local.clone(),
                reason: if cfg.local_only() {
                    RouteReason::LocalOnly
                } else {
                    RouteReason::LocalTask
                },
            });
        }
        if let Some(m) = &input.step_model {
            // Un modèle d'étape peut être un alias ou un identifiant complet.
            let (alias, id) = match cfg.alias_model(m) {
                Some(id) => (m.clone(), id.to_string()),
                None => (m.clone(), m.clone()),
            };
            return Some(Decision {
                alias,
                model_id: id,
                reason: RouteReason::StepModel,
            });
        }
        if (input.wants_image_generation || looks_like_image_request(&input.message))
            && let Some(d) = self.by_role(cfg, "image_generate", RouteReason::ImageGeneration)
        {
            return Some(d);
        }
        if let Some(role) = &input.role
            && role != "chat_default"
            && let Some(d) = self.by_role(cfg, role, RouteReason::Role)
        {
            return Some(d);
        }
        // Choix explicite du propriétaire pour cette session.
        if let Some(p) = &input.pinned {
            return Some(Decision {
                alias: p.alias.clone(),
                model_id: p.model_id.clone(),
                reason: RouteReason::Pinned,
            });
        }
        Some(self.default_decision(cfg))
    }

    pub fn default_decision(&self, cfg: &Config) -> Decision {
        let r = cfg.resolve_role("chat_default");
        Decision {
            model_id: r.model.unwrap_or_else(|| r.label.clone()),
            alias: r.label,
            reason: RouteReason::Default,
        }
    }

    /// Un rôle de sous-système, résolu par le profil actif.
    fn by_role(&self, cfg: &Config, role: &str, reason: RouteReason) -> Option<Decision> {
        let r = cfg.resolve_role_with(role, &self.catalog);
        Some(Decision {
            model_id: r.model?,
            alias: r.label,
            reason,
        })
    }

    /// Chaîne de repli d'un modèle ou alias de départ, dans le profil actif (§10.3).
    pub fn fallback_chain(&self, cfg: &Config, alias: &str) -> Vec<Decision> {
        cfg.fallback_labels(alias)
            .iter()
            .filter_map(|a| {
                cfg.alias_model(a).map(|id| Decision {
                    alias: a.clone(),
                    model_id: id.to_string(),
                    reason: RouteReason::Fallback,
                })
            })
            .collect()
    }

    /// Vrai si l'erreur justifie un repli d'alias.
    pub fn should_fallback(err: &LlmError) -> bool {
        matches!(
            err.kind,
            LlmErrorKind::Transient | LlmErrorKind::RateLimited | LlmErrorKind::UnknownModel
        )
    }

    /// Vérifie qu'un alias pointe vers un modèle présent au catalogue (§10.2 :
    /// « un alias invalide ou absent du catalogue est rejeté »).
    pub fn validate_alias(&self, cfg: &Config, alias: &str) -> Result<()> {
        let Some(id) = cfg.alias_model(alias) else {
            return Err(LlmError::new(
                LlmErrorKind::UnknownModel,
                format!("alias inconnu : `{alias}`"),
            ));
        };
        if self.catalog.is_empty() {
            // Catalogue pas encore synchronisé : on ne bloque pas le démarrage.
            return Ok(());
        }
        if self.catalog.get(id).is_none() {
            return Err(LlmError::new(
                LlmErrorKind::UnknownModel,
                format!(
                    "`{id}` est absent du catalogue ({} modèles connus)",
                    self.catalog.len()
                ),
            ));
        }
        Ok(())
    }

    /// Ce modèle appelle-t-il des outils ? `None` : le catalogue ne le connaît pas, on ne
    /// préjuge de rien (issue #54).
    pub fn supports_tools(&self, model_id: &str) -> Option<bool> {
        self.catalog.get(model_id).map(|i| i.supports_tools())
    }
}

#[cfg(test)]
mod tests;
