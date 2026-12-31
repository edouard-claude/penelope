//! Un tour, itération par itération.

use super::attachments::{self, RejectedImages, owner_note};
use super::attempts::{call_record, of_response};
use super::model::{CallFailure, Called};
use super::*;
use penelope_app::attempts::{Attempt, AttemptCause};
use penelope_kernel::journal::CallRecord;

/// Un refus explicite du modèle est une réponse : on la montre telle quelle.
fn show_refusal(response: &mut penelope_llm::types::ChatResponse) {
    if response.message.tool_calls.is_empty()
        && response.message.text().trim().is_empty()
        && let Some(refusal) = response.refusal.clone().filter(|r| !r.trim().is_empty())
    {
        response.message.content = vec![penelope_llm::types::Content::text(refusal)];
    }
}

impl TurnSpec {
    /// Une relance et une réponse de sortie de boucle ont la même route.
    pub(super) async fn project(
        &self,
        conv: &dyn Conversation,
    ) -> anyhow::Result<Vec<ChatMessage>> {
        conv.request_for_route(&self.model_id, &self.fallback_models)
            .await
    }
}

impl AgentLoop {
    /// Les itérations d'un tour, entre ses bornes (`turn_log`).
    pub(super) async fn run_steps(
        &self,
        spec: &TurnSpec,
        prefix: Option<&penelope_app::conversation::PromptPrefix>,
        conv: &dyn Conversation,
        execute: &(dyn ToolExecutor + Send + Sync),
        sink: &dyn TurnSink,
    ) -> anyhow::Result<TurnOutcome> {
        let s = &self.services;
        let cfg = s.config.config();
        let mut detector = LoopDetector::new(cfg.tools.loop_detector_repeats);
        let mut cost = 0.0f64;
        // Une réponse vide a droit à une seule relance, puis devient une erreur explicite.
        let mut empty_retry = false;
        // Le tour a exécuté au moins un outil : condition d'une fin sans message (#467).
        let mut worked = false;
        // Un hook `turn_end` qui retient la réponse obtient une seule relance (#384).
        let mut hook_retried = false;
        let mut hook_note: Option<String> = None;
        // Les tentatives sans réponse du tour, hors historique (#206).
        let attempts = Attempts::default();
        // Reprises hors boucle : une compaction sur dépassement, une relance sans images.
        let mut recovery = Recovery {
            overflow_compacted: false,
            rejected: attachments::load(s, spec.session_id.as_str()).await?,
            dropped: None,
        };
        // Messages du propriétaire arrivés pendant le tour (§3.4).
        let steering = Steering::new(self.inbox.as_deref());
        // Images rendues par les outils, vues à l'appel suivant seulement (#304).
        let shown = ToolImages::default();

        for iteration in 0..self.max_iterations {
            if spec.cancel.is_cancelled() {
                // Les appels que ce tour vient de demander ne partiront pas (§3.4) ; au
                // premier passage, ceux du transcript appartiennent à une reprise.
                if iteration > 0 {
                    self.close_pending(conv, sink, NOT_RUN_STOPPED).await?;
                }
                return Ok(TurnOutcome::Cancelled);
            }

            // 1. Appels en attente : premier passage ou reprise, même chemin.
            match self
                .resolve_pending(spec, conv, execute, sink, &mut detector, &steering, &shown)
                .await?
            {
                Pending::Stop(outcome) => return Ok(outcome),
                Pending::Loop {
                    report,
                    tool,
                    last_result,
                } => {
                    return self
                        .answer_after_loop(
                            spec,
                            conv,
                            report,
                            &tool,
                            last_result.as_deref(),
                            &attempts,
                        )
                        .await;
                }
                // Refus répété de l'exécuteur (#302) : la réponse est l'état connu.
                Pending::Halt { answer } => {
                    return Ok(TurnOutcome::Answered {
                        text: answer,
                        iterations: iteration,
                        cost_usd: cost,
                    });
                }
                Pending::Resolved => worked = true,
                Pending::Nothing => {}
            }
            // 2. Gardes, dans l'ordre fixe : arrêt demandé, budget vérifié **avant** chaque
            // appel et pas après coup, puis le tour déjà long, reprises après approbation
            // comprises : plafond d'appels et point de contrôle de coût (issue #19).
            let cx = TurnContext {
                agent: self,
                spec,
                sink,
                iteration,
                cost,
            };
            if let Some(stop) = run_guards(&default_chain(), &cx).await? {
                return Ok(stop);
            }

            // 3. Appel du modèle, avec repli sur panne transitoire. Ce qui est arrivé
            // pendant le tour est réclamé et écrit d'abord : la lecture n'a pas d'effet.
            let steers = steering.claim(Checkpoint::BeforeModelCall).await?;
            steering.record(s, spec, conv, &steers).await?;
            let mut messages = steering.with_merge_note(spec.project(conv).await?);
            // Le tour précédent a été arrêté pendant ses outils : le modèle le sait, par
            // une note après le dernier message utilisateur, hors du préfixe (§3.4).
            if let Some(note) = interruption_note(&messages) {
                note.apply(&mut messages);
            }
            if spec.cancel.is_cancelled() {
                return Ok(TurnOutcome::Cancelled);
            }
            // Relance vue du modèle seulement : la consigne est dans le `conv.attempt` de la
            // réponse vide, pas dans l'historique ; le pliage l'ajoute de la même façon.
            if let Some(prompt) = attempts.retry_prompt() {
                messages.push(ChatMessage::user(prompt));
            }
            if let Some(images) = shown.message(s, spec, execute).await {
                messages.push(images);
            }
            // Les images déjà refusées ne repartent pas, dans ce tour ni les suivants (#231).
            let sent_images = recovery.rejected.prepare(&mut messages);
            attempts.at_step(iteration + 1);
            // Empreinte et fournisseur amont collant : le cache de préfixe reste chaud et
            // un raté est expliqué (issue #17).
            let previous = s.budget.previous_call(spec.session_id.as_str()).await?;
            let pinned = sticky_upstream(previous.as_ref(), &spec.model_id, s.clock.now_ms());
            let fingerprint = Fingerprint::of(&messages, &spec.tools);
            let called = match self
                .call_model(spec, messages, sink, pinned, None, &attempts)
                .await?
            {
                Ok(called) => called,
                Err(_) if spec.cancel.is_cancelled() => return Ok(TurnOutcome::Cancelled),
                Err(failure) => {
                    match self
                        .recover(spec, conv, failure, &mut recovery, sent_images)
                        .await?
                    {
                        Some(outcome) => return Ok(outcome),
                        None => continue,
                    }
                }
            };

            let fingerprint = called.sent_fingerprint.clone().unwrap_or(fingerprint);
            let response = self
                .record_usage(spec, previous.as_ref(), &fingerprint, prefix, called)
                .await?;
            cost += response.cost_usd;

            // Ce que l'appel dit de lui-même, pour le journal (T5).
            let prov = Provenance {
                turn: spec.origin().map(str::to_owned),
                step: iteration + 1,
                call: Some(Box::new(CallRecord {
                    system_hash: Some(fingerprint.system_hash.clone()),
                    tools_hash: Some(fingerprint.tools_hash.clone()),
                    request_hash: fingerprint.request_hash(),
                    interrupted: response.finish == FinishReason::Cancelled,
                    ..call_record(&response)
                })),
                ..Default::default()
            };
            if response.finish == FinishReason::Cancelled {
                // Ce qui a été écrit avant l'arrêt reste dans le transcript.
                if !response.message.text().is_empty() {
                    conv.record_as(&response.message, false, &prov).await?;
                }
                return Ok(TurnOutcome::Cancelled);
            }

            let mut response = response;
            show_refusal(&mut response);

            // Ni texte ni appel d'outil : on ne livre jamais une réponse vide en silence.
            if response.message.tool_calls.is_empty() && response.message.text().trim().is_empty() {
                // Sauf quand personne n'attend le tour et qu'il a travaillé (#467).
                let silent = (self.silent_end && worked).then_some((iteration + 1, cost));
                if let Some(end) = self
                    .empty_answer(spec, &response, empty_retry, silent, &attempts)
                    .await?
                {
                    return Ok(end);
                }
                empty_retry = true;
                continue;
            }

            conv.record_as(&response.message, false, &prov).await?;
            // Une réponse écrite clôt la relance : le pliage efface la consigne au même
            // `conv.assistant`.
            attempts.set_retry_prompt(None);

            // 4. Pas d'appel d'outil : c'est la réponse finale.
            if response.message.tool_calls.is_empty() {
                // Hooks `turn_end` (#384) : un `block` relance une fois le modèle avec la
                // note, encadrée comme donnée ; au second, la réponse part avec la note.
                if let Some((hook, note)) = s
                    .hooks
                    .turn_end(
                        spec.session_id.as_str(),
                        spec.run(),
                        &response.message.text(),
                    )
                    .await
                {
                    if !hook_retried {
                        hook_retried = true;
                        let block = penelope_observe::injection::wrap_untrusted(
                            &format!("hook {hook}"),
                            &note,
                        );
                        conv.record(
                            &ChatMessage::user(format!(
                                "[Le hook `{hook}` retient cette réponse ; une seule relance.]\n{block}"
                            )),
                            false,
                        )
                        .await?;
                        continue;
                    }
                    hook_note = Some(format!("\n\n_Hook `{hook}` : {note}_"));
                }
                let mut text = response.message.text();
                if let Some(note) = hook_note.take() {
                    text.push_str(&note);
                }
                // Une réponse coupée se dit incomplète à qui la lit, hors historique (#548) ;
                // un sous-agent, sans tour d'origine, rend son texte tel quel.
                if spec.turn_id.is_some()
                    && let Some(note) = response.finish.cut_note()
                {
                    text.push_str(note);
                }
                // L'image que le fournisseur a refusée n'a pas été lue : on le dit, hors
                // historique.
                if let Some(motif) = recovery.dropped {
                    text.push_str(&owner_note(motif));
                }
                // Un tour coûteux le dit, sans que la mention entre dans l'historique.
                if let Some(turn_id) = &spec.turn_id
                    && cfg.budget.show_turn_cost_usd > 0.0
                {
                    let (calls, turn_cost) = s.budget.turn_totals(turn_id.as_str()).await?;
                    if turn_cost >= cfg.budget.show_turn_cost_usd {
                        text.push_str(&format!(
                            "\n\n_Coût de ce tour : {} ({calls} appels au modèle)._",
                            penelope_kernel::budget::usd(turn_cost)
                        ));
                    }
                }
                return Ok(TurnOutcome::Answered {
                    text,
                    iterations: iteration + 1,
                    cost_usd: cost,
                });
            }
            // Sinon, l'itération suivante résout les appels qui viennent d'être écrits.
        }

        Ok(TurnOutcome::call_limit(self.max_iterations))
    }

