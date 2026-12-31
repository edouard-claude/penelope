//! Contrat des requêtes de réglages vers l’hôte appairé.
use super::{Reply, Value, json};
use crate::device::Method;

pub const UNKNOWN: &str = "Réponse manquante. Actualise avant de réessayer.";
pub fn request(method: &str, params: Value) -> Value {
    let timeout = if params["name"] == "mien" {
        780_000
    } else {
        // Installation du canal, biométrie, puis réponse. Le défi signé du Mac
        // garde sa propre durée de validité et ne peut jamais être rejoué.
        match Method::parse(method) {
            Some(Method::Read | Method::Approvals) => 37_000,
            Some(Method::Decide | Method::Inference) => 48_000,
            _ => 25_000,
        }
    };
    let request = json!({"id":uuid::Uuid::new_v4().to_string(),"method":method,"params":params});
    json!({"request":request,"timeout":timeout})
}
pub fn decode(method: &str, mut out: Value) -> Reply {
    if out.get("result").is_some() {
        return Ok(out["result"].take());
    }
    let method = Method::parse(method);
    Err(match out["error"].as_str() {
        Some("denied")
            if matches!(
                method,
                Some(Method::Approvals | Method::Decide | Method::Inference)
            ) =>
        {
            "Sur le Mac, ouvre Pénélope → Accès iPhone et coche « Approbations avec Face ID ». Puis réessaie ici."
        }
        Some("stale") => "Demande déjà traitée, retirée ou expirée. Actualise la carte.",
        Some("link") => {
            "Sur le Mac, ouvre Pénélope → Accès iPhone et vérifie que la liaison est active."
        }
        Some("timeout") if method == Some(Method::Approvals) => {
            "Consultation interrompue. Touche « Consulter avec Face ID » pour réessayer."
        }
        Some("timeout") if matches!(method, Some(Method::Decide | Method::Inference)) => {
            "Décision non confirmée. Aucun renvoi automatique."
        }
        Some("timeout") if method == Some(Method::Read) => {
            "La consultation a pris trop de temps. Relance la commande."
        }
        Some("catchup") => "Le Mac termine la synchronisation. Réessaie dans un instant.",
        Some("checking") => "Connexion au Mac en cours de vérification. Réessaie dans un instant.",
        Some("denied") if matches!(method, Some(Method::AddUrl | Method::Lookup)) => {
            "Sur le Mac, dans Pénélope → Accès iPhone, active « Ajouter des MCP depuis l’iPhone »."
        }
        Some("refused") if matches!(method, Some(Method::AddUrl | Method::Lookup)) => {
            "Vérifie l’URL HTTPS sans paramètres, le nom du serveur et l’accès du Mac."
        }
        Some("denied") if method == Some(Method::Deposit) => {
            "Sur le Mac, dans Pénélope → Accès iPhone, active « Autoriser le dépôt de fichiers »."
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
            "Sur le Mac, dans Pénélope → Accès iPhone, active « Autoriser les consultations » pour cet iPhone."
        }
        Some("denied") => {
            "Sur le Mac, ouvre Pénélope → Accès iPhone et vérifie les réglages temporaires."
        }
        Some("busy") => "Une autre demande est en cours. Attends sa réponse avant de réessayer.",
        Some("auth") => "Authentification requise sur l’iPhone.",
        Some("voice") => "Termine la conversation vocale avant de piloter le Mac.",
        Some("offline") => "Connexion au Mac indisponible. Vérifie le réseau et réessaie.",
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

#[test]
fn read_errors_distinguish_connection_from_permission() {
    let message = |error: &str| decode("ui.read", json!({"error":error})).unwrap_err();
    assert!(message("link").contains("Accès iPhone"));
    assert!(message("denied").contains("consultations"));
    assert!(message("catchup").contains("synchronisation"));
    assert_ne!(message("offline"), message("link"));
    assert_ne!(message("timeout"), message("denied"));
}

#[test]
fn approval_wait_accounts_for_connection_and_challenge() {
    let timeout = |method| request(method, json!({}))["timeout"].as_u64().unwrap();
    assert_eq!(timeout("ui.approvals"), timeout("ui.read"));
    assert!(timeout("ui.decide") > 20_000 + 20_000);
    for method in ["ui.approvals", "ui.decide"] {
        let message = |e: &str| decode(method, json!({"error":e})).unwrap_err();
        assert!(message("denied").contains("Approbations avec Face ID"));
        assert_ne!(message("denied"), message("link"));
        assert_ne!(message("timeout"), UNKNOWN);
    }
}
