//! Étapes `shell` et `tool`, via le ledger d'effets.

use super::*;

/// `shell` : commande dans le workspace du run, via le ledger d'effets.
pub(super) async fn shell_step(ctx: &StepCtx<'_>) -> anyhow::Result<StepOutcome> {
    let s = ctx.s();
    let cfg = s.config.config();
    let step = ctx.step;
    let Some(raw) = step.command_for_os(s.platform.os_name()) else {
        return Ok(done(
            StepResult::Error,
            json!({"error": format!("pas de commande pour {}", s.platform.os_name())}),
        ));
    };
    let command = ctx.render_command(&raw).await;
    let workdir = ctx.workdir();
    let mut roots = vec![workdir.clone()];
    roots.extend(penelope_executor::executor::default_workspaces(s));
    let cwd = match penelope_tools::fs::resolve(&ctx.render(&step.cwd).await, &roots) {
        // Valider les liens sur le chemin réel, puis garder la racine du run
        // pour le ledger et les exclusions du profil (/tmp, /private/tmp sur Mac).
        Ok(path) => match penelope_tools::fs::resolve("", &roots)
            .ok()
            .and_then(|root| path.strip_prefix(root).ok())
        {
            Some(rel) if rel.as_os_str().is_empty() => workdir,
            Some(rel) => workdir.join(rel),
            None => path,
        },
        Err(_) => {
            return Ok(done(
                StepResult::Blocked,
                json!({"error":"répertoire hors des workspaces autorisés"}),
            ));
        }
    };
    let network = cfg.sandbox.shell_network || step.network;
    let args = json!({"command": command, "cwd": cwd.to_string_lossy(), "network": network});
    // Une ouverture globale du réseau ne fait pas partie du plan approuvé.
    let covered = (!network || step.network) && (step.quote || !raw.contains("{{"));
    if let Some(reason) = shell_refusal(ctx, args, covered).await? {
        return Ok(done(StepResult::Blocked, json!({"error":reason})));
    }
    let timeout = step
        .timeout_ms
        .map(Duration::from_millis)
        .unwrap_or(SHELL_TIMEOUT);
    let effect = EffectSpec::new(
        penelope_kernel::effects::EffectKind::Shell,
        "shell",
        json!({"command": command, "cwd": cwd.to_string_lossy()}),
    )
    .run(&ctx.run.id)
    .session(&ctx.run.session_id)
    .step(&step.id)
    .attempt(ctx.attempt);
    // Avec le réseau, déclaré ou ouvert par `sandbox.shell_network`, la sortie peut venir
    // d'ailleurs, et passe aux étapes suivantes. Posé avant la commande, pour tenir après un
    // arrêt.
    if network {
        penelope_vault::turn_trust::mark_run(s, &ctx.run.id, "shell_exec").await?;
    }
    let value = match s.effects.plan(effect).await? {
        Planned::Replayed(v) => v,
        Planned::Ignored => {
            return Ok(done(
                StepResult::Blocked,
                json!({"error":"action ignorée par le propriétaire"}),
            ));
        }
        Planned::InFlight(_) => return Ok(StepOutcome::Waiting("commande en cours".into())),
        Planned::NeedsDecision(id) => {
            return Ok(StepOutcome::Waiting(format!(
                "décision requise pour l'effet {id}"
            )));
        }
        Planned::Fresh(id) => {
            s.effects.dispatching(&id).await?;
            // Réseau déclaré par l'étape, visible dans l'aperçu validé au lancement (#106).
            let profile = penelope_tools::shell::profile_with_denied_reads(
                &cfg.sandbox.default_profile,
                &cwd,
                network,
                &penelope_executor::executor::denied_reads(s),
            );
            let _ = std::fs::create_dir_all(&cwd);
            match penelope_tools::shell::exec(
                &s.platform.processes,
                &command,
                penelope_tools::shell::ExecOptions {
                    profile: Some(&profile),
                    cwd: Some(&cwd),
                    timeout,
                    max_output_bytes: cfg.tools.max_output_bytes,
                    shell: penelope_executor::executor::shell_override(&cfg.tools.shell),
                    cancel: Some(ctx.cancel),
                    env: Vec::new(),
                    tee: None,
                    keyboard: None,
                },
            )
            .await
            {
                Ok(out) => {
                    let v = out.to_json();
                    s.effects.complete(&id, v.clone()).await?;
                    v
                }
                Err(e) => {
                    if e.uncertain() {
                        if penelope_agent::record_uncertain(
                            &s.effects,
                            &s.approvals,
                            &id,
                            &e.to_string(),
                        )
                        .await?
                        {
                            return Ok(StepOutcome::Waiting(format!(
                                "décision requise pour l'effet {id}"
                            )));
                        }
                    } else {
                        s.effects.fail(&id, e.to_string()).await?;
                    }
                    return Ok(done(StepResult::Failure, json!({"error": e.to_string()})));
                }
            }
        }
    };
    if value["statut"] == "fait" && value.get("exitCode").is_none() {
        return Ok(done(StepResult::Success, value));
    }
    let code = value["exitCode"].as_i64().unwrap_or(-1) as i32;
    let ok = step.success_exit_codes.contains(&code);
    let mut out = json!({"stdout": value["stdout"], "stderr": value["stderr"], "exitCode": code});
    // Réseau coupé : l'échec le dit, au lieu d'être relancé à l'identique (#106).
    if !ok
        && !network
        && cfg.sandbox.default_profile != "full"
        && penelope_tools::shell::looks_like_network_failure(
            &command,
            code,
            value["stdout"].as_str().unwrap_or_default(),
            value["stderr"].as_str().unwrap_or_default(),
        )
    {
        out["note"] = json!(
            "Réseau coupé pour cette étape par le bac à sable : elle ne déclare pas \
             `network: true` (sandbox.shell_network est fermé)."
        );
    }
    Ok(done(
        if ok {
            StepResult::Success
        } else {
            StepResult::Failure
        },
        out,
    ))
}

