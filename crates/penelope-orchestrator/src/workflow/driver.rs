//! Pilote : les runs actifs avancent étape par étape, dans leur budget.

use super::*;

/// Boucle du pilote : admet les runs en file, pilote les runs actifs.
pub async fn driver_loop(d: Context) {
    // Les sous-agents d'enfants lancés avant le redémarrage : rattachés, lus ou perdus
    // (#395).
    crate::workflow::child::reattach_all(&d).await;
    // Ce qui nomme encore `tache` ou `build-verify` (#425) : dit, jamais supprimé.
    super::step_mission::retired_report(&d.services).await;
    while !d.handle.is_shutting_down() {
        if let Err(e) = drive_all(&d).await {
            tracing::warn!(error = %e, "pilote de workflows");
        }
        tokio::select! {
            _ = d.workflows.wake.notified() => {}
            _ = tokio::time::sleep(POLL) => {}
        }
    }
}

/// Un passage : chaque run actif non piloté part dans sa propre tâche.
pub async fn drive_all(d: &Context) -> anyhow::Result<usize> {
    {
        let _guard = d.workflows.admission.lock().await;
        admit_held(d).await?;
    }
    credits::resume_due(d).await?;
    let mut started = 0;
    for run in d.services.runs.list(Some(RunState::Running), 500).await? {
        if d.workflows.is_driving(&run.id) {
            continue;
        }
        started += 1;
        let d2 = d.clone();
        tokio::spawn(async move {
            if let Err(e) = drive(&d2, &run.id).await {
                tracing::warn!(run = %run.id, error = %e, "run interrompu");
            }
        });
    }
    Ok(started)
}

/// Admet les runs mis en file dès qu'une place se libère.
async fn admit_held(d: &Context) -> anyhow::Result<()> {
    let s = &d.services;
    for run in s.runs.waiters().await? {
        let Some(wf) = workflow_of(s, &run).await else {
            continue;
        };
        s.runs
            .admit_waiter(&run, wf.settings.concurrency.max_concurrent)
            .await?;
    }
    Ok(())
}

/// Pilote un run jusqu'à ce qu'il attende, s'arrête ou finisse.
pub async fn drive(d: &Context, run_id: &str) -> anyhow::Result<RunState> {
    let Some(cancel) = d.workflows.claim(run_id) else {
        return Ok(RunState::Running);
    };
    struct Claim<'a>(&'a State, &'a str);
    impl Drop for Claim<'_> {
        fn drop(&mut self) {
            self.0.release(self.1);
        }
    }
    let _claim = Claim(&d.workflows, run_id);
    // La machine ne s'endort pas pendant qu'un run avance (#228) : l'assertion tombe dès
    // qu'il attend, s'arrête ou finit.
    let awake = penelope_app::helpers::keep_awake(&d.services, &format!("run {run_id}"));
    // Tout ce que le run journalise porte son identifiant (issue #103).
    let result = {
        use tracing::Instrument;
        drive_claimed(d, run_id, &cancel)
            .instrument(tracing::info_span!("run", run = run_id))
            .await
    };
    drop(awake);
    result
}

