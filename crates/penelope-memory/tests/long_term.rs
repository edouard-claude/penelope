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
