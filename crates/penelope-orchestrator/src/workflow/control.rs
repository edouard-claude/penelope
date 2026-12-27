//! Contrôle d'un run (pause, reprise, arrêt) et réponses du propriétaire.

use super::*;

/// Applique une opération de contrôle puis réveille le pilote.
pub async fn control(
    d: &Context,
    run_id: &str,
    op: &penelope_workflow::Control,
) -> anyhow::Result<RunState> {
    control_at(d, run_id, op, None).await
}

/// Une carte de relance ne peut viser que la version qui l'a produite.
pub async fn control_at(
    d: &Context,
    run_id: &str,
    op: &penelope_workflow::Control,
    expected: Option<i64>,
) -> anyhow::Result<RunState> {
    use penelope_workflow::Control;
    let s = &d.services;
    let run = s
        .runs
        .get(run_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("run {run_id} introuvable"))?;
    anyhow::ensure!(
        expected.is_none_or(|v| v == run.revision),
        "cette carte est périmée, rouvrir /runs"
    );
    if run.state.is_terminal() {
        anyhow::bail!("run {run_id} déjà {}", run.state.as_str());
    }
    if !matches!(op, Control::Cancel | Control::Pause)
        && s.kv_get(&format!("wf.held.{run_id}")).await?.is_some()
    {
        anyhow::bail!("run en file : attendre la libération d'une place");
    }
    if matches!(op, Control::Resume) && run.current_step.is_none() {
        anyhow::bail!(
            "aucune étape à reprendre : vérifier la cause et relancer explicitement l’étape bloquée"
        );
    }
    if let Control::Goto(target) = op
        && !workflow_of(s, &run)
            .await
            .is_some_and(|wf| wf.step(target).is_some())
    {
        anyhow::bail!("étape cible inconnue");
    }
    // Reprendre un run toujours au-dessus de sa borne le re-bloquerait dans la seconde :
    // on le dit au lieu de le faire (issue #136).
    // Toute borne compte, durée et itérations comprises : « running » annoncé puis
    // « durée maximale atteinte » la seconde d'après, c'était le cas du 07/10 (#337).
    if *op == Control::Resume
        && matches!(run.state, RunState::Blocked | RunState::Paused)
        && let Some(wf) = workflow_of(s, &run).await
    {
        // Le temps d'arrêt en cours ne compte pas : il sera versé à la reprise.
        let (current, budget, limit) = limits_now(s, run.clone(), &wf).await?;
        if limit != Limit::Ok {
            anyhow::bail!(
                "reprise impossible, toujours bloqué : {}",
                limit_reason(&limit, &current, &budget)
            );
        }
    }
    let state = match op {
        Control::Pause | Control::Cancel => {
            let st = s.runs.control_visit(&run, op).await?;
            d.workflows.interrupt(run_id);
            if *op == Control::Cancel {
                super::step_mission::stop_current(d, run_id).await;
                finish(d, &run, RunState::Cancelled, "annulé par le propriétaire").await?;
            } else {
                // L'état « en pause » est écrit : sa mission attend avec lui (#456).
                super::step_mission::hold_current(d, run_id).await;
            }
            st
        }
        Control::RetryStep => {
            if run.current_step.is_none() {
                let step = run
                    .blocked_step
                    .as_ref()
                    .and_then(|id| run.step_outputs.get(id));
                anyhow::ensure!(step.is_some(), "aucune étape récupérable");
            }
            s.runs.redirect(&run, None).await?;
            RunState::Running
        }
        Control::SkipStep => {
            let Some(step_id) = run.current_step.clone() else {
                anyhow::bail!("aucune étape à passer");
            };
            let wf = workflow_of(s, &run)
                .await
                .ok_or_else(|| anyhow::anyhow!("workflow retiré du registre"))?;
            let step = wf
                .step(&step_id)
                .ok_or_else(|| anyhow::anyhow!("étape `{step_id}` absente"))?;
            let result = StepResult::Choice("skipped".into());
            let output = json!({"skipped": true});
            let metadata = session_metadata(s, &run.session_id).await;
            let next = choose(
                &step.transitions,
                &EvalContext {
                    step_result: &result,
                    step_output: &output,
                    metadata: &metadata,
                },
            );
            let phase = wf.step(&next).map(|n| n.phase.as_str());
            let advanced = s.runs.skip_visit(&run, &step_id, &next, phase).await?;
            d.workflows.interrupt(run_id);
            if step.kind == "mission" {
                super::step_mission::stop_own(s, run_id).await;
            }
            advanced.state
        }
        Control::Resume => {
            // Une reprise à la main lève la pause faute de crédits (#339).
            let st = s.runs.control_visit(&run, op).await?;
            credits::forget(s, run_id).await?;
            st
        }
        Control::Goto(target) => {
            s.runs.redirect(&run, Some(target.clone())).await?;
            RunState::Running
        }
    };
    let _ = s
        .events
        .append(EventDraft::new(
            "workflow.control",
            json!({"run": run_id, "op": format!("{op:?}"), "state": state.as_str()}),
        ))
        .await;
    d.workflows.wake();
    Ok(state)
}

fn question_token(run: &Run, step: &str, attempt: Option<&str>) -> String {
    let base = format!("{step}.{}", run.iterations);
    match attempt {
        None | Some("0") => base,
        Some(n) => format!("{base}.{n}"),
    }
}

