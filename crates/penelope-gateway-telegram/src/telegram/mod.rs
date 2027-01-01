//! Passerelle Telegram (§14) : réception, commandes, approbations, brouillons, envoi.
//!
//! Trois boucles :
//! - **scrutation** : `getUpdates` en long polling, offset et updates persistés, chaque
//!   update traité une seule fois même après un crash ;
//! - **brouillons** : les fragments du bus deviennent un aperçu `sendMessageDraft`,
//!   limité en fréquence, jamais bloquant ;
//! - **envoi** : les réponses finales, cartes et retours de commandes passent par
//!   `tg_outbox`, dans l'ordre, avec reprise et repli en texte brut.
//!
//! S'y ajoute la **trace des outils** (#222, `trace.rs`) : une bulle par tour, éditée en
//! place, qui dit quels outils tournent.

use penelope_agent::{TurnEvent, TurnOutcome};
use penelope_app::bus::{BusKind, ChannelDelivery, Origin};
use penelope_app::engine::{SessionModels, Transcriber, TurnIntake};
use penelope_app::helpers::{SEEN_CHATS_KEY, seen_chats, shown, topic_name_key};
use penelope_daemon::agent::decide_approval;
use penelope_daemon::runtime::Core;
use penelope_executor::executor::Messenger;
use penelope_hitl::{ApprovalRequest, ApprovalState, Decision};
use penelope_kernel::api::method as m;
use penelope_kernel::risk::PolicyWindow;
use penelope_store::rusqlite::params;
use penelope_telegram::actions::{Action, ClickOutcome, kind as k};
use penelope_telegram::api::{BotTransport, HttpTransport, inline_keyboard, reaction};
use penelope_telegram::render::ButtonSpec;
use penelope_telegram::{Bot, Incoming, TgError, classify, html_to_plain, markdown_to_html};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

mod approvals;
mod bursts;
mod callbacks;
mod captions;
mod cards;
pub mod channel;
mod commands;
mod delivery;
mod drafts;
mod elicitation;
mod forms;
mod keys;
mod lost_topic;
mod media;
mod menus;
mod notices;
mod onboarding;
mod outbox;
mod screens;
mod secrets_capture;
mod sessions_menu;
mod subjects;
mod trace;
mod usage;
mod withdrawn;

use bursts::{Held, TextBurst};
#[cfg(test)]
use bursts::{TELEGRAM_TEXT_LIMIT, held_key};
pub(crate) use cards::approval_card;
pub use cards::render_value;
use cards::{
    background_note, cancelled_note, codex_status_text, context_line, fmt_usd, mcp_list_text,
    mcp_show_text, mcp_state_icon, routing_text, schedules_text,
};
pub use channel::{BOT_USERNAME_KEY, TelegramChat, chat_title_key};
use drafts::Activity;
pub(crate) use drafts::StopReport;
use forms::form_key;
use keys::{
    approval_reason_key, chat_title_of, model_pin_notice, normalise_model_id, recent_log_lines,
    short_model, substitute, topic_name_of,
};
pub use keys::{parse_params, record_seen_chat};
/// Le modèle du rôle `trace` (#273), pour le harnais de scénarios : les lignes de
/// `model.jsonl` marquées `"role": "trace"` servent ses appels.
pub fn trace_role_model(cfg: &penelope_kernel::config::Config) -> Option<String> {
    trace::narrate::role_model(cfg).map(|n| n.model)
}
#[cfg(test)]
use media::{ALBUM_WINDOW, audio_filename};
use media::{Album, unsupported};
#[cfg(test)]
use outbox::shorten_failure;

