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

use penelope_kernel::clock::TestClock;
use penelope_memory::{Level, MemoryIndex, Provenance, index::simple_entry};
fn fixture() -> (MemoryIndex, Provenance) {
    (
        MemoryIndex::new(
            penelope_store::Store::open_memory().unwrap(),
            std::sync::Arc::new(TestClock::default()),
        ),
        Provenance::owner("chat", "interactive", "2026-01-01T00:00:00Z"),
    )
}

#[tokio::test]
async fn correction_is_atomic_and_cannot_branch_from_retired_history() {
    let (db, mut p) = fixture();
    let old = simple_entry("a", "Orion quotidien", Level::Profil, "2026-01-01");
    db.upsert(&old, &p).await.unwrap();
    p.supersedes_uid = Some(old.uid.clone());
    assert!(db.supersede(&old, &p).await.is_err());
    assert_eq!(db.by_level(Level::Profil).await.unwrap().len(), 1);
    let new = simple_entry("b", "Saturne quotidien", Level::Profil, "2026-02-01");
    db.supersede(&new, &p).await.unwrap();
    let stale = simple_entry("c", "Pluton quotidien", Level::Profil, "2026-03-01");
    assert!(db.supersede(&stale, &p).await.is_err());
    assert!(db.get("a").await.unwrap().unwrap().retired_at.is_some());
    let live = db.by_level(Level::Profil).await.unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].uid, "b");
}

#[tokio::test]
async fn rebuilding_cannot_restore_an_explicitly_forgotten_uid() {
    let (db, p) = fixture();
    let one = simple_entry("one", "Orion", Level::Profil, "2026-01-01");
    let two = simple_entry("two", "Vega", Level::Profil, "2026-01-01");
    for e in [&one, &two] {
        db.upsert(e, &p).await.unwrap();
    }
    db.forget_uid("one").await.unwrap();
    db.clear_derived().await.unwrap();
    for e in [&one, &two] {
        db.upsert(e, &p).await.unwrap();
    }
    assert!(db.get("one").await.unwrap().is_none());
    assert!(db.get("two").await.unwrap().is_some());
    db.forget_session("chat").await.unwrap();
    db.upsert(&two, &p).await.unwrap();
    assert!(db.by_level(Level::Profil).await.unwrap().is_empty());
}

#[tokio::test]
async fn six_months_of_project_decisions() {
    use penelope_kernel::clock::Clock;
    use penelope_memory::SearchFilter;
    use std::time::Instant;

    let clock = TestClock::new(1_767_225_600_000);
    let db = MemoryIndex::new(
        penelope_store::Store::open_memory().unwrap(),
        std::sync::Arc::new(clock.clone()),
    );
    let mut elapsed = Vec::new();
    let mut hits = 0;
    let mut expected = 0;
    let mut forbidden = 0;
    let filter = SearchFilter {
        automatic: true,
        projet: Some("Atlas".into()),
        limit: 10,
        ..Default::default()
    };
    for month in 0..6 {
        let now = clock.now_rfc3339();
        let day = &now[..10];
        for i in 0..20 {
            let topic = format!("module{i}");
            let mut p = Provenance::owner(&format!("turn{month}"), "interactive", &now);
            let mut entry = simple_entry(
                &format!("{month}-{i}"),
                &format!("Décision {topic} fournisseur série {month}"),
                Level::Projet,
                day,
            );
            entry.projet = Some("Atlas".into());
            if month == 0 {
                for (id, project) in [
                    ("concurrent", "Vega"),
                    ("obsolete", "Atlas"),
                    ("forgotten", "Atlas"),
                ] {
                    let mut noise = entry.clone();
                    noise.uid = format!("{id}-{i}");
                    noise.projet = Some(project.into());
                    db.upsert(&noise, &p).await.unwrap();
                    match id {
                        "obsolete" => db.set_flags(&noise.uid, false, Some(day)).await.unwrap(),
                        "forgotten" => db.forget_uid(&noise.uid).await.unwrap(),
                        _ => {}
                    }
                }
                db.upsert(&entry, &p).await.unwrap();
            } else {
                p.supersedes_uid = Some(format!("{}-{i}", month - 1));
                db.supersede(&entry, &p).await.unwrap();
            }
        }
        clock.advance_days(30);
        for i in 0..25 {
            let start = Instant::now();
            let results = db
                .search(&format!("module{i}"), None, &filter, &[])
                .await
                .unwrap();
            elapsed.push(start.elapsed());
            let uid = format!("{month}-{i}");
            if i < 20 {
                expected += 1;
                hits += usize::from(results.first().is_some_and(|r| r.entry.uid == uid));
            }
            forbidden += results
                .iter()
                .filter(|r| i >= 20 || r.entry.uid != uid)
                .count();
        }
    }
    elapsed.sort();
    eprintln!(
        "{} recherches, top 1 {hits}/{expected}, intrus {forbidden}, p95 {:?}",
        elapsed.len(),
        elapsed[(elapsed.len() * 95).div_ceil(100) - 1]
    );
    assert!(hits * 100 >= expected * 95);
    assert_eq!(forbidden, 0);
}

