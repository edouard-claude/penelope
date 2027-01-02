//! Appel du modèle : flux, nouvelles tentatives, replis, erreurs lisibles.

use super::*;

mod reservation;
mod retry;

use super::attempts::{Attempts, Partial, failure_cause, stream_cut_message};
use penelope_app::attempts::{Attempt, AttemptCause};
use retry::{Phase, RetryAction, RetryPlan};

/// Une réponse du modèle, et ce que la requête portait de plus que l'historique.
pub(crate) struct Called {
    pub response: ChatResponse,
    pub reservation: Option<String>,
    pub sent_fingerprint: Option<Fingerprint>,
    /// La requête portait l'indice de contexte `agent.context_hint` (#291).
    pub hinted: bool,
}

/// L'indice de contexte pour ce modèle (#291) : le texte exact de `agent.context_hint`,
/// quand il est renseigné et que le modèle passe par le backend Codex, dont l'API
/// Responses connaît le rôle `developer`. Le schéma d'OpenRouter ne le liste pas, un
/// serveur local non plus : un repli vers un autre fournisseur part sans.
pub(crate) fn context_hint(
    cfg: &penelope_kernel::config::Config,
    model_id: &str,
) -> Option<String> {
    let hint = &cfg.agent.context_hint;
    (!hint.trim().is_empty() && penelope_llm::catalog::provider_of(model_id) == "codex")
        .then(|| hint.clone())
}

/// Échec d'un appel au modèle, déjà formulé pour l'utilisateur.
pub(crate) struct CallFailure {
    pub message: String,
    /// Le provider a prouvé que la requête dépasse la fenêtre du modèle.
    pub context_length: bool,
    /// Le provider refuse une image jointe, pour ce motif (#231).
    pub attachment: Option<&'static str>,
}

impl CallFailure {
    fn from_llm(e: &LlmError) -> Self {
        CallFailure {
            message: humanise_llm_error(e),
            context_length: e.kind == LlmErrorKind::ContextLength,
            attachment: (e.kind == LlmErrorKind::AttachmentRejected).then(|| e.attachment_motif()),
        }
    }

    fn plain(message: impl Into<String>) -> Self {
        CallFailure {
            message: message.into(),
            context_length: false,
            attachment: None,
        }
    }
}

async fn prepare_call(
    provider: &dyn Provider,
    request: &mut ChatRequest,
    spec: &TurnSpec,
) -> Result<(Option<f64>, Option<penelope_llm::provider::LocalSlot>), CallFailure> {
    let ceiling = provider
        .prepare_chat(request)
        .await
        .map_err(|e| CallFailure::plain(e.message))?;
    // Le tour garde son bail et ses reçus tant que la requête attend sans réservation.
    let _admission = super::turn_log::phase("admission");
    let slot = provider.admit_local(request, &spec.cancel).await;
    Ok((ceiling, slot.map_err(|e| CallFailure::from_llm(&e))?))
}

impl AgentLoop {
    fn retry_plan(&self, spec: &TurnSpec) -> RetryPlan {
        RetryPlan::new(
            &spec.model_id,
            &spec.fallback_models,
            self.provider.name() == "openrouter",
            retry_budget(&self.services.config.config(), &spec.model_id),
        )
    }

    /// Appelle le modèle en diffusant les fragments ; essaie les replis sur panne.
    ///
    /// Chez OpenRouter, les replis partent dans la requête (`models`) : OpenRouter bascule
    /// lui-même avant le premier jeton, y compris quand la panne survient après le 200.
    /// Ailleurs, ils sont essayés ici, sur les erreurs d'avant flux.
    pub(super) async fn call_model(
        &self,
        spec: &TurnSpec,
        messages: Vec<ChatMessage>,
        sink: &dyn TurnSink,
        pinned_upstream: Option<String>,
        tool_choice: Option<ToolChoice>,
        attempts: &Attempts,
    ) -> anyhow::Result<Result<Called, CallFailure>> {
        // Keep the provider future off the stack of the suspended tool loop.
        penelope_app::worker::inference(Box::pin(self.infer(
            spec,
            messages,
            sink,
            pinned_upstream,
            tool_choice,
            attempts,
        )))
        .await
    }