pub struct TelegramGateway {
    /// Le cœur du daemon : son état partagé et les ports du moteur (T33).
    pub daemon: Arc<Core>,
    pub bot: Arc<Bot>,
    /// Gabarits des cartes (§14.5) : sortis de `Services` (T36), le cœur les lit par le
    /// port `Cards`.
    pub templates: Arc<penelope_telegram::TemplateRegistry>,
    /// Jetons des boutons (`callback_data`).
    pub actions: penelope_telegram::ActionStore,
    owner_id: i64,
    draft_interval: Duration,
    poll_timeout_s: u64,
    outbox_wake: Notify,
    /// Albums en cours de réception, par `media_group_id`.
    albums: Arc<std::sync::Mutex<HashMap<String, Album>>>,
    /// Morceaux d'un même envoi texte en cours de réception, par conversation et par
    /// sujet (issues #49, #462).
    bursts: Arc<std::sync::Mutex<HashMap<bursts::BurstKey, TextBurst>>>,
    /// Sorties mises de côté des sessions en arrière-plan : lues et réécrites sous verrou.
    held_lock: tokio::sync::Mutex<()>,
    /// Indicateurs d'activité des tours en cours, par tour (issue #121).
    activities: Arc<std::sync::Mutex<HashMap<String, Activity>>>,
    /// Intervalle de renvoi de l'indicateur, en millisecondes (Telegram l'efface au bout
    /// de cinq secondes).
    activity_every_ms: std::sync::atomic::AtomicU64,
    /// Bulles de trace ouvertes (`tg.trace.open`) : lues et réécrites sous verrou (#222).
    trace_lock: tokio::sync::Mutex<()>,
    /// Tours suivis par la trace, ou dont la bulle est en train d'être close.
    trace_busy: std::sync::atomic::AtomicUsize,
    /// Demandes de rattrapage adressées à la boucle de trace : `deliver` attend qu'elle ait
    /// lu tout le bus avant d'enfiler la réponse (#222). `None` : pas de boucle.
    trace_sync: std::sync::Mutex<Option<trace::live::SyncTx>>,
    /// Tâches détachées de clics encore en vol (issue #73) : le harnais de scénarios les
    /// attend avant de conclure une étape (#269).
    clicks_busy: std::sync::atomic::AtomicUsize,
}

impl TelegramGateway {
    /// Construit la passerelle depuis la configuration. `Ok(None)` : Telegram n'est
    /// pas configuré (pas de propriétaire ou pas de jeton), ce n'est pas une erreur.
    pub async fn from_config(daemon: Arc<Core>) -> Result<Option<Arc<Self>>, String> {
        let s = &daemon.services;
        let cfg = s.config.config();
        if cfg.owner.telegram_user_id == 0 {
            return Ok(None);
        }
        let token = match s.platform.secrets.expand(&cfg.telegram.token) {
            Ok(t) if !t.trim().is_empty() => t,
            _ => return Ok(None),
        };
        let transport =
            HttpTransport::new(&cfg.telegram.api_base, &token).map_err(|e| e.to_string())?;
        Ok(Some(Self::with_transport(
            daemon.clone(),
            Arc::new(transport),
        )))
    }

    pub fn with_transport(daemon: Arc<Core>, transport: Arc<dyn BotTransport>) -> Arc<Self> {
        let s = &daemon.services;
        let cfg = s.config.config();
        let bot = Arc::new(Bot::new(
            transport,
            cfg.telegram.rate_per_chat_per_s,
            s.clock.clone(),
        ));
        let templates = Arc::new(channel::load_templates(&s.platform.dirs.templates()));
        // Branchées dès la construction, avant `run` : un run repris au démarrage rend
        // déjà ses questions avec les gabarits du canal.
        s.channel.cards.set(Some(Arc::new(channel::TelegramCards {
            templates: templates.clone(),
            store: s.store.clone(),
        })));
        Arc::new(TelegramGateway {
            actions: penelope_telegram::ActionStore::new(
                s.store.clone(),
                s.clock.clone(),
                cfg.owner.telegram_user_id,
            ),
            templates,
            owner_id: cfg.owner.telegram_user_id,
            draft_interval: Duration::from_millis(cfg.telegram.draft_interval_ms.max(300)),
            poll_timeout_s: cfg.telegram.poll_timeout_s,
            outbox_wake: Notify::new(),
            albums: Arc::new(std::sync::Mutex::new(HashMap::new())),
            bursts: Arc::new(std::sync::Mutex::new(HashMap::new())),
            held_lock: tokio::sync::Mutex::new(()),
            activities: Arc::new(std::sync::Mutex::new(HashMap::new())),
            activity_every_ms: std::sync::atomic::AtomicU64::new(4_000),
            trace_lock: tokio::sync::Mutex::new(()),
            trace_busy: std::sync::atomic::AtomicUsize::new(0),
            trace_sync: std::sync::Mutex::new(None),
            clicks_busy: std::sync::atomic::AtomicUsize::new(0),
            daemon,
            bot,
        })
    }