    /// Un appel au modèle a échoué : `None` si une reprise permet de reconstruire la
    /// requête (compaction sur dépassement prouvé, relance sans les images refusées),
    /// chacune une fois par tour ; sinon l'échec du tour.
    async fn recover(
        &self,
        spec: &TurnSpec,
        conv: &dyn Conversation,
        failure: CallFailure,
        recovery: &mut Recovery,
        sent_images: Vec<String>,
    ) -> anyhow::Result<Option<TurnOutcome>> {
        if failure.context_length && !recovery.overflow_compacted {
            recovery.overflow_compacted = true;
            match conv.compact_for_overflow().await {
                Ok(true) => {
                    tracing::info!(
                        session = %spec.session_id,
                        "fenêtre dépassée : historique compacté, nouvel essai"
                    );
                    return Ok(None);
                }
                Ok(false) => {}
                Err(e) => tracing::warn!(
                    session = %spec.session_id,
                    error = %e,
                    "compaction sur dépassement impossible"
                ),
            }
        }
        if let Some(motif) = failure.attachment
            && recovery.dropped.is_none()
            && attachments::reject(
                &self.services,
                spec,
                &mut recovery.rejected,
                sent_images,
                motif,
                &failure.message,
            )
            .await?
        {
            recovery.dropped = Some(motif);
            return Ok(None);
        }
        Ok(Some(TurnOutcome::Failed {
            error: failure.message,
        }))
    }

