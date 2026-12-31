//! Sections `[providers]`, `[models]` et `[models.routing]` : fournisseurs et modèles.

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Providers {
    pub openrouter: OpenRouter,
    pub local: LocalProvider,
    /// Backend Codex d'un abonnement ChatGPT (issue #142).
    pub codex: Codex,
    /// Endpoints OpenAI-compatibles supplémentaires : chacun sert les modèles de sa liste
    /// `models` (#259), par exemple mlx_lm.server pour le texte à côté de mlx-audio.
    pub extra: BTreeMap<String, LocalProvider>,
}

impl Providers {
    /// Endpoint qui sert un modèle `local:` ou `openai_compat:` (nom sans préfixe) :
    /// l'endpoint supplémentaire actif qui le liste, sinon `providers.local` s'il est
    /// actif (#259). `penelope-llm` route selon la même règle.
    pub fn local_endpoint(&self, model: &str) -> Option<(&str, &LocalProvider)> {
        self.extra
            .iter()
            .find(|(_, e)| e.enabled && e.models.iter().any(|m| m == model))
            .map(|(name, e)| (name.as_str(), e))
            .or_else(|| self.local.enabled.then_some(("local", &self.local)))
    }

    /// Un modèle `local:` ou `openai_compat:` a-t-il un endpoint actif qui le sert ? La
    /// voix comme le texte suivent la même règle : un endpoint de `providers.extra` qui le
    /// liste suffit, `providers.local` éteint (#335). Un modèle en ligne passe.
    pub fn check_local(&self, model_id: &str) -> std::result::Result<(), String> {
        let Some((prefix, bare)) = model_id.split_once(':') else {
            return Ok(());
        };
        if !matches!(prefix, "local" | "openai_compat") || self.local_endpoint(bare).is_some() {
            return Ok(());
        }
        Err(format!(
            "`{model_id}` vise un serveur local, mais aucun endpoint actif ne le sert : \
             l'ajouter à la liste `models` d'un `providers.extra.*` actif, ou \
             `penelope config set providers.local.enabled true`"
        ))
    }
}

/// Préfixes de fournisseur reconnus dans un identifiant `fournisseur:modèle` (§10.2).
///
/// La liste vit ici parce que `penelope-llm` (qui découpe les identifiants) et la
/// validation de configuration (qui refuse un préfixe inconnu) doivent dire la même
/// chose. Un identifiant dont la partie gauche n'est pas de cette liste **et** porte un
/// `/` reste un modèle OpenRouter à suffixe (`x-ai/grok-4:free`).
pub const PROVIDER_PREFIXES: &[&str] = &["openrouter", "openai_compat", "local", "codex"];

/// Vrai si `p` nomme un fournisseur.
pub fn is_provider_prefix(p: &str) -> bool {
    PROVIDER_PREFIXES.contains(&p)
}

/// Vérifie un identifiant de modèle d'alias. Un préfixe inconnu est une faute de frappe
/// (`openroutr:`, `codx:`) : avant, il partait en silence chez OpenRouter, identifiant
/// complet en nom de modèle (issue #142).
pub fn check_model_id(id: &str) -> std::result::Result<(), String> {
    let Some((prefix, rest)) = id.split_once(':') else {
        return Err(format!(
            "`{id}` doit être de la forme `fournisseur:modèle` ({})",
            PROVIDER_PREFIXES.join(", ")
        ));
    };
    if is_provider_prefix(prefix) {
        return if rest.trim().is_empty() {
            Err(format!("`{id}` : aucun modèle après `{prefix}:`"))
        } else {
            Ok(())
        };
    }
    // `x-ai/grok-4:free` : pas un préfixe de fournisseur, un identifiant OpenRouter qui
    // porte un suffixe de variante. Le `/` du vendeur le distingue d'une faute de frappe.
    if prefix.contains('/') {
        return Ok(());
    }
    Err(format!(
        "`{id}` : fournisseur `{prefix}` inconnu (attendu {})",
        PROVIDER_PREFIXES.join(", ")
    ))
}

