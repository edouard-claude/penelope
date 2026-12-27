//! Seuls les fils ui-* sont visibles dans le compagnon. Aucun RPC arbitraire.
use super::{Event, Journal, result, valid};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Read;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Poll,
    Design {
        id: String,
        brief: String,
        base: Option<String>,
    },
    Restore {
        id: String,
        revision: String,
        target: String,
    },
    Publish {
        id: String,
        revision: String,
        remove: bool,
    },
    Ask {
        session: String,
        id: String,
        text: String,
        #[serde(default)]
        model: Option<String>,
    },
    Note {
        session: String,
        id: String,
        name: String,
        value: Option<String>,
    },
}
fn allowed(s: &str) -> bool {
    s.starts_with("ui-") && valid(s)
}
pub async fn exchange(j: &mut Journal) -> Result<Value> {
    let input = std::io::stdin().take(65537);
    let mut operation = None;
    match serde_json::from_reader(input)? {
        Action::Design { id, brief, base } => {
            ensure!(
                allowed(&id)
                    && !brief.trim().is_empty()
                    && brief.len() <= 4000
                    && base.as_deref().is_none_or(allowed),
                "demande de widget invalide"
            );
            j.submit(Event::Ask {
                session: super::widgets::STUDIO.into(),
                id,
                text: json!({"brief":brief,"base":base,"patch":base.is_some()}).to_string(),
                model: None,
            })
            .await?;
        }
        Action::Restore {
            id,
            revision,
            target,
        } => {
            ensure!(
                allowed(&id) && allowed(&revision) && allowed(&target),
                "révision invalide"
            );
            operation = Some(id.clone());
            j.submit(Event::Note {
                session: super::widgets::BOOK.into(),
                id,
                name: revision,
                value: Some(format!("restore:{target}")),
            })
            .await?;
        }
        Action::Publish {
            id,
            revision,
            remove,
        } => {
            ensure!(allowed(&id) && allowed(&revision), "révision invalide");
            operation = Some(id.clone());
            j.submit(Event::Note {
                session: super::widgets::BOOK.into(),
                id,
                name: revision.clone(),
                value: (!remove).then_some(revision),
            })
            .await?;
        }
        Action::Poll => {}
        Action::Ask {
            session,
            id,
            text,
            model,
        } => {
            ensure!(
                allowed(&session)
                    && session != super::widgets::STUDIO
                    && session != super::widgets::BOOK
                    && allowed(&id)
                    && !text.trim().is_empty()
                    && text.len() <= 32000,
                "tour invalide"
            );
            ensure!(model.as_deref().is_none_or(valid_model), "modèle invalide");
            j.submit(Event::Ask {
                session,
                id,
                text,
                model,
            })
            .await?;
        }
        Action::Note {
            session,
            id,
            name,
            value,
        } => {
            ensure!(
                allowed(&session)
                    && session != super::widgets::STUDIO
                    && session != super::widgets::BOOK
                    && allowed(&id)
                    && !name.trim().is_empty()
                    && name.len() <= 128
                    && value.as_ref().is_none_or(|s| s.len() <= 4096),
                "note invalide"
            );
            if session == "ui-fallback-v1" {
                ensure!(
                    allowed(&name) && value.as_deref().is_none_or(valid_model),
                    "secours invalide"
                );
            }
            j.submit(Event::Note {
                session,
                id,
                name,
                value,
            })
            .await?;
        }
    }
    j.refresh().await?;
    let mut turns = Vec::new();
    for id in j.state.order.iter().rev() {
        if let Some(Event::Ask {
            session,
            text,
            model,
            ..
        }) = j.state.requests.get(id)
            && allowed(session)
            && session != super::widgets::STUDIO
        {
            turns.push(json!({"id":id,"session":session,"question":text,"model":model,"result":super::reply::project(result(j,id))}));
            if turns.len() == 100 {
                break;
            }
        }
    }
    turns.reverse();
    let notes = j
        .state
        .notes
        .iter()
        .filter(|((s, _), _)| allowed(s) && s != super::widgets::BOOK)
        .map(|((s, k), v)| json!({"session":s,"name":k,"value":v}))
        .collect::<Vec<_>>();
    let presence = super::presence::probe(j).await;
    Ok(
        json!({"widgets":j.state.widgets.view(&j.state),"widget_error":operation.and_then(|op|j.state.widgets.errors.get(&op)),"presence":presence,"routing":1,"seq":j.state.seq,"turns":turns,"notes":notes}),
    )
}

fn valid_model(id: &str) -> bool {
    id.len() <= 160
        && id.split_once('/').is_some_and(|(provider, model)| {
            [provider, model].iter().all(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-:".contains(&c))
            })
        })
}

#[test]
fn model_is_an_identifier() {
    assert!(valid_model("anthropic/claude-sonnet-4.5"));
    for bad in ["", "x", "https://example.org/m", "a/b c", "a/b/c", "x/"] {
        assert!(!valid_model(bad));
    }
}
