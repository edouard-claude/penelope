//! Commandes du propriétaire aux frontières authentifiées, jamais dans la boucle d'outils.
//! Le texte à exporter reste en mémoire. La base ne reçoit que l'empreinte et le reçu.
pub mod dialogue;
pub mod plan;
mod selection;
use crate::{catalog_refresh, services::Services};
use anyhow::{Context, Result, ensure};
use penelope_kernel::time::InstantExt as _;
use penelope_kernel::{budget::UsageRecord, canonical::canonical_hash, ids::Ulid};
use penelope_llm::{
    PlannedCall, RequestKeys,
    admission::{Decision, Export, Reason, Target, decide},
};
pub use selection::attach;
pub(crate) use selection::attach_voice;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::Mutex;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Conversation,
    Once,
}
#[derive(Debug, Eq, PartialEq)]
pub enum Command<'a> {
    SetInferenceTarget(Target, Scope),
    Status,
    Approve(&'a str),
    Reject(&'a str),
    Refresh,
    Select(&'a str),
}
pub fn parse(text: &str) -> Option<Command<'_>> {
    use Command::*;
    let text = text.trim();
    if text.starts_with("alias:") {
        return Some(Select(text));
    }
    if let Some(id) = text.strip_prefix("Autoriser ") {
        return id.parse::<Ulid>().ok().map(|_| Approve(id));
    }
    if let Some(id) = text.strip_prefix("Refuser ") {
        return id.parse::<Ulid>().ok().map(|_| Reject(id));
    }
    match text
        .trim_end_matches(['.', '?'])
        .trim()
        .to_lowercase()
        .as_str()
    {
        "passe cette conversation sur openrouter" | "dialogue openrouter" => {
            Some(Select("dialogue"))
        }
        "openrouter pour un tour" => Some(Select("single")),
        "demande avant repli" => Some(Select("ask")),
        "local sans attente" => Some(Select("refuse")),
        "routage avec outils" => Some(Select("auto-tools")),
        "routage automatique" => Some(Select("auto")),
        "mission openrouter" => Some(Select("mission")),
        "mission mlx" => Some(Select("mission-local")),
        "garde ce projet exclusivement local" => Some(Select("private")),
        "utilise codex pour cette demande" => Some(Select("codex-once")),
        "passe sur codex" => Some(Select("codex")),
        "mission codex" => Some(Select("mission-codex")),
        "liste les modèles disponibles"
        | "quel fournisseur utilise cette mission"
        | "pourquoi attends-tu" => Some(Status),
        "passe sur openrouter" => Some(SetInferenceTarget(Target::OpenRouter, Scope::Conversation)),
        "repasse sur mlx" | "passe sur mlx" | "reviens en local" | "reste en local" => {
            Some(SetInferenceTarget(Target::Mlx, Scope::Conversation))
        }
        "utilise openrouter pour cette demande" => {
            Some(SetInferenceTarget(Target::OpenRouter, Scope::Once))
        }
        "quel modèle utilises-tu" | "pourquoi es-tu en attente" => Some(Status),
        "actualiser les modèles openrouter" => Some(Refresh),
        _ => None,
    }
}
type ResolveProject =
    for<'a> fn(&'a Services, &'a str, &'a str) -> futures::future::BoxFuture<'a, Option<String>>;
