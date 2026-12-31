//! Lecture, validation et accès par chemin de la configuration.

use super::*;

/// Clés retirées, avec la raison : un fichier écrit par une version antérieure les porte
/// encore, il se lit sans erreur. Une section retirée en entier est nommée seule.
pub const RETIRED_KEYS: &[(&str, &str)] = &[
    (
        "workflows",
        "La section [workflows] est retirée en V2. Les anciens graphes ne sont plus exécutés.",
    ),
    (
        "history",
        "`history.source` est retirée en 1.0 (épopée #208, T16) : la conversation se relit \
         toujours depuis le journal d'événements ; la ligne peut être effacée",
    ),
    (
        "backup.git_remote",
        "`backup.git_remote` est retirée en 1.0.46 (#327) : GitHub n'est plus une \
         destination de sauvegarde, rien n'y est poussé. Choisir un fournisseur avec \
         `penelope backup setup` (S3, dossier ou iCloud), puis effacer la ligne",
    ),
    (
        "backup.max_push_bytes",
        "`backup.max_push_bytes` est retirée en 1.0.46 (#327) : la limite était celle des \
         fichiers de GitHub, qui ne reçoit plus de sauvegarde ; la ligne peut être effacée",
    ),
    (
        "tools.ci_hosts",
        "`tools.ci_hosts` est retirée en 1.0.54 (#352) : l'outil `ci_variable_set` est remplacé \
         par `shell_exec` avec `secrets`, qui injecte un secret collé dans n'importe quelle \
         commande ; la ligne peut être effacée",
    ),
];

/// La raison du retrait d'une clé (ou de la section qui la contient), si elle l'est.
pub fn retired(key: &str) -> Option<&'static str> {
    RETIRED_KEYS
        .iter()
        .find(|(k, _)| key == *k || key.starts_with(&format!("{k}.")))
        .map(|(_, why)| *why)
}

/// Ce qu'une lecture tolérante a laissé de côté : `doctor` et `config validate` nomment
/// les deux listes (#76, #469).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ignored {
    /// Clés que ce binaire ne connaît pas : version plus récente, ou faute de frappe.
    pub unknown: Vec<String>,
    /// Clés retirées ([`RETIRED_KEYS`]) que le fichier porte encore.
    pub retired: Vec<String>,
}

impl Ignored {
    /// Une ligne de journal par clé retirée, avec la raison du retrait.
    pub fn warn_retired(&self) {
        for key in &self.retired {
            let why = retired(key).unwrap_or_default();
            tracing::warn!(cle = %key, "clé de configuration retirée, ignorée : {why}");
        }
    }
}

impl Config {
    /// Lecture **tolérante** (issue #76) : une clé que ce binaire ne connaît pas (écrite
    /// par une version plus récente, ou faute de frappe) est ignorée et renvoyée pour être
    /// signalée par `doctor`, `config validate` et le démarrage. Un retour arrière ne
    /// dépend ainsi d'aucun état écrit par la version que l'on quitte. Une valeur mal
    /// typée reste une erreur.
    ///
    /// Une clé retirée ([`RETIRED_KEYS`]) n'est pas inconnue : elle est ignorée avec un
    /// avertissement qui dit pourquoi, et n'est pas renvoyée.
    pub fn parse(s: &str) -> Result<(Config, Vec<String>)> {
        let (cfg, ignored) = Config::read(s)?;
        ignored.warn_retired();
        Ok((cfg, ignored.unknown))
    }

    /// [`parse`](Self::parse), avec les clés retirées à part et sans rien écrire au
    /// journal : ce que lit qui doit les **dire** (#469).
    pub fn read(s: &str) -> Result<(Config, Ignored)> {
        let cfg: Config = toml::from_str(s).map_err(|e| KernelError::config(e.to_string()))?;
        let raw: toml::Table = toml::from_str(s).map_err(|e| KernelError::config(e.to_string()))?;
        let known = toml::Value::try_from(&cfg).map_err(|e| KernelError::config(e.to_string()))?;
        let mut unknown = Vec::new();
        if let Some(known) = known.as_table() {
            unknown_keys("", &raw, known, &mut unknown);
        }
        let (retired, unknown) = unknown.into_iter().partition(|key| retired(key).is_some());
        Ok((cfg, Ignored { unknown, retired }))
    }