    /// L'appel entre au budget, avec son empreinte et la cause d'un raté de cache.
    /// `hinted` : la requête portait l'indice de l'expérience #291.
    async fn record_usage(
        &self,
        spec: &TurnSpec,
        previous: Option<&penelope_kernel::budget::PreviousCall>,
        fingerprint: &Fingerprint,
        prefix: Option<&penelope_app::conversation::PromptPrefix>,
        called: Called,
    ) -> anyhow::Result<ChatResponse> {
        let Called {
            response,
            hinted,
            reservation,
            sent_fingerprint,
        } = called;
        let s = &self.services;
        // Le prompt système rendu devient une ligne, adressée par l'empreinte déjà
        // calculée (issue #205). L'écriture suit l'appel : elle n'est pas dans la
        // latence du premier jeton, et son échec ne coûte que le diagnostic.
        if sent_fingerprint.is_none()
            && let Some(prefix) = prefix
            && let Err(e) = s.snapshots.record(&fingerprint.system_hash, prefix).await
        {
            tracing::warn!(error = %e, "instantané du prompt non enregistré");
        }
        let miss = miss_cause(
            previous,
            &Observed {
                fingerprint,
                model: &response.model,
                upstream: response.upstream.as_deref(),
                prompt: response.usage.prompt,
                cached: response.usage.cached,
                now_ms: s.clock.now_ms(),
            },
        );
        // « Le préfixe a changé » ne suffit pas : dire laquelle des tuiles a bougé.
        let miss = match miss {
            Some("prefixe") => Some(
                s.snapshots
                    .prefix_cause(
                        previous.and_then(|p| p.system_hash.as_deref()),
                        &fingerprint.system_hash,
                    )
                    .await,
            ),
            other => other.map(String::from),
        };
        s.budget
            .record_call(
                penelope_kernel::budget::UsageRecord {
                    msg_count: Some(fingerprint.chain.len() as i64),
                    request_hash: fingerprint.request_hash(),
                    system_hash: Some(fingerprint.system_hash.clone()),
                    tools_hash: Some(fingerprint.tools_hash.clone()),
                    miss_cause: miss,
                    session_id: Some(spec.session_id.0.clone()),
                    run_id: spec.run().map(str::to_owned),
                    turn_id: spec.origin().map(str::to_owned),
                    model: response.model.clone(),
                    provider: response.provider.clone(),
                    role: Some("chat".into()),
                    generation_id: (!response.id.is_empty()).then(|| response.id.clone()),
                    upstream: response.upstream.clone(),
                    finish: Some(format!("{:?}", response.finish).to_lowercase()),
                    prompt: response.usage.prompt,
                    completion: response.usage.completion,
                    cached: response.usage.cached,
                    cache_write: response.usage.cache_write,
                    reasoning: response.usage.reasoning,
                    cost_usd: response.cost_usd,
                    estimated: response.cost_estimated,
                    context_hint: hinted,
                    ..Default::default()
                },
                reservation,
            )
            .await?;
        Ok(response)
    }

