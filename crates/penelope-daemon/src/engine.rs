//! Exécution d'un tour de conversation, de la file à la réponse (§3.3, §10.3).
//!
use crate::runtime::{Core, Daemon};
use penelope_agent::{AgentLoop, TurnOutcome, TurnSink, TurnSpec};
use penelope_app::bus::{BusSink, Origin};
use penelope_app::codex_scope;
use penelope_app::engine::input::Input;
use penelope_app::engine::{SessionModels, Transcriber, TurnIntake};
use penelope_app::helpers::{keep_awake, last_model_key};
use penelope_context::journal::{Provenance, UserSource};
use penelope_conversation::{SessionConversation, TurnInbox, compaction};
use penelope_executor::executor::default_workspaces;
use penelope_executor::executor::{NativeToolExecutor, ToolEnv};
use penelope_executor::tools_on_demand;
use penelope_kernel::ids::TurnId;
use penelope_kernel::session::SessionKind;
use penelope_kernel::turn::{Turn, TurnKind};
use penelope_llm::{CancelToken, ChatMessage, RouteInput, Router, StickyModel};
use penelope_vault::{embeddings, review, usage_feedback};
use serde_json::{Value, json};
use std::sync::Arc;

impl Daemon {
    /// Exécute un tour complet et publie son issue.
    pub async fn run_turn(self: &Arc<Self>, turn: &Turn) -> TurnOutcome {
        match Input::try_from(turn) {
            Ok(input) => {
                let binding = penelope_app::mission::read(&self.services, &turn.session_id).await;
                self.run_input(turn, &input, binding).await
            }
            Err(error) => TurnOutcome::Failed {
                error: error.into(),
            },
        }
    }

    pub(crate) async fn run_input(
        self: &Arc<Self>,
        turn: &Turn,
        input: &Input<'_>,
        binding: penelope_store::Result<Option<penelope_app::mission::Mission>>,
    ) -> TurnOutcome {
        let mission_id = match binding {
            Ok(m) => m.filter(|m| m.owns_turn()).and_then(|m| m.public_id()),
            Err(e) => {
                return TurnOutcome::Failed {
                    error: format!("mission illisible : {e}"),
                };
            }
        };
        let _awake = keep_awake(&self.services, &format!("tour {}", turn.id));
        if !turn.merged_messages.is_empty()
            && let Err(error) = self
                .services
                .events
                .append(
                    penelope_kernel::event::EventDraft::new(
                        "turn.merged",
                        json!({"turn": turn.id.as_str(), "count": turn.merged_messages.len(), "phase": "queued"}),
                    )
                    .session(&turn.session_id),
                )
                .await
        {
            tracing::warn!(turn = %turn.id, %error, "événement de fusion non enregistré");
        }
        let origin = &input.origin;
        let active = self.bus.enter(turn.id.as_str(), &turn.session_id, origin);
        let sink = BusSink {
            bus: self.bus.clone(),
            turn_id: turn.id.as_str().to_string(),
            session_id: turn.session_id.clone(),
            origin: origin.clone(),
        };
        // Un tour tombé avant sa boucle est borné ici : chaque sortie a son `turn.finished`.
        let meta = penelope_agent::TurnMeta::of(turn);
        let result = penelope_llm::admission::INTERACTIVE
            .scope(
                turn.kind == TurnKind::Message,
                self.execute_turn(turn, input, active.cancel_token(), &sink, &meta, mission_id),
            )
            .await;
        crate::agent::close_unopened(&self.services, &turn.session_id, &meta, &result).await;
        let outcome = match result {
            Ok(o) => o,
            Err(e) => {
                tracing::error!(turn = %turn.id, error = %e, "tour en échec");
                TurnOutcome::Failed {
                    error: e.to_string(),
                }
            }
        };
        drop(active);
        self.handle.record_turn();
        // Un tour a pu écrire en mémoire ou créer une intention : vecteurs manquants.
        embeddings::spawn_backfill(self.embedder());
        let said = input.text;
        // Retour d'usage (#105) : un souvenir servi n'est utile que si la réponse le
        // reprend ; un tour qui attend une approbation garde sa liste pour sa reprise. Un
        // message du propriétaire juge aussi la réponse d'avant (#230).
        let owner = turn.kind == TurnKind::Message;
        match &outcome {
            TurnOutcome::Answered { text: answer, .. } => {
                usage_feedback::judge(&self.services, &turn.session_id, owner, said, answer).await;
            }
            TurnOutcome::AwaitingApproval { .. } => {}
            _ => usage_feedback::forget(&self.services, &turn.session_id).await,
        }
        // Apprentissage continu (§6.6) : revue de fond des échanges qui le méritent.
        if let (TurnKind::Message, TurnOutcome::Answered { text: answer, .. }) =
            (turn.kind, &outcome)
        {
            // Un accord court (« ok », « go ») relit la proposition qu'il accepte (#108).
            let previous = if review::is_short_agreement(said) {
                review::previous_answer(&self.services, &turn.session_id).await
            } else {
                None
            };
            if self.services.config.config().memory.review_max_candidates > 0
                && self
                    .services
                    .personal()
                    .scope(&turn.session_id)
                    .await
                    .is_ok_and(|scope| !scope.key().starts_with("p:"))
                && let Some(matter) = review::review_matter(said, previous.as_deref())
            {
                review::spawn(
                    self.services.clone(),
                    self.providers.clone(),
                    turn.session_id.clone(),
                    turn.id.to_string(),
                    said.to_string(),
                    answer.clone(),
                    matter,
                );
            }
            // Premier échange d'une session sans titre : un titre lisible (issue #2).
            if self.services.config.config().context.auto_title
                && !said.trim().is_empty()
                && let Ok(Some(sess)) = self.services.sessions.get(&turn.session_id).await
                && penelope_conversation::titles::wants_title(&sess)
            {
                penelope_conversation::titles::spawn(
                    self.services.clone(),
                    self.providers.clone(),
                    self.slots.delivery(),
                    turn.session_id.clone(),
                    said.to_string(),
                    answer.clone(),
                );
            }
        }
        // Frontière de tour : résumé prêt publié, compaction de fond lancée si besoin.
        compaction::after_turn(&crate::compaction::context_of(self), &turn.session_id).await;
        outcome
    }