async fn drive_claimed(
    d: &Context,
    run_id: &str,
    cancel: &CancelToken,
) -> anyhow::Result<RunState> {
    let s = &d.services;
    loop {
        let Some(run) = s.runs.get(run_id).await? else {
            anyhow::bail!("run {run_id} introuvable");
        };
        if run.state != RunState::Running || cancel.is_cancelled() {
            return Ok(run.state);
        }
        let Some(wf) = workflow_of(s, &run).await else {
            return finish(d, &run, RunState::Failed, "workflow retiré du registre").await;
        };
        let (run, budget, limit) = limits_now(s, run, &wf).await?;
        if limit != Limit::Ok {
            // Sa mission attend avec lui, ou rend d'abord son résultat (#456).
            let reason = limit_reason(&limit, &run, &budget);
            if let Some(state) = super::step_mission::on_limit(d, &run, &wf, reason).await? {
                return Ok(state);
            }
        }
        let Some(step_id) = run.current_step.clone() else {
            return finish(
                d,
                &run,
                RunState::Blocked,
                "étape absente : reprise manuelle nécessaire",
            )
            .await;
        };
        let Some(step) = wf.step(&step_id).cloned() else {
            return finish(
                d,
                &run,
                RunState::Failed,
                &format!("étape `{step_id}` absente"),
            )
            .await;
        };

        let outcome = execute_with_retry(d, &run, &wf, &step, cancel).await?;
        let (result, output) = match outcome {
            StepOutcome::Waiting(why) => {
                tracing::debug!(run = %run.id, step = %step.id, %why, "étape en attente");
                return Ok(RunState::Running);
            }
            StepOutcome::Done { result, output } => (result, output),
        };
        if cancel.is_cancelled() {
            // Pause ou annulation du **run** pendant l'étape : son résultat n'est pas
            // enregistré. Un délai d'étape, lui, est un résultat comme un autre (#56).
            let state = s.runs.get(run_id).await?.map(|r| r.state);
            return Ok(state.unwrap_or(RunState::Cancelled));
        }

        let metadata = session_metadata(s, &run.session_id).await;
        let eval = EvalContext {
            step_result: &result,
            step_output: &output,
            metadata: &metadata,
        };
        let next = choose(&step.transitions, &eval);
        let next = if step.kind == "mission"
            && (result == StepResult::Blocked || (next == DONE && !result.is_ok()))
        {
            BLOCKED.to_string()
        } else {
            next
        };
        // Un arrêt voulu par le workflow dit sa raison (tag de sa transition) : « limite de
        // reprises atteinte », « arrêt demandé par le propriétaire » (#191).
        let stop_reason = step
            .transitions
            .iter()
            .find(|t| penelope_workflow::conditions::evaluate(&t.condition, &eval))
            .filter(|t| t.goto == BLOCKED && !t.tag.is_empty())
            .map(|t| t.tag.clone());
        // Sortie d'un sous-groupe par sa transition taguée : la boucle s'arrête là.
        if let Some(tag) = penelope_workflow::validate::escape_tag(&wf, &step, &next) {
            let _ = s
                .events
                .append(
                    EventDraft::new(
                        "workflow.subgroup_exited",
                        json!({"run": run.id, "group": step.sub_group, "tag": tag, "from": step.id, "to": next}),
                    )
                    .session(&run.session_id),
                )
                .await;
        }
        // Une boucle qui recommence dit ce qui la retient : les critères non cochés d'une
        // transition `metadata_all_in` écartée (issue #137).
        let unmet: Vec<String> = step
            .transitions
            .iter()
            .take_while(|t| t.goto != next)
            .flat_map(|t| penelope_workflow::conditions::unmet_items(&t.condition, &metadata))
            .collect();
        if !unmet.is_empty() {
            tracing::info!(run = %run.id, step = %step.id, next = %next, ?unmet, "transition retenue");
        }
        let phase = wf.step(&next).map(|n| n.phase.as_str());
        let run = s
            .runs
            .advance_visit(&run, &step.id, &result, output.clone(), &next, phase)
            .await?;
        let _ = s
            .events
            .append(
                EventDraft::new(
                    "workflow.step",
                    json!({"run": run.id, "step": step.id, "result": result.as_str(),
                           "next": next, "unmet": unmet}),
                )
                .session(&run.session_id),
            )
            .await;
        progress(d, &run, &wf, Some((&step, &result))).await;
        if next == DONE {
            return finish(d, &run, RunState::Done, "").await;
        }
        if next == BLOCKED {
            let reason = match stop_reason {
                Some(tag) => format!("`{}` → {} : {tag}", step.id, result.as_str()),
                None => format!(
                    "aucune transition de `{}` ne convient au résultat `{}`",
                    step.id,
                    result.as_str()
                ),
            };
            return finish(d, &run, RunState::Blocked, &reason).await;
        }
    }
}