/// Le plan couvre le gabarit du snapshot, les variables citées et le réseau déclaré.
/// Il ne peut lever ni un refus ni une demande de règle, de mode ou de hook (#545).
async fn shell_refusal(
    ctx: &StepCtx<'_>,
    args: Value,
    covered: bool,
) -> anyhow::Result<Option<String>> {
    use penelope_agent::{CallScope, Gated, ToolExecutor, VerdictLayer};
    let exec = ctx.executor().await;
    let scope = CallScope {
        session: &ctx.run.session_id,
        run: Some(&ctx.run.id),
    };
    let call = penelope_llm::types::ToolCall {
        id: visit_key("shell", ctx.run, &ctx.step.id),
        name: "shell_exec".into(),
        arguments: args,
    };
    let info = exec.describe_call(&call.name, &call.arguments).await;
    Ok(
        match scope.authorize(&ctx.d.agent, &exec, call, info).await? {
            Gated::Refused(_, reason) => Some(reason),
            Gated::Go {
                rewritten_by: Some(_),
                ..
            } => Some("Commande modifiée par un hook hors du plan validé.".into()),
            Gated::Go { verdict, .. }
                if verdict.decision == PolicyDecision::Auto
                    || (covered
                        && verdict.layer == VerdictLayer::Default
                        && verdict.decision == PolicyDecision::Ask) =>
            {
                None
            }
            Gated::Go { verdict, .. } => Some(format!(
                "Commande non autorisée par le plan. {}",
                verdict.reason
            )),
        },
    )
}