#[derive(Default)]
pub struct Inference {
    pub personal_encoder: std::sync::OnceLock<crate::personal::Encoder>,
    pub transfers: crate::personal_transfer::Requests,
    pub resolve_project: std::sync::OnceLock<ResolveProject>,
    plan: plan::State,
    sessions: std::sync::Mutex<HashMap<String, Arc<Mutex<Preference>>>>,
    // L'enveloppe de dépense est commune à toutes les conversations.
    budget: Mutex<()>,
}
#[derive(Default)]
struct Preference {
    conversation: Option<Target>,
    once: Option<Target>,
    review: Option<Review>,
    next: Option<(i64, &'static str)>,
    pending: Vec<selection::Ticket>,
}
#[derive(Clone, PartialEq)]
struct Quote {
    generation: u64,
    project: String,
    binding: Option<Value>,
    base: String,
    model: String,
    body: Value,
    ceiling: f64,
    pricing: Value,
    window: u64,
    parameters: Value,
    stamp: i64,
}
impl Inference {
    async fn preference(
        &self,
        sid: &str,
        now: i64,
        generation: u64,
    ) -> tokio::sync::OwnedMutexGuard<Preference> {
        let session = {
            let mut index = self.sessions.lock().unwrap();
            index.retain(|_, entry| {
                if Arc::strong_count(entry) > 1 {
                    return true;
                }
                let Ok(mut p) = entry.try_lock() else {
                    return true;
                };
                p.expire(now, generation);
                !p.pending.is_empty()
                    || p.next.is_some()
                    || p.review.is_some()
                    || p.conversation.is_some()
                    || p.once.is_some()
            });
            index.entry(sid.to_string()).or_default().clone()
        };
        let mut p = session.lock_owned().await;
        p.expire(now, generation);
        p
    }
}
impl Preference {
    fn expire(&mut self, now: i64, generation: u64) {
        self.pending
            .retain(|t| t.expires > now && t.generation == generation);
        self.next = self.next.filter(|(expiry, _)| *expiry > now);
        if self
            .review
            .as_ref()
            .is_some_and(|r| now >= r.expires || generation != r.quote.generation)
        {
            self.review = None;
        }
    }
}
struct Review {
    id: String,
    expires: i64,
    quote: Quote,
}
fn fresh(s: &Services, stamp: i64) -> bool {
    matches!(s.clock.now_ms().checked_sub(stamp), Some(0..=3_600_000))
}
fn price(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite() && *n >= 0.)
}
fn rate(prices: &Value, key: &str) -> Result<f64> {
    price(&prices[key])
        .filter(|n| *n > 0.)
        .context("PriceUnknown")
}
async fn quote(s: &Services, sid: &str, text: &str) -> Result<Quote> {
    priced(s, sid, text, true).await
}
async fn export_context(
    s: &Services,
    sid: &str,
    text: &str,
    h: &penelope_kernel::config::HybridRouting,
) -> Result<(String, Option<Value>)> {
    let session = s.sessions.require(sid).await?;
    let resolved = match s.inference.resolve_project.get() {
        Some(resolve) => resolve(s, sid, text).await,
        None => None,
    };
    let binding = s
        .kv_get(&project_key(sid))
        .await?
        .map(|v| serde_json::from_str::<Value>(&v))
        .transpose()?;
    let project = match binding.as_ref().and_then(|v| v.get("project")) {
        Some(Value::String(name)) => name.clone(),
        None if binding.is_none()
            && !s
                .channel
                .delivery
                .get()
                .is_some_and(|channel| channel.requires_project(&session))
            && resolved.is_none() =>
        {
            session.workspace.unwrap_or_else(|| "personal".into())
        }
        Some(Value::Null) => "personal".into(),
        _ => anyhow::bail!("projet indéterminé"),
    };
    ensure!(
        session.kind == penelope_kernel::session::SessionKind::Chat
            && session.closed_at.is_none()
            && resolved.as_ref().is_none_or(|name| name == &project)
            && h.export_projects.contains(&project),
        "ExportForbidden"
    );
    ensure!(
        !text.trim().is_empty()
            && text.len() <= 16384
            && !penelope_observe::contains_secret(text)
            && !penelope_observe::is_suspicious(text),
        "export sensible refusé"
    );
    ensure!(
        s.kv_get(&selection::private_key(&project)).await?.is_none(),
        "Projet local"
    );
    Ok((project, binding))
}
async fn priced(s: &Services, sid: &str, text: &str, check_budget: bool) -> Result<Quote> {
    let generation = s.config.generation();
    let base = catalog_refresh::endpoint(s)?;
    let cfg = s.config.config();
    let h = cfg
        .models
        .routing
        .hybrid
        .as_ref()
        .context("ExportForbidden")?;
    let (project, binding) = export_context(s, sid, text, h).await?;
    let list = catalog_refresh::snapshot(s).await?;
    let stamp = list["at"]
        .as_i64()
        .filter(|n| fresh(s, *n))
        .context("PriceUnknown : actualiser les modèles OpenRouter")?;
    let model = h
        .cloud
        .strip_prefix("openrouter:")
        .context("ExportForbidden")?;
    let mut matches = list["data"]
        .as_array()
        .context("PriceUnknown")?
        .iter()
        .filter(|r| r["id"] == model);
    let row = matches.next().context("PriceUnknown")?;
    ensure!(matches.next().is_none(), "tarif ambigu");
    let prices = &row["pricing"];
    let input = rate(prices, "prompt")?;
    let output = rate(prices, "completion")?;
    ensure!(
        input.max(output) * 1e6 <= h.max_usd_per_million,
        "BudgetExceeded"
    );
    for key in ["request", "internal_reasoning", "input_cache_write"] {
        ensure!(
            prices.get(key).is_none() || price(&prices[key]) == Some(0.),
            "PriceUnknown"
        );
    }
    let mut provider = penelope_llm::routing_value(&cfg.providers.openrouter.routing);
    provider["allow_fallbacks"] = json!(false);
    provider["require_parameters"] = json!(true);
    provider["max_price"] = json!({"prompt":input*1e6,"completion":output*1e6,"request":0});
    let body = json!({
        "model": model, "messages":[{"role":"user","content":text}],
        "stream":false, "max_tokens":h.resources.output_tokens, "provider":provider
    });
    let window = row["context_length"]
        .as_u64()
        .context("capacité inconnue")?;
    let manifest = penelope_llm::render::measure(&body, window, h.resources.margin_tokens);
    ensure!(manifest.total() <= window, "ContextTooLarge");
    // La fenêtre entière borne aussi les tokens de gabarit du fournisseur.
    let ceiling = window as f64 * input + manifest.output as f64 * output;
    // Une coupure avant le reçu conserve la réservation. Le rapprochement est manuel.
    if check_budget {
        let prefix = format!("inference.reserve.{sid}.");
        let (pending, session_pending) = s
            .store
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT COALESCE(SUM(CAST(v AS REAL)),0.0),
                COALESCE(SUM(CASE WHEN instr(k,?1)=1 THEN CAST(v AS REAL) ELSE 0 END),0.0)
                FROM kv WHERE k GLOB 'inference.reserve.*'",
                    [prefix],
                    |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)),
                )?)
            })
            .await?;
        let (daily, limit, _) = s.budget.limits(&cfg.budget, Some(sid), None).await?;
        ensure!(
            ceiling.is_finite()
                && s.budget.spent_today().await? + pending + ceiling <= daily
                && s.budget.spent_session(sid).await? + session_pending + ceiling <= limit,
            "BudgetExceeded"
        );
    }
    ensure!(
        generation == s.config.generation(),
        "configuration modifiée"
    );
    Ok(Quote {
        generation,
        project,
        binding,
        base,
        model: h.cloud.clone(),
        body,
        ceiling,
        pricing: prices.clone(),
        window,
        parameters: row["supported_parameters"].clone(),
        stamp,
    })
}
fn preview(r: &Review) -> Value {
    let q = &r.quote;
    json!({"id":r.id,"expires_ms":r.expires,"project":q.project,"destination":format!("{}/chat/completions",q.base),"model":q.model,"max_usd":q.ceiling,"request":q.body})
}
pub fn project_key(sid: &str) -> String {
    format!("session.project.{sid}")
}

