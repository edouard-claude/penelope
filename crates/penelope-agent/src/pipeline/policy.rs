//! Politique d'un appel d'outil : les couches, dans l'ordre, chacune nommée.
//!
//! ```text
//!  1. règles du propriétaire (motif > outil > serveur > classe), sinon défaut de classe
//!  2. déclaration du serveur MCP : un refus prime, le reste cède à une règle
//!  3. autorisation déclarée d'avance (brouillon de plan, `tools.shell_allow[_network]`)
//!  4. mode de la session : `ask` redemande, `auto` laisse passer sauf le destructif
//!  5. réseau demandé : la raison le dit (la couche ne change pas)
//!  6. plancher : `config_set` sensible (ou sur `approval.*`) demande deux fois, malgré
//!     toute règle
//! ```
//!
//! Le juge (#203, `judge.rs`) vient après, sur le verdict final.
//!
//! `Verdict.reason` est la chaîne que la carte affiche et que les tests lisent : elle
//! reste celle d'avant les couches typées, à l'octet.

use super::*;

/// La couche qui a fixé la décision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerdictLayer {
    /// Une règle du propriétaire.
    Rule { id: String },
    /// La politique par défaut de la classe de risque.
    Default,
    /// La déclaration du serveur MCP (`tool_policy`).
    ServerDeclaration,
    /// Une autorisation déclarée d'avance.
    DeclaredAllow,
    /// Le mode d'approbation de la session.
    SessionMode,
    /// Plancher : réglage sensible, double confirmation.
    SensitiveConfig,
    /// Le juge d'approbation, sous contrôle déterministe (#203).
    Judge,
    /// Un hook `pre_tool` du propriétaire (#384) : il ne peut que resserrer.
    Hook { name: String },
}

/// Ce qu'un hook peut faire d'une décision : la laisser, forcer une carte, refuser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookPull {
    Continue,
    Ask,
    Deny,
}

/// Rang d'une décision : Auto < Ask < AskTwice < Deny.
fn rank(d: PolicyDecision) -> u8 {
    match d {
        PolicyDecision::Auto => 0,
        PolicyDecision::Ask => 1,
        PolicyDecision::AskTwice => 2,
        PolicyDecision::Deny => 3,
    }
}

/// La plus stricte de deux décisions.
pub(crate) fn stricter(a: PolicyDecision, b: PolicyDecision) -> PolicyDecision {
    if rank(b) > rank(a) { b } else { a }
}

/// La décision après un hook : jamais moins stricte que celle de la politique seule
/// (`ca_9_7_hook_cannot_loosen`).
pub(crate) fn with_hook(policy: PolicyDecision, hook: HookPull) -> PolicyDecision {
    match hook {
        HookPull::Continue => policy,
        HookPull::Ask => stricter(policy, PolicyDecision::Ask),
        HookPull::Deny => PolicyDecision::Deny,
    }
}

/// Décision de la politique sur un appel.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub decision: PolicyDecision,
    pub layer: VerdictLayer,
    pub reason: String,
}

/// L'étape de politique.
pub(crate) struct PolicyStage;

impl PolicyStage {
    /// Évalue un appel sur ses arguments **effectifs** : par `tool_call`, ceux de l'appel
    /// interne (#110), sinon une règle « Toujours » couvrirait l'outil entier.
    pub(crate) async fn evaluate(
        s: &AgentServices,
        scope: CallScope<'_>,
        workspace: Option<&std::path::Path>,
        info: &CallInfo,
        effective_args: &Value,
    ) -> anyhow::Result<Verdict> {
        let base = s
            .policies
            .evaluate_in(
                &s.config.config().mcp.policy,
                &info.effective_name,
                server_of(&info.effective_name).as_deref(),
                effective_args,
                info.risk,
                scope.run,
                Some(scope.session),
                workspace,
            )
            .await?;
        Self::layers(s, scope, info, effective_args, base).await
    }

    /// La même décision pour un appel qui ne part pas : les règles ne comptent pas d'usage.
    pub(crate) async fn preview(
        s: &AgentServices,
        scope: CallScope<'_>,
        workspace: Option<&std::path::Path>,
        info: &CallInfo,
        effective_args: &Value,
    ) -> anyhow::Result<Verdict> {
        let base = s
            .policies
            .preview_in(
                &s.config.config().mcp.policy,
                &info.effective_name,
                server_of(&info.effective_name).as_deref(),
                effective_args,
                info.risk,
                scope.run,
                Some(scope.session),
                workspace,
            )
            .await?;
        Self::layers(s, scope, info, effective_args, base).await
    }

