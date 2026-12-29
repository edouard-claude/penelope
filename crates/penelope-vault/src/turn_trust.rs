//! Provenance des écritures de mémoire (§6.5, #447, #541 à #543).
//!
//! Seuls les mots du tour courant peuvent justifier une écriture en son nom.
//! La réponse finale ne fait pas disparaître les sources que le modèle peut
//! encore relire. La revue de fond et les outils consultent le même historique.

use penelope_app::services::Services;
use penelope_llm::types::{ChatMessage, Role};
use penelope_memory::{Origin, TurnContamination};
use serde_json::Value;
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

pub fn framed(text: &str) -> bool {
    FRAMES.iter().any(|f| text.contains(f))
}

/// Le tour en cours : ce que le propriétaire y a dit, et ce qui y est entré d'ailleurs.
#[derive(Debug, Default)]
pub struct TurnTrust {
    /// Messages du propriétaire, hors déclencheurs, relances et contenus transférés.
    pub owner: Vec<String>,
    contamination: TurnContamination,
}

/// Entrées lues à la fois : la garde parcourt toute la session, jamais d'un bloc.
const PAGE: usize = 256;

/// Lit tout le transcript de la session. La compaction change la fenêtre du modèle, pas
/// les messages de cet historique ; un retour arrière en retire les entrées coupées. Une
/// lecture qui échoue ne prouve ni l'absence de contenu tiers ni la parole du
/// propriétaire.
pub async fn load(s: &Services, sid: &str, internal: bool) -> TurnTrust {
    let mut reader = Reader::new(internal);
    let mut after = 0;
    loop {
        match s.context.history.outline(sid, after, PAGE, FRAMES).await {
            Ok(page) => {
                for (seq, message) in &page {
                    reader.observe(message);
                    after = *seq;
                }
                if page.len() < PAGE {
                    break;
                }
            }
            Err(error) => {
                tracing::warn!(%error, session = sid, "garde de provenance : historique illisible");
                return unreadable();
            }
        }
    }
    let mut trust = reader.trust;
    // Les notes de travail entrent dans chaque prompt : celles qui viennent d'ailleurs
    // exposent aussi la session qui les a reprises.
    match crate::session_notes::exposure(s, sid).await {
        Ok(sources) => trust.expose(&sources),
        Err(error) => {
            tracing::warn!(%error, session = sid, "garde de provenance : notes illisibles");
            return unreadable();
        }
    }
    trust
}

fn unreadable() -> TurnTrust {
    let mut trust = TurnTrust::default();
    trust.expose(&["historique tronqué".to_string()]);
    trust
}

/// Vrai si ce résultat apporte un contenu dont l'auteur n'est ni le propriétaire ni
/// l'agent. `name` est l'outil réel, derrière `tool_call`.
pub fn is_external(name: &str, network: bool, text: &str) -> bool {
    network
        || reads_raw_file(name)
        || name == "mcp_resource_read"
        || name.starts_with("mcp__")
        || NETWORK_TOOLS.contains(name)
        || framed(text)
}

/// Encadre ce qu'un sous-agent ou un run exposé (`from`) rend à une conversation, sous une
/// forme que la garde du lecteur reconnaît.
pub fn frame_result(text: &str, from: &str, sources: &[String]) -> String {
    let source = format!("{from}, {}", sources.join(", "));
    penelope_memory::provenance::frame_untrusted(text, &source)
}

/// La même marque dans la valeur structurée d'un résultat, en tête : le ledger ne garde que
/// cette valeur, et un appel rejoué doit exposer son lecteur comme le premier.
pub fn label_value(value: Value, from: &str, sources: &[String]) -> Value {
    if sources.is_empty() {
        return value;
    }
    let mut out = serde_json::Map::new();
    let mark = format!("{} {from}, {}]", FRAMES[1], sources.join(", "));
    out.insert("provenance".into(), Value::String(mark));
    match value {
        Value::Object(fields) => out.extend(fields),
        other => {
            out.insert("contenu".into(), other);
        }
    }
    Value::Object(out)
}

const RUN_EXTERNAL: &str = "wf.external.";

/// Les marques d'un run, à écrire dans la transaction qui le publie : il n'existe pas sans
/// elles.
pub fn run_marks(run: &str, sources: &[String]) -> Vec<(String, String)> {
    sources
        .iter()
        .map(|source| (format!("{RUN_EXTERNAL}{run}.{source}"), "1".to_string()))
        .collect()
}