    /// Aucun clic dont le travail détaché court encore.
    pub fn clicks_idle(&self) -> bool {
        self.clicks_busy.load(std::sync::atomic::Ordering::SeqCst) == 0
    }

    /// Branche la passerelle dans le daemon (messages, livraison).
    pub fn register(self: &Arc<Self>) {
        let hooks = &self.daemon.slots;
        if let Ok(mut g) = hooks.messenger.write() {
            *g = Some(self.clone());
        }
        if let Ok(mut g) = hooks.delivery.write() {
            *g = Some(self.clone());
        }
        self.daemon.services.elicitations.attach(self.clone());
    }

    /// Vérifie le jeton, publie les commandes, lance les boucles.
    pub async fn start(self: &Arc<Self>) -> Result<Vec<tokio::task::JoinHandle<()>>, String> {
        let me =
            self.bot.get_me().await.map_err(|e| {
                format!("jeton Telegram refusé ({e}) : vérifier `telegram_bot_token`")
            })?;
        let username = me.get("username").and_then(|u| u.as_str()).unwrap_or("?");
        tracing::info!(bot = username, "Telegram connecté");
        // Liens profonds des textes longs (digest, audit) vers un écran précis (issue #30).
        let _ = self
            .daemon
            .services
            .kv_set(BOT_USERNAME_KEY, username)
            .await;
        if let Err(e) = self
            .bot
            .set_commands(penelope_telegram::commands::to_bot_commands())
            .await
        {
            tracing::warn!(error = %e, "setMyCommands refusé");
        }
        self.register();
        // Un sujet = un projet, rétroactif (#301) : les sujets déjà nommés deviennent des
        // projets et leurs sessions y sont rattachées, une fois, avant le premier message.
        let adopted = self.adopt_subjects().await;
        if adopted.changed() {
            tracing::info!(report = ?adopted, "sujets devenus projets au démarrage");
        }
        // Effets restés incertains après un arrêt brutal : la question part sans attendre
        // que le propriétaire pense à `/approvals` (#83).
        if let Err(e) = self.announce_uncertain_effects().await {
            tracing::warn!(error = %e, "effets incertains non annoncés");
        }
        // Bulles de trace d'une vie précédente : closes, jamais laissées sur « ⏳ » (#222).
        if let Err(e) = self.close_orphan_traces().await {
            tracing::warn!(error = %e, "traces d'outils non closes");
        }
        // Rafales qu'un arrêt a coupées : leurs messages repartent avant le premier
        // update (#462). Ici et pas dans la boucle : une boucle relancée a encore sa mémoire.
        match self.resume_held_updates().await {
            Ok(0) => {}
            Ok(n) => tracing::info!(updates = n, "rafales coupées par l'arrêt : rejouées"),
            Err(e) => tracing::warn!(error = %e, "rafales coupées par l'arrêt non rejouées"),
        }
        // Surveillées : une panique relance la boucle au lieu de rendre le bot muet (#84).
        let (a, b, c, m) = (self.clone(), self.clone(), self.clone(), self.clone());
        let (t, n) = (self.clone(), self.clone());
        let sup = self.daemon.supervision();
        Ok(vec![
            penelope_app::tasks::spawn_supervised(&sup, "telegram.poll", move || {
                a.clone().poll_loop()
            }),
            penelope_app::tasks::spawn_supervised(&sup, "telegram.drafts", move || {
                b.clone().draft_loop()
            }),
            penelope_app::tasks::spawn_supervised(&sup, "telegram.trace", move || {
                t.clone().trace_loop()
            }),
            penelope_app::tasks::spawn_supervised(&sup, "telegram.outbox", move || {
                c.clone().outbox_loop()
            }),
            penelope_app::tasks::spawn_supervised(&sup, "telegram.maintenance", move || {
                m.clone().maintenance_loop()
            }),
            penelope_app::tasks::spawn_supervised(&sup, "telegram.notices", move || {
                n.clone().notice_loop()
            }),
        ])
    }

