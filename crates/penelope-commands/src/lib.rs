//! Catalogue commun des commandes. Les adaptateurs assurent le rendu.
#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};

/// Métadonnées de l’adaptateur du canal historique dans le contrat de configuration.
pub const OWNER_FIELD: &str = "owner.telegram_user_id";
pub const HOME_HINT: &str = "Le choix d’un sujet d’accueil est propre à Telegram.";
pub const MISSING_OWNER: &str = "Renseigne ton identifiant Telegram dans Configuration.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Command {
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub example: &'static str,
    /// Méthode RPC équivalente (§15, CA 15 : toute action Telegram a un équivalent CLI).
    pub rpc: &'static str,
}

const fn c(
    name: &'static str,
    category: &'static str,
    description: &'static str,
    example: &'static str,
    rpc: &'static str,
) -> Command {
    Command {
        name,
        category,
        description,
        example,
        rpc,
    }
}

/// Toutes les commandes du tableau §14.6, dans l'ordre du catalogue.
pub fn all() -> Vec<Command> {
    [
        session_commands(),
        model_commands(),
        memory_commands(),
        mcp_and_skill_commands(),
        workflow_commands(),
        control_commands(),
    ]
    .concat()
}

/// Session : ouvrir, nommer, rembobiner, arrêter.
fn session_commands() -> Vec<Command> {
    vec![
        // Session
        c(
            "new",
            "Session",
            "Nouvelle session, éventuellement nommée",
            "/new refonte facturation",
            "session.new",
        ),
        c(
            "sessions",
            "Session",
            "Liste les sessions",
            "/sessions",
            "session.list",
        ),
        c(
            "switch",
            "Session",
            "Bascule vers une session",
            "/switch s_01J8",
            "session.switch",
        ),
        c(
            "title",
            "Session",
            "Renomme la session",
            "/title Refonte du site",
            "session.title",
        ),
        c(
            "close",
            "Session",
            "Ferme une session et vide sa file",
            "/close",
            "session.close",
        ),
        c(
            "purge",
            "Session",
            "Efface le contenu d'une session (RGPD)",
            "/purge s_01J8",
            "session.purge",
        ),
        c(
            "fork",
            "Session",
            "Duplique la session courante",
            "/fork",
            "session.fork",
        ),
        c(
            "rewind",
            "Session",
            "Revient en arrière de n tours",
            "/rewind 2",
            "session.rewind",
        ),
        c(
            "compact",
            "Session",
            "Force une compaction",
            "/compact",
            "session.compact",
        ),
        c(
            "export",
            "Session",
            "Exporte la session",
            "/export",
            "session.export",
        ),
        c(
            "stop",
            "Session",
            "Arrête la génération en cours",
            "/stop",
            "chat.stop",
        ),
    ]
}

/// Modèles, puis le sujet, le mode et le foyer de la session, puis les coûts.
fn model_commands() -> Vec<Command> {
    vec![
        // Modèles
        c(
            "model",
            "Modèles",
            "Modèle de la session, à choisir en un bouton",
            "/model",
            "session.model",
        ),
        c(
            "models",
            "Modèles",
            "Catalogue filtrable",
            "/models deepseek",
            "model.list",
        ),
        c(
            "projet",
            "Session",
            "Sujet de travail de la session : la mémoire d'office s'y limite",
            "/projet fidelatoo",
            "session.project",
        ),
        c(
            "mission",
            "Session",
            "Travail d'une traite jusqu'au critère de fin : objectif, puis `--check` ; sans argument, l'état ; `stop` l'arrête",
            "/mission ajouter l'export CSV --check cargo test",
            "mission.start",
        ),
        c(
            "mode",
            "Session",
            "Ce qui part sans demande : tout demander, lectures libres, tout sauf le destructif",
            "/mode auto",
            "session.mode",
        ),
        c(
            "home",
            "Session",
            "Fait de ce sujet le foyer : les avis sans session y arriveront",
            "/home",
            "config.set",
        ),
        c(
            "budget",
            "Modèles",
            "Coûts : jour, session, requêtes les plus chères",
            "/budget sessions",
            "usage",
        ),
        c(
            "usage",
            "Modèles",
            "Consommation : tokens d'entrée, cache, sortie, coût",
            "/usage turn",
            "usage",
        ),
        c(
            "context",
            "Modèles",
            "Fenêtre de contexte : remplissage, tuiles, compaction, cache",
            "/context",
            "context",
        ),
    ]
}

