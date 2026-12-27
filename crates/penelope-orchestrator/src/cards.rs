//! Les cartes partagent les décisions du moteur avec la CLI et Telegram.
use penelope_app::services::Services;
use penelope_hitl::{ApprovalKind as Kind, ApprovalRequest, Decision};
use penelope_kernel::risk::PolicyWindow;
use serde_json::{Value, json};

fn choices(a: &ApprovalRequest) -> Vec<&'static str> {
    let p = &a.payload;
    if a.kind == Kind::BudgetExceeded && p["checkpoint"] == true {
        return vec!["once", "deny"];
    }
    match a.kind {
        Kind::EffectUnknown => return vec!["done", "retry", "deny"],
        Kind::BudgetExceeded => {
            let valid = match p["scope"].as_str() {
                Some("jour") => true,
                Some("run") => p["run_id"].as_str().or(a.run_id.as_deref()).is_some(),
                Some("session") | None => a.session_id.is_some(),
                _ => false,
            };
            return if valid
                && p["budget"] == true
                && p["spent"].is_number()
                && p["limit"].is_number()
            {
                vec!["plus5", "plus20", "deny"]
            } else {
                vec!["deny"]
            };
        }
        Kind::MemoryProposal
            if p["contradiction"] == true
                && p["quand"].as_str().is_some_and(|v| !v.trim().is_empty()) =>
        {
            return vec!["once", "exception", "deny"];
        }
        _ => {}
    }
    let mut out = vec!["once"];
    if a.kind == Kind::ToolCall
        && p["arguments"].is_object()
        && p["every_time"] != true
        && p["checkpoint"] != true
        && a.subject != "workflow_start"
        && !penelope_agent::always_creates_no_rule(&a.subject, p.get("arguments"))
    {
        if p["double"] != true {
            if a.run_id.is_some() {
                out.push("run")
            } else if a.session_id.is_some() {
                out.push("session")
            }
        }
        out.push("always");
    }
    out.push("deny");
    out
}

pub async fn cards(s: &Services, p: &Value) -> anyhow::Result<Value> {
    let list = if let Some(id) = p["id"].as_str() {
        s.approvals.get(id).await?.into_iter().collect::<Vec<_>>()
    } else {
        s.approvals.pending(50).await?
    };
    let mut cards = Vec::new();
    for a in list {
        if a.state != penelope_hitl::ApprovalState::Pending || a.expires_at <= s.clock.now_rfc3339()
        {
            continue;
        }
        let mut v = serde_json::to_value(&a)?;
        v["actions"] = json!(choices(&a));
        v["patterns"] = json!(penelope_agent::arg_patterns(
            &a.subject,
            a.payload.get("arguments")
        ));
        if let Some(sid) = &a.session_id {
            v["scheduled"] = json!(
                s.kv_get(&penelope_hitl::policy::schedule_key(sid))
                    .await?
                    .is_some()
            );
        }
        cards.push(v);
    }
    Ok(json!({"cards":cards}))
}

pub async fn decision(s: &Services, id: &str, action: &str, p: &Value) -> anyhow::Result<Decision> {
    let a = s
        .approvals
        .get(id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Demande absente"))?;
    anyhow::ensure!(
        a.state == penelope_hitl::ApprovalState::Pending && choices(&a).contains(&action),
        "Choix indisponible"
    );
    anyhow::ensure!(
        action == "deny"
            || (action == "once" && a.payload["double"] != true)
            || p["confirmed"] == true,
        "Confirmation requise"
    );
    let mut d = Decision::approve_once("ui");
    match action {
        "deny" => d = Decision::deny("ui", p["reason"].as_str().map(String::from)),
        "always" => d = Decision::approve_always("ui"),
        "session" => d.window = PolicyWindow::Session,
        "run" => d.window = PolicyWindow::Run,
        "done" => d.choice = penelope_agent::EFFECT_DONE.into(),
        "retry" => d.choice = penelope_agent::EFFECT_RETRY.into(),
        "exception" => d.choice = "memory_as_exception".into(),
        "plus5" | "plus20" => d.choice = action.into(),
        _ => {}
    }
    Ok(d)
}

pub async fn budget_card(
    ctx: &crate::Context,
    a: &ApprovalRequest,
    decision: &Decision,
) -> anyhow::Result<bool> {
    if !decision.approved {
        return Ok(false);
    }
    let s = &ctx.services;
    let p = &a.payload;
    let amount = match decision.choice.as_str() {
        "plus5" => 5.0,
        "plus20" => 20.0,
        _ => anyhow::bail!("Montant invalide"),
    };
    let raised = p["spent"]
        .as_f64()
        .unwrap_or_default()
        .max(p["limit"].as_f64().unwrap_or_default())
        + amount;
    match p["scope"].as_str() {
        Some("jour") => {
            s.budget.raise_daily(raised).await?;
        }
        Some("run") => {
            let run = p["run_id"]
                .as_str()
                .or(a.run_id.as_deref())
                .ok_or_else(|| anyhow::anyhow!("Exécution absente"))?;
            s.budget.raise_run(run, raised).await?;
            crate::workflow::control(ctx, run, &penelope_workflow::Control::Resume).await?;
        }
        _ => {
            let sid = a
                .session_id
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("Session absente"))?;
            s.sessions.set_budget(sid, Some(raised)).await?;
            return Ok(true);
        }
    }
    Ok(false)
}
