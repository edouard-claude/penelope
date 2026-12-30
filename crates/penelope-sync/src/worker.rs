use super::{
    journal::{Journal, required},
    state::{Event, Host, Metrics, Tokens},
};
use anyhow::{Context, Result, ensure};
use penelope_companion::chat_status::ChatTimeout;
use penelope_llm::{
    CancelToken, Catalog, ChatMessage, ChatRequest, FinishReason, OpenAiCompatProvider,
    OpenRouterProvider, Provider, collect_stream,
};
use std::{
    env,
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};
const POLL: Duration = Duration::from_millis(400);
const RENEW: Duration = Duration::from_secs(5);
const STALE: Duration = Duration::from_secs(25);

struct Engine {
    provider: Box<dyn Provider>,
    catalog: Catalog,
    model: String,
    probe: Option<String>,
    local: Option<OpenAiCompatProvider>,
}
impl Engine {
    fn new(host: Host) -> Result<Self> {
        let catalog = Catalog::new();
        let model = required("PENELOPE_SYNC_MODEL")?;
        let mut probe = None;
        let mut local = None;
        let provider: Box<dyn Provider> = match host {
            Host::Mac => {
                let url = required("PENELOPE_LOCAL_URL")?;
                ensure!(
                    penelope_kernel::config::loopback_url(&url),
                    "URL locale requise"
                );
                probe = Some(
                    url.split_once("://")
                        .context("URL locale")?
                        .1
                        .split('/')
                        .next()
                        .context("port")?
                        .to_owned(),
                );
                let endpoint = OpenAiCompatProvider::new(
                    url,
                    env::var("PENELOPE_LOCAL_KEY").unwrap_or_default(),
                    catalog.clone(),
                )?;
                local = Some(endpoint.clone());
                Box::new(endpoint)
            }
            Host::Vps => {
                let (url, key) = match env::var("PENELOPE_SYNC_TEST_ENDPOINT") {
                    Ok(url) => {
                        ensure!(
                            penelope_kernel::config::loopback_url(&url),
                            "doublure locale uniquement"
                        );
                        (url, "test".to_string())
                    }
                    Err(_) => anyhow::bail!("secours VPS automatique désactivé en V2"),
                };
                Box::new(OpenRouterProvider::new(url, key, catalog.clone())?)
            }
        };
        Ok(Self {
            probe,
            local,
            provider,
            catalog,
            model,
        })
    }
    async fn available(&self) -> bool {
        let Some(addr) = &self.probe else { return true };
        matches!(
            timeout(
                Duration::from_millis(500),
                tokio::net::TcpStream::connect(addr)
            )
            .await,
            Ok(Ok(_))
        )
    }
    async fn answer(
        &self,
        messages: Vec<ChatMessage>,
        selected: Option<&str>,
        design: bool,
    ) -> Result<(String, Metrics)> {
        let model = selected.unwrap_or(&self.model);
        let req = ChatRequest {
            model: model.to_owned(),
            messages,
            stream: true,
            max_tokens: Some(4096),
            ..Default::default()
        };
        let start = Instant::now();
        let rx = self.provider.chat_stream(req, CancelToken::new()).await?;
        let answer = collect_stream(rx, model, self.provider.name(), &self.catalog).await?;
        let mut text = answer.message.text();
        ensure!(
            matches!(answer.finish, FinishReason::Stop | FinishReason::Length)
                && !text.is_empty()
                && text.len() <= 96_000,
            "réponse incomplète"
        );
        // La définition d'un widget est relue par le moteur : une coupure s'y voit déjà.
        if !design && let Some(note) = answer.finish.cut_note() {
            text.push_str(note);
        }
        let u = answer.usage;
        let tokens = (u.prompt > 0 || u.completion > 0).then_some(Tokens {
            input: u.prompt,
            output: u.completion,
            cached: u.cached,
        });
        Ok((
            text,
            Metrics {
                duration_ms: start.elapsed().as_millis() as u64,
                context: penelope_companion::context::Sample::remote(model, u.prompt),
                tokens,
            },
        ))
    }
}