/// `tool` : outil natif ou MCP, politique et approbation comme en conversation.
pub(super) async fn tool_step(ctx: &StepCtx<'_>) -> anyhow::Result<StepOutcome> {
    let s = ctx.s();
    let step = ctx.step;
    let args = ctx.render_json(&step.args).await;
    let args = if args.is_null() { json!({}) } else { args };
    let exec = ctx.executor().await;
    use penelope_agent::ToolExecutor;
    // Même forme qu'en conversation : `cd <workspace> && …` porte son `cwd` (#123).
    let args = exec.normalise_call(&step.tool, &args).unwrap_or(args);
    let info = exec.describe_call(&step.tool, &args).await;
    let call_id = format!(
        "wf-{}-{}-{}-{}",
        ctx.run.id, step.id, ctx.run.iterations, ctx.attempt
    );
    // Arguments vérifiés avant toute carte : une étape qui ne pourrait pas aboutir échoue
    // sans rien demander au propriétaire (issue #117).
    if let Err(e) = exec.precheck(&step.tool, &args).await {
        return Ok(done(StepResult::Error, json!({"error": e.for_model()})));
    }

    let prior = s
        .approvals
        .find_for_call(&ctx.run.session_id, &call_id)
        .await?;
    if let Some(a) = &prior {
        match a.state {
            ApprovalState::Pending => {
                send_approval_once(ctx, a.id.as_str()).await;
                return Ok(StepOutcome::Waiting(format!("approbation {}", a.id)));
            }
            ApprovalState::Approved => {}
            _ => {
                return Ok(done(
                    StepResult::Failure,
                    json!({"error":"appel refusé par le propriétaire"}),
                ));
            }
        }
    }
    let scope = penelope_agent::CallScope {
        session: &ctx.run.session_id,
        run: Some(&ctx.run.id),
    };
    let call = penelope_llm::types::ToolCall {
        id: call_id.clone(),
        name: step.tool.clone(),
        arguments: args,
    };
    let (args, info, effective, verdict) =
        match scope.authorize(&ctx.d.agent, &exec, call, info).await? {
            penelope_agent::Gated::Refused(_, reason) => {
                return Ok(done(StepResult::Failure, json!({"error":reason})));
            }
            penelope_agent::Gated::Go {
                call,
                info,
                args,
                verdict,
                ..
            } => (call.arguments, info, args, verdict),
        };
    if verdict.decision == PolicyDecision::Deny {
        return Ok(done(
            StepResult::Failure,
            json!({"error":format!("refusé par la politique : {}", verdict.reason)}),
        ));
    }
    if verdict.decision != PolicyDecision::Auto
        && !prior
            .as_ref()
            .is_some_and(|a| scope.covers(a, &info, &effective, &args, &verdict))
    {
        let approval = s
            .approvals
            .create(
                ApprovalKind::ToolCall,
                &info.effective_name,
                info.risk,
                json!({
                    "tool": info.effective_name,
                    "arguments": penelope_observe::redact_json(&effective),
                    "args_digest": penelope_agent::args_digest(&effective),
                    "reason": verdict.reason,
                    "double": verdict.decision == PolicyDecision::AskTwice,
                    "every_time": verdict.layer == penelope_agent::VerdictLayer::SensitiveConfig,
                    "call_id": call_id,
                    "run": ctx.run.id,
                    "step": step.id,
                }),
                vec!["Autoriser".into(), "Refuser".into()],
                Some(scope.session),
                scope.run,
                false,
            )
            .await?;
        send_approval_once(ctx, approval.id.as_str()).await;
        return Ok(StepOutcome::Waiting(format!("approbation {}", approval.id)));
    }

    let effect = EffectSpec::new(
        penelope_agent::effect_kind(&info.effective_name),
        info.effective_name.clone(),
        args.clone(),
    )
    .run(&ctx.run.id)
    .session(&ctx.run.session_id)
    .step(&call_id)
    .idempotent(info.idempotent);
    let (ok, value, text) = match s.effects.plan(effect).await? {
        Planned::Replayed(v) => (true, v, String::new()),
        Planned::Ignored => {
            return Ok(done(
                StepResult::Blocked,
                json!({"error":"action ignorée par le propriétaire"}),
            ));
        }
        Planned::InFlight(_) => return Ok(StepOutcome::Waiting("appel en cours".into())),
        Planned::NeedsDecision(id) => {
            return Ok(StepOutcome::Waiting(format!(
                "décision requise pour l'effet {id}"
            )));
        }
        Planned::Fresh(id) => {
            s.effects.dispatching(&id).await?;
            let call = exec.execute(&step.tool, &args);
            let outcome = match step.timeout_ms {
                None => call.await,
                Some(ms) => match tokio::time::timeout(Duration::from_millis(ms), call).await {
                    Ok(r) => r,
                    Err(_) => {
                        ctx.cancel.cancel();
                        Err(penelope_tools::ToolError::Timeout(ms))
                    }
                },
            };
            match outcome {
                Ok(o) if !o.is_error => {
                    s.effects.complete(&id, o.value.clone()).await?;
                    (true, o.value, o.text)
                }
                Ok(o) => {
                    s.effects.fail(&id, o.text.clone()).await?;
                    (false, o.value, o.text)
                }
                Err(e) => {
                    if e.uncertain() {
                        if penelope_agent::record_uncertain(
                            &s.effects,
                            &s.approvals,
                            &id,
                            &e.to_string(),
                        )
                        .await?
                        {
                            return Ok(StepOutcome::Waiting(format!(
                                "décision requise pour l'effet {id}"
                            )));
                        }
                    } else {
                        s.effects.fail(&id, e.to_string()).await?;
                    }
                    if matches!(e, penelope_tools::ToolError::Timeout(_)) {
                        return Ok(done(StepResult::Timeout, json!({"error":e.to_string()})));
                    }
                    (false, Value::Null, e.to_string())
                }
            }
        }
    };
    let structured = value
        .get("structuredContent")
        .cloned()
        .unwrap_or(Value::Null);
    let mut output = json!({"data": value, "text": text});
    if !structured.is_null() {
        output["structuredContent"] = structured;
    }
    if !ok {
        output["error"] = json!(text);
    }
    Ok(done(
        if ok {
            StepResult::Success
        } else {
            StepResult::Failure
        },
        output,
    ))
}
