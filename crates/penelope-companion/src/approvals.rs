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

/// Reçu d’affichage uniquement. Aucun argument ni droit n’est conservé.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Receipt {
    Approved,
    Denied,
    Closed,
}

impl crate::live::Link {
    pub fn receipt(&self, thread: &str, id: &str) -> Option<Receipt> {
        self.receipts.get(thread)?.get(id).copied()
    }

    pub fn observe_approval(&mut self, request: &Value, response: &Value) {
        let (Some(thread), Some(id)) = (request["thread"].as_str(), request["id"].as_str()) else {
            return;
        };
        if !valid(id) || thread.is_empty() || self.removed.contains(thread) {
            return;
        }
        let receipt = match request["name"].as_str() {
            Some("approval_decide") if request["confirmed"] == true => {
                match response["state"].as_str() {
                    Some("approved") => Receipt::Approved,
                    Some("denied") => Receipt::Denied,
                    _ => return,
                }
            }
            // Seule une lecture ciblée permet de clore une ancienne carte.
            // La boîte globale est paginée et son compteur peut être en retard.
            Some("approvals") if response.as_array().is_some_and(Vec::is_empty) => Receipt::Closed,
            _ => return,
        };
        let row = self
            .receipts
            .entry(thread.into())
            .or_default()
            .entry(id.into())
            .or_insert(receipt);
        if *row == Receipt::Closed {
            *row = receipt;
        }
    }
}

#[test]
fn receipt_survives_restart_and_journal_replay_without_confirming_another_request() {
    let id = "a_01234567890123456789012345";
    let next = "a_01234567890123456789012346";
    let mut link = crate::live::Link::default();
    let request = decision(&json!({"id":id,"actions":["once"]}), "ui-main", "once", "").unwrap();
    link.observe_approval(&request, &json!({"error":"timeout"}));
    link.observe_approval(&inbox("", ""), &json!([]));
    assert_eq!(link.receipt("ui-main", id), None);
    link.observe_approval(&request, &json!({"state":"approved"}));
    let mut restored = crate::Workspace::new();
    restored.link = serde_json::from_value(serde_json::to_value(link).unwrap()).unwrap();
    restored.receive(
        json!({"seq":7,"presence":{"state":"mac","pending":1},"turns":[
            {"id":"turn-1","session":"ui-main","question":"test","result":{"host":"mac","state":"answered","approval_id":id}}
        ]}),
        false,
    );
    restored
        .link
        .observe_approval(&inbox("ui-main", id), &json!([]));
    assert_eq!(
        restored.link.receipt("ui-main", id),
        Some(Receipt::Approved)
    );
    assert_eq!(restored.threads[0].posts[0].approval.as_deref(), Some(id));
    assert_eq!(restored.link.receipt("other", id), None);
    assert_eq!(restored.link.receipt("ui-main", next), None);
    restored
        .link
        .observe_approval(&inbox("ui-main", next), &json!([]));
    assert_eq!(
        restored.link.receipt("ui-main", next),
        Some(Receipt::Closed)
    );
}