#[tokio::test]
async fn ninety_days_later_only_the_documented_reason_survives() {
    use penelope_kernel::clock::Clock;
    use penelope_memory::{Candidate, CandidateStore, CandidateType, Origin};
    let clock = std::sync::Arc::new(TestClock::new(1_767_225_600_000));
    let store = penelope_store::Store::open_memory().unwrap();
    let db = MemoryIndex::new(store.clone(), clock.clone());
    let candidates = CandidateStore::new(store, clock.clone());
    let mut old = simple_entry("old", "Atlas utilise Orion", Level::Projet, "2026-01-01");
    old.projet = Some("Atlas".into());
    let quote = "On choisit Orion pour Atlas parce que le client exige le hors ligne.";
    let candidate = Candidate::new(
        CandidateType::Decision,
        &old.text,
        Origin::Owner,
        "interactive",
        &clock.now_rfc3339(),
    )
    .said_by_owner(quote)
    .in_session("first");
    let ids = vec![candidate.id.clone()];
    candidates.record(vec![candidate], 1).await.unwrap();
    let mut p = Provenance::new(
        Origin::Agent,
        "dream",
        "consolidation",
        &clock.now_rfc3339(),
    );
    db.consolidate_entry(&old, &p, &ids).await.unwrap();
    candidates.set_state(&ids, "promoted", None).await.unwrap();
    clock.advance_days(90);
    p.observed_at = clock.now_rfc3339();
    p.supersedes_uid = Some("old".into());
    let mut new = simple_entry("new", "Atlas utilise Vega", Level::Projet, "2026-04-01");
    new.projet = old.projet.clone();
    db.consolidate_entry(&new, &p, &[]).await.unwrap();
    let trace = db.timeline("new").await.unwrap();
    assert_eq!(trace["projet"], "Atlas");
    assert_eq!(trace["incomplet"], false);
    let steps = trace["chronologie"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0]["citations"][0]["citation"], quote);
    assert_eq!(steps[0]["indices_motifs"][0], 0);
    assert_eq!(steps[0]["retire_le"], p.observed_at);
    assert_eq!(steps[1]["texte"], new.text);
    assert!(steps[1]["indices_motifs"].is_null());
    assert!(db.timeline("old").await.unwrap().is_null());
    db.forget_session("first").await.unwrap();
    let trace = db.timeline("new").await.unwrap();
    assert_eq!(trace["incomplet"], true);
    assert_eq!(trace["chronologie"].as_array().unwrap().len(), 1);
    assert!(!trace.to_string().contains("Orion"));
    db.forget_uid("new").await.unwrap();
    assert!(db.timeline("new").await.unwrap().is_null());
}

#[tokio::test]
async fn a_different_project_or_untrusted_document_cannot_supply_history() {
    use penelope_memory::Origin;
    let (db, p) = fixture();
    let mut prior = simple_entry("prior", "Secret Atlas", Level::Projet, "2026-01-01");
    prior.projet = Some("Atlas".into());
    db.upsert(&prior, &p).await.unwrap();
    let mut now = simple_entry("current", "Vega", Level::Projet, "2026-02-01");
    now.projet = Some("Vega".into());
    db.supersede(&now, &p.clone().supersedes("prior"))
        .await
        .unwrap();
    let trace = db.timeline("current").await.unwrap();
    assert_eq!(trace["incomplet"], true);
    assert!(!trace.to_string().contains("Atlas"));
    let untrusted = simple_entry("doc", "Document", Level::Cure, "2026-02-01");
    db.upsert(
        &untrusted,
        &Provenance {
            origin: Origin::Untrusted,
            ..p
        },
    )
    .await
    .unwrap();
    assert!(db.timeline("doc").await.unwrap().is_null());
}