    async fn infer(
        &self,
        spec: &TurnSpec,
        messages: Vec<ChatMessage>,
        sink: &dyn TurnSink,
        pinned_upstream: Option<String>,
        tool_choice: Option<ToolChoice>,
        attempts: &Attempts,
    ) -> anyhow::Result<Result<Called, CallFailure>> {
        let s = &self.services;
        let mut plan = self.retry_plan(spec);

        loop {
            let model_id = plan.model().to_string();
            let provider = self.provider_of(&model_id, plan.is_primary()).await;
            // Expérience #291 : décidé par le modèle de **cette** tentative, hors
            // `messages`, donc hors historique et hors empreinte.
            let developer_note = context_hint(&s.config.config(), &model_id);
            let hinted = developer_note.is_some();
            let mut request = ChatRequest {
                model: model_id.clone(),
                messages: fit_modalities(&messages, &s.catalog, &model_id),
                tools: spec.tools.clone(),
                tool_choice: (!spec.tools.is_empty())
                    .then_some(tool_choice.unwrap_or(ToolChoice::Auto)),
                stream: true,
                session_id: Some(spec.session_id.0.clone()),
                fallback_models: plan.server_fallbacks(),
                // Collant pour le modèle principal seulement : un repli change de fournisseur.
                pinned_upstream: plan.is_primary().then(|| pinned_upstream.clone()).flatten(),
                developer_note,
                ..Default::default()
            };

            let (ceiling, slot) = match prepare_call(provider.as_ref(), &mut request, spec).await {
                Ok(pair) => pair,
                Err(failure) => return Ok(Err(failure)),
            };
            let Some((llm_id, reserved)) = self
                .prepare_attempt(spec, &request, provider.name(), ceiling)
                .await?
            else {
                return Ok(Err(CallFailure::plain(
                    "appel refusé, arrêt demandé ou budget disponible insuffisant",
                )));
            };
            attempts.sent(&llm_id);

            let sent_fingerprint =
                ceiling.map(|_| Fingerprint::of(&request.messages, &request.tools));
            let inference = super::turn_log::phase("inference");
            let opened = match slot {
                Some(slot) => slot.stream(spec.cancel.clone()).await,
                None => provider.chat_stream(request, spec.cancel.clone()).await,
            };
            let stream = match opened {
                Ok(st) => st,
                Err(e) => {
                    drop(inference);
                    s.llm_state
                        .failed(
                            &llm_id,
                            &e.to_string(),
                            reservation::uncertain(&e, reserved),
                        )
                        .await?;
                    let action = if ceiling.is_some() {
                        RetryAction::GiveUp
                    } else {
                        plan.on_error(&e, Phase::BeforeStream, spec.cancel.is_cancelled())
                    };
                    let fell_back = matches!(action, RetryAction::Fallback { .. });
                    let cause = failure_cause(false, fell_back);
                    let attempt = failed_attempt(provider.name(), &model_id, &e, &llm_id, cause);
                    attempts.record(s, spec, attempt).await;
                    match action {
                        RetryAction::RetrySame { wait_s: secs } => {
                            tracing::warn!(
                                model = %model_id, error = %e, secs, attempt = plan.retries(),
                                "erreur avant le flux : nouvel essai"
                            );
                            s.events
                                .append(
                                    TurnEventKind::LlmRetried
                                        .draft(json!({
                                            "model": model_id,
                                            "attempt": plan.retries(),
                                            "wait_s": secs,
                                            "error": e.to_string(),
                                        }))
                                        .session(spec.session_id.as_str()),
                                )
                                .await?;
                            if !sleep_unless_cancelled(&spec.cancel, secs).await {
                                return Ok(Err(CallFailure::plain("arrêt demandé")));
                            }
                            continue;
                        }
                        RetryAction::Fallback { .. } => {
                            tracing::warn!(model = %model_id, error = %e, "repli sur le modèle suivant");
                            continue;
                        }
                        RetryAction::GiveUp => {
                            let failure = with_attempts(&e, plan.retries(), plan.waited_secs());
                            return Ok(Err(credits_failure(s, spec, &model_id, &e, failure).await));
                        }
                    }
                }
            };
            s.llm_state.response_started(&llm_id).await?;
            sink.emit(TurnEvent::Model {
                model_id: model_id.clone(),
            });

            // Ce qui est déjà parti vers l'utilisateur : texte de réponse ou appel d'outil.
            // Le texte et le raisonnement reçus sont gardés pour la tentative, si le flux
            // casse (#206).
            let shown = std::sync::atomic::AtomicBool::new(false);
            let partial = Partial::default();
            let observe = |chunk: &StreamChunk| match chunk {
                StreamChunk::Prefill => sink.emit(TurnEvent::Prefill),
                StreamChunk::Delta { text } => {
                    if !text.is_empty() {
                        shown.store(true, std::sync::atomic::Ordering::SeqCst);
                        partial.text(text);
                    }
                    sink.emit(TurnEvent::Delta(text.clone()))
                }
                StreamChunk::Reasoning { text } => {
                    partial.reasoning(text);
                    sink.emit(TurnEvent::Reasoning(text.clone()))
                }
                StreamChunk::ToolCall(_) => shown.store(true, std::sync::atomic::Ordering::SeqCst),
                _ => {}
            };
            let collected =
                collect_stream_observed(stream, &model_id, provider.name(), &s.catalog, &observe)
                    .await;
            drop(inference);
            match collected {
                Ok(mut r) => {
                    if ceiling.is_some() && r.finish == penelope_llm::FinishReason::Cancelled {
                        s.llm_state
                            .failed(&llm_id, "flux interrompu après départ", true)
                            .await?;
                    } else {
                        s.llm_state.completed(&llm_id).await?;
                    }
                    provider.observe_chat(&mut r).await;
                    watch_served(s, spec, &model_id, plan.is_primary(), attempts, &r.model).await;
                    report_fallback(s, spec, sink, &model_id, &r).await?;
                    return Ok(Ok(Called {
                        response: r,
                        sent_fingerprint,
                        reservation: reserved.then_some(llm_id),
                        hinted,
                    }));
                }
                Err(e) => {
                    s.llm_state
                        .failed(&llm_id, &e.to_string(), e.maybe_billed || reserved)
                        .await?;
                    let shown = shown.load(std::sync::atomic::Ordering::SeqCst);
                    let phase = if shown {
                        Phase::AfterText
                    } else {
                        Phase::InStream
                    };
                    let action = if ceiling.is_some() {
                        RetryAction::GiveUp
                    } else {
                        plan.on_error(&e, phase, spec.cancel.is_cancelled())
                    };
                    let fell_back = matches!(action, RetryAction::Fallback { .. });
                    let cause = failure_cause(true, fell_back);
                    let mut attempt =
                        failed_attempt(provider.name(), &model_id, &e, &llm_id, cause);
                    let text = partial.into_attempt(&mut attempt);
                    attempts.record(s, spec, attempt).await;
                    match action {
                        RetryAction::RetrySame { wait_s: secs } => {
                            tracing::warn!(
                                model = %model_id,
                                error = %e,
                                secs,
                                attempt = plan.stream_retries(),
                                "flux interrompu avant tout texte : nouvel essai"
                            );
                            if !sleep_unless_cancelled(&spec.cancel, secs).await {
                                return Ok(Err(CallFailure::plain("arrêt demandé")));
                            }
                        }
                        RetryAction::Fallback { .. } => {
                            tracing::warn!(
                                model = %model_id,
                                error = %e,
                                "flux interrompu avant tout texte : repli sur le modèle suivant"
                            );
                        }
                        // Des fragments sont déjà partis : pas de repli silencieux, on le dit,
                        // en citant le début gardé dans la tentative (#206).
                        RetryAction::GiveUp if shown => {
                            let failure = CallFailure::from_llm(&e);
                            let mut failure =
                                credits_failure(s, spec, &model_id, &e, failure).await;
                            failure.message = stream_cut_message(&failure.message, &text);
                            return Ok(Err(failure));
                        }
                        RetryAction::GiveUp => {
                            let retries = plan.retries() + plan.stream_retries();
                            let failure = with_attempts(&e, retries, plan.waited_secs());
                            return Ok(Err(credits_failure(s, spec, &model_id, &e, failure).await));
                        }
                    }
                }
            }
        }
    }
}