    /// Trace d'une réponse sans texte ni appel d'outil : au journal du daemon et dans
    /// `turn.empty_answer`. `silent` : le tour s'arrête là, sans message (#467).
    async fn note_empty(
        &self,
        spec: &TurnSpec,
        response: &penelope_llm::types::ChatResponse,
        retried: bool,
        silent: bool,
    ) -> anyhow::Result<()> {
        if silent {
            tracing::info!(
                session = %spec.session_id,
                model = %response.model,
                prompt_tokens = response.usage.prompt,
                completion_tokens = response.usage.completion,
                "tour terminé sans message : personne ne l'attendait"
            );
        } else {
            tracing::warn!(
                session = %spec.session_id,
                model = %response.model,
                upstream = ?response.upstream,
                finish = ?response.finish,
                native_finish = ?response.native_finish,
                prompt_tokens = response.usage.prompt,
                completion_tokens = response.usage.completion,
                reasoning_tokens = response.usage.reasoning,
                reasoning_chars = response.reasoning.chars().count(),
                retried,
                "réponse vide du modèle"
            );
        }
        self.services
            .events
            .append(
                TurnEventKind::EmptyAnswer
                    .draft(json!({
                        "model": response.model,
                        "upstream": response.upstream,
                        "generation_id": response.id,
                        "finish": format!("{:?}", response.finish),
                        "native_finish": response.native_finish,
                        "prompt_tokens": response.usage.prompt,
                        "completion_tokens": response.usage.completion,
                        "reasoning_tokens": response.usage.reasoning,
                        "retried": retried,
                        "silent": silent,
                    }))
                    .session(spec.session_id.as_str()),
            )
            .await?;
        Ok(())
    }

