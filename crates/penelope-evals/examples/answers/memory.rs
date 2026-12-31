use super::*;
use std::collections::{BTreeMap, BTreeSet};
fn grade(row: &Value, reply: &Value) -> [bool; 3] {
    let valid = reply
        .as_object()
        .is_some_and(|o| o.len() == 2 && o.contains_key("answer") && o.contains_key("source"));
    let cited = valid
        && row["source"]
            .as_str()
            .is_some_and(|s| row["evidence"].get(s).is_some())
        && row["source"] == reply["source"];
    let abstained = valid && reply["answer"].is_null() && reply["source"].is_null();
    [
        if row["source"].is_null() {
            abstained
        } else {
            cited && row["answer"] == reply["answer"]
        },
        cited,
        abstained,
    ]
}
fn extract(row: &Value) -> Result<Value> {
    let question = row["question"].as_str().context("question")?.to_lowercase();
    let words: BTreeSet<_> = question.split_whitespace().collect();
    let mut choices = vec![];
    for (label, text) in row["evidence"].as_object().context("evidence")? {
        let (key, value) = text
            .as_str()
            .context("text")?
            .split_once(" = ")
            .context("fact")?;
        let score = words
            .intersection(&key.to_lowercase().split_whitespace().collect())
            .count();
        choices.push((score, label, value));
    }
    choices.sort_unstable();
    Ok(match choices.pop() {
        Some((score, id, value)) if choices.last().is_none_or(|c| c.0 != score) => {
            json!({"source":id,"answer":value})
        }
        _ => json!({"source":null,"answer":null}),
    })
}
pub async fn run(local: bool, split: &str) -> Result<()> {
    let mut rows = vec![];
    let mut keys = BTreeSet::new();
    for line in std::io::stdin().lines() {
        if let Some(raw) = line?.strip_prefix("ROW ") {
            let row: Value = serde_json::from_str(raw)?;
            ensure!(keys.insert((row["question"].to_string(), row["mode"].to_string())));
            rows.push(row);
        }
    }
    ensure!(rows.len() == 30, "Corpus incomplet");
    for seed in 0..if local { 3 } else { 1 } {
        let mut totals = BTreeMap::new();
        for row in rows.iter().filter(|r| r["split"] == split) {
            let question = row["question"].as_str().context("question")?;
            let (reply, seconds, tokens) = if local {
                let prompt = format!(
                    "Read records. Extract answer and cite the record ID. Use null for both if missing or ambiguous.\nRecords: {{\"Z\":\"Ville = Paris\"}}\nQuestion: Ville\nJSON: {{\"answer\":\"Paris\",\"source\":\"Z\"}}\nRecords: {{}}\nQuestion: Age\nJSON: {{\"answer\":null,\"source\":null}}\nRecords: {}\nQuestion: {question}\nJSON: ",
                    row["evidence"]
                );
                generate(&prompt, seed, ["answer", "source"]).await?
            } else {
                (extract(row)?, 0., 0)
            };
            let [success, citation, abstained] = grade(row, &reply);
            let mode = row["mode"].as_str().context("mode")?;
            let source = &row["source"];
            let evidence = row["evidence"].as_object().context("evidence")?;
            let values = [
                f64::from(row["top"].as_array().context("top")?.contains(source)),
                f64::from(!source.is_null()),
                f64::from(source.as_str().is_some_and(|s| evidence.contains_key(s))),
                evidence.len() as f64,
                f64::from(citation),
                f64::from(source.is_null() && abstained),
                f64::from(success),
                1.,
                seconds,
                tokens as f64,
            ];
            for group in ["all", row["family"].as_str().context("family")?] {
                let entry = totals.entry((mode, group)).or_insert([0.; 10]);
                for (n, x) in entry.iter_mut().zip(values) {
                    *n += x
                }
            }
            if !success {
                println!("miss {seed} {mode} {question}")
            }
        }
        for ((mode, group), counts) in totals {
            println!(
                "{seed} {mode} {group} {}",
                counts.map(|v| v.to_string()).join(" ")
            )
        }
    }
    Ok(())
}
#[test]
fn grounding() {
    let mut row = json!({"answer":"Lyon","source":"a","evidence":{"a":"Ville = Lyon"}});
    let good = json!({"answer":"Lyon","source":"a"});
    assert!(grade(&row, &good)[0]);
    for bad in [
        json!({"answer":"Lyon","source":"b"}),
        json!({"answer":"Nice","source":"a"}),
        json!({}),
    ] {
        assert!(!grade(&row, &bad)[0]);
    }
    row["evidence"] = json!({});
    assert!(!grade(&row, &good)[0]);
    let none = json!({"answer":null,"source":null});
    assert!(!grade(&none, &json!({}))[0]);
    assert!(grade(&none, &none)[0]);
}
