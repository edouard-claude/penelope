//! Décisions du propriétaire : approbations et effets incertains.

use super::*;

/// Choix d'une demande `effect_unknown` (#83) : l'appel a eu lieu (vérifié par le
/// propriétaire), il faut le relancer, ou il reste tel quel.
pub const EFFECT_DONE: &str = "C'est fait";
pub const EFFECT_RETRY: &str = "Relancer";
pub const EFFECT_IGNORE: &str = "Ignorer";

/// Ce qu'a produit une décision : enregistrée (approuvée ou refusée), ou arrivée après
/// une autre. Un refus enregistré n'est pas une décision perdue (#219).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decided {
    Approved,
    Denied,
    AlreadyDecided,
}

impl Decided {
    fn of(decision: &Decision) -> Self {
        if decision.approved {
            Self::Approved
        } else {
            Self::Denied
        }
    }

    /// La décision est celle qui a tranché (la première).
    #[must_use]
    pub fn recorded(self) -> bool {
        self != Self::AlreadyDecided
    }

    #[must_use]
    pub fn approved(self) -> bool {
        self == Self::Approved
    }
}

/// Tranche un effet incertain : la décision passe au ledger, **jamais** dans une règle.
/// La transition est faite avant que le canal ne remette le tour en file : la reprise
/// trouve l'effet `completed` (rejoué), `planned` (relancé) ou la demande refusée.
async fn decide_uncertain_effect(
    s: &AgentServices,
    a: &penelope_hitl::ApprovalRequest,
    decision: &Decision,
) -> anyhow::Result<Decided> {
    use penelope_kernel::effects::UnknownDecision;
    use penelope_kernel::ids::EffectId;
    let ledger = match (decision.approved, decision.choice.as_str()) {
        (true, EFFECT_DONE) => UnknownDecision::MarkCompleted(json!({
            "statut": "fait",
            "note": "Le propriétaire a vérifié : cet appel avait bien eu lieu. Il n'est pas relancé.",
        })),
        (true, EFFECT_RETRY) => UnknownDecision::Retry,
        (false, _) => UnknownDecision::Ignore,
        (true, other) => anyhow::bail!(
            "effet incertain : choisir « {EFFECT_DONE} », « {EFFECT_RETRY} » ou « \
             {EFFECT_IGNORE} » (reçu « {other} ») ; en ligne de commande, `penelope approve \
             <id> --effect done|retry` ou `penelope deny <id>`"
        ),
    };
    let effect_id = a.payload["effect_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("demande {} sans effet", a.id.0))?
        .to_string();
    // Pas de règle, quelle que soit la fenêtre demandée.
    let recorded = Decision {
        window: PolicyWindow::Once,
        reason: decision.reason.clone().or_else(|| {
            (!decision.approved)
                .then(|| "effet incertain laissé tel quel, sans relance".to_string())
        }),
        ..decision.clone()
    };
    match s
        .approvals
        .decide_with_effect(
            a.id.as_str(),
            &recorded,
            Some((EffectId(effect_id.clone()), ledger)),
        )
        .await
    {
        Ok(_) => {
            s.events
                .append(TurnEventKind::ApprovalDecided.draft(json!({
                    "id": a.id.as_str(),
                    "approved": decision.approved,
                    "via": decision.via,
                    "window": "once",
                    "effect": effect_id,
                    "choice": decision.choice,
                })))
                .await?;
            Ok(Decided::of(decision))
        }
        Err(penelope_hitl::HitlError::AlreadyDecided { .. }) => Ok(Decided::AlreadyDecided),
        Err(e) => Err(e.into()),
    }
}

/// La règle de pouvoirs que la carte a proposée (#203), relue et revérifiée : la demande
/// est en base, et une règle illisible n'est jamais écrite.
fn power_grant_of(payload: &Value) -> Option<penelope_hitl::powers::PowerGrant> {
    serde_json::from_value::<penelope_hitl::powers::PowerGrant>(
        payload.get("judged")?.get("grant")?.clone(),
    )
    .ok()
    .filter(|g| g.readable())
}

/// Tranche une approbation : la première décision gagne, une fenêtre crée une règle.
pub async fn decide_approval(
    s: &AgentServices,
    approval_id: &str,
    decision: &Decision,
) -> anyhow::Result<Decided> {
    let mut session_scope = None;
    if let Some(a) = s.approvals.get(approval_id).await? {
        if a.kind == penelope_hitl::ApprovalKind::EffectUnknown {
            return decide_uncertain_effect(s, &a, decision).await;
        }
        // Une double confirmation ne prend pas de fenêtre de run ou de session (#445) :
        // « Pour cette session » y tranchait d'un clic et posait une règle sur un outil
        // destructif entier. « Toujours », lui, vaut toujours (décision 0026), sauf sur un
        // réglage sensible, que son plancher redemande quoi que dise une règle. Le refus
        // est ici, pas dans le canal : un bouton d'une ancienne carte n'y échappe pas.
        if a.state == penelope_hitl::ApprovalState::Pending
            && a.payload["double"] == Value::Bool(true)
            && decision.approved
        {
            let every_time = a.payload["every_time"] == Value::Bool(true);
            match decision.window {
                PolicyWindow::Once => {}
                PolicyWindow::Always if !every_time => {}
                PolicyWindow::Always => anyhow::bail!(
                    "demande {approval_id} sur un réglage sensible : elle s'autorise une \
                     fois, à chaque fois"
                ),
                PolicyWindow::Run | PolicyWindow::Session => anyhow::bail!(
                    "demande {approval_id} à double confirmation : elle s'autorise une fois \
                     ou « Toujours », jamais « pour cette session »"
                ),
            }
        }
        if decision.approved && decision.window == PolicyWindow::Session {
            session_scope = s.policies.session_scope(a.session_id.as_deref()).await?;
        }
    }
    match s.approvals.decide(approval_id, decision).await {
        Ok(a) => {
            // Une règle ne naît que d'un appel d'outil dont on a vu les arguments : une
            // demande sans arguments (budget, effet incertain…) n'ouvre jamais une
            // autorisation sur l'outil entier (#83, régression de #67).
            let rule_allowed = a.payload.get("arguments").is_some()
                && !matches!(
                    a.kind,
                    penelope_hitl::ApprovalKind::BudgetExceeded
                        | penelope_hitl::ApprovalKind::EffectUnknown
                );
            // « Toujours », « pour ce run », « pour cette session » : règle visible et
            // révocable dans `/policies`.
            let window_ref = match decision.window {
                PolicyWindow::Run => a.run_id.clone().or_else(|| a.session_id.clone()),
                // Une session de planification : la règle vaut pour la planification (#379).
                PolicyWindow::Session => session_scope,
                _ => None,
            };
            if decision.approved && decision.window != PolicyWindow::Once && rule_allowed {
                let window = if decision.window == PolicyWindow::Run && a.run_id.is_none() {
                    PolicyWindow::Session
                } else {
                    decision.window
                };
                // Un « toujours » est borné au contexte de l'appel (famille de commandes,
                // répertoire, remote), pas à l'outil entier (issue #67). Une liste
                // `a && b` en demande une par famille (issue #150).
                let patterns = arg_patterns(&a.subject, a.payload.get("arguments"));
                // Une commande sans famille, mais jugée (#203) : la règle porte sur les
                // pouvoirs que la carte a nommés, jamais sur la forme de la ligne.
                let grant = (patterns.is_empty() && a.subject == "shell_exec")
                    .then(|| power_grant_of(&a.payload))
                    .flatten();
                if let Some(mut grant) = grant {
                    grant.judged = Some(approval_id.to_string());
                    s.policies
                        .create_rule(
                            penelope_hitl::RuleScope::Tool,
                            Some(&a.subject),
                            None,
                            Some(grant.to_pattern()),
                            PolicyDecision::Auto,
                            window,
                            window_ref.as_deref(),
                        )
                        .await?;
                    s.approvals.note_powers_rule(approval_id).await?;
                }
                // Une commande sans famille (composée) : autorisée cette fois, jamais le
                // shell entier (issue #111).
                else if patterns.is_empty()
                    && matches!(a.subject.as_str(), "shell_exec" | "git_clone")
                {
                    tracing::info!(
                        approval = approval_id,
                        "appel sans motif sûr : autorisé une fois, sans règle"
                    );
                    s.approvals.note_rules(approval_id, 0).await?;
                } else {
                    // Sans motif (outils MCP), la règle porte sur l'outil : une seule.
                    let patterns: Vec<Option<Value>> = if patterns.is_empty() {
                        vec![None]
                    } else {
                        patterns.into_iter().map(Some).collect()
                    };
                    let created = patterns.len();
                    for pattern in patterns {
                        s.policies
                            .create_rule(
                                penelope_hitl::RuleScope::Tool,
                                Some(&a.subject),
                                server_of(&a.subject).as_deref(),
                                pattern,
                                PolicyDecision::Auto,
                                window,
                                window_ref.as_deref(),
                            )
                            .await?;
                    }
                    s.approvals.note_rules(approval_id, created).await?;
                }
            } else if !decision.approved && decision.window.creates_rule() && rule_allowed {
                let pattern = if a.subject == "git_clone" {
                    arg_pattern(&a.subject, a.payload.get("arguments"))
                } else {
                    None
                };
                if a.subject != "git_clone" || pattern.is_some() {
                    s.policies
                        .create_rule(
                            penelope_hitl::RuleScope::Tool,
                            Some(&a.subject),
                            server_of(&a.subject).as_deref(),
                            pattern,
                            PolicyDecision::Deny,
                            decision.window,
                            None,
                        )
                        .await?;
                }
            }
            s.events
                .append(TurnEventKind::ApprovalDecided.draft(json!({
                    "id": approval_id,
                    "approved": decision.approved,
                    "via": decision.via,
                    "window": decision.window.as_str(),
                })))
                .await?;
            Ok(Decided::of(decision))
        }
        // Déjà tranché par l'autre canal : la première décision gagne.
        Err(penelope_hitl::HitlError::AlreadyDecided { .. }) => Ok(Decided::AlreadyDecided),
        Err(e) => Err(e.into()),
    }
}

pub async fn request_resolution(
    approvals: &penelope_hitl::ApprovalStore,
    e: &penelope_kernel::effects::Effect,
) -> anyhow::Result<()> {
    approvals.create(penelope_hitl::ApprovalKind::EffectUnknown,
        e.tool.as_deref().unwrap_or(e.kind.as_str()),penelope_kernel::risk::RiskClass::Unknown,
        json!({"effect_id":e.id.as_str(),"request":e.request,"attempts":e.attempts,"call_id":e.step_id}),
        vec![EFFECT_DONE.into(), EFFECT_RETRY.into(), EFFECT_IGNORE.into()],
        e.session_id.as_deref(),e.run_id.as_deref(),false).await?;
    Ok(())
}

/// Le même verdict est utilisé par le chat, les étapes et les jobs.
pub async fn record_uncertain(
    effects: &penelope_kernel::effects::EffectLedger,
    approvals: &penelope_hitl::ApprovalStore,
    id: &penelope_kernel::ids::EffectId,
    error: &str,
) -> anyhow::Result<bool> {
    if !effects.uncertain(id, error).await? {
        return Ok(false);
    }
    notify_uncertain(effects, approvals, id).await?;
    Ok(true)
}

pub(crate) async fn notify_uncertain(
    effects: &penelope_kernel::effects::EffectLedger,
    approvals: &penelope_hitl::ApprovalStore,
    id: &penelope_kernel::ids::EffectId,
) -> anyhow::Result<()> {
    let e = effects
        .get(id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("effet absent"))?;
    request_resolution(approvals, &e).await?;
    Ok(())
}
