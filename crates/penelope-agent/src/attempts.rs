//! Tentatives hors surface : ce qu'un appel au modèle a coûté sans donner de réponse
//! (issue #206, épopée #208, tâche T9).
//!
//! Un flux coupé après du texte, une erreur d'avant flux, un repli, une réponse vide
//! relancée : chacun devient une [`Attempt`] remise au port [`AttemptSink`] (T15), que la
//! composition écrit en `conv.attempt` du journal, jamais dans la surface
//! (`design/v1/source-de-verite.md` §2.2). Seule la consigne de relance d'une
//! réponse vide est lue par la requête suivante du même tour ; en phase 1 elle reste
//! ajoutée à la main par la boucle, avec le même texte que le pliage.
//!
//! Aucune ligne d'usage n'est écrite ici : une réponse vide est déjà comptée par
//! `budget.record`, et une tentative échouée n'a pas d'usage connu.

use super::*;
use penelope_app::attempts::{Attempt, AttemptCause, TokenUsage};
use penelope_kernel::journal::CallRecord;
use std::sync::atomic::{AtomicU32, Ordering};

/// Tentatives gardées par tour : au-delà, elles ne sont plus que dans les journaux
/// du daemon. Une boucle de replis ne remplit pas la base.
pub const MAX_ATTEMPTS_PER_TURN: u32 = 10;

/// Consigne ajoutée à la requête qui suit une réponse vide. Vue du modèle seulement :
/// elle est dans le `conv.attempt`, jamais dans l'historique.
pub const EMPTY_RETRY_PROMPT: &str = "(Relance automatique : ta réponse précédente était vide. \
     Réponds maintenant, en texte, au dernier message.)";

/// Caractères du partiel cités au propriétaire et dans les journaux.
const EXCERPT_CHARS: usize = 200;

/// Les tentatives d'une exécution de la boucle : l'étape en cours, la consigne de
/// relance en vigueur et le compte, pour le plafond.
#[derive(Default)]
pub(super) struct Attempts {
    step: AtomicU32,
    recorded: AtomicU32,
    retry_prompt: Mutex<Option<&'static str>>,
    /// La ligne `llm_requests` du dernier appel parti : celle d'une réponse vide.
    last_request: Mutex<Option<String>>,
    /// Échecs depuis la dernière réponse, et le dernier motif : ce que l'annonce d'un
    /// repli dit (#333).
    failures: Mutex<(u32, Option<String>)>,
}

impl Attempts {
    /// Étape (itération + 1) de l'appel qui part.
    pub(super) fn at_step(&self, step: u32) {
        self.step.store(step, Ordering::SeqCst);
    }

    /// La consigne que les requêtes suivantes ajoutent, jusqu'à une réponse écrite.
    pub(super) fn set_retry_prompt(&self, prompt: Option<&'static str>) {
        *self.retry_prompt.lock().unwrap_or_else(|p| p.into_inner()) = prompt;
    }

    pub(super) fn retry_prompt(&self) -> Option<&'static str> {
        *self.retry_prompt.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// L'appel qui part, par sa ligne `llm_requests`.
    pub(super) fn sent(&self, llm_request_id: &str) {
        *self.last_request.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(llm_request_id.to_string());
    }

    /// Les échecs depuis la dernière réponse, remis à zéro : une réponse vient d'arriver.
    pub(super) fn take_failures(&self) -> (u32, Option<String>) {
        std::mem::take(&mut *self.failures.lock().unwrap_or_else(|p| p.into_inner()))
    }

    /// Garde une tentative par le port. Le partiel et l'erreur sont rédigés (#134).
    /// Au-delà du plafond, seule la ligne de journal reste. Un échec d'écriture ne change
    /// pas l'issue de l'appel : il ne coûte que la trace.
    pub(super) async fn record(&self, s: &AgentServices, spec: &TurnSpec, mut p: Attempt) {
        if let Some(e) = &p.error {
            let mut f = self.failures.lock().unwrap_or_else(|p| p.into_inner());
            *f = (f.0 + 1, Some(e.chars().take(100).collect()));
        }
        p.turn = spec.origin().map(str::to_owned);
        p.step = self.step.load(Ordering::SeqCst);
        // Une tentative est toujours celle du dernier appel parti : une réponse vide
        // est épinglée à sa requête comme un échec (§2.2).
        if p.llm_request_id.is_none() {
            p.llm_request_id = self
                .last_request
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
        }
        // La requête qui suit ajoute encore la consigne : le pliage doit la retrouver
        // sur la dernière tentative, quelle qu'en soit la cause.
        if p.retry_prompt.is_none() {
            p.retry_prompt = self.retry_prompt().map(String::from);
        }
        let redact = |t: &mut Option<String>| {
            if let Some(v) = t.as_mut() {
                *v = penelope_observe::redact(v);
            }
        };
        redact(&mut p.partial_text);
        redact(&mut p.partial_reasoning);
        redact(&mut p.error);
        tracing::warn!(
            turn = spec.origin(),
            session = %spec.session_id,
            step = p.step,
            cause = p.cause.as_str(),
            model = p.model.as_deref(),
            provider = p.provider.as_deref(),
            upstream = p.upstream.as_deref(),
            error = p.error.as_deref(),
            text = p.partial_text.as_deref().map(excerpt).as_deref(),
            "tentative sans réponse"
        );
        let n = self.recorded.fetch_add(1, Ordering::SeqCst);
        if n >= MAX_ATTEMPTS_PER_TURN {
            if n == MAX_ATTEMPTS_PER_TURN {
                tracing::warn!(
                    session = %spec.session_id,
                    max = MAX_ATTEMPTS_PER_TURN,
                    "plafond de tentatives du tour atteint : les suivantes ne sont plus journalisées"
                );
            }
            return;
        }
        if let Err(e) = s.attempts.record(spec.session_id.as_str(), &p).await {
            tracing::warn!(session = %spec.session_id, error = %e, "tentative non journalisée");
        }
    }
}