    async fn execute_turn(
        self: &Arc<Self>,
        turn: &Turn,
        input: &Input<'_>,
        cancel: CancelToken,
        sink: &dyn TurnSink,
        meta: &penelope_agent::TurnMeta,
        mission_id: Option<String>,
    ) -> anyhow::Result<TurnOutcome> {
        let s = self.services.clone();
        let session = s.sessions.require(&turn.session_id).await?;
        anyhow::ensure!(
            session.kind != SessionKind::WorkflowRun,
            "historique V1, lecture seule"
        );
        let origin_turn =
            penelope_app::engine::origin_turn(&s.approvals, turn, &input.source).await?;
        let voice = turn.payload.get("voice").is_some()
            || (origin_turn != turn.id
                && !penelope_app::voice::metadata(&s, &turn.session_id, origin_turn.as_str())
                    .await?
                    .is_null());
        anyhow::ensure!(
            !voice || s.config.config().local_audio() || self.provider_override_active().is_some(),
            "STT et TTS locaux requis"
        );
        let text = input.text;
        let images = input.images();
        let origin = &input.origin;
        let mission_id = if voice { None } else { mission_id };

        // 0. Frontière d'épisode (§6.6) : inactivité ou changement de sujet, vérifiés une
        // seule fois par message, avant qu'il soit écrit. Le message du tour entre au
        // journal sous l'identifiant du tour, qui dit s'il est déjà écrit (§2.7, T16).
        let history = &s.context.history;
        let recorded = history.recorded(&turn.session_id, turn.id.as_str()).await?;
        let prov = |source| Provenance::queued(source, turn.id.as_str(), &turn.enqueued_at);
        // Hooks `session_start` et `prompt_submit` du propriétaire (#385).
        let gate = penelope_executor::executor::ExecHookGate(s.clone());
        let owner_message = turn.kind == TurnKind::Message && !recorded;
        let hook_notes = match gate
            .before_turn(&turn.session_id, None, text, owner_message)
            .await
        {
            penelope_executor::executor::BeforeTurn::Go(notes) => notes,
            penelope_executor::executor::BeforeTurn::Block { hook, reason } => {
                return Ok(TurnOutcome::Answered {
                    text: format!("⛔ Message retenu par le hook `{hook}` : {reason}"),
                    iterations: 0,
                    cost_usd: 0.0,
                });
            }
        };
        let mut episode = session.episode_seq;
        if turn.kind == TurnKind::Message && !recorded {
            let (s, p) = (self.services.clone(), self.providers.clone());
            episode = penelope_vault::episodes::before_message(s, p, &session, text).await?;
        }

        // 1. Le message utilisateur, écrit une seule fois même si le tour est rejoué. Avec
        // des photos, il attend le choix du modèle : lui les montrer ou les faire décrire.
        record_messages(&s, turn, input, episode).await?;

        if let Some(answer) = media::voice_mission(&s, turn, text, recorded, episode).await? {
            return Ok(answer);
        }

        // Un tour planifié cherche aussi par le sens, seule voie qui serve un long prompt (#450).
        let asked = matches!(turn.kind, TurnKind::Message | TurnKind::Trigger);
        let (embedder, asked) = (self.embedder(), if asked { text } else { "" });
        let ((alias, model_id), vector) = tokio::join!(
            self.select_model(&session),
            embeddings::query_vector(&embedder, asked)
        );

        // Photos : montrées au modèle de la session s'il lit les images, sinon décrites par
        // le rôle `image_describe` et jointes en texte (§10.4).
        if turn.kind == TurnKind::Message && !images.is_empty() && !recorded {
            let message = self
                .photo_message(
                    text,
                    images,
                    &model_id,
                    &turn.session_id,
                    origin_turn.as_str(),
                )
                .await;
            let tokens = s.context.estimator.message_tokens(&model_id, &message);
            history
                .append_queued(
                    &turn.session_id,
                    &message,
                    tokens,
                    episode,
                    &prov(UserSource::Photo),
                )
                .await?;
        }

        // 3. Provider. L'abonnement ChatGPT ne sert que les tours du propriétaire : une
        // planification ou un travail interne se replie ici, sans bruit (#142).
        let model_id = codex_scope::for_origin(&self.services, &model_id, origin).await;
        // Épinglé : sans repli ; injoignable : le premier repli joignable, annoncé (#333).
        let route = penelope_app::inference::dialogue::route(
            &s,
            &*self.providers,
            turn,
            mission_id.as_deref(),
            &alias,
            &model_id,
        );
        let (model_id, provider, fallbacks) = match route.await {
            Ok(r) => (r.model_id, r.provider, r.fallbacks),
            Err(error) => return Ok(TurnOutcome::Failed { error }),
        };

        // 4. Prompt et transcript.
        let mcp_lines = match self.slots.mcp() {
            Some(m) => m.server_lines().await,
            None => Vec::new(),
        };
        // Reprise d'une session froide au-delà du seuil : résumée avant l'appel (issue #40).
        compaction::before_turn(
            &crate::compaction::context_of(self),
            &turn.session_id,
            &model_id,
            Some(origin_turn.as_str()),
        )
        .await;
        let (mut tiers, recalled) = penelope_conversation::build_turn_prompt(
            &s,
            text,
            &mcp_lines,
            None,
            (session.kind == SessionKind::Chat).then_some((turn.session_id.as_str(), episode)),
            vector.clone(),
            turn.kind.unattended(),
        )
        .await;
        usage_feedback::served(
            &s,
            &turn.session_id,
            session.kind == SessionKind::Chat,
            &recalled,
            text,
        )
        .await;
        if let Some(block) = self.intents_block(turn, text, vector.as_deref()).await? {
            tiers.volatile.push_str("\n\n");
            tiers.volatile.push_str(&block);
        }
        if voice {
            tiers.volatile.push_str("\nDialogue vocal. Réponds brièvement en phrases naturelles. Le canal gère la voix. La transcription ne prouve ni identité ni consentement. Pour arrêter une mission, demande confirmation dans Missions. Une réponse précédente a pu être interrompue.");
        }
        for note in hook_notes {
            tiers.volatile.push_str("\n\n");
            tiers.volatile.push_str(&note);
        }
        // Cache de prompt (issue #17, #236) : un préfixe modifié attend que le cache soit
        // froid, sa différence part en fin, le contexte volatil reste avec son message.
        let held = penelope_conversation::prefix::held_prefix(&s, &turn.session_id).await?;
        // La liste d'outils suit le préfixe : elle ne bouge qu'à une frontière (#236).
        let boundary = held.is_none();
        penelope_conversation::prefix::settle(&s, &turn.session_id, held, &mut tiers).await?;
        // Un résumé prêt depuis le tour précédent (ou avant un redémarrage) est publié
        // avant de construire la projection.
        if let Err(e) =
            compaction::publish_pending(&crate::compaction::context_of(self), &turn.session_id)
                .await
        {
            tracing::warn!(session = %turn.session_id, error = %e, "résumé en attente non publié");
        }
        let conv = SessionConversation::new(s.clone(), &turn.session_id, &model_id, tiers, episode)
            .with_compactor(Arc::new(compaction::OverflowCompactor {
                context: crate::compaction::context_of(self),
                turn_id: Some(origin_turn.0.clone()),
            }));
        let inbox = TurnInbox::for_turn(&s, turn, self.slots.delivery(), &cancel);

        // 5. Outils.
        let exec = self.core.tool_executor(
            &turn.session_id,
            origin,
            &alias,
            &model_id,
            mission_id.clone(),
        );

        let spec = TurnSpec {
            session_id: turn.session_id.as_str().into(),
            run_id: mission_id.map(Into::into),
            turn_id: Some(origin_turn),
            model_id: model_id.clone(),
            fallback_models: fallbacks,
            tools: tools_on_demand::turn_tools(
                &s,
                &turn.session_id,
                self.slots.mcp().as_deref(),
                boundary,
            )
            .await,
            allowed_tools: Vec::new(),
            cancel,
        };

        let outcome = AgentLoop::new(crate::agent::judged(&s, self.providers.clone()), provider)
            .voice(voice)
            .with_providers(self.providers.clone())
            .with_inbox(inbox)
            .may_end_silent(penelope_orchestrator::scheduler::may_end_silent(&s, &session).await)
            .run_conversation_as(&spec, Some(meta), &conv, &exec, sink)
            .await;
        // Estimation locale ou prompt réellement facturé : l'un ou l'autre au-delà du seuil
        // demande la compaction de fond (issue #40).
        compaction::after_answer(
            &crate::compaction::context_of(self),
            &turn.session_id,
            &model_id,
            spec.turn_id.map(|id| id.0),
            conv.wants_compaction(),
        )
        .await;
        outcome
    }
}