/// Backend Codex d'un abonnement ChatGPT (issue #142) : les modèles du plan (`gpt-6-astra`,
/// `gpt-5.6-*`) par « Sign in with ChatGPT », sans clé d'API.
///
/// Usage **toléré** par OpenAI (page « Codex for Open Source », déclarations publiques),
/// jamais garanti par contrat : Pénélope emprunte l'identité du client Codex CLI, et le
/// fournisseur peut être coupé du jour au lendemain. Repli documenté : une clé d'API sur
/// `openai_compat`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Codex {
    /// Fournisseur actif. Faux tant que le compte n'est pas connecté
    /// (`penelope model auth codex`).
    pub enabled: bool,
    /// Adresse du backend Codex.
    pub base_url: String,
    /// Serveur d'autorisation du compte ChatGPT.
    pub issuer: String,
    /// Identifiant du client OAuth, celui de Codex CLI.
    pub client_id: String,
    /// En-tête `originator` envoyé au backend. Le serveur filtre cette valeur : la changer
    /// sans raison donne un 403 sur toutes les requêtes.
    pub originator: String,
    /// Version de client annoncée (`User-Agent`, `?client_version=`). `auto` : celle du
    /// Codex CLI installé (PATH ou application ChatGPT), sinon la dernière connue à la
    /// compilation ; une version posée l'épingle. Le catalogue et certains identifiants de
    /// modèle en dépendent (issue #148), et une identité en retard coïncide avec des
    /// surcharges (issue #313) : `doctor` signale un retard de plus de dix versions.
    pub client_version: String,
    /// Silence toléré pendant un flux, comme pour OpenRouter.
    pub stream_idle_timeout: String,
    /// Nouvelles tentatives d'un modèle `codex:` sur erreur transitoire, avant le flux
    /// (5xx, coupure : 1 s, 2 s, 4 s…) comme pendant le flux avant tout texte
    /// (« servers overloaded » : 2 s, 4 s, 8 s, 16 s), avant le repli. 5 comme Codex CLI
    /// (`stream_max_retries`). Un 429 de quota n'est jamais rejoué. 0 : aucune.
    pub request_retries: u32,
    /// Résumé de raisonnement demandé (`auto`, `concise`, `detailed`, ou vide).
    pub reasoning_summary: String,
    /// Verbosité du texte rendu (`low`, `medium`, `high`).
    pub verbosity: String,
    /// Part de la fenêtre de quota qui déclenche une alerte (0 à 1).
    pub quota_alert_ratio: f64,
    /// Part de la fenêtre de quota au-delà de laquelle le fournisseur se met en retrait et
    /// laisse le repli jouer (0 à 1).
    pub quota_stop_ratio: f64,
    /// Modèles servis, en repli quand `GET /models` ne répond pas.
    pub models: Vec<String>,
}

