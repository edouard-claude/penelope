//! Seuls les fils ui-* sont visibles dans le compagnon. Aucun RPC arbitraire.
use super::{Event, Journal, result, valid};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Read;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Poll {
        since: Option<u64>,
    },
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
pub(super) fn request(raw: &[u8]) -> Result<Event> {
    ensure!(raw.len() <= 65536, "demande trop grande");
    match serde_json::from_slice(raw)? {
        Action::Design { id, brief, base } => {
            ensure!(
                allowed(&id)
                    && !brief.trim().is_empty()
                    && brief.len() <= 4000
                    && base.as_deref().is_none_or(allowed),
                "demande de widget invalide"
            );
            Ok(Event::Ask {
                session: super::widgets::STUDIO.into(),
                id,
                text: json!({"brief":brief,"base":base,"patch":base.is_some()}).to_string(),
                model: None,
            })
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
            Ok(Event::Note {
                session: super::widgets::BOOK.into(),
                id,
                name: revision,
                value: Some(format!("restore:{target}")),
            })
        }
        Action::Publish {
            id,
            revision,
            remove,
        } => {
            ensure!(allowed(&id) && allowed(&revision), "révision invalide");
            Ok(Event::Note {
                session: super::widgets::BOOK.into(),
                id,
                name: revision.clone(),
                value: (!remove).then_some(revision),
            })
        }
        Action::Poll { .. } => anyhow::bail!("lecture imbriquée"),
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
                    && session != "ui-runtime-v1"
                    && allowed(&id)
                    && !text.trim().is_empty()
                    && text.len() <= 32000,
                "tour invalide"
            );
            ensure!(model.as_deref().is_none_or(valid_model), "modèle invalide");
            Ok(Event::Ask {
                session,
                id,
                text,
                model,
            })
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
                    && session != "ui-runtime-v1"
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
            Ok(Event::Note {
                session,
                id,
                name,
                value,
            })
        }
    }
}

pub async fn exchange(j: &mut Journal) -> Result<Value> {
    let mut raw = vec![];
    std::io::stdin().take(98305).read_to_end(&mut raw)?;
    ensure!(raw.len() <= 98304, "requête trop grande");
    let mut operation = None;
    let mut since = None;
    if let Ok(Action::Poll { since: cursor }) = serde_json::from_slice(&raw) {
        since = cursor.filter(|&n| n > 0 && n <= j.state.seq);
    } else {
        let (event, proof) = if let Ok(proof) = serde_json::from_slice::<super::auth::Phone>(&raw) {
            let event = proof.verify(j.state.phone.as_deref())?;
            ensure!(super::auth::fresh(proof.at), "demande expirée");
            (event, Some(proof))
        } else {
            ensure!(j.local(), "signature requise");
            (request(&raw)?, None)
        };
        operation = Some(event.id().to_string());
        j.submit_as(event, proof.as_ref()).await?;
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
            && since.is_none_or(|n| j.state.changed.get(id).is_some_and(|seq| *seq > n))
            && session != super::widgets::STUDIO
            && session != "ui-runtime-v1"
        {
            turns.push(json!({"id":id,"session":session,"question":text,"model":model,"result":super::reply::project(result(&j.state,id))}));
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
        .filter(|((s, name), _)| {
            allowed(s) && s != super::widgets::BOOK && (s != "ui-runtime-v1" || name == "snapshot")
        })
        .map(|((s, k), v)| json!({"session":s,"name":k,"value":v}))
        .collect::<Vec<_>>();
    // Un delta vide ne signifie pas que la file a été vidée.
    let queue = j
        .state
        .pending
        .iter()
        .find_map(|id| match j.state.requests.get(id) {
            Some(Event::Ask { session, .. }) if allowed(session) => Some(
                if j.state.active.is_some() && j.state.pending.front() == Some(id) {
                    "started"
                } else {
                    "pending"
                },
            ),
            _ => None,
        });
    let presence = super::presence::probe(j).await;
    Ok(
        json!({"widgets":j.state.widgets.view(&j.state),"widget_error":operation.and_then(|op|j.state.widgets.errors.get(&op)),"presence":presence,"routing":1,"queue":queue,"seq":j.state.seq,"turns":turns,"notes":notes}),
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

#[test]
fn runtime_is_not_a_user_session() {
    for action in [
        json!({"op":"note","session":"ui-runtime-v1","id":"ui-test","name":"snapshot","value":"{}"}),
        json!({"op":"note","session":"ui-runtime-v1","id":"ui-test","name":"cmd-test","value":"{}"}),
        json!({"op":"ask","session":"ui-runtime-v1","id":"ui-test","text":"test"}),
    ] {
        assert!(request(&serde_json::to_vec(&action).unwrap()).is_err());
    }
}