fn receipt(sid: &str) -> String {
    format!("inference.last.{sid}")
}
// Le même bail de session que TurnQueue empêche une réponse locale de
// devancer une réponse distante. Aucune autre conversation ne détient ce bail.
struct Departure {
    store: penelope_store::Store,
    id: String,
    armed: bool,
}
impl Departure {
    async fn release(&mut self) -> Result<()> {
        let id = self.id.clone();
        self.store
            .write(move |tx| {
                tx.execute(
                    "DELETE FROM leases WHERE holder=?1 AND resource LIKE 'session:%'",
                    [id],
                )?;
                Ok(())
            })
            .await?;
        self.armed = false;
        Ok(())
    }
}
impl Drop for Departure {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let id = self.id.clone();
        let store = self.store.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                // Si le processus lui-même s’arrête, recover_on_boot fait foi.
                let _ = store
                    .write(move |tx| {
                        tx.execute(
                            "UPDATE llm_requests SET state='send_unknown', maybe_billed=1
                        WHERE id=?1 AND state IN ('dispatching','response_started')",
                            [&id],
                        )?;
                        tx.execute(
                            "DELETE FROM leases WHERE holder=?1 AND resource LIKE 'session:%'",
                            [id],
                        )?;
                        Ok(())
                    })
                    .await;
            });
        }
    }
}