/// Mémoire.
fn memory_commands() -> Vec<Command> {
    vec![
        // Mémoire
        c(
            "audit",
            "Mémoire",
            "Audit de la mémoire sur 100, prochaine action",
            "/audit",
            "mem.audit",
        ),
        c(
            "accueil",
            "Mémoire",
            "Entretien d'accueil : profil, outils, style, limites",
            "/accueil limites",
            "onboard.next",
        ),
        c(
            "note",
            "Mémoire",
            "Note dans le journal du jour",
            "/note le client préfère les PR courtes",
            "mem.search",
        ),
        c(
            "retiens",
            "Mémoire",
            "Écriture directe en mémoire",
            "/retiens toujours répondre en français",
            "mem.search",
        ),
        c(
            "oublie",
            "Mémoire",
            "Recherche puis approbation de retrait",
            "/oublie caprover",
            "mem.forget",
        ),
        c(
            "recall",
            "Mémoire",
            "Recherche explicite en mémoire",
            "/recall déploiement",
            "mem.search",
        ),
        c(
            "appris",
            "Mémoire",
            "Apprentissages récents",
            "/appris 7",
            "mem.learned",
        ),
        c(
            "pratique",
            "Mémoire",
            "Affiche une pratique et ses exceptions",
            "/pratique langage-backend",
            "mem.show",
        ),
        c(
            "dream",
            "Mémoire",
            "Lance la consolidation",
            "/dream",
            "mem.dream",
        ),
        c(
            "intentions",
            "Mémoire",
            "Liste les intentions armées",
            "/intentions",
            "intent.list",
        ),
        c(
            "mien",
            "Mémoire",
            "Déclare un document comme rédigé par toi",
            "/mien",
            "mem.search",
        ),
        c(
            "forget",
            "Mémoire",
            "Oublie tout ce qui vient d'une session",
            "/forget s_01J8",
            "mem.forget",
        ),
    ]
}

/// MCP et skills.
fn mcp_and_skill_commands() -> Vec<Command> {
    vec![
        // MCP
        c(
            "mcp",
            "MCP",
            "État et administration des serveurs MCP",
            "/mcp",
            "mcp.list",
        ),
        c(
            "p",
            "MCP",
            "Exécute un prompt MCP",
            "/p redmine resume_ticket",
            "mcp.show",
        ),
        // Skills
        c(
            "skills",
            "Skills",
            "Liste les skills",
            "/skills",
            "skill.list",
        ),
        c(
            "skill",
            "Skills",
            "Administration d'une skill",
            "/skill rollback revue-de-code",
            "skill.rollback",
        ),
    ]
}

/// Workflows et planification.
fn workflow_commands() -> Vec<Command> {
    vec![
        // Workflows
        c("wf", "Workflows", "Liste les workflows", "/wf", "wf.list"),
        c(
            "run",
            "Workflows",
            "Démarre un workflow",
            "/run ticket-to-deploy ticket_url=…",
            "wf.run",
        ),
        c(
            "runs",
            "Workflows",
            "Runs en cours et récents",
            "/runs",
            "wf.runs",
        ),
        c(
            "resume",
            "Workflows",
            "Relance un run bloqué",
            "/resume r_01J8",
            "wf.control",
        ),
        // Planification
        c(
            "schedules",
            "Planification",
            "Déclencheurs planifiés",
            "/schedules",
            "schedule.list",
        ),
    ]
}

/// Approbations, système et aide.
fn control_commands() -> Vec<Command> {
    vec![
        // HITL
        c(
            "approvals",
            "HITL",
            "Demandes en attente",
            "/approvals",
            "approvals",
        ),
        c(
            "policies",
            "HITL",
            "Règles d'autorisation",
            "/policies",
            "policies",
        ),
        c(
            "quiet",
            "HITL",
            "Heures silencieuses",
            "/quiet 22:00-07:00",
            "quiet",
        ),
        // Système
        c("status", "Système", "État du daemon", "/status", "status"),
        c(
            "doctor",
            "Système",
            "Diagnostic complet",
            "/doctor",
            "doctor",
        ),
        c(
            "config",
            "Système",
            "Configuration et générations",
            "/config",
            "config.status",
        ),
        c(
            "logs",
            "Système",
            "Derniers logs",
            "/logs mcp redmine",
            "tail",
        ),
        c(
            "restart",
            "Système",
            "Redémarre le daemon",
            "/restart",
            "restart",
        ),
        c(
            "upgrade",
            "Système",
            "Vérifie, installe (`install`) ou annule (`rollback`) une mise à jour",
            "/upgrade install",
            "upgrade",
        ),
        c(
            "secret",
            "Système",
            "Liste ou supprime un secret ; pour en saisir : /secrets",
            "/secret list",
            "secret.list",
        ),
        c(
            "secrets",
            "Système",
            "Range un bloc de credentials collé, sans modèle, puis l'efface",
            "/secrets mentaleco",
            "secret.set",
        ),
        // Aide
        c(
            "help",
            "Aide",
            "Catalogue des commandes avec exemples",
            "/help",
            "status",
        ),
    ]
}

/// Familles de commandes, dans l'ordre du catalogue.
pub fn categories() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for c in all() {
        if !out.contains(&c.category) {
            out.push(c.category);
        }
    }
    out
}

pub fn find(name: &str) -> Option<Command> {
    all().into_iter().find(|c| c.name == name)
}
