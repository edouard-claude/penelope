//! Du vault au bloc volatile après redémarrage et réduction du contexte.
#![forbid(unsafe_code)]
use penelope_app::services::Services;
use penelope_context::{CompactionParams, Tiers};
use penelope_kernel::{clock::TestClock, session::SessionKind};
use penelope_llm::types::ChatMessage;
use penelope_memory::{CurrentContext, Level, Recall, RecallParams, SearchFilter, edit};
use penelope_vault::vault_ops;
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

type Question = (String, String, String, Option<String>, Option<String>);
#[derive(Deserialize)]
struct Corpus {
    facts: Vec<Vec<String>>,
    questions: Vec<Question>,
}

async fn open(root: &Path) -> Services {
    Services::for_tests(root.to_owned(), Arc::new(TestClock::new(1790000000000)))
        .await
        .unwrap()
}

// Encodeur témoin figé, indépendant des réponses et des UID.
fn embed(text: &str) -> Vec<f32> {
    let lower = text.to_lowercase();
    [
        "train",
        "bicyclette",
        "bureau",
        "atlas",
        "cours",
        "portail",
        "facture",
        "montagne",
    ]
    .map(|word| f32::from(lower.contains(word) || (word == "bicyclette" && lower.contains("vélo"))))
    .to_vec()
}

async fn populate(root: &Path, corpus: &Corpus) -> BTreeMap<String, String> {
    let s = open(root).await;
    let vault = root.join("notes");
    fs::create_dir_all(&vault).unwrap();
    let mut labels = BTreeMap::new();
    for fact in &corpus.facts {
        let sid = s
            .sessions
            .create(SessionKind::Chat, None)
            .await
            .unwrap()
            .id
            .to_string();
        let uid = vault_ops::remember(&s, &vault, Level::Cure, &fact[2], &sid)
            .await
            .unwrap();
        for change in &fact[3..] {
            let file = vault.join("notes.md");
            let old = fs::read_to_string(&file).unwrap();
            fs::write(file, edit::replace_entry_text(&old, &uid, change).unwrap()).unwrap();
            vault_ops::reindex(&s, &vault).await.unwrap();
            assert_eq!(s.memory.get(&uid).await.unwrap().unwrap().text, *change);
        }
        if fact[0] == "H" {
            assert!(vault_ops::forget(&s, &vault, &uid).await.unwrap());
        }
        labels.insert(uid, fact[0].clone());
    }
    // Le journal contient un homonyme volontairement hors du rappel automatique.
    let uid = vault_ops::remember(
        &s,
        &vault,
        Level::Episodic,
        "Atlas Lyon responsable = Intrus",
        "journal",
    )
    .await
    .unwrap();
    labels.insert(uid, "journal".into());
    labels
}

#[tokio::test]
async fn after_restart() {
    let corpus: Corpus =
        serde_json::from_str(include_str!("../bench/answers/memory.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let labels = populate(dir.path(), &corpus).await;
    let s = open(dir.path()).await;
    vault_ops::reindex(&s, &dir.path().join("notes"))
        .await
        .unwrap();
    for (uid, label) in &labels {
        let entry = s.memory.get(uid).await.unwrap();
        if label == "H" {
            assert!(
                !s.memory
                    .live()
                    .await
                    .unwrap()
                    .iter()
                    .any(|(id, _)| id == uid)
            );
            continue;
        }
        let text = entry.unwrap().text;
        s.memory
            .put_embedding(uid, "fixture", &embed(&text))
            .await
            .unwrap();
    }
    let p = CompactionParams::from_config(&s.config.config(), 8192, "mock:model");
    for (split, family, q, source, answer) in &corpus.questions {
        for mode in ["lexical", "hybrid", "off"] {
            let sid = s
                .sessions
                .create(SessionKind::Chat, None)
                .await
                .unwrap()
                .id
                .to_string();
            for text in ["bruit ".repeat(1500), q.clone()] {
                s.context
                    .history
                    .append(&sid, &ChatMessage::user(text), 64, 1, false, None)
                    .await
                    .unwrap();
            }
            let mut evidence = BTreeMap::new();
            let mut top = vec![];
            let mut tiers = Tiers::default();
            if mode != "off" {
                let vector = (mode == "hybrid").then(|| embed(q));
                let filter = SearchFilter {
                    limit: 5,
                    automatic: true,
                    ..Default::default()
                };
                let ranked = s
                    .memory
                    .search(q, vector.clone(), &filter, &[])
                    .await
                    .unwrap();
                for hit in ranked {
                    top.push(&labels[&hit.entry.uid]);
                }
                let recalled = Recall::new(&s.memory, RecallParams::default())
                    .path1(q, &CurrentContext::default(), vector, &[])
                    .await;
                assert_eq!(recalled.degraded, mode == "lexical");
                tiers.volatile = recalled.render();
                for hit in recalled.triggered {
                    evidence.insert(&labels[&hit.entry.uid], hit.entry.text);
                }
            }
            for label in top.iter().chain(evidence.keys()) {
                assert!(!matches!(label.as_str(), "journal" | "H"));
            }
            let msgs = s
                .context
                .build_request(&sid, &tiers, &p, "mock:model", false)
                .await
                .unwrap()
                .messages;
            let (short, _) = s.context.emergency(msgs, 512, "mock:model").unwrap();
            let prompt = short
                .iter()
                .map(ChatMessage::text)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(!prompt.contains("bruit") && prompt.contains(q));
            assert!(!prompt.contains("Intrus") && !prompt.contains("bois"));
            for fact in evidence.values() {
                assert!(prompt.contains(fact), "{prompt}");
            }
            if family == "paraphrase" && mode == "hybrid" {
                assert!(top.iter().any(|id| id.as_str() == "B"));
            }
            if family == "correction" && mode != "off" {
                assert!(
                    prompt.contains("trois")
                        && !prompt.contains("six")
                        && !prompt.contains("quatre")
                );
            }
            println!(
                "ROW {}",
                json!({"split":split,"family":family,"question":q,"source":source,"answer":answer,"mode":mode,"top":top,"evidence":evidence})
            );
        }
    }
}