impl AgentLoop {
    /// Le fournisseur d'une tentative : celui du tour pour le modèle principal, celui de
    /// son modèle pour un repli (#259). Un repli sans fournisseur (compte Codex absent)
    /// reste sur celui du tour, comme avant.
    async fn provider_of(&self, model_id: &str, primary: bool) -> Arc<dyn Provider> {
        let Some(source) = self.providers.as_ref().filter(|_| !primary) else {
            return self.provider.clone();
        };
        match source.fallback_provider(model_id).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(model = %model_id, error = %e, "repli sans fournisseur propre");
                self.provider.clone()
            }
        }
    }
}

/// #333 : un repli qui répond est dit une fois dans la conversation, le retour au modèle
/// du tour aussi (`model_watch`). Un repli fait par OpenRouter compte quand il sert l'un
/// des replis demandés ; ailleurs, un nom de modèle servi qui diffère n'est pas un écart.
async fn watch_served(
    s: &AgentServices,
    spec: &TurnSpec,
    model_id: &str,
    primary: bool,
    attempts: &Attempts,
    upstream: &str,
) {
    let failed = attempts.take_failures();
    use penelope_app::model_watch::{Place, Watch, fallback_key, short};
    let by_server = spec
        .fallback_models
        .iter()
        .find(|f| primary && penelope_llm::catalog::strip_provider(f) == upstream);
    let served = by_server.map_or(model_id, String::as_str);
    let watch = Watch {
        store: &s.store,
        events: &s.events,
        now_ms: s.clock.now_ms(),
    };
    let place = Place {
        session: Some(spec.session_id.as_str()),
        origin: None,
    };
    let key = fallback_key(spec.session_id.as_str());
    if served == spec.model_id {
        let text = format!("✅ retour sur `{}`", short(served));
        watch.settle(&place, &key, served, &text).await;
        return;
    }
    let why = match failed {
        (0, _) => "en échec, repli fait par le fournisseur".to_string(),
        (n, e) => format!(
            "en échec après {n} tentative{} ({})",
            if n > 1 { "s" } else { "" },
            e.as_deref().unwrap_or("panne")
        ),
    };
    let text = format!(
        "⚠️ repli sur `{}` : `{}` {why}",
        short(served),
        short(&spec.model_id)
    );
    watch.deviate(&place, &key, served, &text).await;
}

