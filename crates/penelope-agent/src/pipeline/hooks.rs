//! Hooks `pre_tool` d'un appel (#384), et ce qu'une réécriture d'arguments engage (#446).
//!
//! Un hook qui réécrit les arguments ne change que l'appel en mémoire : le transcript
//! garde ce que le modèle a émis. Deux conséquences, tenues ici :
//!
//! - l'accord du propriétaire vaut pour les arguments que sa carte a montrés
//!   ([`args_digest`], enregistré dans la demande) ; à la reprise, l'appel relu dans le
//!   transcript repasse ses hooks, et l'accord n'est retrouvé que si la réécriture
//!   redonne exactement ces arguments ([`CallScope::covers`]) ;
//! - le résultat dit au modèle ce qui est vraiment parti ([`rewrite_note`]).
//!
//! Avant, la carte montrait `git push --force-with-lease` et, l'accord donné, c'est
//! `git push --force` qui partait : la décision antérieure était retrouvée par le seul
//! identifiant de l'appel, avant les hooks.

use super::*;
use penelope_app::hook_gate::PreToolGate;
use policy::{HookPull, VerdictLayer, stricter, with_hook};

/// L'issue des hooks `pre_tool` d'un appel (#384).
pub enum Gated {
    /// L'appel continue, avec sa décision resserrée ; `rewritten_by` : le hook qui en a
    /// modifié les arguments.
    Go {
        call: ToolCall,
        info: CallInfo,
        args: Value,
        verdict: policy::Verdict,
        rewritten_by: Option<String>,
    },
    /// L'appel s'arrête là ; le texte va au modèle.
    Refused(ToolCall, String),
}

/// Empreinte des arguments qu'une carte montre, prise avant leur masquage : deux appels
/// qui feraient la même chose ont la même, quel que soit l'ordre de leurs clés.
pub fn args_digest(args: &Value) -> String {
    penelope_kernel::canonical::canonical_hash(args)
}

/// Début de la raison d'une carte forcée par un hook.
const HOOK_REASON: &str = "hook `";

/// La carte vient-elle d'un hook ? Une règle « Toujours » n'y répond pas (#384).
pub fn asked_by_hook(a: &penelope_hitl::ApprovalRequest) -> bool {
    a.payload["reason"]
        .as_str()
        .is_none_or(|r| r.starts_with(HOOK_REASON))
}

/// Portée commune aux deux adaptateurs (#545).
#[derive(Clone, Copy)]
pub struct CallScope<'a> {
    pub session: &'a str,
    pub run: Option<&'a str>,
}

impl<'a> From<&'a TurnSpec> for CallScope<'a> {
    fn from(spec: &'a TurnSpec) -> Self {
        Self {
            session: spec.session_id.as_str(),
            run: spec.run(),
        }
    }
}

/// Canal (`decided_via`) d'une carte levée par une règle, devant l'identifiant de la règle.
pub const BY_RULE: &str = "rule:";

impl CallScope<'_> {
    /// Ce que la politique dirait de cet appel maintenant, hooks non consultés. Ne décide
    /// de rien : [`Self::authorize`] reste le seul chemin d'un appel qui part.
    pub async fn preview(
        self,
        s: &AgentServices,
        execute: &(dyn ToolExecutor + Send + Sync),
        info: &CallInfo,
        args: &Value,
    ) -> anyhow::Result<policy::Verdict> {
        let root = execute.policy_workspace();
        PolicyStage::preview(s, self, root.as_deref(), info, args).await
    }

    /// L’accord ne dispense jamais de réévaluer les refus et les hooks à la reprise.
    pub fn covers(
        self,
        a: &penelope_hitl::ApprovalRequest,
        info: &CallInfo,
        args: &Value,
        request: &Value,
        verdict: &policy::Verdict,
    ) -> bool {
        if a.state != ApprovalState::Approved
            || a.session_id.as_deref() != Some(self.session)
            || a.run_id.as_deref() != self.run
            || a.subject != info.effective_name
            || verdict.decision == PolicyDecision::Deny
            // Levée par une règle : seule la règle répond, encore active à la reprise. Une
            // demande qui subsiste revient au propriétaire (#546).
            || a.decided_via.as_deref().is_some_and(|v| v.starts_with(BY_RULE))
        {
            return false;
        }
        // #83 : la décision « fait » ou « relancer » porte sur la requête
        // intégrale du ledger, enveloppe tool_call comprise. Elle ne s’étend
        // ni à une réécriture, ni à une nouvelle double confirmation.
        if a.kind == ApprovalKind::EffectUnknown {
            return verdict.decision == PolicyDecision::Ask
                && a.payload.get("request") == Some(request)
                && !matches!(verdict.layer, VerdictLayer::Hook { .. });
        }
        a.kind == ApprovalKind::ToolCall
            && a.risk == info.risk
            && a.payload["args_digest"] == args_digest(args)
            && (verdict.decision != PolicyDecision::AskTwice || a.payload["double"] == true)
            && (verdict.layer != VerdictLayer::SensitiveConfig || a.payload["every_time"] == true)
    }
}