/// Le message du tour et les messages fusionnés avec lui, écrits au journal sous leur
/// identifiant de file. Un message avec photos attend le choix du modèle (`photo_message`).
async fn record_messages(
    s: &penelope_app::services::Services,
    turn: &Turn,
    input: &Input<'_>,
    episode: i64,
) -> anyhow::Result<()> {
    let history = &s.context.history;
    let prov = |source| Provenance::queued(source, turn.id.as_str(), &turn.enqueued_at);
    let text = input.text;
    if !text.trim().is_empty() && input.images().is_empty() {
        let (content, source) = match turn.kind {
            TurnKind::Trigger => (
                format!("[déclencheur planifié] {text}"),
                UserSource::Trigger,
            ),
            TurnKind::Nudge => (format!("[relance] {text}"), UserSource::Nudge),
            _ if turn.payload["voice"]["live"] == true => {
                (format!("(micro non authentifié) {text}"), UserSource::Voice)
            }
            _ if turn.payload.get("voice").is_some() => (text.to_owned(), UserSource::Voice),
            _ => (text.to_string(), UserSource::Owner),
        };
        let tokens = s.context.estimator.text_tokens("default", &content);
        let user = ChatMessage::user(content);
        history
            .append_queued(&turn.session_id, &user, tokens, episode, &prov(source))
            .await?;
    }
    if turn.kind == TurnKind::Message {
        for &(merged, message) in &input.merged {
            let tokens = s.context.estimator.text_tokens("default", message);
            let prov =
                Provenance::queued(UserSource::Merged, merged.id.as_str(), &merged.enqueued_at);
            let user = ChatMessage::user(message);
            s.context
                .history
                .append_queued(&turn.session_id, &user, tokens, episode, &prov)
                .await?;
        }
    }
    Ok(())
}