    fn shutting_down(&self) -> bool {
        self.daemon.handle.is_shutting_down()
    }

    /// Jetons de boutons expirés, retirés chaque minute (ex-maintenance du daemon, T36).
    async fn maintenance_loop(self: Arc<Self>) {
        while !self.shutting_down() {
            if let Err(e) = self.announce_uncertain_effects().await {
                tracing::warn!(error=%e,"effets incertains non annoncés");
            }
            if let Err(e) = self.actions.purge_expired().await {
                tracing::warn!(error = %e, "jetons de boutons expirés");
            }
            for _ in 0..120 {
                if self.shutting_down() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }

    /// Pousse chaque demande `effect_unknown` en attente, une fois : dans le chat de sa
    /// session, sinon en privé au propriétaire.
    pub async fn announce_uncertain_effects(&self) -> anyhow::Result<usize> {
        let s = &self.daemon.services;
        let mut sent = 0;
        for a in s.approvals.pending(200).await? {
            if a.kind != penelope_hitl::ApprovalKind::EffectUnknown {
                continue;
            }
            let flag = format!("tg.card.effect.{}", a.id.as_str());
            if s.kv_get(&flag).await?.is_some() {
                continue;
            }
            let (chat_id, topic_id) = self
                .recorded_approval_destination(&a)
                .await
                .unwrap_or_else(|| self.home_chat());
            self.send_approval_card(chat_id, topic_id, &a).await?;
            s.kv_set(&flag, "1").await?;
            sent += 1;
        }
        Ok(sent)
    }

    // ================================================================ réception

    async fn poll_loop(self: Arc<Self>) {
        let s = &self.daemon.services;
        let mut backoff = Duration::from_secs(1);
        let mut offset = s
            .kv_get("tg.offset")
            .await
            .ok()
            .flatten()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        // Le prochain getUpdates n’acquitte que le préfixe terminé. Telegram
        // conserve les autres updates, y compris si le daemon est interrompu.
        let mut pending = BTreeMap::<i64, tokio::task::JoinHandle<()>>::new();
        let mut tails = HashMap::<_, tokio::sync::oneshot::Receiver<()>>::new();
        while !self.shutting_down() {
            let previous = offset;
            while let Some(mut next) = pending.first_entry() {
                // Un lot encore non acquitté serait immédiatement renvoyé.
                // Attendre la fin du premier traitement ou une nouvelle scrutation,
                // sans retarder son acquittement derrière un long polling réseau.
                let delay = if previous == offset {
                    Duration::from_millis(350)
                } else {
                    Duration::ZERO
                };
                let Ok(result) = tokio::time::timeout(delay, next.get_mut()).await else {
                    break;
                };
                let (id, _) = next.remove_entry();
                if let Err(e) = result {
                    tracing::error!(update=id,error=%e,"tâche Telegram interrompue");
                    for job in pending.values() {
                        job.abort();
                    }
                    return;
                }
                offset = id + 1;
            }
            if offset != previous {
                let _ = s.kv_set("tg.offset", &offset.to_string()).await;
            }
            tails.retain(|_, r| {
                matches!(
                    r.try_recv(),
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty)
                )
            });
            match self.bot.get_updates(offset, self.poll_timeout_s).await {
                Ok(updates) => {
                    backoff = Duration::from_secs(1);
                    for u in updates {
                        let Some(id) = u["update_id"].as_i64() else {
                            continue;
                        };
                        if id < offset || pending.contains_key(&id) {
                            continue;
                        }
                        let msg = u
                            .get("message")
                            .or_else(|| u.get("edited_message"))
                            .or_else(|| u.pointer("/callback_query/message"))
                            .unwrap_or(&u);
                        let key = (
                            msg.pointer("/chat/id").and_then(Value::as_i64),
                            msg["message_thread_id"].as_i64(),
                        );
                        let (done, tail) = tokio::sync::oneshot::channel();
                        let prior = tails.insert(key, tail);
                        let gateway = self.clone();
                        pending.insert(
                            id,
                            tokio::spawn(async move {
                                if let Some(prior) = prior {
                                    let _ = prior.await;
                                }
                                if let Err(e) = gateway.process_update(&u).await {
                                    tracing::error!(update=id,error=%e,"update Telegram en échec");
                                    gateway.report_failure(&u, &e).await;
                                }
                                let _ = done.send(());
                            }),
                        );
                    }
                    if pending.is_empty() {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "getUpdates en échec, nouvelle tentative");
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(60));
                }
            }
        }
        for job in pending.into_values() {
            job.abort();
        }
    }

