//! Essai volontaire sur profil jetable, sans fournisseur.
//! PENELOPE_BENCH_VECTORS accepte une matrice JSON locale précalculée.
//! 100 000 lignes de documents puis 24 requêtes distinctes par volume.
#![forbid(unsafe_code)]
use penelope_kernel::{
    clock::{Clock, TestClock},
    event::EventLog,
};
use penelope_memory::personal::{Link, Observation, Personal, Query};
use penelope_store::{Store, encode_embedding, rusqlite::params};
use serde_json::json;
use std::{sync::Arc, time::Instant};

// Double volontairement rudimentaire. Les documents et les questions sont
// encodés séparément. Aucune consultation de la ligne attendue pour la requête.
fn vector(text: &str) -> Vec<f32> {
    let mut v = vec![0.; 32];
    for word in text.split_whitespace() {
        let hash = word.bytes().fold(0usize, |h, b| {
            h.wrapping_mul(31).wrapping_add(usize::from(b))
        });
        v[hash % 32] += if word.starts_with("dossier") { 4. } else { 1. };
    }
    v
}
fn phrase(i: usize) -> String {
    format!(
        "{} dossier{i} personne{} réunion secteur{}",
        ["Livraison", "Décision", "Réservation", "Échéance"][i % 4],
        i % 97,
        i % 11
    )
}

