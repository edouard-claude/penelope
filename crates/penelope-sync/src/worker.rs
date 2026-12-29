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
                        (url, "test".into())
                    }
                    Err(_) => (
                        "https://openrouter.ai/api/v1".to_owned(),
                        required("OPENROUTER_API_KEY")?,
                    ),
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
    j: &mut Journal,
    engine: &Engine,
    id: String,
    fence: u64,
    messages: Vec<ChatMessage>,
    pulse: &super::presence::Pulse,
) -> Result<()> {
    let event = j
        .state
        .requests
        .get(&id)
        .context("requête absente")?
        .clone();
    let design = super::widgets::is_design(&event);
    let catalog = j.state.widgets.guide();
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
    tokio::pin!(call);
    let mut tick = tokio::time::interval(RENEW);
    tick.tick().await;
    let mut timeout = None;
    let answer = loop {
        tokio::select! {
            result=&mut call=>break match result{
                Ok(Ok(text))=>Some(text),
                Err(_)=>{
                    if streaming {
                        timeout = Some(ChatTimeout::Limit);
                    }
                    eprintln!("Sync : plafond de {} s atteint au tour {fence}", limit.as_secs());
                    None
                },
                Ok(Err(e))=>if let Some((reason, line)) = stopped(fence, &e) {
                    timeout = Some(reason);
                    eprintln!("{line}");
                    None
                } else {let category=if e.downcast_ref::<std::io::Error>().is_some(){"E/S"}else if engine.local.is_some()&&!design{"RPC Mac"}else{"modèle"}; eprintln!("Sync : échec {category} au tour {fence}"); None}
            },
            _=tick.tick()=>{
                // Une perte du lien n'autorise pas de seconde inférence. La
                // réponse est conservée localement tant que la prise reste valide.
                if j.refresh().await.is_ok() {
                    pulse.mark(j);
                    if !j.state.owns(&id,fence){return Ok(())}
                    if matches!(j.append(&Event::Renew{id:id.clone(),fence}).await,Ok(true)) && j.refresh().await.is_ok(){
                        pulse.mark(j);
                    }
                }
            }
        }
    };
    let answer = answer.map(|(text, m)| {
        let output =
            if !design && matches!(&event,Event::Ask{session,..} if session.starts_with("ui-")) {
                j.state.widgets.materialize(&text).unwrap_or(text)
            } else {
                text
            };
        (output, m)
    });
    j.save(fence, &closing(id, fence, answer, timeout))?;
    Ok(())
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
    let engine = Engine::new(host)?;
    let mut j = Journal::open(false).await?;
    // À la demande d’arrêt, finir la prise et publier son résultat avant de quitter.
    ensure!(
        j.local() == (host == Host::Mac),
        "identité incompatible avec le rôle"
    );
    let shutdown = tokio::spawn(shutdown());
    let pulse = super::presence::Pulse::start(&j, host, engine.probe.clone()).await?;
    let mut waiting = None;
    let grace = Duration::from_millis(
        env::var("PENELOPE_GRACE_MS")
            .unwrap_or_else(|_| "3000".into())
            .parse::<u64>()?
            .clamp(500, 60000),
    );
    eprintln!("Synchronisation {host:?} prête, séquence {}", j.state.seq);
    loop {
        j.refresh().await?;
        pulse.mark(&j);
        if j.flush().await? {
            continue;
        }
        if shutdown.is_finished() {
            shutdown.await??;
            return Ok(());
        }
        if host == Host::Mac {
            j.sync_phone().await?;
        }
        let Some(id) = j.state.pending.front().cloned() else {
            waiting = None;
            sleep(POLL).await;
            continue;
        };
        if let Some(active) = &j.state.active {
            if active.seen.elapsed() > STALE {
                j.append(&Event::End {
                    id,
                    fence: active.fence,
                    answer: None,
                    metrics: None,
                    timeout: None,
                })
                .await?;
            } else {
                sleep(POLL).await;
            }
            continue;
        }
        // Même avec un secours imposé, le Mac garde tout le délai de priorité.
        if host == Host::Vps {
            if !matches!(&waiting,Some((old,_)) if old==&id) {
                waiting = Some((id.clone(), Instant::now()));
            }
            if waiting.as_ref().is_some_and(|(_, at)| at.elapsed() < grace) {
                sleep(POLL).await;
                continue;
            }
        }
        if j.authorized(&id)
            && (!engine.available().await || (host == Host::Mac && !super::desktop::ready()))
        {
            sleep(POLL).await;
            continue;
        }
        let messages = j
            .state
            .messages_for(&id, host == Host::Mac && super::desktop::root().is_some())?;
        let fence = j.state.seq + 1;
        if j.append(&Event::Start {
            id: id.clone(),
            host,
        })
        .await?
        {
            j.refresh().await?;
            if j.state.owns(&id, fence) {
                pulse.mark(&j);
                if !j.authorized(&id) {
                    eprintln!("Sync : demande expirée ou appareil révoqué, séquence {fence}");
                    j.save(fence, &Event::Expired { id, fence })?;
                } else {
                    run_claim(&mut j, &engine, id, fence, messages, &pulse).await?;
                }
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