    /// Dit au propriétaire qu'un update n'a pas pu être traité, dans la conversation où il
    /// l'a envoyé (issue #71).
    async fn report_failure(&self, update: &Value, error: &anyhow::Error) {
        let msg = update
            .get("message")
            .or_else(|| update.get("edited_message"))
            .or_else(|| update.pointer("/callback_query/message"));
        let chat_id = msg
            .and_then(|m| m.pointer("/chat/id"))
            .and_then(|v| v.as_i64())
            .unwrap_or(self.owner_id);
        let topic_id = msg
            .and_then(|m| m.get("message_thread_id"))
            .and_then(|v| v.as_i64());
        let reply_to = msg
            .and_then(|m| m.get("message_id"))
            .and_then(|v| v.as_i64());
        let text = format!("⚠️ Ta demande n'a pas pu être traitée : {error}");
        if let Err(e) = self.reply(chat_id, topic_id, reply_to, &text).await {
            tracing::warn!(error = %e, "échec non signalé au propriétaire");
        }
    }

    /// Traite un update. Idempotent : un update déjà traité est ignoré, un update retenu
    /// dans une rafale aussi (#462).
    pub async fn process_update(self: &Arc<Self>, update: &Value) -> anyhow::Result<()> {
        self.process(update, false).await
    }

