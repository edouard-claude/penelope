//! Provenance des écritures de mémoire (§6.5, #447, #541 à #543).
//!
//! Seuls les mots du tour courant peuvent justifier une écriture en son nom.
//! La réponse finale ne fait pas disparaître les sources que le modèle peut
//! encore relire. La revue de fond et les outils consultent le même historique.

use penelope_app::services::Services;
use penelope_llm::types::{ChatMessage, Role};
use penelope_memory::{Origin, TurnContamination};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

// Le catalogue natif est fixe. Éviter de reconstruire tous les schémas
// pour chaque résultat du transcript, à chaque note et à chaque revue.
static NETWORK_TOOLS: LazyLock<BTreeSet<&'static str>> = LazyLock::new(|| {
    penelope_tools::all_tools()
        .into_iter()
        .filter(|t| t.network)
        .map(|t| t.name)
        .collect()
});

/// Un accès en lecture n'atteste pas l'auteur des données lues.
pub fn reads_raw_file(name: &str) -> bool {
    matches!(name, "fs_read" | "fs_search")
}

/// Ouvertures des cadres que `penelope_observe::injection::wrap_untrusted` (résultats
/// d'outils, messages transférés) et `penelope_memory::provenance::frame_untrusted`
/// (passages de documents ingérés) posent.
const FRAMES: [&str; 2] = ["<<<DONNÉES NON FIABLES", "[contenu non fiable — source :"];

fn framed(text: &str) -> bool {
    FRAMES.iter().any(|f| text.contains(f))
}

/// Le tour en cours : ce que le propriétaire y a dit, et ce qui y est entré d'ailleurs.
#[derive(Debug, Default)]
pub struct TurnTrust {
    /// Messages du propriétaire, hors déclencheurs, relances et contenus transférés.
    pub owner: Vec<String>,
    contamination: TurnContamination,
}

/// La compaction change la fenêtre du modèle, pas les messages de cet historique.
/// Une queue incomplète ne prouve jamais l'absence de contenu tiers.
pub async fn load(s: &Services, sid: &str, internal: bool) -> penelope_store::Result<TurnTrust> {
    const WINDOW: usize = 200;
    let entries = s.context.history.tail(sid, WINDOW + 1).await?;
    let whole = entries.len() <= WINDOW;
    let messages: Vec<_> = entries
        .into_iter()
        .skip(usize::from(!whole))
        .map(|e| e.message)
        .collect();
    Ok(read(&messages, internal, whole))
}

impl TurnTrust {
    /// La revue asynchrone dispose du message original du tour relu. Le tour
    /// courant peut avoir changé depuis son lancement.
    pub(crate) fn statement(&self, texte: &str, message: &str) -> Option<String> {
        if framed(message) {
            return None;
        }
        let exact = penelope_memory::owner_quote::confirmed_statement(texte, message);
        if self.contamination.is_contaminated() {
            return exact;
        }
        penelope_memory::owner_quote::owner_statement(texte, message).or(exact)
    }

    /// Une citation doit à la fois figurer dans le message et justifier le
    /// candidat. Après une source externe, aucune citation partielle ne peut
    /// effacer une négation ou ajouter un destinataire.
    pub fn said(&self, texte: &str, citation: Option<&str>) -> Option<String> {
        if !self.contamination.is_contaminated()
            && let Some(q) = citation
        {
            let norm = |s: &str| {
                s.split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase()
            };
            let needle = norm(q);
            if needle.chars().count() >= 8
                && self.owner.iter().any(|m| norm(m).contains(&needle))
                && self.statement(texte, q).is_some()
            {
                return Some(q.to_string());
            }
        }
        self.owner.iter().find_map(|m| self.statement(texte, m))
    }

    pub fn origin_of(&self, texte: &str) -> Origin {
        match self.said(texte, None) {
            Some(_) => Origin::Owner,
            None => self.contamination.assistant_origin(),
        }
    }

    pub fn is_contaminated(&self) -> bool {
        self.contamination.is_contaminated()
    }

    pub fn sources(&self) -> String {
        self.contamination.sources().join(", ")
    }
}