/// Marque un run qui a lu une source externe. Les sorties d'étapes passent aux suivantes
/// hors de tout transcript : c'est le run qui porte l'exposition, reprise comprise.
pub async fn mark_run(s: &Services, run: &str, source: &str) -> anyhow::Result<()> {
    s.kv_set(&format!("{RUN_EXTERNAL}{run}.{source}"), "1")
        .await
}

/// [`run_sources`] pour qui affiche ce run : une provenance illisible vaut une exposition.
pub async fn shown_run_sources(s: &Services, run: &str) -> Vec<String> {
    run_sources(s, run).await.unwrap_or_else(|error| {
        tracing::warn!(%error, run, "garde de provenance : run illisible");
        vec!["provenance illisible".to_string()]
    })
}

/// Sources externes de ce que garde un artefact : celles de son run et de la session où il
/// est né. Une origine absente, disparue ou illisible vaut une exposition ; un artefact qui
/// n'existe pas n'a rien à montrer. `reader` : la session qui le lit, toujours connue.
pub async fn artifact_sources(s: &Services, artifact: &str, reader: &str) -> Vec<String> {
    match artifact_origin(s, artifact, reader).await {
        Ok(sources) => sources.into_iter().collect(),
        Err(error) => {
            tracing::warn!(%error, artifact, "garde de provenance : artefact d'origine illisible");
            vec!["origine illisible".to_string()]
        }
    }
}

async fn artifact_origin(
    s: &Services,
    artifact: &str,
    reader: &str,
) -> anyhow::Result<BTreeSet<String>> {
    let (id, reader) = (artifact.to_string(), reader.to_string());
    // Session d'origine, si elle existe encore, et runs dont elle dépend ; `None` : pas
    // d'artefact de ce nom.
    type Born = Option<(Option<String>, Vec<String>)>;
    let born: Born = s
        .store
        .read(move |c| {
            let mut st = c.prepare(
                "SELECT CASE WHEN session_id = ?2 OR session_id IN (SELECT id FROM sessions)
                        THEN session_id END
                 FROM artifacts WHERE id = ?1",
            )?;
            let mut rows = st.query([&id, &reader])?;
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            let session: Option<String> = row.get(0)?;
            let mut st = c.prepare(
                "SELECT a.run_id FROM artifacts a WHERE a.id = ?1 AND a.run_id IS NOT NULL
                 UNION SELECT r.id FROM artifacts a JOIN sessions x ON x.id = a.session_id
                 JOIN workflow_runs r ON r.session_id IN (x.id, x.parent_id)
                 WHERE a.id = ?1",
            )?;
            let runs = st.query_map([&id], |r| r.get(0))?;
            Ok(Some((session, runs.collect::<Result<_, _>>()?)))
        })
        .await?;
    let mut out = BTreeSet::new();
    let Some((session, runs)) = born else {
        return Ok(out);
    };
    if session.is_none() && runs.is_empty() {
        out.insert("origine inconnue".to_string());
    }
    if let Some(session) = session {
        out.extend(load(s, &session, false).await.external().iter().cloned());
    }
    for run in runs {
        out.extend(run_sources(s, &run).await?);
    }
    Ok(out)
}

/// Sources externes d'un run, de ceux qui l'ont lancé et de leurs autres enfants : leurs
/// sorties peuvent devenir ses paramètres, les siennes leurs résultats.
pub async fn run_sources(s: &Services, run: &str) -> anyhow::Result<Vec<String>> {
    let run = run.to_string();
    Ok(s.store
        .read(move |c| {
            // '/' suit '.' : la borne haute du préfixe, pour rester sur la clé primaire.
            let mut st = c.prepare(
                "WITH RECURSIVE up(id) AS (
                     SELECT ?1
                     UNION SELECT r.parent_run FROM workflow_runs r JOIN up ON r.id = up.id
                     WHERE r.parent_run IS NOT NULL),
                 family(id) AS (
                     SELECT id FROM up
                     UNION SELECT r.id FROM workflow_runs r JOIN family f ON r.parent_run = f.id)
                 SELECT DISTINCT substr(k, length(?2 || f.id) + 2)
                 FROM family f JOIN kv ON k > ?2 || f.id || '.' AND k < ?2 || f.id || '/'
                 ORDER BY 1",
            )?;
            let rows = st.query_map([run.as_str(), RUN_EXTERNAL], |r| r.get(0))?;
            Ok(rows.collect::<Result<Vec<String>, _>>()?)
        })
        .await?)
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

    /// Ajoute des sources que le transcript de la session ne montre pas.
    pub fn expose(&mut self, sources: &[String]) {
        for source in sources {
            self.contamination.observe_tool_result(source, true);
        }
    }

    pub fn external(&self) -> &[String] {
        self.contamination.sources()
    }

    pub fn is_contaminated(&self) -> bool {
        self.contamination.is_contaminated()
    }

    pub fn sources(&self) -> String {
        self.contamination.sources().join(", ")
    }
}

