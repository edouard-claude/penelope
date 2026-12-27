//! Cartes natives. Les scripts n'ont jamais accès aux décisions.

use serde_json::{Value, json};

pub fn valid(id: &str) -> bool {
    id.strip_prefix("a_").is_some_and(|s| {
        s.len() == 26
            && s.bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
    })
}
pub fn hint<'a>(answer: &'a str, via: &str) -> Option<(&'a str, &'a str)> {
    if via != "Mac" {
        return None;
    }
    let (prefix, body) = answer.rsplit_once("⚠️  approbation requise : ")?;
    let (_, tail) = body.rsplit_once("\n→ penelope approve ")?;
    let (id, other) = tail.trim_end().split_once("   ou   penelope deny ")?;
    (id == other && valid(id)).then_some((prefix, id))
}

// Avant Face ID, ne montrer que le motif déjà présent dans le fil.
pub fn preview(answer: &str) -> String {
    let Some((_, body)) = answer.rsplit_once("⚠️  approbation requise : ") else {
        return String::new();
    };
    let Some((header, tail)) = body.split_once('\n') else {
        return String::new();
    };
    let what = header
        .split_once(" (risque ")
        .map(|v| v.0)
        .unwrap_or_default();
    let Ok(v) = serde_json::from_str::<Value>(tail.split("\n→").next().unwrap_or("")) else {
        return what.to_owned();
    };
    v["pourquoi"]
        .as_str()
        .unwrap_or(what)
        .chars()
        .take(240)
        .collect()
}

pub fn unavailable(route: Option<&str>) -> Option<&'static str> {
    match route {
        Some("mac") => None,
        Some("catchup") => Some("Synchronisation du Mac en cours. La demande reste en attente."),
        Some("vps") => Some("VPS actif · la décision nécessite le retour du Mac."),
        Some("offline") => Some("Mac hors ligne. La demande reste en attente."),
        _ => Some("Vérification de la connexion au Mac…"),
    }
}

#[test]
fn cli_is_only_a_hint() {
    let id = "a_01234567890123456789012345";
    let line = format!(
        "⚠️  approbation requise : http_fetch (risque external)\n{{}}\n→ penelope approve {id}   ou   penelope deny {id}"
    );
    assert_eq!(hint(&line, "Mac"), Some(("", id)));
    assert!(hint(&line, "VPS").is_none());
    assert!(hint(&(line + "x"), "Mac").is_none());
}

#[test]
fn online_approvals_are_independent_from_administration() {
    assert!(unavailable(Some("mac")).is_none());
    for state in [Some("catchup"), Some("offline"), Some("vps"), None] {
        assert!(unavailable(state).is_some())
    }
}

pub fn inbox(thread: &str, id: &str) -> Value {
    json!({"name":"approvals","thread":thread,"id":id,"scope":"paired"})
}
pub fn decision(card: &Value, thread: &str, action: &str, reason: &str) -> Option<Value> {
    if !card["id"].as_str().is_some_and(valid)
        || !card["actions"].as_array()?.iter().any(|v| v == action)
        || card["thread"].as_str().is_some_and(|bound| bound != thread)
    {
        return None;
    }
    Some(
        json!({"name":"approval_decide","id":card["id"],"thread":thread,"action":action,"reason":reason,"confirmed":true}),
    )
}
pub fn phone_method(packet: &Value) -> &'static str {
    if packet["name"] == "approval_decide" {
        "ui.decide"
    } else {
        "ui.approvals"
    }
}
#[test]
fn decisions_bind_to_proposed_action_and_thread() {
    let card = json!({"id":"a_01234567890123456789012345","thread":"t","actions":["once","deny"]});
    assert!(decision(&card, "t", "always", "").is_none());
    assert!(decision(&card, "other", "once", "").is_none());
    assert_eq!(
        phone_method(&decision(&card, "t", "once", "").unwrap()),
        "ui.decide"
    );
    assert_eq!(phone_method(&inbox("t", "")), "ui.approvals");
}