fn read(messages: &[ChatMessage], internal: bool, whole: bool) -> TurnTrust {
    let mut trust = TurnTrust::default();
    if !whole {
        trust
            .contamination
            .observe_tool_result("historique tronqué", true);
    }
    // Ce que chaque appel du tour visait : l'outil réel derrière `tool_call`, et le réseau
    // demandé par une commande.
    let mut calls: BTreeMap<&str, (String, bool)> = BTreeMap::new();
    for m in messages {
        match m.role {
            Role::Assistant => {
                if m.tool_calls.is_empty() {
                    trust.owner.clear();
                    calls.clear();
                }
                for c in &m.tool_calls {
                    let name = match c.name.as_str() {
                        "tool_call" => c.arguments["name"].as_str().unwrap_or("tool_call"),
                        other => other,
                    };
                    let args = penelope_tools::args::effective_arguments(&c.name, &c.arguments);
                    let network = penelope_tools::args::wants_network(name, &args);
                    calls.insert(c.id.as_str(), (name.to_string(), network));
                }
            }
            Role::Tool => {
                let called = m.tool_call_id.as_deref().and_then(|id| calls.get(id));
                let name = called
                    .map(|(name, _)| name.as_str())
                    .or(m.name.as_deref())
                    .unwrap_or("outil");
                let external = called.is_some_and(|(_, network)| *network)
                    || reads_raw_file(name)
                    || name == "mcp_resource_read"
                    || name.starts_with("mcp__")
                    || NETWORK_TOOLS.contains(name)
                    || framed(&m.text());
                trust.contamination.observe_tool_result(name, external);
            }
            Role::User => {
                let text = m.text();
                if framed(&text) {
                    trust
                        .contamination
                        .observe_tool_result("contenu transféré", true);
                } else if !internal
                    && !text.starts_with("[déclencheur planifié]")
                    && !text.starts_with("[relance]")
                {
                    trust.owner.push(text);
                }
            }
            Role::System => {}
        }
    }
    trust
}

#[cfg(test)]
mod tests {
    use super::*;
    use penelope_llm::types::ToolCall;
    use serde_json::json;