impl Default for Codex {
    fn default() -> Self {
        Codex {
            enabled: false,
            base_url: "https://chatgpt.com/backend-api/codex".into(),
            issuer: "https://auth.openai.com".into(),
            client_id: "app_EMoamEEZ73f0CkXaXp7hrann".into(),
            originator: "codex_cli_rs".into(),
            client_version: "auto".into(),
            stream_idle_timeout: "120s".into(),
            request_retries: 5,
            reasoning_summary: "auto".into(),
            verbosity: "medium".into(),
            quota_alert_ratio: 0.8,
            quota_stop_ratio: 0.95,
            models: vec![
                "gpt-6-astra".into(),
                "gpt-5.6-sol".into(),
                "gpt-5.6-terra".into(),
                "gpt-5.6-luna".into(),
                "gpt-5.5".into(),
                "gpt-5.4".into(),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenRouter {
    /// Clé d'API, par référence au magasin de secrets.
    pub api_key: String,
    /// Adresse de l'API OpenRouter.
    pub base_url: String,
    /// Nouvelles tentatives sur erreur transitoire **avant** le flux (5xx, délai de
    /// connexion, limite de débit : 1 s, 2 s, 4 s, 8 s) et pendant le flux avant tout
    /// texte (2 s, 4 s, 8 s, 16 s), avant le repli ; un modèle `codex:` suit
    /// `providers.codex.request_retries`. 0 : aucune.
    pub request_retries: u32,
    /// Silence toléré **pendant** un flux : au-delà, le flux est coupé et relancé. Tout
    /// octet reçu, commentaire compris, remet le compteur à zéro.
    pub stream_idle_timeout: String,
    /// Période de rechargement du catalogue de modèles.
    pub catalog_refresh: String,
    /// Attribution (`HTTP-Referer`, `X-OpenRouter-Title`, `X-OpenRouter-Categories`).
    pub referer: String,
    /// Titre d'attribution (`X-OpenRouter-Title`).
    pub title: String,
    /// Catégories d'attribution (`X-OpenRouter-Categories`).
    pub categories: String,
    pub routing: OpenRouterRouting,
    /// Fournisseur actif.
    pub enabled: bool,
}

impl Default for OpenRouter {
    fn default() -> Self {
        OpenRouter {
            api_key: "${SECRET:openrouter_api_key}".into(),
            base_url: "https://openrouter.ai/api/v1".into(),
            request_retries: 4,
            stream_idle_timeout: "120s".into(),
            catalog_refresh: "6h".into(),
            referer: "https://github.com/edouard-claude/penelope".into(),
            title: "Penelope".into(),
            categories: "personal-agent".into(),
            routing: OpenRouterRouting::default(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenRouterRouting {
    /// OpenRouter peut passer à un autre provider du même modèle en cas d'échec.
    pub allow_fallbacks: bool,
    /// Ordre imposé des providers. Attention : il désactive le routage collant, donc le
    /// cache de préfixe entre deux tours.
    pub order: Vec<String>,
    /// `deny` : uniquement des providers qui ne conservent pas les données.
    pub data_collection: String,
    /// Uniquement les providers qui acceptent tous les paramètres de la requête.
    pub require_parameters: bool,
    /// Uniquement des endpoints à rétention nulle (ZDR).
    pub zdr: bool,
    /// `price`, `throughput` ou `latency` ; vide = répartition par défaut d'OpenRouter.
    pub sort: String,
    /// Providers autorisés, à l'exclusion des autres ; vide : tous.
    pub only: Vec<String>,
    /// Providers exclus.
    pub ignore: Vec<String>,
    /// Quantifications acceptées (`fp8`, `bf16`…) ; vide = toutes.
    pub quantizations: Vec<String>,
}

impl Default for OpenRouterRouting {
    fn default() -> Self {
        OpenRouterRouting {
            allow_fallbacks: true,
            order: Vec::new(),
            data_collection: "allow".into(),
            require_parameters: false,
            zdr: false,
            sort: String::new(),
            only: Vec::new(),
            ignore: Vec::new(),
            quantizations: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalProvider {
    /// Type d'endpoint (`openai_compat`).
    pub kind: String,
    /// Adresse de l'endpoint OpenAI-compatible.
    pub base_url: String,
    /// Clé éventuelle, par référence au magasin de secrets.
    pub api_key: String,
    /// Endpoint actif.
    pub enabled: bool,
    /// Modèles servis par l'endpoint ; pour un endpoint de `providers.extra`, les seuls
    /// qui y partent (`local:<modèle>`), les autres restant à `providers.local` (#259).
    pub models: Vec<String>,
    /// Silence toléré pendant un flux, comme pour OpenRouter.
    pub stream_idle_timeout: String,
    /// Fenêtre de contexte annoncée pour les modèles servis par cet endpoint, quand
    /// `GET /models` ne la donne pas.
    pub context_window: u64,
}

impl Default for LocalProvider {
    fn default() -> Self {
        LocalProvider {
            kind: "openai_compat".into(),
            base_url: "http://127.0.0.1:8080/v1".into(),
            api_key: String::new(),
            enabled: false,
            models: Vec::new(),
            stream_idle_timeout: "120s".into(),
            context_window: 32_768,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Models {
    /// Alias de modèle vers un identifiant `fournisseur:modèle` (§10.2) : des noms courts,
    /// que les profils peuvent citer à la place d'un identifiant.
    pub aliases: BTreeMap<String, String>,
    /// Profil actif (#332) : `defaut` tant que le propriétaire n'en a pas choisi d'autre.
    pub profile: String,
    /// Profils de modèles (#332) : un principal, des surcharges par rôle, des modèles de
    /// capacité. Sans `defaut` écrit, il est déduit de `roles` et `routing`.
    pub profiles: BTreeMap<String, ModelProfile>,
    /// Clés d'avant les profils : rôle vers alias. Lues pour déduire le profil `defaut`
    /// tant qu'il n'est pas écrit, ignorées ensuite.
    pub roles: BTreeMap<String, String>,
    /// Classifieur (`classifier`, `sticky`, toujours lus) ; étages et replis d'avant les
    /// profils, lus comme `roles`.
    pub routing: Routing,
    /// Repère des coordonnées que rend le modèle du rôle `image_locate` : `auto` (déduit
    /// de la famille du modèle et des valeurs rendues), `pixels` (pixels de l'image) ou
    /// `per_mille` (0 à 1000 sur chaque axe, comme UI-TARS et Qwen3-VL). `image_inspect`
    /// ramène toujours les points en pixels de l'image, et refuse ceux qui ne tiennent
    /// pas dans le repère.
    pub locate_frame: String,
}

/// Repères de coordonnées d'un modèle de pointage (issues #125 et #128).
pub const LOCATE_FRAMES: &[&str] = &["auto", "pixels", "per_mille"];

/// Forme attendue d'une valeur, d'après la valeur en place : pour un message qui dit quoi
/// écrire au lieu de l'erreur brute du désérialiseur (issue #138).
pub fn expected_shape(current: &serde_json::Value) -> &'static str {
    match current {
        serde_json::Value::Array(_) => "une liste : `[\"a\", \"b\"]`, ou une valeur seule",
        serde_json::Value::Number(_) => "un nombre",
        serde_json::Value::Bool(_) => "`true` ou `false`",
        serde_json::Value::Object(_) => "une table : `{\"clé\": \"valeur\"}`",
        _ => "une chaîne",
    }
}

/// Valeur donnée à un champ liste : une valeur seule vaut une liste d'un élément, jamais
/// découpée (`"a b"` donne `["a b"]`, pas deux éléments) ; une liste passe telle quelle ;
/// le reste est refusé en nommant la forme attendue. Même règle pour `config set` et
/// `mcp edit` (issue #138).
pub fn list_value(
    field: &str,
    current: &serde_json::Value,
    new: serde_json::Value,
) -> std::result::Result<serde_json::Value, String> {
    if !current.is_array() {
        return Ok(new);
    }
    match new {
        serde_json::Value::Array(_) => Ok(new),
        serde_json::Value::String(_) => Ok(serde_json::Value::Array(vec![new])),
        other => Err(format!(
            "`{field}` attend {} ; reçu `{other}`",
            expected_shape(current)
        )),
    }
}

/// Tables de la configuration dont les clés sont libres : `config set` y ajoute une
/// entrée nouvelle (`models.roles.image_locate`), là où une clé de structure inconnue
/// reste une faute de frappe refusée.
pub const MAP_PATHS: &[&str] = &[
    "models.aliases",
    "models.roles",
    "models.routing.fallback",
    "models.profiles",
    "context.model_thresholds",
    "providers.extra",
];

/// Modèle d'embeddings par défaut : multilingue, servi par OpenRouter, sans serveur local
/// (issue #11).
pub const DEFAULT_EMBEDDING_MODEL: &str = "openrouter:openai/text-embedding-3-small";
/// Synthèse vocale par défaut : Voxtral TTS de Mistral, servi en local par mlx-audio
/// (issue #41).
pub const DEFAULT_TTS_MODEL: &str = "openai_compat:mlx-community/Voxtral-4B-TTS-2603-mlx-4bit";

/// Ancien défaut, qui exigeait un serveur local d'embeddings.
pub const LEGACY_EMBEDDING_MODEL: &str = "openai_compat:embeddings-default";

impl Default for Models {
    fn default() -> Self {
        // §10.2 : identifiants donnés à titre d'exemple de configuration initiale.
        let aliases = [
            ("main", "openrouter:deepseek/deepseek-v4-pro"),
            ("fast", "openrouter:deepseek/deepseek-v4-flash"),
            ("reasoning", "openrouter:z-ai/glm-5.2"),
            ("summarizer", "openrouter:deepseek/deepseek-v4-flash"),
            ("vision", "openrouter:google/gemini-3.1-flash-image"),
            ("image", "openrouter:google/gemini-3.1-flash-image"),
            ("embedding", DEFAULT_EMBEDDING_MODEL),
            ("stt", "openai_compat:whisper-default"),
            ("tts", DEFAULT_TTS_MODEL),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();

        let roles = [
            ("chat_default", "main"),
            ("classifier", "fast"),
            ("compaction", "summarizer"),
            ("memory_review", "fast"),
            ("approval_judge", "fast"),
            ("code", "reasoning"),
            ("image_generate", "image"),
            ("image_describe", "vision"),
            ("image_locate", "vision"),
            ("embedding", "embedding"),
            ("stt", "stt"),
            ("tts", "tts"),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();

        Models {
            aliases,
            profile: DEFAULT_PROFILE.into(),
            profiles: BTreeMap::new(),
            roles,
            routing: Routing::default(),
            locate_frame: "auto".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Routing {
    #[serde(skip_serializing_if = "Option::is_none")]
    /// MLX seul (`local_only`), export ponctuel (`balanced`) ou Mac isolé (`offline`).
    pub hybrid: Option<HybridRouting>,
    /// Ancienne clé de profil, ignorée pour le choix du fournisseur en V2.
    pub classifier: bool,
    /// Alias d'un message simple (clé d'avant les profils, lue pour `defaut`).
    pub low: String,
    /// Alias d'un message moyen (clé d'avant les profils, lue pour `defaut`).
    pub medium: String,
    /// Alias d'un message complexe (clé d'avant les profils, lue pour `defaut`).
    pub high: String,
    /// Ancienne clé de profil, aucun épinglage automatique en V2.
    pub sticky: bool,
    /// Alias de repli, dans l'ordre, quand un modèle ne répond pas (clé d'avant les
    /// profils, lue pour `defaut`).
    pub fallback: BTreeMap<String, Vec<String>>,
}

impl Default for Routing {
    fn default() -> Self {
        Routing {
            hybrid: None,
            classifier: true,
            low: "fast".into(),
            medium: "main".into(),
            high: "reasoning".into(),
            sticky: true,
            fallback: [
                ("main".to_string(), vec!["fast".to_string()]),
                ("reasoning".to_string(), vec!["main".to_string()]),
            ]
            .into_iter()
            .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HybridMode {
    LocalOnly,
    Balanced,
    Offline,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HybridRouting {
    pub mode: HybridMode,
    pub local: String,
    #[serde(default)]
    pub cloud: String,
    /// Optional ChatGPT subscription model, independent of the legacy Codex adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chatgpt: Option<String>,
    #[serde(default)]
    pub max_usd_per_million: f64,
    #[serde(default)]
    pub resources: Resources,
    /// Liste positive des espaces de travail autorisés. « personal » pour un fil sans dossier.
    #[serde(default)]
    pub export_projects: Vec<String>,
    #[serde(default)]
    pub prefer_cloud: bool,
    /// Droits explicites de dialogue. Une ancienne configuration n’en accorde aucun.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<InferenceGrant>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InferenceGrant {
    pub project: String,
    pub model: String,
    pub endpoint: String,
    pub expires_ms: i64,
    pub max_call_usd: f64,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub mission: Option<String>,
    #[serde(default)]
    pub history: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared_history: bool,
    #[serde(default)]
    pub transcripts: bool,
    #[serde(default)]
    pub autonomous: bool,
    #[serde(default)]
    pub children: bool,
    #[serde(default)]
    pub fallback: bool,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub results: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Resources {
    /// Concurrence demandée et plafond explicitement confirmé du serveur MLX.
    pub slots: usize,
    pub backend_slots: usize,
    pub max_load: Option<f64>,
    pub audio_bytes: u64,
    pub resident_bytes: u64,
    pub kv_bytes_per_token: u64,
    pub heavy_tokens: Option<u64>,
    pub output_tokens: u32,
    pub margin_tokens: u64,
}
impl Default for Resources {
    fn default() -> Self {
        Self {
            slots: 1,
            backend_slots: 1,
            max_load: None,
            audio_bytes: 0,
            resident_bytes: 0,
            kv_bytes_per_token: 0,
            heavy_tokens: None,
            output_tokens: 2048,
            margin_tokens: 256,
        }
    }
}

impl Config {
    /// La consolidation ne reprend jamais le repli distant d'un tour interactif.
    pub fn memory_model(
        &self,
        role: &str,
        alias: Option<&str>,
    ) -> std::result::Result<String, String> {
        if let Some(h) = &self.models.routing.hybrid {
            if !self.loopback_model(&h.local) {
                return Err("mémoire hybride : serveur local absent ou hors boucle locale".into());
            }
            return Ok(h.local.clone());
        }
        let label = alias
            .map(str::to_owned)
            .unwrap_or_else(|| self.role_alias(role));
        self.alias_model(&label)
            .map(str::to_owned)
            .ok_or_else(|| format!("aucun modèle pour {label}, rôle {role}"))
    }

    pub fn local_audio(&self) -> bool {
        self.role_model("stt")
            .is_some_and(|m| self.loopback_model(&m))
            && self
                .role_model("tts")
                .is_some_and(|m| self.loopback_model(&m))
    }
    pub fn offline(&self) -> bool {
        self.models
            .routing
            .hybrid
            .as_ref()
            .is_some_and(|h| h.mode == HybridMode::Offline)
    }
    pub fn local_only(&self) -> bool {
        self.models
            .routing
            .hybrid
            .as_ref()
            .is_some_and(|h| h.mode != HybridMode::Balanced)
    }
    pub fn loopback_model(&self, id: &str) -> bool {
        let Some(("local" | "openai_compat", model)) = id.split_once(':') else {
            return false;
        };
        let Some((_, endpoint)) = self.providers.local_endpoint(model) else {
            return false;
        };
        !model.is_empty() && loopback_url(&endpoint.base_url)
    }
}

pub fn loopback_url(url: &str) -> bool {
    let Some(("http" | "https", tail)) = url.split_once("://") else {
        return false;
    };
    let authority = tail.split('/').next().unwrap_or_default();
    authority
        .parse::<std::net::SocketAddr>()
        .is_ok_and(|addr| addr.ip().is_loopback() && addr.port() != 0)
}

#[test]
fn memory_stays_local_even_with_an_override() {
    let mut cfg = Config::sample(42);
    assert_eq!(
        cfg.memory_model("dream", None).ok(),
        cfg.role_model("dream")
    );
    cfg.providers.local.enabled = true;
    for mode in [HybridMode::Balanced, HybridMode::LocalOnly] {
        cfg.models.routing.hybrid = Some(HybridRouting {
            mode,
            local: "local:assistant".into(),
            cloud: "openrouter:vendor/think".into(),
            chatgpt: None,
            resources: Default::default(),
            export_projects: vec![],
            grants: vec![],
            prefer_cloud: false,
            max_usd_per_million: 3.0,
        });
        cfg.providers.local.base_url = "http://127.0.0.1:8080/v1".into();
        for role in ["dream", "memory_review"] {
            assert_eq!(
                cfg.memory_model(role, Some("main")).unwrap(),
                "local:assistant"
            );
        }
        cfg.providers.local.base_url = "https://example.org:443/v1".into();
        assert!(cfg.memory_model("dream", Some("main")).is_err());
    }
}