    /// Lecture **stricte** : toute clé inconnue est une erreur. Pour une saisie, pas pour
    /// le fichier qu'une autre version a pu écrire.
    pub fn from_toml(s: &str) -> Result<Config> {
        let (cfg, unknown) = Config::parse(s)?;
        if !unknown.is_empty() {
            return Err(KernelError::config(format!(
                "clé inconnue : {}",
                unknown.join(", ")
            )));
        }
        Ok(cfg)
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|e| KernelError::config(e.to_string()))
    }

    /// Fichier de premier démarrage : seules les clés qui diffèrent des valeurs par
    /// défaut, sous un en-tête qui dit où trouver les autres (#76). Un fichier court
    /// suit les défauts des versions suivantes et se relit par une version antérieure.
    pub fn sample_toml(owner_id: i64) -> Result<String> {
        let body = edit_toml("", &Config::default(), &Config::sample(owner_id))?;
        Ok(format!("{SAMPLE_HEADER}{body}"))
    }

    /// Validation sémantique, au-delà du typage TOML (§4.4 étape 2).
    pub fn validate(&self) -> Result<()> {
        if self.owner.telegram_user_id == 0 {
            return Err(KernelError::config(
                "owner.telegram_user_id est obligatoire (aucun propriétaire = bot ouvert)",
            ));
        }
        self.validate_local_voice()
    }

    /// La voix CLI n’ouvre aucun bot. Les deux modèles audio sont ensuite
    /// contrôlés par Audio::open, qui exige une adresse de boucle locale.
    pub fn validate_local_voice(&self) -> Result<()> {
        self.validate_owner_and_channels()?;
        self.validate_models()?;
        self.validate_profiles()?;
        self.validate_turn_limits()?;
        self.validate_schedules()?;
        self.validate_mcp_and_runtime()?;
        self.validate_webhooks()
    }

    /// Webhooks entrants (#294) : une adresse d'écoute lisible avec un port non nul, ou
    /// vide (pas de serveur) ; des plafonds qui laissent passer au moins une requête.
    fn validate_webhooks(&self) -> Result<()> {
        let w = &self.webhooks;
        if !w.listen.trim().is_empty() {
            let bind = w.listen.parse::<std::net::SocketAddr>().map_err(|_| {
                KernelError::config("webhooks.listen invalide (attendu `hôte:port`)")
            })?;
            if bind.port() == 0 {
                return Err(KernelError::config(
                    "webhooks.listen doit porter un port non nul",
                ));
            }
        }
        if w.max_body_bytes < 1024 {
            return Err(KernelError::config(
                "webhooks.max_body_bytes doit valoir au moins 1024",
            ));
        }
        if w.rate_per_minute == 0 || w.prompt_turns_per_hour == 0 {
            return Err(KernelError::config(
                "webhooks.rate_per_minute et webhooks.prompt_turns_per_hour doivent valoir au moins 1",
            ));
        }
        Ok(())
    }

    /// Propriétaire, flux runtime et canal Telegram.
    fn validate_owner_and_channels(&self) -> Result<()> {
        self.owner
            .timezone
            .parse::<crate::time::Tz>()
            .map_err(|_| {
                KernelError::config(format!("fuseau inconnu : {}", self.owner.timezone))
            })?;

        if !self.observability.runtime_consumers.is_empty() {
            let bind = self
                .observability
                .runtime_stream_bind
                .parse::<std::net::SocketAddr>()
                .map_err(|_| KernelError::config("observability.runtime_stream_bind invalide"))?;
            if bind.ip() != std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST) || bind.port() == 0
            {
                return Err(KernelError::config(
                    "observability.runtime_stream_bind doit être 127.0.0.1 avec un port non nul",
                ));
            }
            let mut names = std::collections::BTreeSet::new();
            for consumer in &self.observability.runtime_consumers {
                if consumer.name.trim().is_empty()
                    || !names.insert(&consumer.name)
                    || consumer.token_secret.trim().is_empty()
                {
                    return Err(KernelError::config(
                        "chaque consommateur runtime doit avoir un nom unique et un token_secret",
                    ));
                }
            }
        }

        // Seul le long polling est servi (#294) : accepter `webhook` laisserait le bot
        // sourd sans un mot, comme la clé le promettait depuis la 0.17.
        if self.telegram.mode != "polling" {
            return Err(KernelError::config(format!(
                "telegram.mode : `{}` n'est pas servi, seul `polling` l'est (webhook_url est sans effet, #294)",
                self.telegram.mode
            )));
        }
        if !self.telegram.quiet_hours.is_empty() {
            TimeRange::parse(&self.telegram.quiet_hours)?;
        }

        Ok(())
    }

    /// Rôles, routage et replis : chaque alias cité existe, chaque identifiant se lit.
    fn validate_models(&self) -> Result<()> {
        if let Some(h) = &self.models.routing.hybrid {
            if !self.loopback_model(&h.local) || check_model_id(&h.local).is_err() {
                return Err(KernelError::config(
                    "models.routing.hybrid.local exige un modèle local actif sur 127.0.0.1 ou [::1] avec port",
                ));
            }
            if !(1..=64).contains(&h.resources.slots)
                || !(1..=64).contains(&h.resources.backend_slots)
                || h.resources
                    .max_load
                    .is_some_and(|n| !n.is_finite() || n <= 0.)
                || h.resources.output_tokens == 0
                || h.resources.margin_tokens == 0
            {
                return Err(KernelError::config("créneaux, sortie ou marge invalides"));
            }
            if let Some(model) = &h.chatgpt
                && !model.strip_prefix("codex:").is_some_and(|slug| {
                    !slug.is_empty()
                        && slug.len() <= 128
                        && slug
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                })
            {
                return Err(KernelError::config(
                    "models.routing.hybrid.chatgpt exige codex:<slug>",
                ));
            }
            if h.mode == HybridMode::Balanced
                && (h.chatgpt.is_none() || !h.cloud.is_empty() || h.prefer_cloud)
                && (!h.cloud.starts_with("openrouter:")
                    || check_model_id(&h.cloud).is_err()
                    || !self.providers.openrouter.enabled
                    || !h.max_usd_per_million.is_finite()
                    || h.max_usd_per_million <= 0.0)
            {
                return Err(KernelError::config(
                    "models.routing.hybrid exige OpenRouter actif, cloud explicite et seuils positifs",
                ));
            }
        }
        for (role, alias) in &self.models.roles {
            if !self.models.aliases.contains_key(alias) {
                return Err(KernelError::config(format!(
                    "models.roles.{role} pointe vers l'alias inconnu `{alias}`"
                )));
            }
        }
        for target in [
            &self.models.routing.low,
            &self.models.routing.medium,
            &self.models.routing.high,
        ] {
            if !self.models.aliases.contains_key(target) {
                return Err(KernelError::config(format!(
                    "models.routing référence l'alias inconnu `{target}`"
                )));
            }
        }
        for (from, chain) in &self.models.routing.fallback {
            if !self.models.aliases.contains_key(from) {
                return Err(KernelError::config(format!(
                    "models.routing.fallback : alias source inconnu `{from}`"
                )));
            }
            for to in chain {
                if !self.models.aliases.contains_key(to) {
                    return Err(KernelError::config(format!(
                        "models.routing.fallback.{from} : alias cible inconnu `{to}`"
                    )));
                }
            }
        }
        for (alias, id) in &self.models.aliases {
            check_model_id(id)
                .map_err(|e| KernelError::config(format!("alias `{alias}` : {e}")))?;
        }

        if !LOCATE_FRAMES.contains(&self.models.locate_frame.as_str()) {
            return Err(KernelError::config(format!(
                "models.locate_frame doit valoir {} (reçu `{}`)",
                LOCATE_FRAMES.join(", "),
                self.models.locate_frame
            )));
        }
        Ok(())
    }

    /// Mode d'approbation et bornes du contexte d'un tour.
    fn validate_turn_limits(&self) -> Result<()> {
        if !APPROVAL_MODES.contains(&self.tools.approval_mode.as_str()) {
            return Err(KernelError::config(format!(
                "tools.approval_mode doit valoir {} (reçu `{}`)",
                APPROVAL_MODES.join(", "),
                self.tools.approval_mode
            )));
        }
        if !(0.1..=0.95).contains(&self.context.compaction_threshold) {
            return Err(KernelError::config(
                "context.compaction_threshold doit être entre 0.1 et 0.95",
            ));
        }
        if self.context.tail_min_tokens > self.context.tail_max_tokens {
            return Err(KernelError::config(
                "context.tail_min_tokens > context.tail_max_tokens",
            ));
        }
        if self.context.max_prompt_tokens != 0 && self.context.max_prompt_tokens < 20_000 {
            return Err(KernelError::config(
                "context.max_prompt_tokens doit valoir 0 (aucun plafond) ou au moins 20000 : \
                 en dessous, la queue verbatim et le préfixe ne tiennent plus",
            ));
        }
        if !(0.0..=1.0).contains(&self.context.max_tool_result_share) {
            return Err(KernelError::config(
                "context.max_tool_result_share doit être entre 0 et 1",
            ));
        }

        Ok(())
    }

    /// Durées, quotas, baux, jobs d'outils et crons.
    fn validate_schedules(&self) -> Result<()> {
        parse_duration(&self.memory.episode_idle)?;
        parse_duration(&self.memory.dream_retry_wait)?;
        // Une valeur mal écrite éteindrait ou garderait le raisonnement au hasard : elle
        // est refusée ici plutôt que devinée à 3 h du matin (issue #152).
        if !matches!(self.memory.consolidation_reasoning.as_str(), "auto" | "off") {
            return Err(KernelError::config(format!(
                "memory.consolidation_reasoning : `{}` inconnu (attendu `auto` ou `off`)",
                self.memory.consolidation_reasoning
            )));
        }
        parse_duration(&self.memory.vault_git_autocommit)?;
        parse_duration(&self.memory.intents.cooldown)?;
        parse_duration(&self.memory.intents.expiry)?;
        parse_duration(&self.mcp.default_timeout)?;
        parse_duration(&self.mcp.idle_timeout)?;
        parse_duration(&self.providers.openrouter.catalog_refresh)?;
        parse_duration(&self.providers.openrouter.stream_idle_timeout)?;
        parse_duration(&self.providers.local.stream_idle_timeout)?;
        parse_duration(&self.providers.codex.stream_idle_timeout)?;
        for (field, value) in [
            ("quota_alert_ratio", self.providers.codex.quota_alert_ratio),
            ("quota_stop_ratio", self.providers.codex.quota_stop_ratio),
        ] {
            if !(0.0..=1.0).contains(&value) {
                return Err(KernelError::config(format!(
                    "providers.codex.{field} doit être entre 0 et 1 (reçu {value})"
                )));
            }
        }
        if self.providers.codex.quota_alert_ratio > self.providers.codex.quota_stop_ratio {
            return Err(KernelError::config(
                "providers.codex.quota_alert_ratio doit valoir au plus quota_stop_ratio : \
                 alerter après s'être mis en retrait n'avertit de rien",
            ));
        }
        let lease_ttl = parse_duration(&self.runners.lease_ttl)?;
        let heartbeat = parse_duration(&self.runners.heartbeat)?;
        // Il faut au moins deux battements par bail : sinon un tour un peu long expire et
        // un autre runner le reprend alors qu'il tourne encore (#43).
        if heartbeat * 2 > lease_ttl {
            return Err(KernelError::config(format!(
                "runners.heartbeat ({}) doit valoir au plus la moitié de runners.lease_ttl \
                 ({}) : au-delà, un tour en cours perd son bail et part en double",
                self.runners.heartbeat, self.runners.lease_ttl
            )));
        }
        parse_duration(&self.tools.shell_timeout)?;
        parse_duration(&self.tools.background_after)?;
        // Un plafond nul interdirait tout job sans le dire (issue #204) ; un plafond
        // global sous celui d'une session promettrait à chaque session ce que le daemon
        // ne peut pas tenir.
        if self.tools.jobs_per_session == 0 {
            return Err(KernelError::config(
                "tools.jobs_per_session doit valoir au moins 1",
            ));
        }
        if self.tools.jobs_total < self.tools.jobs_per_session {
            return Err(KernelError::config(format!(
                "tools.jobs_total ({}) doit valoir au moins tools.jobs_per_session ({})",
                self.tools.jobs_total, self.tools.jobs_per_session
            )));
        }
        crate::cron::Cron::parse(&self.memory.dreaming_cron)?;
        if !self.backup.cron.trim().is_empty() {
            crate::cron::Cron::parse(&self.backup.cron)?;
        }
        crate::cron::Cron::parse(&self.memory.digest_cron)?;
        // L'agenda du digest (#295) : un outil MCP par son nom qualifié, ou rien.
        let agenda = self.digest.agenda.trim();
        if !agenda.is_empty() && !agenda_tool_is_qualified(agenda) {
            return Err(KernelError::config(format!(
                "digest.agenda doit nommer un outil MCP qualifié `mcp__<serveur>__<outil>` \
                 (par exemple `mcp__agenda__events_today`), lu : « {agenda} »"
            )));
        }
        self.validate_backup_s3()?;
        self.validate_voice_postprocess()
    }

    /// Post-traitement vocal (#299) : moteur et périphérique connus, délai lisible et non
    /// nul. Vérifié même éteint : une clé fausse se voit avant d'allumer.
    fn validate_voice_postprocess(&self) -> Result<()> {
        if !(300..=3000).contains(&self.voice.endpoint_ms)
            || !(50..=200).contains(&self.voice.speed_percent)
            || !matches!(self.voice.partial_ms, 0 | 200..=10000)
        {
            return Err(KernelError::config("temporisation ou débit vocal invalide"));
        }
        let p = &self.voice.postprocess;
        if !VOICE_ENGINES.contains(&p.engine.trim()) {
            return Err(KernelError::config(format!(
                "voice.postprocess.engine `{}` inconnu : {}",
                p.engine,
                VOICE_ENGINES.join(", ")
            )));
        }
        if !VOICE_RESEMBLE_DEVICES.contains(&p.resemble_device.trim()) {
            return Err(KernelError::config(format!(
                "voice.postprocess.resemble_device `{}` inconnu : {}",
                p.resemble_device,
                VOICE_RESEMBLE_DEVICES.join(", ")
            )));
        }
        if parse_duration(&p.timeout)?.is_zero() {
            return Err(KernelError::config(
                "voice.postprocess.timeout : un délai non nul est attendu",
            ));
        }
        Ok(())
    }

    /// Fournisseur de sauvegarde (#327) : un nom connu, et ce qu'il lui faut.
    fn validate_backup_provider(&self) -> Result<()> {
        let b = &self.backup;
        match b.provider.trim() {
            "" | "icloud" => Ok(()),
            "s3" if b.s3.enabled() => Ok(()),
            "s3" => Err(KernelError::config(
                "backup.provider = \"s3\" : renseigner backup.s3.endpoint et backup.s3.bucket \
                 (`penelope backup setup`)",
            )),
            "dir" => {
                let dir = b.dir.trim();
                if dir.starts_with('/') || dir.starts_with("~/") || dir.starts_with("{data}") {
                    Ok(())
                } else {
                    Err(KernelError::config(format!(
                        "backup.provider = \"dir\" : backup.dir doit être un chemin absolu \
                         (`/Volumes/NAS/penelope`, `~/Sauvegardes`), pas `{dir}`"
                    )))
                }
            }
            other => Err(KernelError::config(format!(
                "backup.provider `{other}` inconnu : {} (GitHub n'est plus une destination \
                 de sauvegarde, #327)",
                BACKUP_PROVIDERS.join(", ")
            ))),
        }
    }

    /// Destination S3 (#289) : adresse en HTTPS (HTTP seulement vers la boucle locale),
    /// sans identifiants ; bucket renseigné dès que l'adresse l'est, et réciproquement.
    fn validate_backup_s3(&self) -> Result<()> {
        self.validate_backup_provider()?;
        let s3 = &self.backup.s3;
        let (endpoint, bucket) = (s3.endpoint.trim(), s3.bucket.trim());
        if endpoint.is_empty() && bucket.is_empty() {
            return Ok(());
        }
        if endpoint.is_empty() || bucket.is_empty() {
            return Err(KernelError::config(
                "backup.s3.endpoint et backup.s3.bucket vont ensemble : renseigner les deux, \
                 ou aucun",
            ));
        }
        let (scheme, rest) = endpoint.split_once("://").ok_or_else(|| {
            KernelError::config(format!(
                "backup.s3.endpoint `{endpoint}` : une adresse `https://…` est attendue"
            ))
        })?;
        let authority = rest.split('/').next().unwrap_or_default();
        if authority.is_empty() {
            return Err(KernelError::config(format!(
                "backup.s3.endpoint `{endpoint}` : hôte manquant"
            )));
        }
        if authority.contains('@') {
            return Err(KernelError::config(
                "backup.s3.endpoint ne porte pas d'identifiants : ils vont dans \
                 backup.s3.access_key_id et backup.s3.secret_access_key",
            ));
        }
        let host = authority
            .trim_start_matches('[')
            .split([']', ':'])
            .next()
            .unwrap_or_default();
        let local = matches!(host, "127.0.0.1" | "::1" | "localhost");
        if !(scheme == "https" || (scheme == "http" && local)) {
            return Err(KernelError::config(format!(
                "backup.s3.endpoint `{endpoint}` : HTTPS obligatoire hors boucle locale \
                 (les identifiants et l'archive passeraient en clair)"
            )));
        }
        if bucket.contains('/') {
            return Err(KernelError::config(format!(
                "backup.s3.bucket `{bucket}` : un nom de bucket, sans `/` (le chemin va dans \
                 backup.s3.prefix)"
            )));
        }
        Ok(())
    }

    /// Hôte MCP et ses politiques, runners, bac à sable, budget.
    fn validate_mcp_and_runtime(&self) -> Result<()> {
        if !matches!(self.mcp.registry_mode.as_str(), "lazy" | "eager") {
            return Err(KernelError::config(
                "mcp.registry_mode doit valoir `lazy` ou `eager`",
            ));
        }
        if !matches!(
            self.mcp.oauth_redirect_mode.as_str(),
            "paste_back" | "public_callback"
        ) {
            return Err(KernelError::config(
                "mcp.oauth_redirect_mode doit valoir `paste_back` ou `public_callback`",
            ));
        }
        if self.mcp.oauth_redirect_mode == "public_callback"
            && self.mcp.public_callback_url.is_empty()
        {
            return Err(KernelError::config(
                "mcp.public_callback_url est requis en mode public_callback",
            ));
        }
        // Un autre hôte ne serait pas une adresse de bouclage : le code d'autorisation
        // partirait sur le réseau.
        if !matches!(self.mcp.callback_host.as_str(), "127.0.0.1" | "localhost") {
            return Err(KernelError::config(
                "mcp.callback_host doit valoir `127.0.0.1` ou `localhost`",
            ));
        }
        for (k, v) in [
            ("read", &self.mcp.policy.read),
            ("write", &self.mcp.policy.write),
            ("destructive", &self.mcp.policy.destructive),
            ("external", &self.mcp.policy.external),
            ("unknown", &self.mcp.policy.unknown),
        ] {
            if !matches!(v.as_str(), "auto" | "ask" | "ask_twice" | "deny") {
                return Err(KernelError::config(format!(
                    "mcp.policy.{k} : valeur inconnue `{v}`"
                )));
            }
        }
        if self.runners.count == 0 || self.runners.count > 64 {
            return Err(KernelError::config("runners.count doit être entre 1 et 64"));
        }
        if !matches!(
            self.sandbox.default_profile.as_str(),
            "readonly" | "workspace-write" | "mcp-stdio" | "full"
        ) {
            return Err(KernelError::config(format!(
                "sandbox.default_profile inconnu : `{}`",
                self.sandbox.default_profile
            )));
        }
        if self.budget.alert_ratio <= 0.0 || self.budget.alert_ratio > 1.0 {
            return Err(KernelError::config(
                "budget.alert_ratio doit être dans ]0, 1]",
            ));
        }
        Ok(())
    }

    /// Identifiant `fournisseur:modèle` d'un alias ; un identifiant complet se rend
    /// lui-même (un profil peut citer l'un ou l'autre, #332).
    pub fn alias_model<'a>(&'a self, alias: &'a str) -> Option<&'a str> {
        self.models
            .aliases
            .get(alias)
            .map(|s| s.as_str())
            .or_else(|| check_model_id(alias).is_ok().then_some(alias))
    }

    /// Seuil de compaction effectif pour un modèle (surcharge §19 `context.model_thresholds`).
    pub fn compaction_threshold_for(&self, model_id: &str) -> f64 {
        self.model_threshold(model_id)
            .unwrap_or(self.context.compaction_threshold)
    }

    /// Seuil propre au modèle, s'il y en a un (identifiant avec ou sans provider).
    pub fn model_threshold(&self, model_id: &str) -> Option<f64> {
        let bare = model_id.split_once(':').map(|(_, m)| m).unwrap_or(model_id);
        self.context
            .model_thresholds
            .get(model_id)
            .or_else(|| self.context.model_thresholds.get(bare))
            .copied()
    }

    /// Heures calmes du propriétaire ; `None` : désactivées. La clé reste sous `[telegram]`
    /// (configuration installée), la notion appartient au propriétaire : le cœur passe
    /// par ici, jamais par la section (#296).
    pub fn quiet_range(&self) -> Option<TimeRange> {
        TimeRange::parse(&self.telegram.quiet_hours).ok()
    }

    /// Vrai si `now_ms` tombe dans les heures calmes, à l'heure du propriétaire.
    pub fn quiet_at(&self, now_ms: i64) -> bool {
        self.quiet_range()
            .is_some_and(|r| r.contains_at(now_ms, &self.owner.timezone))
    }

    /// Configuration minimale valide, utilisée par les tests et `penelope init`.
    pub fn sample(owner_id: i64) -> Config {
        Config {
            owner: Owner {
                telegram_user_id: owner_id,
                ..Default::default()
            },
            ..Default::default()
        }
    }
}