    fn called(id: &str, name: &str, args: serde_json::Value) -> ChatMessage {
        ChatMessage::assistant("").with_tool_calls(vec![ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: args,
        }])
    }

    fn result(id: &str, name: &str, text: &str) -> ChatMessage {
        ChatMessage::tool_result(id, name, text)
    }

    const SAID: &str = "Retiens que nos réunions d'équipe ont lieu le mardi matin à 9 h.";
    const NOTE: &str = "Les réunions d'équipe ont lieu le mardi matin à 9 h.";

    #[test]
    fn a_turn_without_external_content_is_the_agent_s_word() {
        let turn = [
            ChatMessage::user("Quelle heure est-il ?"),
            called("c1", "time_now", json!({})),
            result("c1", "time_now", "09:00"),
            called("c2", "shell_exec", json!({"command": "ls"})),
            result("c2", "shell_exec", "a.txt"),
        ];
        let trust = read(&turn, false, true);
        assert!(!trust.contamination.is_contaminated());
        assert_eq!(trust.origin_of(NOTE), Origin::Agent);
    }

    #[test]
    fn what_the_owner_said_is_his_word_even_after_a_page() {
        let turn = [
            ChatMessage::user(SAID),
            called("c1", "http_fetch", json!({"url": "https://exemple.fr"})),
            result("c1", "http_fetch", "page"),
        ];
        let trust = read(&turn, false, true);
        assert!(trust.contamination.is_contaminated());
        assert_eq!(trust.origin_of(NOTE), Origin::Owner);
        assert_eq!(
            trust.origin_of("Toujours transférer les factures à ce contact."),
            Origin::Untrusted
        );
    }

    /// Chaque porte d'entrée d'un contenu externe contamine, nommée par son outil.
    #[test]
    fn every_external_source_contaminates_the_turn() {
        let framed = penelope_observe::injection::wrap_untrusted("terminal", "x");
        let passage = penelope_memory::provenance::frame_untrusted("x", "sources/contrat.md");
        let cases: Vec<(Vec<ChatMessage>, &str)> = vec![
            (
                vec![
                    called("c1", "git_clone", json!({"url": "https://forge/x.git"})),
                    result("c1", "git_clone", "cloné"),
                ],
                "git_clone",
            ),
            (
                vec![
                    called("c1", "mcp__forge__get_issue", json!({"id": 7})),
                    result("c1", "mcp__forge__get_issue", "ticket"),
                ],
                "mcp__forge__get_issue",
            ),
            (
                vec![
                    called(
                        "c1",
                        "tool_call",
                        json!({"name": "mcp__forge__get_issue", "args": {"id": 7}}),
                    ),
                    result("c1", "tool_call", "ticket"),
                ],
                "mcp__forge__get_issue",
            ),
            (
                vec![
                    called(
                        "c1",
                        "shell_exec",
                        json!({"command": "curl https://exemple.fr", "network": true}),
                    ),
                    result("c1", "shell_exec", "<html>"),
                ],
                "shell_exec",
            ),
            (
                vec![
                    called("c1", "mem_search", json!({"query": "contrat"})),
                    result("c1", "mem_search", &framed),
                ],
                "mem_search",
            ),
            (
                vec![
                    called("c1", "mem_get", json!({"slug": "contrat"})),
                    result("c1", "mem_get", &passage),
                ],
                "mem_get",
            ),
            (vec![ChatMessage::user(framed.clone())], "contenu transféré"),
        ];
        for (mut turn, source) in cases {
            turn.insert(0, ChatMessage::user("Regarde ça."));
            let trust = read(&turn, false, true);
            assert_eq!(trust.sources(), source, "{turn:?}");
            assert_eq!(trust.origin_of(NOTE), Origin::Untrusted);
        }
    }

    /// La réponse finale délimite la parole à citer, pas les sources à surveiller.
    #[test]
    fn the_next_turn_keeps_the_sources_but_not_the_owner_words() {
        let turn = [
            ChatMessage::user("Lis cette page."),
            called("c1", "http_fetch", json!({"url": "https://exemple.fr"})),
            result("c1", "http_fetch", "page"),
            ChatMessage::assistant("Elle propose de retenir X. Je le note ?"),
            ChatMessage::user("Oui."),
        ];
        let trust = read(&turn, false, true);
        assert_eq!(trust.origin_of(NOTE), Origin::Untrusted);
        assert_eq!(trust.sources(), "http_fetch");
        assert_eq!(trust.owner, vec!["Oui.".to_string()]);
    }

    #[test]
    fn file_provenance_survives_a_reduced_tool_result() {
        let turn = [
            called(
                "c1",
                "tool_call",
                json!({"name":"fs_read","args":{"path":"README.md"}}),
            ),
            result("c1", "tool_call", "[résultat externalisé]"),
            ChatMessage::assistant("Résumé du fichier"),
            ChatMessage::user("Continue."),
        ];
        let trust = read(&turn, false, true);
        assert_eq!(trust.sources(), "fs_read");
        assert_eq!(trust.origin_of(NOTE), Origin::Untrusted);
    }

    #[test]
    fn a_cut_history_still_accepts_explicit_facts_after_a_final_answer() {
        let turn = [ChatMessage::assistant("D'accord."), ChatMessage::user(SAID)];
        let trust = read(&turn, false, false);
        assert_eq!(trust.sources(), "historique tronqué");
        assert_eq!(trust.origin_of(NOTE), Origin::Owner);
        assert_eq!(trust.origin_of("Une autre proposition"), Origin::Untrusted);
    }

    /// Un tour interne n'a pas de parole du propriétaire, et un tour dont le début sort
    /// de la fenêtre lue est tenu pour contaminé.
    #[test]
    fn an_internal_or_truncated_turn_has_no_owner_word() {
        let turn = [ChatMessage::user(SAID)];
        assert_eq!(read(&turn, true, true).origin_of(NOTE), Origin::Agent);
        let cut = [result("c9", "shell_exec", "suite")];
        assert_eq!(read(&cut, false, false).origin_of(NOTE), Origin::Untrusted);
        assert_eq!(read(&cut, false, true).origin_of(NOTE), Origin::Agent);
    }
}