async fn run_claim(
    event: Event,
    engine: std::sync::Arc<Engine>,
    fence: u64,
    messages: Vec<ChatMessage>,
    catalog: String,
    pulse: super::presence::Pulse,
) -> (u64, Event, bool) {
    let id = event.id().to_owned();
    let design = super::widgets::is_design(&event);
    let start = tokio::time::Instant::now();
    let streaming = !design
        && engine.local.is_some()
        && super::desktop::root().is_some()
        && matches!(&event, Event::Ask {session, ..} if session.starts_with("ui-"));
    let limit = if streaming {
        super::activity::LIMIT
    } else {
        super::activity::IDLE
    };
    let call = tokio::time::timeout_at(start + limit, async {
        if !design
            && let Some(local) = &engine.local
            && let Some(text) = super::desktop::answer(
                &event,
                &messages,
                local,
                &engine.model,
                &catalog,
                start,
                |phase| pulse.activity(fence, phase),
            )
            .await?
        {
            return Ok(text);
        }
        let selected = match &event {
            Event::Ask { model, .. } if engine.probe.is_none() => model.as_deref(),
            _ => None,
        };
        engine.answer(messages, selected, design).await
    });
    let mut timeout = None;
    let answer = match call.await {
        Ok(Ok(text)) => Some(text),
        Err(_) => {
            if streaming {
                timeout = Some(ChatTimeout::Limit);
            }
            eprintln!(
                "Sync : plafond de {} s atteint au tour {fence}",
                limit.as_secs()
            );
            None
        }
        Ok(Err(e)) => {
            if let Some((reason, line)) = stopped(fence, &e) {
                timeout = Some(reason);
                eprintln!("{line}");
                None
            } else {
                let category = if e.downcast_ref::<std::io::Error>().is_some() {
                    "E/S"
                } else if engine.local.is_some() && !design {
                    "RPC Mac"
                } else {
                    "modèle"
                };
                eprintln!("Sync : échec {category} au tour {fence}");
                None
            }
        }
    };
    (fence, closing(id, fence, answer, timeout), streaming)
}

/// Motif d'un flux coupé et ligne du journal local : motif, durée, dernière phase et
/// nombre d'appels MCP, jamais le contenu du tour.
pub(super) fn stopped(fence: u64, error: &anyhow::Error) -> Option<(ChatTimeout, String)> {
    let stop = error.downcast_ref::<super::activity::StreamTimeout>()?;
    Some((stop.reason, format!("Sync : tour {fence}, {stop}")))
}

/// Clôture d'une prise, avec sa réponse ou le motif de son arrêt.
pub(super) fn closing(
    id: String,
    fence: u64,
    answer: Option<(String, Metrics)>,
    timeout: Option<ChatTimeout>,
) -> Event {
    let (answer, metrics) = answer.unzip();
    Event::End {
        id,
        fence,
        answer,
        metrics,
        timeout,
    }
}

async fn shutdown() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate())?;
        tokio::select! {result=tokio::signal::ctrl_c()=>result,_=term.recv()=>Ok(())}
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}

pub async fn serve(host: Host) -> Result<()> {
    let engine = std::sync::Arc::new(Engine::new(host)?);
    if let Some(dir) = super::desktop::root() {
        let home = dir.join("../Penelope");
        let (cfg, _) = penelope_kernel::config::Config::read(&std::fs::read_to_string(
            home.join("config/config.toml"),
        )?)?;
        ensure!(!cfg.offline(), "synchronisation interdite hors ligne");
        engine.catalog.admission.configure(
            cfg.models
                .routing
                .hybrid
                .map(|h| h.resources)
                .unwrap_or_default(),
            Some(home.join("data")),
        );
    }
    let mut j = Journal::open(false).await?;
    // À la demande d’arrêt, finir la prise et publier son résultat avant de quitter.
    ensure!(
        j.local() == (host == Host::Mac),
        "identité incompatible avec le rôle"
    );
    let shutdown = tokio::spawn(shutdown());
    let pulse = super::presence::Pulse::start(&j, host, engine.probe.clone()).await?;
    let mut jobs = tokio::task::JoinSet::<(u64, Event, bool)>::new();
    let mut handles = std::collections::BTreeMap::<u64, (String, tokio::task::AbortHandle)>::new();
    let mut waiting = None;
    let grace = Duration::from_millis(
        env::var("PENELOPE_GRACE_MS")
            .unwrap_or_else(|_| "3000".into())
            .parse::<u64>()?
            .clamp(500, 60000),
    );
    loop {
        // Un seul rédacteur pour les séquences du journal. Les tâches ne détiennent
        // ni SQLite ni le verrou du journal pendant une attente réseau ou MCP.
        while let Some(done) = jobs.try_join_next() {
            let (fence, mut result, format) = match done {
                Ok(v) => v,
                Err(e) if e.is_cancelled() => continue,
                Err(e) => {
                    eprintln!("Sync : tâche interrompue ({})", e.id());
                    continue;
                }
            };
            handles.remove(&fence);
            if format
                && let Event::End {
                    answer: Some(text), ..
                } = &mut result
                && let Some(view) = j.state.widgets.materialize(text)
            {
                *text = view;
            }
            if j.state.owns(result.id(), fence) {
                j.save(fence, &result)?;
            }
        }
        if let Err(e) = j.refresh().await {
            if jobs.is_empty() {
                return Err(e);
            }
            sleep(POLL).await;
            continue;
        }
        handles.retain(|f, (id, job)| {
            if !j.state.owns(id, *f) {
                job.abort();
                return false;
            }
            !job.is_finished()
        });
        pulse.mark(&j);
        if j.flush().await? {
            continue;
        }
        if let Some((id, c)) = j.state.active.iter().find(|(_, c)| {
            c.seen.elapsed()
                > if handles.contains_key(&c.fence) {
                    RENEW
                } else {
                    STALE
                }
        }) {
            let fence = c.fence;
            let id = id.clone();
            let event = if handles.contains_key(&fence) {
                Event::Renew { id, fence }
            } else {
                Event::End {
                    id,
                    fence,
                    answer: None,
                    metrics: None,
                    timeout: None,
                }
            };
            j.append(&event).await?;
            continue;
        }
        if shutdown.is_finished() {
            if jobs.is_empty() {
                shutdown.await??;
                return Ok(());
            }
            sleep(POLL).await;
            continue;
        }
        if host == Host::Mac {
            j.sync_phone().await?;
        }
        let Some(id) = j
            .state
            .pending
            .iter()
            .find(|id| j.state.can_start(id))
            .cloned()
        else {
            waiting = None;
            sleep(POLL).await;
            continue;
        };
        if host == Host::Vps {
            if !matches!(&waiting,Some((old,_)) if old==&id) {
                waiting = Some((id.clone(), Instant::now()));
            }
            if waiting.as_ref().is_some_and(|(_, at)| at.elapsed() < grace) {
                sleep(POLL).await;
                continue;
            }
        }
        let desktop = host == Host::Mac && super::desktop::root().is_some();
        if j.authorized(&id)
            && (if desktop {
                !super::desktop::ready()
            } else {
                !engine.available().await
            })
        {
            sleep(POLL).await;
            continue;
        }
        let messages = j.state.messages_for(&id, desktop)?;
        let fence = j.state.seq + 1;
        if j.append(&Event::Start {
            id: id.clone(),
            host,
        })
        .await?
        {
            j.refresh().await?;
            if !j.state.owns(&id, fence) {
                continue;
            }
            if !j.authorized(&id) {
                j.save(fence, &Event::Expired { id, fence })?;
            } else {
                let event = j
                    .state
                    .requests
                    .get(&id)
                    .context("requête absente")?
                    .clone();
                let job = jobs.spawn(run_claim(
                    event,
                    engine.clone(),
                    fence,
                    messages,
                    j.state.widgets.guide(),
                    pulse.clone(),
                ));
                handles.insert(fence, (id, job));
            }
        }
    }
}