pub(super) async fn question_id(s: &Services, run: &Run, step: &str) -> anyhow::Result<String> {
    let n = s.kv_get(&visit_key("attempt", run, step)).await?;
    Ok(question_token(run, step, n.as_deref()))
}

/// Enregistre la réponse du propriétaire à une étape `user` et réveille le run.
pub async fn answer(
    d: &Context,
    run_id: &str,
    visit: &str,
    choice: &str,
    input: Option<&str>,
) -> anyhow::Result<()> {
    let s = &d.services;
    let run = s
        .runs
        .get(run_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("run {run_id} introuvable"))?;
    let step = run
        .current_step
        .clone()
        .ok_or_else(|| anyhow::anyhow!("le run n'attend plus de réponse"))?;
    let expected = question_id(s, &run, &step).await?;
    if visit != expected {
        anyhow::bail!("cette question n'est plus d'actualité");
    }
    let wf = workflow_of(s, &run)
        .await
        .ok_or_else(|| anyhow::anyhow!("workflow retiré du registre"))?;
    let def = wf
        .step(&step)
        .ok_or_else(|| anyhow::anyhow!("étape `{step}` absente"))?;
    let review = def.kind == "mission";
    let mut def = def.clone();
    if review {
        def.choices = super::step_mission::review_choices();
        def.input.clear();
    } else if def.kind != "user" {
        anyhow::bail!("l'étape `{step}` n'attend pas de réponse");
    }
    if !def.choices.is_empty() && !def.choices.iter().any(|c| c == choice) {
        anyhow::bail!(
            "choix inconnu `{choice}` (choix : {})",
            def.choices.join(", ")
        );
    }
    // Un formulaire arrive en objet JSON, validé contre son schéma : l'étape suivante lit
    // `stepOutput.input.<champ>`.
    let input: Value = match def.input.strip_prefix("form:") {
        Some(id) => {
            let schema = wf
                .settings
                .forms
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("formulaire `{id}` absent du workflow"))?;
            let raw = input.ok_or_else(|| anyhow::anyhow!("formulaire `{id}` non rempli"))?;
            let v: Value = serde_json::from_str(raw)
                .map_err(|e| anyhow::anyhow!("formulaire `{id}` : JSON illisible ({e})"))?;
            penelope_kernel::schema::validate_ok(schema, &v)
                .map_err(|e| anyhow::anyhow!("formulaire `{id}` : {e}"))?;
            v
        }
        None => input.map(|t| json!(t)).unwrap_or(Value::Null),
    };
    let key = visit_key("answer", &run, &step);
    let value = json!({"choice":choice,"input":input}).to_string();
    let attempt = visit_key("attempt", &run, &step);
    let expected = visit.to_owned();
    s.store
        .write(move |tx| {
            run.visit().ensure_active(tx)?;
            if review && penelope_store::kv_get(tx, &visit_key("asked", &run, &step))?.is_none() {
                return Err(penelope_store::StoreError::other(
                    "aucune validation de mission en attente",
                ));
            }
            let n = penelope_store::kv_get(tx, &attempt)?;
            if question_token(&run, &step, n.as_deref()) != expected {
                return Err(penelope_store::StoreError::other("question périmée"));
            }
            match penelope_store::kv_get(tx, &key)? {
                Some(old) if old != value => Err(penelope_store::StoreError::other(
                    "réponse déjà enregistrée",
                )),
                Some(_) => Ok(()),
                None => penelope_store::kv_set(tx, &key, &value),
            }
        })
        .await?;
    d.workflows.wake();
    Ok(())
}

/// Schéma du formulaire qu'attend la question `visit` d'un run, s'il y en a un.
pub async fn form_of(s: &Services, run_id: &str, visit: &str) -> Option<Value> {
    let run = s.runs.get(run_id).await.ok()??;
    let step = run.current_step.clone()?;
    if visit != question_id(s, &run, &step).await.ok()? {
        return None;
    }
    let wf = workflow_of(s, &run).await?;
    let id = wf.step(&step)?.input.strip_prefix("form:")?.to_string();
    wf.settings.forms.get(&id).cloned()
}

/// Projection pour le graphe du compagnon, sans les entrées ni les sorties d'outils.
/// Une question est une attente dans un run actif, ce n'est pas une panne du run.
pub async fn monitor(s: &Services, id: &str) -> anyhow::Result<Value> {
    let run = s
        .runs
        .get(id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("run absent"))?;
    let mut question = None;
    if run.state == RunState::Running
        && let Some(step) = run.current_step.as_deref()
        && s.kv_get(&visit_key("asked", &run, step)).await?.is_some()
        && s.kv_get(&visit_key("answer", &run, step)).await?.is_none()
    {
        question = Some(question_id(s, &run, step).await?);
    }
    let history = s
        .runs
        .trace(id)
        .await?
        .into_iter()
        .filter(|v| !v["endedAt"].is_null())
        .map(|v| json!({"step":v["step"],"ended":true,"result":v["result"]}))
        .collect::<Vec<_>>();
    Ok(
        json!({"id":id,"step":run.current_step,"state":if question.is_some(){"waiting"}else{run.state.as_str()},"visit":run.iterations,"question":question,"workflow":run.workflow_id,"history":history}),
    )
}