/// Temps passé à attendre le propriétaire (étapes `user`), attente en cours comprise. La
/// borne de durée d'un run mesure son travail, pas le temps que prend une décision
/// humaine : un gate de production approuvé le lendemain reste approuvable (#193).
pub(super) async fn owner_wait_ms(s: &Services, run: &Run, wf: &Workflow) -> i64 {
    let prefix = format!("wf.waited.{}.%", run.id);
    let answered: i64 = s
        .store
        .read(move |c| {
            Ok(c.query_row(
                "SELECT COALESCE(SUM(CAST(v AS INTEGER)), 0) FROM kv WHERE k LIKE ?1",
                [prefix],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap_or(0);
    let current = match run.current_step.as_deref().and_then(|id| wf.step(id)) {
        Some(step) if matches!(step.kind.as_str(), "user" | "mission") => {
            asked_since(s, run, &step.id)
                .await
                .map_or(0, |at| (s.clock.now_ms() - at).max(0))
        }
        _ => 0,
    };
    answered + current
}

/// Quand la question de la visite courante d'une étape `user` est partie.
pub(super) async fn asked_since(s: &Services, run: &Run, step_id: &str) -> Option<i64> {
    s.kv_get(&visit_key("asked_at", run, step_id))
        .await
        .ok()
        .flatten()?
        .parse()
        .ok()
}

/// Exécute une étape, avec relances (`retry`) sur échec.
async fn execute_with_retry(
    d: &Context,
    run: &Run,
    wf: &Workflow,
    step: &Step,
    cancel: &CancelToken,
) -> anyhow::Result<StepOutcome> {
    let s = &d.services;
    let checkpoint = format!("wf.checkpoint.{}", run.id);
    if let Some(raw) = s.kv_get(&checkpoint).await? {
        let saved: Checkpoint = serde_json::from_str(&raw)?;
        match saved {
            Checkpoint::Result { result, output } => return Ok(done(result, output)),
            Checkpoint::Retry { due_ms } if due_ms > s.clock.now_ms() => {
                return Ok(StepOutcome::Waiting("relance programmée".into()));
            }
            Checkpoint::Retry { .. } => {}
        }
    }
    let attempt_key = visit_key("attempt", run, &step.id);
    let mut attempt: u32 = s
        .kv_get(&attempt_key)
        .await?
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    loop {
        // Jeton propre à l'étape : son délai n'annule pas le run (issue #56).
        let step_cancel = cancel.child();
        let ctx = StepCtx {
            d,
            run,
            wf,
            step,
            attempt,
            cancel: &step_cancel,
        };
        let outcome = execute_step(&ctx).await?;
        let retry = step.retry.unwrap_or_default();
        match &outcome {
            StepOutcome::Done { result, .. }
                if !result.is_ok()
                    && matches!(result, StepResult::Failure | StepResult::Error)
                    && attempt < retry.max =>
            {
                attempt += 1;
                let backoff = retry
                    .backoff_ms
                    .saturating_mul(1 << (attempt - 1).min(6))
                    .min(300_000);
                let due_ms = s.clock.now_ms().saturating_add(backoff as i64);
                save_checkpoint(
                    s,
                    run,
                    Checkpoint::Retry { due_ms },
                    Some((attempt_key.clone(), attempt)),
                )
                .await?;
                if backoff >= 1000 {
                    return Ok(StepOutcome::Waiting("relance programmée".into()));
                }
                // L'attente écoute la pause et l'annulation : jusqu'à 300 s sans rien
                // regarder, c'était un run qu'on ne pouvait plus arrêter (issue #57).
                let deadline = tokio::time::Instant::now() + Duration::from_millis(backoff);
                while tokio::time::Instant::now() < deadline {
                    if cancel.is_cancelled() {
                        return Ok(outcome);
                    }
                    tokio::time::sleep_until(
                        deadline.min(tokio::time::Instant::now() + Duration::from_millis(200)),
                    )
                    .await;
                }
            }
            StepOutcome::Done { result, output } if !cancel.is_cancelled() => {
                save_checkpoint(
                    s,
                    run,
                    Checkpoint::Result {
                        result: result.clone(),
                        output: output.clone(),
                    },
                    None,
                )
                .await?;
                return Ok(outcome);
            }
            _ => return Ok(outcome),
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
enum Checkpoint {
    Retry { due_ms: i64 },
    Result { result: StepResult, output: Value },
}

async fn save_checkpoint(
    s: &Services,
    run: &Run,
    state: Checkpoint,
    attempt: Option<(String, u32)>,
) -> anyhow::Result<()> {
    let key = format!("wf.checkpoint.{}", run.id);
    let value = serde_json::to_string(&state)?;
    let visit = run.visit();
    s.store
        .write(move |tx| {
            visit.ensure_active(tx)?;
            if let Some((key, n)) = attempt {
                penelope_store::kv_set(tx, &key, &n.to_string())?;
            }
            penelope_store::kv_set(tx, &key, &value)
        })
        .await?;
    Ok(())
}

/// Termine un run : état, carte, réveil du parent.
pub(super) async fn finish(
    d: &Context,
    run: &Run,
    state: RunState,
    reason: &str,
) -> anyhow::Result<RunState> {
    let s = &d.services;
    let current = s.runs.get(&run.id).await?;
    let unexplained = current
        .as_ref()
        .is_some_and(|r| r.error.as_deref().unwrap_or_default().is_empty());
    // L'état déjà posé (`advance` a pu bloquer le run) n'est pas réécrit ; sa raison, si
    // le run n'en a pas encore, l'est (#220).
    if current.map(|r| r.state) != Some(state) || (unexplained && !reason.is_empty()) {
        s.runs
            .transition(run, state, (!reason.is_empty()).then_some(reason))
            .await?;
    }
    let _ = s
        .events
        .append(
            EventDraft::new(
                "workflow.finished",
                json!({"run": run.id, "state": state.as_str(), "reason": reason}),
            )
            .session(&run.session_id),
        )
        .await;
    if state.is_terminal() {
        worktree::on_finish(s, run).await;
    }
    if let (Some(run), Some(wf)) = (s.runs.get(&run.id).await?, workflow_of(s, run).await) {
        progress(d, &run, &wf, None).await;
    }
    if run.parent_run.is_some() {
        d.workflows.wake();
    }
    Ok(state)
}

pub(super) async fn session_metadata(s: &Services, session_id: &str) -> Value {
    s.sessions
        .get(session_id)
        .await
        .ok()
        .flatten()
        .map(|sess| sess.metadata)
        .unwrap_or_else(|| json!({}))
}