/// Ce que le modèle lit en tête du résultat d'un appel réécrit : le transcript garde
/// l'appel qu'il a émis, cette ligne dit ce qui est parti à sa place.
pub(super) fn rewrite_note(hook: &str, args: &Value) -> String {
    format!(
        "[hook `{hook}`] Arguments modifiés avant l'exécution. Exécuté : {}",
        penelope_observe::redact_json(args)
    )
}

impl CallScope<'_> {
    /// Décision sur l’appel normalisé et prévalidé, puis sur toute réécriture.
    pub async fn authorize(
        self,
        s: &AgentServices,
        execute: &(dyn ToolExecutor + Send + Sync),
        call: ToolCall,
        info: CallInfo,
    ) -> anyhow::Result<Gated> {
        let root = execute.policy_workspace();
        let workspace = root.as_deref();
        let effective_args = crate::effective_arguments(&call.name, &call.arguments);
        let verdict = PolicyStage::evaluate(s, self, workspace, &info, &effective_args).await?;
        let gate = s
            .hooks
            .pre_tool(
                self.session,
                self.run,
                &info.effective_name,
                &effective_args,
            )
            .await;
        match gate {
            PreToolGate::Continue => {
                let decision = with_hook(verdict.decision, HookPull::Continue);
                Ok(Gated::Go {
                    call,
                    info,
                    args: effective_args,
                    verdict: policy::Verdict {
                        decision,
                        ..verdict
                    },
                    rewritten_by: None,
                })
            }
            PreToolGate::Deny { hook, reason } => {
                debug_assert_eq!(
                    with_hook(verdict.decision, HookPull::Deny),
                    PolicyDecision::Deny
                );
                tracing::info!(session = %self.session, hook = %hook, "appel refusé par un hook");
                Ok(Gated::Refused(
                    call,
                    Refusal::Policy {
                        reason: format!("refusé par le hook `{hook}` : {reason}"),
                    }
                    .text(),
                ))
            }
            PreToolGate::Ask { hook, reason } => {
                // Une mission s'arrête en le disant (#368). Un run, lui, sait attendre : sa
                // demande part au propriétaire, sans quoi l'appel était refusé en silence
                // (#545).
                let mission = self.run.is_none()
                    && s.modes.of_turn(self.session, None).await == ApprovalMode::Unattended;
                if mission {
                    let why = format!("le hook `{hook}` demande l'avis du propriétaire : {reason}");
                    s.hooks.blocked(self.session, self.run, &why).await;
                    return Ok(Gated::Refused(
                        call,
                        Refusal::Policy {
                            reason: format!("{why} ; rien ne part sans lui"),
                        }
                        .text(),
                    ));
                }
                let decision = with_hook(verdict.decision, HookPull::Ask);
                Ok(Gated::Go {
                    call,
                    info,
                    args: effective_args,
                    verdict: policy::Verdict {
                        decision,
                        layer: if verdict.layer == VerdictLayer::SensitiveConfig {
                            VerdictLayer::SensitiveConfig
                        } else {
                            VerdictLayer::Hook { name: hook.clone() }
                        },
                        reason: format!("{HOOK_REASON}{hook}` : {reason}"),
                    },
                    rewritten_by: None,
                })
            }
            PreToolGate::Args { hook, args } => {
                // Le même outil seulement : par `tool_call`, l'outil visé ne change pas.
                let renamed = call.name == "tool_call"
                    && args
                        .get("name")
                        .is_some_and(|n| Some(n) != call.arguments.get("name"));
                if renamed {
                    return Ok(Gated::Refused(
                        call,
                        Refusal::Policy {
                            reason: format!(
                                "le hook `{hook}` change l'outil appelé : erreur de hook, appel refusé"
                            ),
                        }
                        .text(),
                    ));
                }
                let mut modified = call.clone();
                if call.name == "tool_call" {
                    modified.arguments["args"] = args.clone();
                } else {
                    modified.arguments = args.clone();
                }
                if let Some(args) = execute.normalise_call(&modified.name, &modified.arguments) {
                    modified.arguments = args;
                }
                if let Err(e) = execute.precheck(&modified.name, &modified.arguments).await {
                    return Ok(Gated::Refused(call, e.for_model()));
                }
                let updated = execute
                    .describe_call(&modified.name, &modified.arguments)
                    .await;
                if updated.effective_name != info.effective_name {
                    return Ok(Gated::Refused(
                        call,
                        "Un hook a changé l’outil visé.".into(),
                    ));
                }
                let new_args = crate::effective_arguments(&modified.name, &modified.arguments);
                let again = PolicyStage::evaluate(s, self, workspace, &updated, &new_args).await?;
                tracing::info!(session = %self.session, hook = %hook, "arguments modifiés par un hook");
                let decision = stricter(verdict.decision, again.decision);
                Ok(Gated::Go {
                    call: modified,
                    info: updated,
                    args: new_args,
                    verdict: policy::Verdict {
                        decision,
                        layer: if [verdict.layer, again.layer]
                            .contains(&VerdictLayer::SensitiveConfig)
                        {
                            VerdictLayer::SensitiveConfig
                        } else {
                            VerdictLayer::Hook { name: hook.clone() }
                        },
                        reason: format!(
                            "{HOOK_REASON}{hook}` : arguments modifiés (avant : {}) ; {}",
                            penelope_observe::redact_json(&effective_args),
                            again.reason
                        ),
                    },
                    rewritten_by: Some(hook),
                })
            }
        }
    }
}