#[tokio::test]
#[ignore = "modèle local uniquement"]
async fn real_widget() {
    use super::widgets::Book;
    use serde_json::json;
    let engine = Engine::new(Host::Mac).unwrap();
    let mut book = Book::default();
    let brief=json!({"brief":"Crée une carte OpenStreetMap pour situer plusieurs restaurants avec des points nommés, champ lieux."}).to_string();
    let (answer, _) = engine
        .answer(book.prompt("ui-atlas", &brief), None, true)
        .await
        .unwrap();
    book.start("ui-atlas", &brief);
    book.finish("ui-atlas", Some(&answer));
    book.change("publish", "ui-atlas", Some("ui-atlas"));
    assert_eq!(book.published.len(), 1, "{answer}");
    let (response,_)=engine.answer(vec![ChatMessage::system(book.guide()),ChatMessage::user("Montre-moi mes deux restaurants à Chiang Mai, A (18.789,98.97), B (18.797,98.98).")],None,false).await.unwrap();
    assert!(
        book.materialize(&response)
            .is_some_and(|s| s.contains("presentation")),
        "{response}"
    );
}

#[tokio::test]
#[ignore = "modèle local uniquement"]
async fn real_widget_patch() {
    use super::widgets::Book;
    use serde_json::json;
    let engine = Engine::new(Host::Mac).unwrap();
    let mut book = Book::default();
    book.start("ui-first", "{}");
    book.finish("ui-first", Some(r#"{"name":"Suivi","usage":"Suivi du budget","blocks":[{"kind":"metric","key":"prix","title":"Prix"}],"example":{"prix":42}}"#));
    book.change("publish", "ui-first", Some("ui-first"));
    let brief=json!({"brief":"Ajoute à la fin une jauge de progression du budget avec une valeur d’exemple de 60. Garde le prix et le nom.","base":"ui-first","patch":true}).to_string();
    book.start("ui-next", &brief);
    let (answer, _) = engine
        .answer(book.prompt("ui-next", &brief), None, true)
        .await
        .unwrap();
    book.finish("ui-next", Some(&answer));
    book.change("publish-next", "ui-next", Some("ui-next"));
    let spec = &book.published["ui-first"]["spec"];
    assert_eq!(spec["preview"]["blocks"][1]["kind"], "gauge", "{answer}");
    assert_eq!(spec["preview"]["blocks"][1]["data"], 60);
    assert_eq!(spec["preview"]["blocks"][0]["data"], 42);
    assert_eq!(spec["name"], "Suivi");
    book.change("ui-undo", "ui-next", Some("restore:ui-first"));
    assert_eq!(
        book.published["ui-first"]["spec"]["blocks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
