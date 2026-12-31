//! Providers : OpenRouter et endpoint OpenAI-compatible générique (§10.1).
//!
//! Le streaming SSE est **obligatoire** : le PRD exige un premier retour visible en
//! moins de 1,5 s (§1), et la machine d'état des appels (§4.3) s'appuie sur l'arrivée des
//! en-têtes pour distinguer `dispatching` de `response_started`.

use crate::catalog::{Catalog, ModelInfo, parse_openrouter_models, strip_provider};
use crate::sse::{EventAccumulator, SseDecoder, StreamAccumulator};
use crate::types::*;
use futures::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Flux de fragments renvoyé par un provider.
pub type ChunkStream = mpsc::Receiver<StreamChunk>;

#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;

    /// Filtre le rendu avant empreinte et réservation. Seul un transport contrôlé
    /// produit un plafond ferme et interdit les reprises implicites.
    async fn prepare_chat(&self, _req: &mut ChatRequest) -> Result<Option<f64>> {
        Ok(None)
    }

    /// Waiting for an offline slot is not a dispatched request.
    async fn admit_scheduled(
        &self,
        _req: &mut ChatRequest,
        _cancel: &CancelToken,
    ) -> Result<Option<LocalSlot>> {
        Ok(None)
    }
    async fn observe_chat(&self, _response: &mut ChatResponse) {}

    /// Lance un appel en streaming. Le `Sender` est fermé à la fin du flux.
    async fn chat_stream(
        &self,
        req: ChatRequest,
        cancel: tokio_util_lite::CancelToken,
    ) -> Result<ChunkStream>;

    /// Rafraîchit le catalogue depuis le provider.
    async fn fetch_models(&self) -> Result<Vec<ModelInfo>>;

    /// Embeddings (§6.11) : un vecteur par texte, dans l'ordre.
    async fn embed(&self, model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
        let _ = (model, inputs);
        Err(LlmError::new(
            LlmErrorKind::BadRequest,
            format!("le provider `{}` ne calcule pas d'embeddings", self.name()),
        ))
    }

    /// Transcrit un fichier audio (rôle `stt`). Le nom de fichier porte le format
    /// (`.ogg`, `.mp3`, `.wav`…), que les serveurs lisent à l'extension.
    async fn transcribe(
        &self,
        model: &str,
        audio: Vec<u8>,
        filename: &str,
        language: Option<&str>,
    ) -> Result<Transcription> {
        let _ = (model, audio, filename, language);
        Err(LlmError::new(
            LlmErrorKind::BadRequest,
            format!("le provider `{}` ne sait pas transcrire", self.name()),
        ))
    }

    /// Synthèse vocale (rôle `tts`, issue #41) : `POST /audio/speech`, renvoie les octets
    /// audio au format demandé (`wav`).
    async fn speak(&self, model: &str, input: &str, voice: &str, format: &str) -> Result<Vec<u8>> {
        let _ = (model, input, voice, format);
        Err(LlmError::new(
            LlmErrorKind::BadRequest,
            format!(
                "le provider `{}` ne sait pas synthétiser la voix",
                self.name()
            ),
        ))
    }
}

/// Texte au plus par appel de synthèse vocale.
pub const SPEECH_MAX_CHARS: usize = 4_000;

