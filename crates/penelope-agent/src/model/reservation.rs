//! Admission au dernier instant, y compris sur repli, reprise et réponse de fin.
use super::*;
use penelope_app::delegation::{Authority, Caller, authority};
use penelope_kernel::budget::Reservation;
use penelope_llm::{catalog::Catalog, tokens::TokenEstimator};

fn estimate(catalog: &Catalog, request: &ChatRequest) -> Option<f64> {
    let tokens = TokenEstimator::new();
    std::iter::once(&request.model)
        .chain(&request.fallback_models)
        .try_fold(0.0_f64, |max, model| {
            if matches!(penelope_llm::catalog::provider_of(model), "local" | "codex") {
                return Some(max);
            }
            let info = catalog.get(model)?;
            if info.price_prompt == 0.0 && info.price_completion == 0.0 {
                return None;
            }
            let prompt = request
                .messages
                .iter()
                .map(|m| tokens.message_tokens(model, m))
                .sum::<u64>()
                + request
                    .tools
                    .iter()
                    .map(|t| tokens.tool_tokens(model, t))
                    .sum::<u64>()
                + request
                    .developer_note
                    .as_ref()
                    .map_or(0, |n| tokens.text_tokens(model, n));
            let completion = request
                .max_tokens
                .map(u64::from)
                .or(info.max_output)
                .unwrap_or(4096);
            let cost = info.cost(&Usage {
                prompt,
                completion,
                ..Default::default()
            });
            (cost.is_finite() && cost >= 0.0).then_some(max.max(cost))
        })
}

async fn dispatch(
    s: &AgentServices,
    spec: &TurnSpec,
    id: &str,
    request: &ChatRequest,
    ceiling: Option<f64>,
) -> penelope_store::Result<bool> {
    let session = spec.session_id.0.clone();
    let run = spec.run().map(str::to_owned);
    let main_turn = spec.turn_id.is_some();
    let caller = Caller::model(main_turn);
    let estimate = ceiling.or_else(|| estimate(&s.catalog, request));
    let (clock, config, budget, cancel) = (
        s.clock.clone(),
        s.config.clone(),
        s.budget.clone(),
        spec.cancel.clone(),
    );
    s.llm_state
        .dispatch_if(id, move |tx, request_id| {
            let now = clock.now_ms();
            if cancel.is_cancelled() {
                return Ok(false);
            }
            let mission_limit = match authority(tx, &session, run.as_deref(), now, caller)? {
                Authority::Denied => return Ok(false),
                Authority::Mission(limit) => Some(limit),
                Authority::Ordinary => None,
            };
            // Sans tarif, répartir le palier de coût sur un tour standard.
            // Chaque tentative inconnue garde sa part jusqu’à rapprochement.
            let cfg = config.config();
            let checkpoint = cfg.budget.turn_checkpoint_usd;
            let estimate = estimate
                .or_else(|| (checkpoint > 0.0).then_some(checkpoint / f64::from(TURN_CALLS)));
            Reservation {
                request_id,
                session: &session,
                run: run.as_deref(),
                day: &budget.day_at(now),
                estimate,
                mission_limit,
                main_turn,
            }
            .reserve(tx, &cfg.budget)
        })
        .await
}

pub(super) fn uncertain(e: &LlmError, reserved: bool) -> bool {
    e.maybe_billed
        || (reserved
            && matches!(
                e.kind,
                LlmErrorKind::Cancelled | LlmErrorKind::Transient | LlmErrorKind::Other
            ))
}

impl AgentLoop {
    pub(super) async fn prepare_attempt(
        &self,
        spec: &TurnSpec,
        request: &ChatRequest,
        provider: &str,
        ceiling: Option<f64>,
    ) -> anyhow::Result<Option<(String, bool)>> {
        let s = &self.services;
        // Machine d'état des appels LLM (§4.3). Les trois clés de l'empreinte sont
        // calculées sur le corps réellement envoyé : c'est par elles que la requête
        // se retrouve, le corps n'étant jamais recopié (issue #205).
        let llm_id = format!("q_{}", penelope_kernel::ids::Ulid::new());
        let body = serde_json::to_value(request).unwrap_or(Value::Null);
        let keys = Fingerprint::of(&request.messages, &request.tools).keys();
        s.llm_state
            .plan(
                penelope_llm::PlannedCall {
                    id: &llm_id,
                    session_id: Some(spec.session_id.as_str()),
                    run_id: spec.run(),
                    model: &request.model,
                    provider,
                    keys,
                },
                &body,
            )
            .await?;
        let reserved = ceiling.is_some()
            || self.delegated
            || spec.run().is_some_and(|id| id.starts_with("m_"));
        let admitted = if reserved {
            dispatch(s, spec, &llm_id, request, ceiling).await?
        } else {
            s.llm_state.dispatching(&llm_id).await?
        };
        if !admitted {
            return Ok(None);
        }
        if spec.cancel.is_cancelled() {
            s.llm_state
                .failed(&llm_id, "annulation avant émission", false)
                .await?;
            return Ok(None);
        }
        Ok(Some((llm_id, reserved)))
    }
}