    /// `replay` : l'update vient de la base, retenu par une rafale que l'arrêt a coupée ;
    /// il est traité de nouveau, sa rafale n'étant plus en mémoire.
    async fn process(self: &Arc<Self>, update: &Value, replay: bool) -> anyhow::Result<()> {
        let s = &self.daemon.services;
        let update_id = update
            .get("update_id")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        // Conversations autorisées relues à chaque update : `config set` s'applique à
        // chaud (issue #113).
        let access = penelope_telegram::Access {
            owner_id: self.owner_id,
            allowed_chats: s.config.config().telegram.allowed_chats.clone(),
        };
        // Un bloc de secrets attendu est rangé avant toute écriture : son texte n'entre
        // jamais en base (#350).
        if self.capture_secrets(update, &access).await? {
            return Ok(());
        }
        let (now, raw) = (s.clock.now_rfc3339(), update.to_string());
        let already = s
            .store
            .write(move |tx| {
                tx.execute(
                    "INSERT OR IGNORE INTO tg_updates(update_id, received_at, processed, payload)
                     VALUES(?1, ?2, 0, ?3)",
                    params![update_id, now, raw],
                )?;
                let processed: i64 = tx.query_row(
                    "SELECT processed FROM tg_updates WHERE update_id = ?1",
                    [update_id],
                    |r| r.get(0),
                )?;
                Ok(processed == 1 || (processed == bursts::HELD && !replay))
            })
            .await?;
        if already {
            return Ok(());
        }

        // Nom du sujet Telegram : il est le projet de ses sessions (#119, #301). Un nom
        // qui fait foi (création, renommage) remplace l'ancien ; le nom de naissance
        // répété en tête des messages ne sert qu'à un sujet encore inconnu.
        if let Some(t) = topic_name_of(update)
            && access.allowed_chats.contains(&t.chat)
        {
            let key = topic_name_key(t.chat, t.topic);
            let previous = s.kv_get(&key).await.ok().flatten();
            let changed = previous.as_deref() != Some(t.name.as_str());
            if changed && (t.current || previous.is_none()) {
                let _ = s.kv_set(&key, &t.name).await;
                self.subject_named(t.chat, t.topic, &t.name, previous.as_deref())
                    .await;
            }
        }
        // Titre du groupe : il nomme où livre une planification (#124).
        if let Some((chat, title)) = chat_title_of(update)
            && access.allowed_chats.contains(&chat)
        {
            let key = chat_title_key(chat);
            if s.kv_get(&key).await.ok().flatten().as_deref() != Some(title.as_str()) {
                let _ = s.kv_set(&key, &title).await;
            }
        }
        let incoming = classify(update, &access);
        if !self.captions(update, &incoming).await? {
            self.handle(incoming).await?;
        }

        // Traité : seul `update_id` sert encore (déduplication). Le texte intégral n'a
        // plus de raison d'être gardé (issue #46). Un update retenu dans une rafale garde
        // le sien jusqu'à la mise en file (#462).
        s.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE tg_updates SET processed = 1, payload = '{}'
                     WHERE update_id = ?1 AND processed = 0",
                    [update_id],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    async fn handle_text(self: &Arc<Self>, incoming: Incoming) -> anyhow::Result<()> {
        let s = &self.daemon.services;
        let Incoming::Text {
            update_id,
            chat_id,
            message_id,
            topic_id,
            text,
            forwarded,
            direct_anonymous,
            replied,
            ..
        } = incoming
        else {
            unreachable!()
        };

        if direct_anonymous && let Some(alias) = penelope_app::inference::anonymous_switch(&text) {
            return self
                .command(chat_id, topic_id, message_id, "model", alias)
                .await;
        }
        if self
            .awaited_answer(chat_id, topic_id, message_id, &text)
            .await?
        {
            return Ok(());
        }

        // Profil vide : l'accueil est proposé une fois, sans retenir le message.
        if s.kv_get("tg.onboard.proposed").await?.is_none()
            && penelope_dream::onboarding::profile_is_empty(&self.daemon.services).await
        {
            s.kv_set("tg.onboard.proposed", &s.clock.now_rfc3339())
                .await?;
            self.propose_onboarding(chat_id, topic_id).await?;
        }
        let origin = Origin::Telegram {
            chat_id,
            topic_id,
            message_id: Some(message_id),
        };
        let session = self.daemon.chat_session_for(&origin).await?;
        if direct_anonymous {
            match penelope_app::inference::anonymous_codex(s, &session, &text).await {
                Ok(Some(content)) => {
                    self.daemon
                        .enqueue_message(
                            &session,
                            &content,
                            &origin,
                            Some(format!("tg:{update_id}")),
                        )
                        .await?;
                    self.react(chat_id, message_id, reaction::RECEIVED);
                    return Ok(());
                }
                Err(e) => {
                    return self
                        .reply(
                            chat_id,
                            topic_id,
                            Some(message_id),
                            &format!("Inférence suspendue ({e})"),
                        )
                        .await;
                }
                Ok(None) => {}
            }
        }
        if !forwarded && replied.is_none() {
            let reply = inference_reply(s, &session, &text).await;
            if let Some(reply) = reply {
                return self
                    .reply(chat_id, topic_id, Some(message_id), &reply)
                    .await;
            }
        }
        let content = if forwarded {
            penelope_observe::injection::wrap_untrusted("message transféré", &text)
        } else {
            text
        };
        // « Répondre » à une bulle : le contrat de citation du cœur (#381).
        let content = match replied {
            Some(r) => {
                let quoted = self.quoted_of(chat_id, r).await;
                penelope_app::channel::with_quote(&content, &quoted)
            }
            None => content,
        };
        self.react(chat_id, message_id, reaction::RECEIVED);
        // Les morceaux d'un même envoi attendent la fin de la fenêtre et partent
        // en un seul tour (issue #49) ; un message court tapé part tout de suite
        // (issue #96).
        self.buffer_text(&origin, &session, message_id, update_id, content, forwarded)
            .await?;
        Ok(())
    }

    async fn handle(self: &Arc<Self>, incoming: Incoming) -> anyhow::Result<()> {
        let s = &self.daemon.services;
        // Une URL à `code=` et `state=` n'est un retour OAuth de Pénélope que si ce
        // `state` est attendu ; celle d'un outil tiers va à l'agent, dans son sujet
        // (issue #320).
        let incoming = match &incoming {
            Incoming::OAuthCallback { text, .. }
                if !penelope_mcp_host::auth::awaits(s, text).await =>
            {
                incoming.into_text()
            }
            _ => incoming,
        };
        match incoming {
            text @ Incoming::Text { .. } => return self.handle_text(text).await,
            Incoming::Command {
                chat_id,
                topic_id,
                message_id,
                anonymous,
                command,
                args,
                ..
            } => {
                self.message_command(chat_id, topic_id, message_id, &command, &args, anonymous)
                    .await?;
            }
            Incoming::Callback {
                callback_id,
                data,
                message_id,
                chat_id,
                topic_id,
                from_id,
                ..
            } => {
                self.callback(&callback_id, &data, chat_id, topic_id, message_id, from_id)
                    .await?;
            }
            Incoming::StoppedGeneration { draft_id, .. } => {
                if let Some(session) = self.daemon.bus.session_for_draft(draft_id) {
                    self.daemon.bus.cancel_session(&session);
                }
            }
            Incoming::Voice {
                update_id,
                chat_id,
                message_id,
                topic_id,
                file_id,
                file_name,
                mime_type,
                file_size,
                dictated,
                ..
            } => {
                // Téléchargement puis transcription : détachés, sinon `/stop` et les
                // boutons attendent la fin (issue #69).
                let me = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = me
                        .voice(
                            update_id,
                            chat_id,
                            topic_id,
                            message_id,
                            &file_id,
                            file_name.as_deref(),
                            mime_type.as_deref(),
                            file_size,
                            dictated,
                        )
                        .await
                    {
                        tracing::warn!(error = %e, "vocal Telegram non traité");
                    }
                });
            }
            photo @ Incoming::Photo { .. } => {
                // Téléchargement de la photo : détaché aussi (issue #69).
                let me = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = me.photo(photo).await {
                        tracing::warn!(error = %e, "photo Telegram non traitée");
                    }
                });
            }
            document @ Incoming::Document { .. } => {
                // Téléchargement du document : détaché comme vocaux et photos, sinon
                // `/stop` et les boutons attendent jusqu'à 20 Mo (issue #98).
                let me = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = me.document(document).await {
                        tracing::warn!(error = %e, "document Telegram non traité");
                    }
                });
            }
            Incoming::OAuthCallback {
                chat_id,
                topic_id,
                message_id,
                text,
                ..
            } => {
                // Adresse de retour collée (§8.5, `paste_back`) : elle ne sert qu'une fois.
                // Le compte rendu part dans le sujet d'où elle vient (issue #320).
                let note = match penelope_mcp_host::auth::complete(s, &text).await {
                    Ok(server) => {
                        let mcp = self.daemon.slots.mcp_supervisor();
                        penelope_mcp_host::auth::reconnect(mcp, &server).await
                    }
                    Err(e) => format!("🔐 Autorisation impossible : {e}"),
                };
                self.reply(chat_id, topic_id, Some(message_id), &note)
                    .await?
            }
            Incoming::Edited { .. } => {}
            Incoming::Unsupported {
                chat_id,
                topic_id,
                message_id,
                what,
                ..
            } => {
                // Dit au propriétaire, sans tour : il n'y a rien à faire lire (#461).
                tracing::info!(
                    field = what.as_deref().unwrap_or("aucun"),
                    "message Telegram d'un type non pris en charge"
                );
                self.reply(chat_id, topic_id, Some(message_id), &unsupported(&what))
                    .await?;
            }
            Incoming::Unauthorized { from_id, .. } => {
                // Aucune réponse : ne pas confirmer l'existence du bot à un inconnu.
                tracing::warn!(from = from_id, "message Telegram d'un inconnu ignoré");
            }
            Incoming::ForeignChat {
                chat_id,
                chat_type,
                title,
                from_id,
                ..
            } => {
                // Silence dans la conversation, mais l'identifiant est dit : c'est ce qu'il
                // faut ajouter à `telegram.allowed_chats` (issue #113).
                tracing::warn!(
                    chat = chat_id,
                    kind = %chat_type,
                    title = %title,
                    from = from_id,
                    "conversation Telegram non autorisée ignorée : \
                     telegram.allowed_chats"
                );
                record_seen_chat(s, chat_id, &chat_type, &title).await;
            }
            Incoming::Ignored { reason, .. } => {
                tracing::debug!(%reason, "update ignoré");
            }
        }
        Ok(())
    }

    /// Réponses de formulaire, accueil, titre ou motif de refus.
    async fn awaited_answer(
        self: &Arc<Self>,
        chat_id: i64,
        topic_id: Option<i64>,
        message_id: i64,
        text: &str,
    ) -> anyhow::Result<bool> {
        let s = &self.daemon.services;
        // Renommage demandé depuis le menu `/sessions` il y a moins de 5 min : ce
        // message est le titre.
        let title_key = format!("tg.await_title.{chat_id}");
        if let Some(raw) = s.kv_get(&title_key).await?
            && let Some((target, at)) = raw.split_once(' ')
            && s.clock.now_ms() - at.parse::<i64>().unwrap_or(0) < 5 * 60_000
        {
            let target = target.to_string();
            s.kv_set(&title_key, "").await?;
            let note = match penelope_conversation::titles::clean(text) {
                Some(title) => {
                    s.sessions.set_title(&target, &title, false).await?;
                    format!("✏️ Session renommée : « {title} ».")
                }
                None => "Titre vide : rien n'a changé.".to_string(),
            };
            self.reply(chat_id, topic_id, Some(message_id), &note)
                .await?;
            return Ok(true);
        }
        // Entretien d'accueil en cours : ce message répond à la question posée.
        let onboard_key = format!("tg.onboard.{chat_id}");
        if let Some(raw) = s.kv_get(&onboard_key).await?
            && let Ok(v) = serde_json::from_str::<Value>(&raw)
            && let Some(rel) = v["rel"].as_str()
        {
            let n = v["n"].as_u64().unwrap_or(0) as u32;
            match penelope_dream::onboarding::answer(&self.daemon.services, rel, n, Some(text))
                .await
            {
                Ok(sitting) => self.onboarding_ask(chat_id, topic_id, &sitting).await?,
                Err(e) => {
                    self.reply(chat_id, topic_id, Some(message_id), &format!("⚠️ {e}"))
                        .await?
                }
            }
            return Ok(true);
        }
        // Un formulaire d'étape `user` est en cours : ce message remplit le champ.
        if let Some(raw) = self.form_pending(chat_id, topic_id).await?
            && !raw.is_empty()
        {
            self.form_input(chat_id, &raw, Some(text)).await?;
            return Ok(true);
        }

        // Une raison de refus était attendue : ce message la donne.
        let reason_key = approval_reason_key(chat_id, topic_id);
        if let Some(approval_id) = s.kv_get(&reason_key).await?
            && !approval_id.is_empty()
        {
            s.kv_set(&reason_key, "").await?;
            let d = Decision::deny("telegram", Some(text.to_string()));
            self.finalize_decision(&approval_id, &d, chat_id, topic_id)
                .await?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests;

async fn inference_reply(
    s: &penelope_app::services::Services,
    session: &str,
    text: &str,
) -> Option<String> {
    match penelope_app::inference::owner(s, session, text).await {
        Ok(Some(v)) => v["text"].as_str().map(str::to_owned),
        Err(e) => Some(format!("Inférence suspendue ({e})")),
        Ok(None) => None,
    }
}
