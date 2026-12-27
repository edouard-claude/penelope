//! Contrat des requêtes de réglages vers l’hôte appairé.
use super::{Reply, Value, json};

pub const UNKNOWN: &str = "Réponse manquante. Actualise avant de réessayer.";
pub fn request(method: &str, params: Value) -> Value {
    let timeout = if params["name"] == "mien" {
        780_000
    } else {
        25_000
    };
    let request = json!({"id":uuid::Uuid::new_v4().to_string(),"method":method,"params":params});
    json!({"request":request,"timeout":timeout})
}
pub fn decode(method: &str, mut out: Value) -> Reply {
    if out.get("result").is_some() {
        return Ok(out["result"].take());
    }
    use crate::device::Method;
    let method = Method::parse(method);
    Err(match out["error"].as_str() {
        Some("denied") if matches!(method, Some(Method::Approvals | Method::Decide)) => {
            "Mac connecté. Dans Pénélope Voix, active « Autoriser les décisions de l’iPhone »."
        }
        Some("stale") => "Demande déjà traitée, retirée ou expirée. Actualise la carte.",
        Some("offline") if matches!(method, Some(Method::Approvals | Method::Decide)) => {
            "Liaison avec Pénélope Voix impossible. Vérifie l’accès iPhone sur le Mac."
        }
        Some("denied") if matches!(method, Some(Method::AddUrl | Method::Lookup)) => {
            "Dans Pénélope Voix sur le Mac, active « Ajouter des MCP depuis l’iPhone »."
        }
        Some("refused") if matches!(method, Some(Method::AddUrl | Method::Lookup)) => {
            "Vérifie l’URL HTTPS sans paramètres, le nom du serveur et l’accès du Mac."
        }
        Some("denied") if method == Some(Method::Deposit) => {
            "Dans Voix sur le Mac, active « Autoriser le dépôt de fichiers »."
        }
        Some("deposit") => "Le Mac a refusé le fichier. Vérifie le format et la taille.",
        Some("pair") => "Associe d’abord ton iPhone dans Chat → Voix.",
        Some("noSession") if method == Some(Method::Deposit) => {
            "Envoie un premier message dans ce fil quand le Mac est actif, puis joins le fichier."
        }
        Some("noSession") => {
            "Aucun échange sur le Mac pour ce fil. Envoie un message quand le Mac est actif."
        }
        Some("denied") if method == Some(Method::Read) => {
            "Dans Voix sur le Mac, active « Autoriser les consultations » pour cet iPhone."
        }
        Some("denied") => "Sur le Mac, autorise les réglages de cet iPhone dans Pénélope · Voix.",
        Some("busy") => "Une autre demande est en cours. Attends sa réponse avant de réessayer.",
        Some("auth") => "Authentification requise sur l’iPhone.",
        Some("voice") => "Termine la conversation vocale avant de piloter le Mac.",
        Some("offline") => "Mac indisponible. Vérifie que l’accès iPhone est actif.",
        Some("owner") => penelope_commands::MISSING_OWNER,
        Some("refused") => "Action refusée par le Mac. Vérifie les paramètres.",
        _ => UNKNOWN,
    })
}

#[test]
fn unknown_response_is_not_an_ack() {
    assert_eq!(decode("ui.command", Value::Null), Err(UNKNOWN));
    assert_eq!(
        decode("ui.command", json!({"result":null})),
        Ok(Value::Null)
    );
    let v = request("ui.command", json!({"name":"mien"}));
    assert_eq!(v["timeout"], 780_000);
    assert!(v["request"].get("timeout").is_none());
}