    /// Ni texte ni appel d'outil : une relance au plus, puis une erreur qui dit pourquoi.
    /// `None` : relancer.
    ///
    /// `silent` (itérations, coût) : personne n'attend ce tour et il a exécuté au moins un
    /// outil. N'avoir rien à dire après avoir travaillé est alors une fin, sans message
    /// (#467) ; une réponse coupée par son plafond reste un raté.
    async fn empty_answer(
        &self,
        spec: &TurnSpec,
        response: &penelope_llm::types::ChatResponse,
        empty_retry: bool,
        silent: Option<(u32, f64)>,
        attempts: &Attempts,
    ) -> anyhow::Result<Option<TurnOutcome>> {
        let s = &self.services;
        if let Some((iterations, cost_usd)) =
            silent.filter(|_| response.finish == FinishReason::Stop)
        {
            self.note_empty(spec, response, false, true).await?;
            return Ok(Some(TurnOutcome::Answered {
                text: String::new(),
                iterations,
                cost_usd,
            }));
        }
        // Budget de sortie mangé par le raisonnement : relancer ne changerait rien.
        let reasoning_ate_budget = response.finish == FinishReason::Length
            && response.usage.reasoning > 0
            && response
                .usage
                .completion
                .saturating_sub(response.usage.reasoning)
                <= 2;
        self.note_empty(spec, response, empty_retry, false).await?;
        let retry = !empty_retry && !reasoning_ate_budget;
        attempts
            .record(
                s,
                spec,
                Attempt {
                    retry_prompt: retry.then(|| EMPTY_RETRY_PROMPT.to_string()),
                    ..of_response(AttemptCause::EmptyAnswer, response)
                },
            )
            .await;
        if retry {
            attempts.set_retry_prompt(Some(EMPTY_RETRY_PROMPT));
            return Ok(None);
        }
        let upstream = response
            .upstream
            .as_deref()
            .map(|u| format!(" chez {u}"))
            .unwrap_or_default();
        let cause = if reasoning_ate_budget {
            format!(
                "le raisonnement a consommé tout le budget de sortie ({} tokens sur {})",
                response.usage.reasoning, response.usage.completion
            )
        } else {
            format!(
                "aucun texte, deux fois (fin : {:?}{} ; {} tokens produits dont {} de \
                 raisonnement)",
                response.finish,
                response
                    .native_finish
                    .as_deref()
                    .map(|n| format!(", amont : {n}"))
                    .unwrap_or_default(),
                response.usage.completion,
                response.usage.reasoning
            )
        };
        Ok(Some(TurnOutcome::Failed {
            error: format!(
                "le modèle `{}`{upstream} n'a pas répondu : {cause}. Essayer un autre \
                 modèle (`/model main openrouter:<identifiant>`) ; `/models` montre le \
                 routage en vigueur",
                response.model
            ),
        }))
    }
}

/// Les reprises d'un tour, chacune permise une fois.
struct Recovery {
    /// Un dépassement de fenêtre prouvé a droit à une compaction, pas davantage.
    overflow_compacted: bool,
    /// Les images refusées de la session, retirées de chaque requête.
    rejected: RejectedImages,
    /// Le motif du refus d'image de ce tour, dit au propriétaire sous la réponse.
    dropped: Option<&'static str>,
}
