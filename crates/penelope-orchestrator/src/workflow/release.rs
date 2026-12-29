//! Le passage d'un run en autonomie ou sous supervision (#546), le même par la CLI, la RPC
//! et l'outil `workflow_control`.
//!
//! ```text
//!  carte en attente du run, d'un sous-run ou de leur mission
//!    │ appel d'outil simple, arguments visibles et intacts, sans hook ?
//!    │ la politique, refaite maintenant, répond-elle `Auto` par une règle ?
//!    ├─ oui : la carte est levée au nom de la règle (`rule:<id>`)
//!    └─ non : elle attend le propriétaire
//! ```
//!
//! L'autonomie n'autorise rien : elle évite seulement d'attendre un accord que le
//! propriétaire a déjà donné par une règle, posée après la carte. La levée ne vaut pas
//! accord non plus : à la reprise, l'appel repasse la politique et les hooks, et une règle
//! révoquée entre-temps donne une nouvelle carte (`CallScope::covers`).

use super::*;
use penelope_agent::{CallScope, ToolExecutor, VerdictLayer};
use penelope_hitl::{ApprovalRequest, Decision};
use penelope_kernel::turn::TurnKind;

/// Fixe le mode d'un run actif. Rend les cartes levées (`released`) et celles qui
/// attendent encore (`pending`). Repasser sous supervision ne lève rien.
pub async fn set_autonomy(d: &Context, run_id: &str, autonomous: bool) -> anyhow::Result<Value> {
    let s = &d.services;
    // Refuse un run inconnu ou terminé avant d'écrire son mode.
    pending_for_run(s, run_id).await?;
    penelope_app::autonomy::set(s, run_id, autonomous).await?;
    let released = match autonomous {
        true => release(d, run_id).await?,
        false => Vec::new(),
    };
    Ok(json!({
        "run": run_id,
        "autonomous": autonomous,
        "released": released,
        "pending": pending_for_run(s, run_id).await?,
    }))
}

async fn release(d: &Context, run_id: &str) -> anyhow::Result<Vec<String>> {
    let s = &d.services;
    let Some(root) = s.runs.get(run_id).await? else {
        return Ok(Vec::new());
    };
    let runs = watch::family(s, &root).await?;
    let mut out = Vec::new();
    for (a, run) in watch::asked_by(s, &runs).await? {
        let Some(rule) = rule_for(d, &a, run).await? else {
            continue;
        };
        let by_rule = Decision::approve_once(&format!("{}{rule}", penelope_agent::BY_RULE));
        let decided = penelope_agent::decide_approval(&d.agent, a.id.as_str(), &by_rule).await?;
        // Le propriétaire a pu trancher pendant l'examen : sa décision gagne.
        if decided.recorded() {
            tracing::info!(approval = %a.id, run = %run.id, %rule, "carte levée par une règle");
            resume(d, &a, run).await?;
            out.push(a.id.to_string());
        }
    }
    Ok(out)
}

/// La règle du propriétaire qui autorise aujourd'hui l'appel de cette carte, s'il y en a une.
async fn rule_for(d: &Context, a: &ApprovalRequest, run: &Run) -> anyhow::Result<Option<String>> {
    let args = &a.payload["arguments"];
    // Une double confirmation, un réglage sensible ou un hook demandent le propriétaire
    // lui-même. Des arguments masqués ou sans empreinte ne disent pas ce qui partirait.
    if a.kind != ApprovalKind::ToolCall
        || a.payload["double"] == json!(true)
        || a.payload["every_time"] == json!(true)
        || penelope_agent::asked_by_hook(a)
        || a.payload["args_digest"] != json!(penelope_agent::args_digest(args))
    {
        return Ok(None);
    }
    let Some(session) = a.session_id.as_deref() else {
        return Ok(None);
    };
    let mut workspaces: Vec<_> = run.workdir.iter().map(std::path::PathBuf::from).collect();
    workspaces.extend(penelope_executor::executor::default_workspaces(&d.services));
    let exec = executor(d, session, a.run_id.clone(), workspaces);
    let info = exec.describe_call(&a.subject, args).await;
    if info.effective_name != a.subject || info.risk != a.risk {
        return Ok(None);
    }
    let scope = CallScope {
        session,
        run: a.run_id.as_deref(),
    };
    let verdict = scope.preview(&d.agent, &exec, &info, args).await?;
    Ok(match verdict.layer {
        VerdictLayer::Rule { id } if verdict.decision == PolicyDecision::Auto => Some(id),
        _ => None,
    })
}

/// Un exécuteur qui ne sert qu'à décrire des appels à la politique.
pub(super) fn executor(
    d: &Context,
    session: &str,
    run_id: Option<String>,
    workspaces: Vec<std::path::PathBuf>,
) -> NativeToolExecutor {
    let mut exec = NativeToolExecutor::new(
        d.services.clone(),
        ToolEnv {
            session_id: session.to_string(),
            in_workflow: run_id.is_some(),
            run_id,
            origin: penelope_app::helpers::owner_origin_of(&d.services),
            workspaces,
            turn_model: None,
        },
    );
    exec.mcp = d.workflows.ports.mcp.get();
    exec
}

/// Relance ce qui attendait la carte : le pilote pour une étape, la file des tours pour une
/// mission. Un sous-agent lit la décision lui-même.
async fn resume(d: &Context, a: &ApprovalRequest, run: &Run) -> anyhow::Result<()> {
    let s = &d.services;
    if a.run_id.is_some() {
        d.workflows.wake();
        return Ok(());
    }
    let child = penelope_executor::jobs::child_approval_key(a.id.as_str());
    let (None, Some(session)) = (s.kv_get(&child).await?, a.session_id.as_deref()) else {
        return Ok(());
    };
    let origin = origin_of(s, &run.id).await;
    s.turns
        .enqueue(
            session,
            TurnKind::Resume,
            json!({"approval_id": a.id.as_str(), "origin": origin.to_value()}),
            Some(format!("resume:{}", a.id)),
            10,
        )
        .await?;
    d.bus.notify_enqueued();
    Ok(())
}