async fn approve(s: &Services, sid: &str, id: &str) -> Result<Value> {
    let mut pref = s
        .inference
        .preference(sid, s.clock.now_ms(), s.config.generation())
        .await;
    let budget_guard = s.inference.budget.lock().await;
    ensure!(
        pref.review.as_ref().is_some_and(|r| r.id == id),
        "accord absent ou consommé"
    );
    let r = pref.review.take().context("accord absent")?;
    let q = r.quote;
    let text = q.body["messages"][0]["content"]
        .as_str()
        .context("contenu absent")?;
    ensure!(
        s.clock.now_ms() < r.expires && q == quote(s, sid, text).await?,
        "accord périmé ou modifié"
    );
    let cfg = s.config.config();
    let key = s
        .platform
        .secrets
        .expand(&cfg.providers.openrouter.api_key)?;
    ensure!(!key.is_empty(), "clé absente");
    let req = catalog_refresh::client()?
        .post(format!("{}/chat/completions", q.base))
        .bearer_auth(key)
        .json(&q.body);
    let state = &s.llm_state;
    let export = if !cfg.local_only()
        && cfg.providers.openrouter.enabled
        && q.generation == s.config.generation()
    {
        Export::Approved
    } else {
        Export::Forbidden
    };
    let decision = decide(
        Target::OpenRouter,
        Reason::LocalReady,
        export,
        s.clock.now_ms() >= r.expires,
    );
    ensure!(
        decision == Decision::RunCloud,
        "export refusé ({decision:?})"
    );

    let now = s.clock.now_rfc3339();
    let expires = penelope_kernel::time::millis(s.clock.now_ms() + 60_000)
        .unwrap_or_default()
        .iso_millis();
    let mut departure = Departure {
        store: s.store.clone(),
        id: id.into(),
        armed: true,
    };
    let (session, attempt) = (sid.to_string(), id.to_string());
    let day = s.budget.day_at(s.clock.now_ms());
    let budget = cfg.budget.clone();
    let private = selection::private_key(&q.project);
    let bound = q.binding.clone();
    let admitted=s.store.write(move |tx| {
        use penelope_store::rusqlite::params;
        let binding=penelope_store::kv_get(tx,&project_key(&session))?;
        if binding.as_deref().map(|b|serde_json::from_str::<Value>(b).unwrap_or(Value::Null))!=bound {return Ok(false)}
        if tx.execute("UPDATE llm_requests SET state='dispatching', updated_at=?3
          WHERE id=?1 AND session_id=?2 AND state='planned'
            AND NOT EXISTS (SELECT 1 FROM leases WHERE resource='session:' || ?2)
            AND NOT EXISTS (SELECT 1 FROM turn_queue WHERE session_id=?2 AND state IN ('pending','leased'))
            AND EXISTS (SELECT 1 FROM sessions WHERE id=?2 AND state NOT IN ('closed','deleted'))",
          params![attempt,session,now])?==0 {return Ok(false)}
        if penelope_store::kv_get(tx,&private)?.is_some() || !(penelope_kernel::budget::Reservation{
            request_id:&attempt,session:&session,run:None,day:&day,estimate:Some(q.ceiling),mission_limit:None,main_turn:true
        }).reserve(tx,&budget)?{
            tx.execute("UPDATE llm_requests SET state='failed' WHERE id=?1",[&attempt])?;
            return Ok(false)
        }
        tx.execute("INSERT INTO leases(resource,holder,acquired_at,expires_at,heartbeat_at)
          VALUES('session:' || ?1,?2,?3,?4,?3)",params![session,attempt,now,expires])?;

        penelope_store::kv_set(tx,&receipt(&session),&attempt)?;
        Ok(true)
    }).await?;
    if !admitted {
        departure.armed = false;
        anyhow::bail!("fil occupé, accord consommé ou projet modifié");
    }
    // Réserver au pire cas, même si le transport est interrompu. Aucune relance.
    let mut record = UsageRecord {
        session_id: Some(sid.into()),
        model: q.model.clone(),
        provider: "openrouter".into(),
        role: Some("chat".into()),
        request_hash: Some(canonical_hash(&q.body)),
        cost_usd: q.ceiling,
        estimated: true,
        ..Default::default()
    };
    if s.config.generation() != q.generation || s.clock.now_ms() >= r.expires {
        state
            .failed(id, "accord révoqué avant départ", false)
            .await?;

        departure.release().await?;
        anyhow::bail!("accord révoqué");
    }
    let mut send = Box::pin(req.send());
    let first = futures::poll!(&mut send);
    drop(pref);
    drop(budget_guard);
    let result = async {
        let response = match first {
            std::task::Poll::Ready(res) => res,
            std::task::Poll::Pending => send.await,
        }?;
        ensure!(state.response_started(id).await?, "tentative obsolète");
        let answer: Value = response.error_for_status()?.json().await?;
        let reply = answer["choices"][0]["message"]["content"]
            .as_str()
            .context("réponse absente")?
            .to_owned();
        let usage = &answer["usage"];
        record.prompt = usage["prompt_tokens"].as_u64().unwrap_or_default();
        record.completion = usage["completion_tokens"].as_u64().unwrap_or_default();
        record.cached = usage["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap_or_default();
        record.reasoning = usage["completion_tokens_details"]["reasoning_tokens"]
            .as_u64()
            .unwrap_or_default();
        if let Some(cost) = price(&usage["cost"]) {
            record.cost_usd = cost;
            record.estimated = false;
        }
        Ok::<_, anyhow::Error>(reply)
    }
    .await;
    let cost = record.cost_usd;
    let estimated = record.estimated;
    s.budget.record_call(record, Some(id.to_owned())).await?;
    match result {
        Ok(text) => {
            ensure!(state.complete_response(id).await?, "tentative tardive");
            departure.release().await?;
            Ok(json!({"text":text,"cost_usd":cost,"estimated":estimated,"id":id}))
        }
        Err(_) => {
            state.failed(id, "réponse incertaine", true).await?;
            departure.release().await?;
            anyhow::bail!("départ incertain, coût possible, aucune relance ({id})")
        }
    }
}
/// Le compagnon joint son guide et les résultats au texte tapé. Seule la demande
/// délimitée est admissible. Une décision passe par le canal appairé des décisions.
pub async fn companion(s: &Services, sid: &str, prompt: &str) -> Result<Option<Value>> {
    let Some(input) = penelope_observe::injection::composed_request(prompt) else {
        return Ok(None);
    };
    if crate::personal::question(input).is_some() {
        return Ok(Some(
            json!({"text":"Ouvrir /projet pour consulter les traces via le contrôle du Mac."}),
        ));
    }
    if matches!(parse(input), Some(Command::Approve(_) | Command::Reject(_))) {
        return Ok(Some(
            json!({"text":"Ouvrir le sélecteur du Mac ou de l’appareil appairé pour décider."}),
        ));
    }
    match owner(s, sid, input).await {
        Ok(Some(v)) if v["review"].is_object() => Ok(Some(
            json!({"text":"Export en attente. Vérifier la demande dans le sélecteur du Mac ou de l’appareil appairé."}),
        )),
        Err(e) => Ok(Some(json!({"text":format!("Inférence suspendue ({e})")}))),
        other => other,
    }
}

/// Only these literal switches can cross the anonymous Telegram boundary.
pub fn anonymous_switch(text: &str) -> Option<&'static str> {
    match parse(text)? {
        Command::Select("codex") => Some("codex"),
        Command::Select("codex-once") => Some("codex-once"),
        Command::SetInferenceTarget(Target::Mlx, Scope::Conversation) => Some("mlx"),
        _ => None,
    }
}

/// Bind only the current direct post. Never interpret it as an owner command.
pub async fn anonymous_codex(s: &Services, sid: &str, text: &str) -> Result<Option<String>> {
    let mut p = s
        .inference
        .preference(sid, s.clock.now_ms(), s.config.generation())
        .await;
    let mode = selection::mode(s, sid).await?;
    if !matches!(
        p.next.map_or(mode.as_str(), |(_, choice)| choice),
        "codex" | "codex-once"
    ) {
        return Ok(None);
    }
    let content = penelope_observe::injection::wrap_untrusted("message anonyme", text);
    selection::stage(s, sid, &mut p, &mode, &content).await?;
    let ticket = p.pending.last_mut().context("sélection Codex absente")?;
    ticket.route["anonymous"] = json!(true);
    Ok(Some(content))
}

/// L'appelant a authentifié un message direct, sans citation, transfert ni pièce jointe.
pub async fn owner(s: &Services, sid: &str, text: &str) -> Result<Option<Value>> {
    if let Some(command) = crate::personal::question(text) {
        return crate::personal::command(s, sid, &command).await.map(Some);
    }
    let command = parse(text);
    if command == Some(Command::Refresh) {
        let (project, _) = selection::binding(s, sid).await?;
        ensure!(
            s.kv_get(&selection::private_key(&project)).await?.is_none(),
            "Projet local"
        );
        let v = catalog_refresh::manual(s).await?;
        let summary = if v["error"].is_string() {
            "Échec, instantané conservé"
        } else {
            "Catalogue actualisé"
        };
        return Ok(Some(json!({"text":summary,"catalog":v})));
    }
    if let Some(Command::Approve(id)) = command {
        return approve(s, sid, id).await.map(Some);
    }
    let mut pref = s
        .inference
        .preference(sid, s.clock.now_ms(), s.config.generation())
        .await;
    let p = &mut *pref;
    let cfg = s.config.config();
    let h = cfg.models.routing.hybrid.as_ref();
    let mut mode = selection::mode(s, sid).await?;
    let default = if (mode == "export" || mode.is_empty() && h.is_some_and(|h| h.prefer_cloud))
        && !cfg.local_only()
    {
        Target::OpenRouter
    } else {
        Target::Mlx
    };
    match command {
        Some(Command::Select(which)) => {
            selection::select(s, sid, which, p).await?;
            mode = selection::mode(s, sid).await?;
        }
        Some(Command::SetInferenceTarget(target, scope)) => {
            if target == Target::OpenRouter {
                catalog_refresh::endpoint(s)?;
            }
            p.review = None;
            p.next = None;
            p.once = None;
            if scope == Scope::Conversation {
                mode = if target == Target::Mlx {
                    "mlx"
                } else {
                    "export"
                }
                .into();
                selection::persist(s, sid, &mode).await?;
                p.pending.clear();
            }
            match scope {
                Scope::Once => p.once = Some(target),
                Scope::Conversation => p.conversation = Some(target),
            }
        }
        Some(Command::Reject(id)) => {
            ensure!(
                p.review.as_ref().is_some_and(|r| r.id == id),
                "accord absent"
            );
            p.review = None;
        }
        None => {
            let target = if p.next.is_some() {
                Target::Mlx
            } else {
                p.once.take().or(p.conversation).unwrap_or(default)
            };
            if target == Target::Mlx {
                selection::stage(s, sid, p, &mode, text).await?;
                dialogue::shared::remember(s, sid, penelope_llm::Role::User, text, None).await;
                return Ok(None);
            }
            p.review = None;
            let q = quote(s, sid, text).await?;
            let id = Ulid::new().to_string();
            let expires = s.clock.now_ms() + 120000;
            let call = PlannedCall {
                id: &id,
                session_id: Some(sid),
                run_id: None,
                model: &q.model,
                provider: "openrouter",
                keys: RequestKeys {
                    request_hash: Some(canonical_hash(&q.body)),
                    ..Default::default()
                },
            };
            s.llm_state.plan(call, &q.body).await?;
            let review = Review {
                id: id.clone(),
                expires,
                quote: q,
            };
            let v = preview(&review);
            let summary = format!(
                "OpenRouter · accord unique valable 120 s\n{v}\nAutoriser {id}\nRefuser {id}"
            );
            p.review = Some(review);
            return Ok(Some(
                json!({"text":summary,"review":v,"decision":decide(target,Reason::LocalReady,Export::Pending,false)}),
            ));
        }
        _ => {}
    }
    if cfg.local_only() {
        p.once = None;
        p.conversation = Some(Target::Mlx);
        p.review = None;
    }
    let target = p.once.unwrap_or(if p.next.is_some() || mode == "dialogue" {
        Target::OpenRouter
    } else {
        p.conversation
            .unwrap_or(if mode.is_empty() || mode == "export" {
                default
            } else {
                Target::Mlx
            })
    });
    let mode = if let Some((_, choice)) = p.next {
        choice
    } else if p.once.is_some() {
        "export"
    } else {
        &mode
    };
    let scope = if p.once.is_some() || p.next.is_some() {
        "prochaine demande"
    } else if !mode.is_empty() {
        "conversation"
    } else {
        "configuration"
    };
    let target = if mode.starts_with("codex") {
        Target::Codex
    } else {
        target
    };
    let model = mode
        .strip_prefix("alias:")
        .and_then(|a| cfg.models.aliases.get(a))
        .or_else(|| {
            if target == Target::Codex {
                return h.and_then(|h| h.chatgpt.as_ref());
            }
            h.map(|h| {
                if target == Target::Mlx {
                    &h.local
                } else {
                    &h.cloud
                }
            })
        })
        .cloned()
        .or_else(|| cfg.role_model("chat_default"))
        .unwrap_or_default();
    let local = cfg.loopback_model(&model);
    let model = if target == Target::Mlx && !local {
        "MLX non configuré".to_string()
    } else {
        model
    };
    let policy = h
        .map(|v| format!("{:?}", v.mode))
        .unwrap_or_else(|| "local".into());
    let last = if let Some(id) = s.kv_get(&receipt(sid)).await? {
        s.llm_state
            .get(&id)
            .await?
            .map(|r| format!("{id} {:?} (facturation possible)", r.state))
    } else {
        None
    };
    let mut status = resources(s, sid, target).await?;
    if p.review.is_some() {
        status["reason"] = json!(Reason::CloudApprovalRequired);
    }

    let details = selection::describe(s, sid, mode, &mut status).await?;
    let mut summary = format!(
        "{details} · {model} · {policy} · {scope} · file {} · {} · dernier export réduit {}",
        status["queue"],
        status["reason"].as_str().unwrap_or("inconnu"),
        last.as_deref().unwrap_or("aucun")
    );
    append_status(&mut summary, mode, &status);
    Ok(Some(
        json!({"text":summary,"target":target,"scope":scope,"policy":policy,"model":model,"resources":status,"review":p.review.as_ref().map(preview),"last":last,"spent_usd":s.budget.spent_session(sid).await?}),
    ))
}
fn append_status(summary: &mut String, mode: &str, status: &Value) {
    let sensors = serde_json::from_value::<penelope_platform::sensors::Sensors>(
        status["sample"]["sensors"].clone(),
    )
    .unwrap_or_default()
    .summary();
    if !sensors.is_empty() {
        summary.push_str(&format!(" · {sensors}"));
    }
    if mode.starts_with("codex") && status["dialogue"] != true {
        summary.push_str(" · Envoi bloqué, vérifier les droits d’export du projet et du fil.");
    }
}
pub fn answered(sid: &str, mut v: Value) -> Value {
    v["session"] = json!(sid);
    v["turn"] = json!(Ulid::new().to_string());
    v["outcome"] = json!("answered");
    v["iterations"] = json!(0);
    if v["cost_usd"].is_null() {
        v["cost_usd"] = json!(0.)
    }
    v
}

async fn resources(s: &Services, sid: &str, target: Target) -> Result<Value> {
    let cfg = s.config.config();
    let h = cfg.models.routing.hybrid.as_ref();
    s.catalog.admission.measure().await;
    let mut status = s.catalog.admission.status();
    status["manifest"] = s.catalog.admission.manifest(sid);
    let session = sid.to_string();
    status["usage"] = s
        .store
        .read(move |c| {
            Ok(c.query_row(
                "SELECT COUNT(*), SUM(prompt), SUM(completion), SUM(reasoning), SUM(cached),
                    SUM(CASE WHEN role='compaction' THEN cost_usd ELSE 0 END)
                    FROM usage WHERE session_id=?1",
                [session],
                |r| {
                    Ok(json!({
                        "calls":r.get::<_,i64>(0)?, "input":r.get::<_,Option<i64>>(1)?,
                        "output":r.get::<_,Option<i64>>(2)?, "reasoning":r.get::<_,Option<i64>>(3)?,
                        "cached_reported":r.get::<_,Option<i64>>(4)?.filter(|n|*n>0),
                        "compaction_usd":r.get::<_,Option<f64>>(5)?
                    }))
                },
            )?)
        })
        .await?;
    if let Some(h) = h
        && let Some((_, endpoint)) = cfg
            .providers
            .local_endpoint(penelope_llm::catalog::strip_provider(&h.local))
    {
        status["window"] = json!(endpoint.context_window);
        status["output_reserve"] = json!(h.resources.output_tokens);
    }
    status["kv_reused"] = Value::Null;
    status["estimated"] = json!(true);

    if target == Target::OpenRouter
        && let Some(h) = h
    {
        status["window"] = json!(s.catalog.get(&h.cloud).map(|i| i.context_window));
    }
    Ok(status)
}