/// Lecture d'un transcript dans l'ordre, page après page.
struct Reader {
    trust: TurnTrust,
    internal: bool,
    /// Ce que chaque appel du tour visait : l'outil réel derrière `tool_call`, et le réseau
    /// demandé par une commande.
    calls: BTreeMap<String, (String, bool)>,
}

/// Débuts des messages que Pénélope écrit elle-même sous le rôle `user`.
const HARNESS: [&str; 5] = [
    "[déclencheur planifié]",
    "[relance]",
    "[Workflow `",
    "[relance du workflow]",
    "[reprise du workflow",
];

impl Reader {
    fn new(internal: bool) -> Reader {
        Reader {
            trust: TurnTrust::default(),
            internal,
            calls: BTreeMap::new(),
        }
    }

    fn observe(&mut self, m: &ChatMessage) {
        match m.role {
            Role::Assistant => {
                if m.tool_calls.is_empty() {
                    self.trust.owner.clear();
                    self.calls.clear();
                }
                for c in &m.tool_calls {
                    let name = match c.name.as_str() {
                        "tool_call" => c.arguments["name"].as_str().unwrap_or("tool_call"),
                        other => other,
                    };
                    let args = penelope_tools::args::effective_arguments(&c.name, &c.arguments);
                    let network = penelope_tools::args::wants_network(name, &args);
                    self.calls.insert(c.id.clone(), (name.to_string(), network));
                }
            }
            Role::Tool => {
                let called = m.tool_call_id.as_ref().and_then(|id| self.calls.get(id));
                let name = called
                    .map(|(name, _)| name.as_str())
                    .or(m.name.as_deref())
                    .unwrap_or("outil");
                let network = called.is_some_and(|(_, network)| *network);
                let external = is_external(name, network, &m.text());
                self.trust.contamination.observe_tool_result(name, external);
            }
            Role::User => {
                let text = m.text();
                if framed(&text) {
                    self.trust.expose(&["contenu transféré".to_string()]);
                } else if !self.internal && !HARNESS.iter().any(|h| text.starts_with(h)) {
                    self.trust.owner.push(text);
                }
            }
            Role::System => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use penelope_llm::types::ToolCall;
    use serde_json::json;

    fn read(messages: &[ChatMessage], internal: bool) -> TurnTrust {
        let mut reader = Reader::new(internal);
        messages.iter().for_each(|m| reader.observe(m));
        reader.trust
    }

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
        let trust = read(&turn, false);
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
        let trust = read(&turn, false);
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
            let trust = read(&turn, false);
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
        let trust = read(&turn, false);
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
        let trust = read(&turn, false);
        assert_eq!(trust.sources(), "fs_read");
        assert_eq!(trust.origin_of(NOTE), Origin::Untrusted);
    }

    /// Un tour interne n'a pas de parole du propriétaire, une consigne de workflow non plus.
    #[test]
    fn an_internal_turn_or_a_workflow_prompt_has_no_owner_word() {
        let turn = [ChatMessage::user(SAID)];
        assert_eq!(read(&turn, true).origin_of(NOTE), Origin::Agent);
        for head in [
            "[Workflow `veille`, étape `noter` : noter]\n\n",
            "[relance du workflow] ",
            "[reprise du workflow, tour 1/1] ",
        ] {
            let trust = read(&[ChatMessage::user(format!("{head}{SAID}"))], false);
            assert!(trust.owner.is_empty(), "{head}");
        }
    }
}