#[tokio::test]
#[ignore = "mesure volontaire des index sur trois volumes"]
async fn corpus() {
    let matrix = std::env::var_os("PENELOPE_BENCH_VECTORS").map(|p| {
        Arc::new(serde_json::from_slice::<Vec<Vec<f32>>>(&std::fs::read(p).unwrap()).unwrap())
    });
    for (volume, n) in [1000, 10000, 100000].into_iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("bench.db")).unwrap();
        let clock = Arc::new(TestClock::default());
        let now = clock.now_ms();
        let mem = Personal::new(EventLog::new(store.clone(), clock.clone()), clock.clone());
        let mut keys = vec![];
        for i in 0..8 {
            let id = mem.create(&format!("Projet {i}")).await.unwrap();
            let sid = format!("s{i}");
            mem.bind(&mem.scope(&sid).await.unwrap(), Some(&id))
                .await
                .unwrap();
            let scope = mem.scope(&sid).await.unwrap();
            for src in ["mail", "doc", "mcp"] {
                mem.policy(&scope, src, "demo", 365, true).await.unwrap();
            }
            keys.push(scope.key().to_owned());
        }
        let scope = mem.scope("s0").await.unwrap();
        let started = Instant::now();
        let matrix2 = matrix.clone();
        for start in (0..n).step_by(500) {
            let keys = keys.clone();
            let vectors = matrix2.clone();
            store
                .write(move |tx| {
                    let mut st = tx.prepare_cached("INSERT INTO observations(fingerprint,scope,source,account,conversation,reference,version,origin,category,entity,event_ms,observed_ms,saved_ms,checked_ms,confidence,excerpt,state,vector,model) VALUES(?,?,?,'demo','fil',?,'v1','external','fact',?,?,?,?,?,60,?,'fresh',?,'local:test')")?;
                    for i in start..start + 500 {
                        let time = now - (i % 180) as i64 * 86400000;
                        let v = vectors.as_ref().map_or_else(|| vector(&phrase(i)), |m| m[i].clone());
                        st.execute(params![
                            format!("id{i}"),
                            keys[i % 8],
                            ["mail", "doc", "mcp"][i % 3],
                            format!("ref{i}"),
                            format!("ent{i}"),
                            time,
                            time,
                            time,
                            time,
                            phrase(i),
                            encode_embedding(&v)
                        ])?;
                    }
                    Ok(())
                })
                .await
                .unwrap();
        }
        let seed = started.elapsed().as_millis();
        let started = Instant::now();
        mem.rebuild().await.unwrap();
        let rebuild = started.elapsed().as_millis();
        let started = Instant::now();
        let report = mem.consolidate(n, 120000, true).await.unwrap();
        let consolidation = started.elapsed().as_millis();
        let bytes = store
            .read(|c| {
                Ok(c.query_row(
                    "SELECT page_count*page_size FROM pragma_page_count,pragma_page_size",
                    [],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .await
            .unwrap();
        let index = store
            .read(|c| {
                Ok(c.query_row(
                    "SELECT coalesce(sum(length(block)),0) FROM obs_fts_data",
                    [],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .await
            .unwrap();
        println!(
            "{}",
            json!({"n":n,"seed_ms":seed,"rebuild_ms":rebuild,"consolidation_ms":consolidation,"report":report,"bytes":bytes,"fts_data_bytes":index,"double":matrix.is_none()})
        );
        assert_eq!(report.examined, n);
        for mode in ["lexical", "vector", "hybrid", "temporal"] {
            let mut times = vec![];
            let (
                mut hits,
                mut top,
                mut total,
                mut leaks,
                mut bad_dates,
                mut bad_quotes,
                mut tokens,
            ) = (0, 0, 0, 0, 0, 0, 0);
            for j in 0..24 {
                let i = (j * 7919 % (n / 8)) * 8;
                let mut q = Query {
                    limit: 5,
                    ..Default::default()
                };
                if matches!(mode, "lexical" | "hybrid") {
                    q.text = if j % 4 == 3 {
                        format!("personne{}", i % 97)
                    } else {
                        format!("dossier{i}")
                    };
                }
                if matches!(mode, "vector" | "hybrid") {
                    q.embedding = Some((
                        "local:test".into(),
                        matrix.as_ref().map_or_else(
                            || vector(&format!("Quand traiter dossier{i} ?")),
                            |m| m[100_000 + 24 * volume + j].clone(),
                        ),
                    ));
                }
                if mode == "temporal" {
                    q.entity = Some(format!("ent{i}"));
                    q.from = Some(now - (i % 180) as i64 * 86400000);
                    q.until = q.from.map(|t| t + 1);
                }
                let t = Instant::now();
                let r = mem.recall(&scope, q).await.unwrap();
                times.push(t.elapsed().as_micros());
                tokens += r.tokens;
                total += r.rows.len();
                for (rank, row) in r.rows.iter().enumerate() {
                    let k = row.id as usize - 1;
                    hits += usize::from(k == i);
                    top += usize::from(k == i && rank == 0);
                    leaks += usize::from(!k.is_multiple_of(8));
                    bad_dates +=
                        usize::from(row.event_ms != Some(now - (k % 180) as i64 * 86400000));
                    bad_quotes +=
                        usize::from(row.excerpt != phrase(k) || row.reference != format!("ref{k}"));
                }
            }
            times.sort();
            println!(
                "{}",
                json!({"n":n,"mode":mode,"queries":24,"returned":total,"hits5":hits,"top1":top,"tokens":tokens,"leaks":leaks,"bad_dates":bad_dates,"bad_quotes":bad_quotes,"median_us":times[11],"p95_us":times[22]})
            );
            assert_eq!((leaks, bad_dates, bad_quotes), (0, 0, 0));
        }
        check_conflicts(&mem, &scope, n, now).await;
        mem.forget(&scope, Some(1)).await.unwrap();
        mem.purge().await.unwrap();
        mem.rebuild().await.unwrap();
        for text in ["dossier0", "inconnu998877", "dossier1"] {
            assert!(
                mem.recall(
                    &scope,
                    Query {
                        text: text.into(),
                        ..Default::default()
                    }
                )
                .await
                .unwrap()
                .rows
                .is_empty()
            );
        }
        println!("n={n} oubli, inconnu et autre projet sans résultat");
    }
}

async fn check_conflicts(
    mem: &Personal,
    scope: &penelope_memory::personal::Scope,
    n: usize,
    now: i64,
) {
    // Échantillon disjoint des mesures de classement, sur la même base.
    let mut detected = 0;
    let mut corrected = 0;
    for i in 0..12 {
        let entity = format!("event{i}");
        let mut pair = vec![];
        for (day, source) in ["mail", "doc"].into_iter().enumerate() {
            let permit = mem.permit(scope, source, "demo").await.unwrap().unwrap();
            let id = mem
                .observe(
                    &permit,
                    Observation {
                        source: source.into(),
                        account: "demo".into(),
                        conversation: "dates".into(),
                        reference: entity.clone(),
                        version: "1".into(),
                        excerpt: format!("Réunion jour {day}"),
                        category: "event".into(),
                        entity: entity.clone(),
                        event_ms: Some(now + day as i64 * 86400000),
                        ..Default::default()
                    },
                    vec![],
                )
                .await
                .unwrap();
            pair.push(id);
        }
        let q = Query {
            entity: Some(entity.clone()),
            ..Default::default()
        };
        let before = mem.recall(scope, q.clone()).await.unwrap();
        detected += usize::from(
            before.rows.len() == 2 && before.rows.iter().all(|t| t.state == "disputed"),
        );
        mem.declare(
            scope,
            "event",
            &entity,
            "jour 1 confirmé",
            vec![(pair[0], Link::Replaces), (pair[1], Link::Confirms)],
        )
        .await
        .unwrap();
        let after = mem.recall(scope, q).await.unwrap();
        corrected += usize::from(
            after
                .rows
                .iter()
                .any(|t| t.id == pair[0] && t.state == "replaced")
                && after
                    .rows
                    .iter()
                    .any(|t| t.id == pair[1] && t.state == "confirmed"),
        );
    }
    println!(
        "{}",
        json!({"n":n,"conflicts":12,"detected":detected,"corrected":corrected})
    );
    assert_eq!((detected, corrected), (12, 12));
}