/// Ce qu'un flux a déjà livré, texte et raisonnement : le partiel d'une tentative, s'il
/// casse.
#[derive(Default)]
pub(super) struct Partial(Mutex<(String, String)>);

impl Partial {
    pub(super) fn text(&self, t: &str) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .0
            .push_str(t);
    }

    pub(super) fn reasoning(&self, t: &str) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .1
            .push_str(t);
    }

    /// Verse le partiel dans la tentative ; rend le texte, que le propriétaire a vu.
    pub(super) fn into_attempt(self, attempt: &mut Attempt) -> String {
        let (text, reasoning) = self.0.into_inner().unwrap_or_else(|p| p.into_inner());
        attempt.partial_text = (!text.is_empty()).then(|| text.clone());
        attempt.partial_reasoning = (!reasoning.is_empty()).then_some(reasoning);
        text
    }
}

/// Ce qu'une réponse du modèle dit de son appel, sans son contenu.
pub(super) fn call_record(r: &ChatResponse) -> CallRecord {
    CallRecord {
        model: Some(r.model.clone()),
        provider: Some(r.provider.clone()),
        upstream: r.upstream.clone(),
        generation_id: (!r.id.is_empty()).then(|| r.id.clone()),
        finish: Some(format!("{:?}", r.finish).to_lowercase()),
        usage: Some(TokenUsage {
            prompt: r.usage.prompt,
            completion: r.usage.completion,
            cached: r.usage.cached,
            cache_write: r.usage.cache_write,
            reasoning: r.usage.reasoning,
        }),
        cost_usd: Some(r.cost_usd),
        estimated: r.cost_estimated,
        ..Default::default()
    }
}

/// Une réponse reçue puis écartée (réponse vide) : son appel, son usage et son coût,
/// que `budget.record` a déjà comptés. Rien de son contenu n'entre en surface.
pub(super) fn of_response(cause: AttemptCause, r: &ChatResponse) -> Attempt {
    let call = call_record(r);
    Attempt {
        model: call.model,
        provider: call.provider,
        upstream: call.upstream,
        usage: call.usage,
        cost_usd: call.cost_usd,
        partial_reasoning: (!r.reasoning.is_empty()).then(|| r.reasoning.clone()),
        ..Attempt::new(cause)
    }
}

/// Cause d'une tentative échouée : un repli quand la suite change de modèle, sinon le
/// moment de l'échec.
pub(super) fn failure_cause(streamed: bool, fell_back: bool) -> AttemptCause {
    match (fell_back, streamed) {
        (true, _) => AttemptCause::Fallback,
        (false, true) => AttemptCause::StreamCut,
        (false, false) => AttemptCause::BeforeStream,
    }
}

/// Le début d'un partiel, sur une ligne, borné.
pub(super) fn excerpt(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= EXCERPT_CHARS {
        return flat;
    }
    let mut cut: String = flat.chars().take(EXCERPT_CHARS).collect();
    cut.push('…');
    cut
}

/// Ce qui est dit au propriétaire d'une réponse coupée en cours d'écriture : le début
/// reçu, cité, et où il est gardé.
pub(super) fn stream_cut_message(error: &str, partial: &str) -> String {
    let kept = excerpt(&penelope_observe::redact(partial));
    format!(
        "{error}\n\nLa réponse a été coupée en cours d'écriture. Son début est gardé dans le \
         journal du tour, hors de la conversation : « {kept} »"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_partial_is_cited_by_its_beginning() {
        let long = "mot ".repeat(100);
        let cited = excerpt(&long);
        assert_eq!(cited.chars().count(), EXCERPT_CHARS + 1);
        assert!(cited.ends_with('…'));
        assert_eq!(excerpt("  deux\nlignes "), "deux lignes");
        let msg = stream_cut_message("provider indisponible", "Voici le début");
        assert!(msg.contains("coupée en cours d'écriture"), "{msg}");
        assert!(msg.contains("« Voici le début »"), "{msg}");
    }

    #[test]
    fn a_fallback_names_the_attempt_whatever_the_phase() {
        assert_eq!(failure_cause(false, false), AttemptCause::BeforeStream);
        assert_eq!(failure_cause(true, false), AttemptCause::StreamCut);
        assert_eq!(failure_cause(false, true), AttemptCause::Fallback);
        assert_eq!(failure_cause(true, true), AttemptCause::Fallback);
    }
}