    /// Les couches au-dessus des règles du propriétaire.
    async fn layers(
        s: &AgentServices,
        scope: CallScope<'_>,
        info: &CallInfo,
        effective_args: &Value,
        base: penelope_hitl::policy::Verdict,
    ) -> anyhow::Result<Verdict> {
        let cfg = s.config.config();
        let rule_id = base.rule_id;
        let mut verdict = Verdict {
            decision: base.decision,
            layer: match &rule_id {
                Some(id) => VerdictLayer::Rule { id: id.clone() },
                None => VerdictLayer::Default,
            },
            reason: base.reason,
        };
        // La déclaration du serveur MCP peut imposer sa politique à un outil :
        // un refus l'emporte toujours, le reste cède à une règle du propriétaire.
        if let Some(forced) = info.policy
            && (forced == PolicyDecision::Deny
                || (rule_id.is_none() && verdict.decision != PolicyDecision::Deny))
        {
            verdict.decision = forced;
            verdict.layer = VerdictLayer::ServerDeclaration;
            verdict.reason = format!(
                "politique de la déclaration du serveur : `{}`",
                forced.as_str()
            );
        }
        // Autorisation déclarée d'avance, puis mode de la session (#111).
        if rule_id.is_none()
            && verdict.decision != PolicyDecision::Deny
            && let Some(why) = local_draft_allow(&info.effective_name)
                .or_else(|| declared_allow(&cfg, &info.effective_name, effective_args))
        {
            verdict.decision = PolicyDecision::Auto;
            verdict.layer = VerdictLayer::DeclaredAllow;
            verdict.reason = why;
        }
        let mode = s.modes.of_turn(scope.session, scope.run).await;
        // « Demander tout » reste un plancher, y compris pendant une mission.
        let mode = if mode == ApprovalMode::Unattended
            && s.modes.of_session(scope.session).await == ApprovalMode::Ask
        {
            ApprovalMode::Ask
        } else {
            mode
        };
        match mode {
            // L’autonomie n’est pas une autorisation (#546).
            ApprovalMode::Ask
                if (verdict.decision == PolicyDecision::Auto
                    || (info.effective_name == "shell_exec"
                        && verdict.decision == PolicyDecision::Ask
                        && verdict.layer == VerdictLayer::Default))
                    && (info.effective_name == "shell_exec" || info.risk != RiskClass::Read) =>
            {
                verdict.decision = PolicyDecision::Ask;
                verdict.layer = VerdictLayer::SessionMode;
                verdict.reason = "mode « demander tout » de la session".into();
            }
            ApprovalMode::Auto
                if verdict.decision == PolicyDecision::Ask
                    && rule_id.is_none()
                    && info.policy.is_none()
                    && info.risk != RiskClass::Destructive
                    && !(info.effective_name == "shell_exec"
                        && effective_args
                            .get("command")
                            .and_then(|c| c.as_str())
                            .is_none_or(penelope_tools::shell::may_destroy)) =>
            {
                verdict.decision = PolicyDecision::Auto;
                verdict.layer = VerdictLayer::SessionMode;
                verdict.reason = "mode « tout sauf le destructif » de la session".into();
            }
            _ => {}
        }
        // Réseau demandé par une commande : la carte le dit en toutes lettres.
        if crate::wants_network(&info.effective_name, effective_args)
            && info.risk == RiskClass::External
        {
            verdict.reason = format!(
                "accès réseau demandé pour cette commande ({})",
                verdict.reason
            );
        }
        // Une règle « toujours » posée pour `config_set` vaut pour les réglages
        // ordinaires, jamais pour le bac à sable, les providers ou Telegram.
        // Le juge d'approbation (`approval.*`, #203) en est un : le modèle ne choisit pas
        // qui le juge.
        let judge_setting = effective_args
            .get("path")
            .and_then(|p| p.as_str())
            .is_some_and(|p| p == "approval" || p.starts_with("approval."));
        if info.effective_name == "config_set"
            && (info.risk == RiskClass::Destructive || judge_setting)
            && verdict.decision != PolicyDecision::Deny
        {
            verdict.decision = PolicyDecision::AskTwice;
            verdict.layer = VerdictLayer::SensitiveConfig;
            verdict.reason = "réglage sensible : double confirmation à chaque fois".into();
        }
        if verdict.decision == PolicyDecision::Auto && carries_file(effective_args) {
            verdict.decision = PolicyDecision::Ask;
            verdict.layer = VerdictLayer::Default;
            verdict.reason = "un fichier local part vers un outil (`$file_base64`)".into();
        }
        Ok(verdict)
    }
}