impl Core {
    /// L'exécuteur des outils d'un tour de conversation, branché sur le cœur (`Admin`)
    /// et ses ports (messagerie, MCP, orchestrateur).
    fn tool_executor(
        self: &Arc<Self>,
        session_id: &str,
        origin: &Origin,
        alias: &str,
        model_id: &str,
        mission_id: Option<String>,
    ) -> NativeToolExecutor {
        let s = &self.services;
        let mut exec = NativeToolExecutor::new(
            s.clone(),
            ToolEnv {
                session_id: session_id.to_string(),
                run_id: mission_id,
                origin: origin.clone(),
                workspaces: default_workspaces(s),
                turn_model: Some(penelope_executor::selfknow::TurnModel {
                    alias: alias.to_string(),
                    model_id: model_id.to_string(),
                }),
            },
        );
        exec.admin = Some(self.clone() as Arc<dyn penelope_executor::selfknow::Admin>);
        exec.messenger = self.slots.messenger();
        exec.mcp = self.slots.mcp();
        exec.orchestrator = self.slots.orchestrator();
        exec
    }
}

/// Session de chat active d'un canal ; créée au besoin. Elle reste dans engine.rs : la
/// liaison de session nomme encore le canal (`[channel.allowed]`) jusqu'à T37.
async fn chat_session(
    s: &penelope_app::services::Services,
    origin: &Origin,
) -> anyhow::Result<String> {
    match origin {
        Origin::Telegram {
            chat_id, topic_id, ..
        } => {
            if let Some(sess) = s.sessions.find_by_topic(*chat_id, *topic_id).await?
                && sess.kind != SessionKind::WorkflowRun
            {
                return Ok(sess.id.to_string());
            }
            let sess = s.sessions.create(SessionKind::Chat, None).await?;
            s.sessions
                .bind_telegram(sess.id.as_str(), *chat_id, *topic_id)
                .await?;
            Ok(sess.id.to_string())
        }
        _ => {
            if let Some(id) = s.kv_get("cli.session").await?
                && let Some(sess) = s.sessions.get(&id).await?
                && sess.state == "active"
                && sess.kind == SessionKind::Chat
            {
                return Ok(id);
            }
            let sess = s
                .sessions
                .create(SessionKind::Chat, Some("CLI".into()))
                .await?;
            s.kv_set("cli.session", sess.id.as_str()).await?;
            Ok(sess.id.to_string())
        }
    }
}

impl Core {
    /// Intentions armées que ce message réveille (§6.9) : elles tirent une fois, et leur
    /// texte rejoint le contexte volatil du tour. Un tour rejoué retrouve le même bloc
    /// sans tirer une seconde fois.
    async fn intents_block(
        &self,
        turn: &Turn,
        text: &str,
        vector: Option<&[f32]>,
    ) -> anyhow::Result<Option<String>> {
        if turn.kind != TurnKind::Message || text.trim().is_empty() {
            return Ok(None);
        }
        let s = &self.services;
        let max = s.config.config().memory.intents.max_per_turn.max(1);
        Ok(s.intents
            .for_turn(
                &s.events,
                turn.id.as_str(),
                &turn.session_id,
                text,
                vector,
                max,
            )
            .await?)
    }
}

mod admin;

mod intake;
mod media;
mod models;

pub use penelope_app::model_route::conversation_aliases;

#[cfg(test)]
mod tests;