/// Synthèse sur un endpoint `/audio/speech` OpenAI-compatible (mlx-audio, Kokoro-FastAPI…).
async fn read_audio_response(mut resp: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(map_reqwest_error)? {
        if bytes.len() + chunk.len() > limit {
            return Err(LlmError::new(
                LlmErrorKind::Other,
                "réponse audio trop longue",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn speak_openai(
    request: reqwest::RequestBuilder,
    model: &str,
    input: &str,
    voice: &str,
    format: &str,
) -> Result<Vec<u8>> {
    if input.trim().is_empty() {
        return Err(LlmError::new(LlmErrorKind::BadRequest, "texte vide"));
    }
    if input.chars().count() > SPEECH_MAX_CHARS {
        return Err(LlmError::new(
            LlmErrorKind::BadRequest,
            format!("texte trop long pour une synthèse ({SPEECH_MAX_CHARS} caractères au plus)"),
        ));
    }
    let resp = request
        .json(&json!({
            "model": strip_provider(model),
            "input": input,
            "voice": voice,
            "response_format": format,
        }))
        .send()
        .await
        .map_err(map_reqwest_error)?;
    let status = resp.status().as_u16();
    let is_json = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("json"));
    let bytes = read_audio_response(resp, 16 * 1024 * 1024).await?;
    if status >= 400 || is_json {
        return Err(LlmError::from_status(
            status.max(500),
            "synthèse indisponible",
        ));
    }
    if bytes.is_empty() {
        return Err(LlmError::new(LlmErrorKind::Other, "synthèse vide"));
    }
    Ok(bytes)
}

/// Taille maximale d'un envoi multipart de transcription (limite d'OpenAI et d'OpenRouter).
pub const TRANSCRIPTION_MAX_BYTES: usize = 25 * 1024 * 1024;

/// Envoie un audio en `multipart/form-data` à un endpoint `/audio/transcriptions`
/// OpenAI-compatible (OpenRouter, whisper.cpp, faster-whisper-server…).
async fn transcribe_multipart(
    request: reqwest::RequestBuilder,
    model: &str,
    audio: Vec<u8>,
    filename: &str,
    language: Option<&str>,
) -> Result<Transcription> {
    if audio.is_empty() {
        return Err(LlmError::new(LlmErrorKind::BadRequest, "audio vide"));
    }
    if audio.len() > TRANSCRIPTION_MAX_BYTES {
        return Err(LlmError::new(
            LlmErrorKind::BadRequest,
            format!(
                "audio trop gros pour une transcription ({} Mo, 25 au plus)",
                audio.len() / (1024 * 1024)
            ),
        ));
    }
    let mut form = reqwest::multipart::Form::new()
        .text("model", strip_provider(model).to_string())
        .text("response_format", "json")
        .part(
            "file",
            reqwest::multipart::Part::bytes(audio).file_name(filename.to_string()),
        );
    if let Some(l) = language.filter(|l| !l.is_empty()) {
        form = form.text("language", l.to_string());
    }
    let resp = request
        .multipart(form)
        .send()
        .await
        .map_err(map_reqwest_error)?;
    let status = resp.status().as_u16();
    let body = read_audio_response(resp, 256 * 1024).await?;
    if status >= 400 {
        return Err(LlmError::from_status(status, "transcription indisponible"));
    }
    let v: Value = serde_json::from_slice(&body)
        .map_err(|_| LlmError::new(LlmErrorKind::Other, "transcription illisible"))?;
    if v.get("error").is_some() {
        return Err(LlmError::from_status(
            status.max(500),
            "transcription refusée",
        ));
    }
    let usage = v.get("usage");
    Ok(Transcription {
        text: v
            .get("text")
            .and_then(|t| t.as_str())
            .unwrap_or_default()
            .trim()
            .to_string(),
        seconds: usage
            .and_then(|u| u.get("seconds"))
            .and_then(|x| x.as_f64())
            .or_else(|| v.get("duration").and_then(|x| x.as_f64())),
        cost_usd: usage.and_then(|u| u.get("cost")).and_then(|x| x.as_f64()),
    })
}

/// Jeton d'annulation minimal (§3.3), sans dépendre de `tokio-util`.
pub mod tokio_util_lite {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Propagé à chaque appel LLM, outil et processus.
    ///
    /// Un jeton enfant suit son parent sans l'entraîner : annuler le run annule l'étape en
    /// cours, annuler une étape (délai dépassé) ne touche pas le run ni ses sœurs
    /// (issue #56).
    #[derive(Clone, Default)]
    pub struct CancelToken {
        flag: Arc<AtomicBool>,
        parent: Option<Arc<CancelToken>>,
    }

    impl CancelToken {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn cancel(&self) {
            self.flag.store(true, Ordering::SeqCst);
        }
        pub fn is_cancelled(&self) -> bool {
            self.flag.load(Ordering::SeqCst)
                || self.parent.as_ref().is_some_and(|p| p.is_cancelled())
        }
        /// Jeton enfant lié au parent : annuler le parent annule l'enfant, jamais
        /// l'inverse.
        pub fn child(&self) -> CancelToken {
            CancelToken {
                flag: Arc::new(AtomicBool::new(false)),
                parent: Some(Arc::new(self.clone())),
            }
        }
    }
}

pub use tokio_util_lite::CancelToken;

mod body;
mod openai_compat;
mod openrouter;
mod stream;
#[cfg(test)]
use body::message_to_json;
pub use body::*;
use openai_compat::embed_openai;
pub use openai_compat::*;
pub use openrouter::*;
#[cfg(test)]
use stream::local_window;
pub use stream::*;
use stream::{announced_window, map_reqwest_error};

/// Fabrique de providers à partir de la configuration.
pub struct ProviderSet {
    pub openrouter: Option<Arc<OpenRouterProvider>>,
    pub compat: Option<Arc<OpenAiCompatProvider>>,
    /// Endpoints actifs de `providers.extra`, avec les modèles que chacun sert (#259).
    pub extra: Vec<(Vec<String>, Arc<OpenAiCompatProvider>)>,
    /// Backend Codex d'un abonnement ChatGPT, quand un compte est connecté (issue #142).
    pub codex: Option<Arc<crate::codex::CodexProvider>>,
    pub catalog: Catalog,
}

impl ProviderSet {
    /// Validate the actual cached endpoint as well as the configured one.
    pub fn resolve_loopback(
        &self,
        model_id: &str,
    ) -> std::result::Result<Arc<dyn Provider>, String> {
        let bare = crate::catalog::strip_provider(model_id);
        if matches!(
            crate::catalog::provider_of(model_id),
            "local" | "openai_compat"
        ) && let Some(p) = self
            .extra
            .iter()
            .find(|(ids, _)| ids.iter().any(|id| id == bare))
            .map(|(_, p)| p)
            .or(self.compat.as_ref())
            && penelope_kernel::config::loopback_url(p.base_url())
        {
            return Ok(p.clone());
        }
        Err("serveur d’inférence sur cette machine indisponible, vérifier providers.local et models.routing.hybrid.local".into())
    }

    pub fn get(&self, model_id: &str) -> Option<Arc<dyn Provider>> {
        if !model_id.split_once(':').is_some_and(|(family, id)| {
            penelope_kernel::config::is_provider_prefix(family) && !id.is_empty()
        }) {
            return None;
        }
        match crate::catalog::provider_of(model_id) {
            // Un modèle `codex:` ne part **jamais** ailleurs : aucun autre fournisseur ne
            // le sert, et un repli silencieux enverrait `codex:gpt-6-astra` comme nom de
            // modèle à OpenRouter (issue #142). Sans compte connecté, pas de provider :
            // le routeur se replie sur l'alias suivant, en le disant.
            "codex" => self.codex.clone().map(|p| p as Arc<dyn Provider>),
            "openrouter" => self.openrouter.clone().map(|p| p as Arc<dyn Provider>),
            // Même règle que `Providers::local_endpoint` : l'endpoint supplémentaire qui
            // liste le modèle, sinon `providers.local` (#259). Jamais OpenRouter : un
            // modèle local ne part pas en ligne, il échoue en le disant (#335).
            _ => {
                let bare = crate::catalog::strip_provider(model_id);
                self.extra
                    .iter()
                    .find(|(models, _)| models.iter().any(|m| m == bare))
                    .map(|(_, p)| p.clone() as Arc<dyn Provider>)
                    .or_else(|| self.compat.clone().map(|p| p as Arc<dyn Provider>))
            }
        }
    }

    /// Le fournisseur d'un modèle, ou pourquoi il n'y en a pas, en clair.
    pub fn resolve(&self, model_id: &str) -> std::result::Result<Arc<dyn Provider>, String> {
        self.get(model_id)
            .ok_or_else(|| match crate::catalog::provider_of(model_id) {
                "local" | "openai_compat" => format!(
                    "aucun endpoint local ne sert `{model_id}` : l'ajouter à la liste `models` \
                     d'un `providers.extra.*` actif, ou activer `providers.local`. Un modèle \
                     local ne part jamais en ligne"
                ),
                "codex" => format!(
                    "`{model_id}` : aucun compte ChatGPT connecté (`penelope model auth codex`)"
                ),
                _ => format!("aucun provider configuré pour `{model_id}`"),
            })
    }
}

#[cfg(test)]
mod tests;
