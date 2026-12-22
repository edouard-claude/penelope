//! Scénarios de qualification hors réseau, rejouables sans modèle.
use penelope_memory::recall::outcome_of;

#[test]
fn a_new_topic_does_not_confirm_a_tool_preference() {
    let entry = "Utilise Orion quotidiennement";
    for reply in [
        "OK. Combien coûte un GPU ?",
        "Merci",
        "Et pour la mémoire ?",
        "Je teste Orion",
        "Oui, mais pas Orion",
    ] {
        assert_eq!(outcome_of(entry, reply), None, "{reply}");
    }
    assert_eq!(outcome_of(entry, "Je confirme pour Orion"), Some(true));
    assert_eq!(
        outcome_of(entry, "Non, Orion était juste un essai"),
        Some(false)
    );
}

#[test]
fn testing_a_product_is_not_adoption() {
    use penelope_memory::{
        Candidate, CandidateType, Gate, Origin, PromotionGates, candidates::group,
        consolidation::gate,
    };
    let c = Candidate::new(
        CandidateType::Preference,
        "Orion est mon outil principal",
        Origin::Owner,
        "chat",
        "2026-01-01T00:00:00Z",
    )
    .said_by_owner("Je teste Orion cette semaine");
    assert!(matches!(
        gate(&group(vec![c], 0.9)[0], &PromotionGates::default()),
        Gate::Reject(_)
    ));
    assert_eq!(
        outcome_of("Orion quotidien", "Je confirme pour Saturne"),
        None
    );
}