/// Un abandon faute de crédits (#339) : l'arrêt est rangé pour la session du tour, le
/// message dit une pause et le retour prévu, pas une panne. Le canal y propose
/// « Reprendre », le moteur de workflows met le run en pause.
async fn credits_failure(
    s: &AgentServices,
    spec: &TurnSpec,
    model_id: &str,
    e: &LlmError,
    mut failure: CallFailure,
) -> CallFailure {
    if !e.credits_exhausted() {
        return failure;
    }
    let now = s.clock.now_ms();
    let provider = match e.error_type.as_deref() {
        Some("usage_limit_reached" | "usage_not_included") => "codex",
        _ => penelope_llm::catalog::provider_of(model_id),
    };
    let stop = penelope_app::credits::CreditStop {
        provider: provider.to_string(),
        model: model_id.to_string(),
        reason: e.message.chars().take(300).collect(),
        at_ms: now,
        until_ms: e.retry_after.map(|w| now + w as i64 * 1000),
    };
    if let Err(err) = penelope_app::credits::record(&s.store, spec.session_id.as_str(), &stop).await
    {
        tracing::warn!(error = %err, "arrêt faute de crédits non rangé");
    }
    failure.message = stop.failure_text(&s.config.config().owner.timezone);
    failure
}

/// Budget de tentatives : celui du fournisseur du modèle principal (#313) ;
/// `providers.codex.request_retries` n'était lu nulle part.
fn retry_budget(cfg: &penelope_kernel::config::Config, model_id: &str) -> u32 {
    if cfg.loopback_model(model_id) {
        return 0;
    }
    match penelope_llm::catalog::provider_of(model_id) {
        "codex" => cfg.providers.codex.request_retries,
        _ => cfg.providers.openrouter.request_retries,
    }
}

/// La tentative d'un appel qui a échoué : modèle, fournisseur, erreur et requête.
fn failed_attempt(
    provider: &str,
    model_id: &str,
    e: &LlmError,
    llm_id: &str,
    cause: AttemptCause,
) -> Attempt {
    Attempt {
        model: Some(model_id.to_string()),
        provider: Some(provider.to_string()),
        error: Some(e.to_string()),
        llm_request_id: Some(llm_id.to_string()),
        ..Attempt::new(cause)
    }
}

