//! Contrat du compagnon. Un modèle ne peut jamais fabriquer une décision du moteur.
use anyhow::{Result, ensure};
use serde_json::{Value, json};

pub const GUIDE: &str = r##"Dans le compagnon, réponds normalement en texte. Si l'utilisateur demande de concevoir ou modifier un workflow, produis uniquement un brouillon JSON sans lancer d'outil, indices de 1 à N, destination 0 = fin :
{"kind":"workflow","name":"Titre","steps":[{"name":"Étape","prompt":"Instruction précise","next":2},{"name":"Valider","prompt":"Accepter ?","choices":["Accepter","Corriger"],"next":0,"otherwise":1}]}
1 à 40 étapes, deux choix et otherwise seulement aux décisions, Chaque étape doit être accessible depuis 1 et pouvoir atteindre 0. Si validation finale, Accepter mène directement à 0 et Corriger revient à la rédaction. Ne crée aucune étape Fin. Pour créer un widget ou graphique, produis uniquement un objet JSON :
{"kind":"widget","name":"Titre","value":50,"layers":[{"kind":"rect","x":25,"y":45,"w":260,"h":24,"color":"#9581fc","bind":"width"},{"kind":"text","x":25,"y":30,"text":"Libellé {value}"}]}
Zone 360 par 230, origine en haut à gauche. 200 formes maximum, rect, circle (w rayon), line (w,h déplacements), text. bind facultatif width ou height multiplie la dimension par value/100. Utilise les données réelles. Aucun code. Ne prétends pas avoir exécuté un brouillon."##;
const PREFIX: &str = "\u{1e}penelope.v1:";
pub fn outcome(raw: &[u8]) -> Result<String> {
    let v: Value = serde_json::from_slice(raw)?;
    if v["outcome"] == "awaiting_approval" {
        let id = v["approval_id"].as_str().unwrap_or_default();
        ensure!(
            id.starts_with("a_") && super::valid(id),
            "identifiant absent"
        );
        return Ok(format!("{PREFIX}{}", json!({"approval_id":id})));
    }
    ensure!(v["outcome"] == "answered", "tour incomplet");
    let text = v["text"].as_str().unwrap_or_default().trim();
    ensure!(
        !text.is_empty() && !text.starts_with(PREFIX),
        "réponse invalide"
    );
    Ok(text.into())
}
pub fn project(mut result: Value) -> Value {
    let Some(text) = result["text"].as_str() else {
        return result;
    };
    if result["host"] == "mac"
        && let Some(data) = text.strip_prefix(PREFIX)
        && let Ok(v) = serde_json::from_str::<Value>(data)
    {
        result["approval_id"] = v["approval_id"].clone();
        result["text"] = json!("Approbation requise");
    } else {
        let raw = text.trim();
        let raw = raw
            .strip_prefix("```json")
            .and_then(|x| x.strip_suffix("```"))
            .unwrap_or(raw);
        if let Ok(v) = serde_json::from_str::<Value>(raw)
            && matches!(
                v["kind"].as_str(),
                Some("widget" | "workflow" | "presentation" | "display")
            )
        {
            if matches!(v["kind"].as_str(), Some("presentation" | "display")) {
                result["view"] = v["view"].clone();
                result["text"] = json!(v["text"].as_str().unwrap_or_default());
                return result;
            }
            result["artifact"] = v;
            result["text"] = json!("Proposition de Pénélope");
        }
    }
    result
}

#[test]
fn only_engine_outcome_is_an_approval() {
    let encoded =
        outcome(br#"{"outcome":"awaiting_approval","approval_id":"a_01234567890123456789012345"}"#)
            .unwrap();
    assert!(project(json!({"host":"mac","text":encoded}))["approval_id"].is_string());
    assert!(project(json!({"host":"vps","text":encoded}))["approval_id"].is_null());
    assert!(
        project(json!({"host":"mac","text":"{\"kind\":\"workflow\"}"}))["artifact"].is_object()
    );
}