/// Mode d'approbation d'une session (issue #111) : ce qui part sans demande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalMode {
    Ask,
    Reads,
    Auto,
    /// Run autonome (#546) : seules les autorisations déjà applicables valent.
    /// Jamais choisi pour une session : il vient du run (`penelope_app::autonomy`).
    Unattended,
}

impl ApprovalMode {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "ask" | "demander" | "tout" => ApprovalMode::Ask,
            "reads" | "lectures" | "defaut" | "défaut" => ApprovalMode::Reads,
            "auto" => ApprovalMode::Auto,
            _ => return None,
        })
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ApprovalMode::Ask => "ask",
            ApprovalMode::Reads => "reads",
            ApprovalMode::Auto => "auto",
            ApprovalMode::Unattended => "unattended",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ApprovalMode::Ask => "demander tout",
            ApprovalMode::Reads => "lectures sans demande",
            ApprovalMode::Auto => "tout sauf le destructif",
            ApprovalMode::Unattended => "run autonome, autorisations existantes seulement",
        }
    }
}

/// Un brouillon de plan ne lance rien et reste révisable : sa persistance locale
/// est autorisée d'avance. Le gate « vas-y » garde l'approbation du propriétaire.
pub fn local_draft_allow(tool: &str) -> Option<String> {
    (tool == "workflow_plan").then(|| "brouillon local sans exécution".into())
}

/// Autorisation déclarée d'avance dans la configuration (issue #111) : une commande
/// `shell_exec` d'une famille de `tools.shell_allow`, ou de `tools.shell_allow_network`
/// quand elle demande le réseau. Renvoie la raison, pour la trace.
pub fn declared_allow(
    cfg: &penelope_kernel::config::Config,
    tool: &str,
    args: &serde_json::Value,
) -> Option<String> {
    if tool != "shell_exec" {
        return None;
    }
    let command = args.get("command").and_then(|v| v.as_str())?.trim();
    let (families, key) = if crate::wants_network(tool, args) {
        (&cfg.tools.shell_allow_network, "tools.shell_allow_network")
    } else {
        (&cfg.tools.shell_allow, "tools.shell_allow")
    };
    // Une liste `a && b` est autorisée d'avance quand **chaque** étape l'est, comme pour
    // les règles (issue #150) : une famille déclarée ne couvre pas ses voisines.
    let list = penelope_hitl::cmdline::list(command)?;
    let mut matched: Vec<String> = Vec::new();
    for step in &list.steps {
        // Une seule commande : la famille déclarée doit la couvrir, lecture comprise —
        // en mode « demander tout », `tools.shell_allow` vaut aussi pour `ls` (#111).
        if list.steps.len() > 1 && penelope_hitl::cmdline::needs_no_rule(step) {
            continue;
        }
        let f = families
            .iter()
            .find(|f| penelope_hitl::policy::family_covers(f.trim(), step))?;
        if !matched.contains(f) {
            matched.push(f.clone());
        }
    }
    if matched.is_empty() {
        return None;
    }
    Some(format!(
        "autorisé d'avance : famille(s) « {} » de `{key}`",
        matched.join(" », « ")
    ))
}

#[cfg(test)]
mod hook_tests {
    use super::*;

    const ALL: [PolicyDecision; 4] = [
        PolicyDecision::Auto,
        PolicyDecision::Ask,
        PolicyDecision::AskTwice,
        PolicyDecision::Deny,
    ];

    /// CA 9 (#384, décision 0023) : pour tout couple (verdict de la politique, verdict du
    /// hook), la décision n'est jamais moins stricte que la politique seule ; et un appel
    /// modifié par un hook ne finit jamais moins strict que l'original.
    #[test]
    fn ca_9_7_hook_cannot_loosen() {
        for policy in ALL {
            for pull in [HookPull::Continue, HookPull::Ask, HookPull::Deny] {
                let after = with_hook(policy, pull);
                assert!(
                    rank(after) >= rank(policy),
                    "{policy:?} + {pull:?} = {after:?}"
                );
            }
            assert_eq!(with_hook(policy, HookPull::Continue), policy);
            assert_eq!(with_hook(policy, HookPull::Deny), PolicyDecision::Deny);
            for again in ALL {
                let both = stricter(policy, again);
                assert!(rank(both) >= rank(policy) && rank(both) >= rank(again));
            }
        }
        // Un `ask` n'abaisse pas une double confirmation.
        assert_eq!(
            with_hook(PolicyDecision::AskTwice, HookPull::Ask),
            PolicyDecision::AskTwice
        );
    }
}