/// Dit combien de fois on a essayé et combien de temps on a attendu : un échec après
/// trois délais de connexion ne se lit pas comme un échec immédiat (issue #50).
fn with_attempts(e: &LlmError, retries: u32, waited_secs: u64) -> CallFailure {
    let mut failure = CallFailure::from_llm(e);
    if retries > 0 {
        failure.message = format!(
            "{}\n\n{} tentatives, {waited_secs} s d'attente entre elles.",
            failure.message,
            retries + 1
        );
    }
    failure
}

/// Dort `secs` secondes, sauf annulation. Vrai si l'attente est allée au bout.
async fn sleep_unless_cancelled(cancel: &CancelToken, secs: u64) -> bool {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(secs);
    while tokio::time::Instant::now() < deadline {
        if cancel.is_cancelled() {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    !cancel.is_cancelled()
}

/// Un modèle qui ne lit pas les images reçoit une mention à leur place : une photo
/// envoyée plus tôt ne doit pas faire échouer la conversation après un changement de
/// modèle ou un repli.
pub(crate) fn fit_modalities(
    messages: &[ChatMessage],
    catalog: &penelope_llm::catalog::Catalog,
    model_id: &str,
) -> Vec<ChatMessage> {
    let blind = catalog
        .get(penelope_llm::catalog::strip_provider(model_id))
        .map(|i| !i.accepts_images())
        .unwrap_or(false);
    let has_images = messages.iter().any(|m| {
        m.content
            .iter()
            .any(|c| matches!(c, Content::ImageUrl { .. }))
    });
    if !blind || !has_images {
        return messages.to_vec();
    }
    messages
        .iter()
        .map(|m| {
            let mut m = m.clone();
            m.content = m
                .content
                .into_iter()
                .map(|c| match c {
                    Content::ImageUrl { .. } => {
                        Content::text("[image non transmise : ce modèle ne lit pas les images]")
                    }
                    other => other,
                })
                .collect();
            m
        })
        .collect()
}

fn humanise_llm_error(e: &LlmError) -> String {
    let msg = &e.message;
    match e.kind {
        LlmErrorKind::Auth => format!(
            "le provider refuse la clé ou la demande ({msg}). Vérifier la clé : \
             `penelope secret set openrouter_api_key`"
        ),
        LlmErrorKind::UnknownModel => format!(
            "modèle inconnu du provider ({msg}). Changer de modèle : \
             `penelope model set main openrouter:<identifiant>`"
        ),
        LlmErrorKind::PaymentRequired => format!(
            "crédits OpenRouter épuisés ou plafond de la clé atteint ({msg}). \
             Recharger : https://openrouter.ai/settings/credits"
        ),
        LlmErrorKind::RateLimited => match e.retry_after {
            Some(s) => format!("limite de débit du provider ({msg}), réessayer dans {s} s"),
            None => format!("limite de débit du provider ({msg}), réessayer dans un instant"),
        },
        LlmErrorKind::ContentFilter => {
            format!("le provider a refusé la demande (filtre de contenu : {msg})")
        }
        LlmErrorKind::ContextLength => format!(
            "la conversation dépasse la fenêtre du modèle ({msg}). `/compact` résume les \
             anciens échanges, `/new` repart d'une session vide"
        ),
        LlmErrorKind::AttachmentRejected => format!(
            "le provider refuse une image jointe ({}) : {msg}. La renvoyer plus légère ou \
             dans un autre format (JPEG, PNG)",
            e.attachment_motif()
        ),
        LlmErrorKind::Transient => format!("provider indisponible pour l'instant ({msg})"),
        _ => e.to_string(),
    }
}

async fn report_fallback(
    s: &AgentServices,
    spec: &TurnSpec,
    sink: &dyn TurnSink,
    model_id: &str,
    r: &ChatResponse,
) -> anyhow::Result<()> {
    let requested = penelope_llm::catalog::strip_provider(model_id);
    if !r.model.is_empty() && r.model != requested {
        // Repli fait par OpenRouter : on le dit, rien n'est silencieux.
        tracing::warn!(
            session = %spec.session_id,
            requested = %requested,
            served = %r.model,
            "réponse servie par un modèle de repli"
        );
        s.events
            .append(
                TurnEventKind::LlmFallbackUsed
                    .draft(json!({"requested": requested, "served": r.model}))
                    .session(spec.session_id.as_str()),
            )
            .await?;
        sink.emit(TurnEvent::Model {
            model_id: r.model.clone(),
        });
    }

    Ok(())
}
