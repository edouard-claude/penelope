//! Mesures sur disque, sans fournisseur. Les durées restent informatives.
#![forbid(unsafe_code)]

use penelope_app::services::Services;
use penelope_context::{CompactionParams, Tiers};
use penelope_kernel::{
    clock::TestClock,
    effects::{EffectKind, EffectSpec, Planned},
    session::SessionKind,
    turn::TurnKind,
};
use penelope_memory::{IndexedEntry, Level, Provenance, SearchFilter, vault::VaultEntry};
use serde_json::json;
use std::{
    path::Path,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::task::JoinSet;

fn percentiles(mut samples: Vec<u128>) -> [u128; 3] {
    samples.sort_unstable();
    [50, 95, 99].map(|p| samples[(p * samples.len()).div_ceil(100) - 1])
}

// Séparation complète des séries de médianes, à titre indicatif seulement.
fn degraded(base: &[u128], control: &[u128]) -> bool {
    control.iter().min().unwrap() > base.iter().max().unwrap()
}

async fn open(path: &Path) -> Services {
    Services::for_tests(path.to_owned(), Arc::new(TestClock::new(1790000000000)))
        .await
        .unwrap()
}

async fn seed(s: &Services, n: usize, k: usize) -> Vec<String> {
    let mut ids = Vec::new();
    for j in 0..k {
        let id = s
            .sessions
            .create(SessionKind::Chat, None)
            .await
            .unwrap()
            .id
            .to_string();
        for i in 0..n {
            let text = format!(
                "Atlas lot {} variante {j} {}",
                (513 + i * 37) % n,
                "échantillon ".repeat(32)
            );
            s.context
                .history
                .append(
                    &id,
                    &penelope_llm::types::ChatMessage::user(&text),
                    128,
                    i as i64,
                    false,
                    None,
                )
                .await
                .unwrap();
            if j == 0 {
                let entry = VaultEntry {
                    uid: format!("lot{i}"),
                    text,
                    annotations: Default::default(),
                    section: String::new(),
                    line: i,
                };
                s.memory
                    .upsert(
                        &IndexedEntry::from_vault(
                            &entry,
                            "memory.md",
                            Level::Cure,
                            "fait",
                            None,
                            "2026-06-01",
                        ),
                        &Provenance::owner(&id, "message", "2026-06-01T00:00:00Z"),
                    )
                    .await
                    .unwrap();
            }
        }
        ids.push(id);
    }
    ids
}

async fn cycle(s: Arc<Services>, id: String, i: usize, delay: Duration) -> [u128; 5] {
    let p = CompactionParams::from_config(&s.config.config(), 8192, "mock:model");
    let t = Instant::now();
    let ctx = s
        .context
        .build_request(&id, &Tiers::default(), &p, "mock:model", false)
        .await
        .unwrap();
    assert!(!ctx.messages.is_empty());
    let projection = t.elapsed();
    let t = Instant::now();
    let job = s
        .context
        .prepare_summary(&id, &p, 8192, "mock:model", true)
        .await
        .unwrap()
        .unwrap();
    assert!(!job.summarizer_messages().is_empty());
    let summary = t.elapsed();
    let t = Instant::now();
    assert!(
        !s.memory
            .search("Atlas", None, &SearchFilter::explicit(), &[])
            .await
            .unwrap()
            .is_empty()
    );
    let recall = t.elapsed();
    let t = Instant::now();
    s.turns
        .enqueue(&id, TurnKind::Message, json!({"text":"Atlas"}), None, 0)
        .await
        .unwrap()
        .unwrap();
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    let turn = s.turns.claim("bench").await.unwrap().unwrap();
    s.turns.complete(&turn).await.unwrap();
    let queue = t.elapsed();
    let t = Instant::now();
    let spec = EffectSpec::new(EffectKind::Tool, "bench", json!({"i":i}))
        .session(id)
        .step(i.to_string());
    let Planned::Fresh(effect) = s.effects.plan(spec).await.unwrap() else {
        panic!("collision")
    };
    s.effects
        .prepare(&effect)
        .dispatch()
        .await
        .unwrap()
        .complete(json!(true))
        .await
        .unwrap();
    [projection, summary, recall, queue, t.elapsed()].map(|v| v.as_micros())
}

fn resources(s: &Services) {
    let rss = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    assert!(rss.status.success());
    let mut wal = s.platform.dirs.db_path().into_os_string();
    wal.push("-wal");
    println!(
        "rss_kib={} tasks={} wal_bytes={}",
        String::from_utf8_lossy(&rss.stdout).trim(),
        tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks(),
        std::fs::metadata(wal).unwrap().len()
    );
}

async fn series(n: usize, k: usize, delay: Duration) -> u128 {
    let dir = tempfile::tempdir().unwrap();
    let ids = seed(&open(dir.path()).await, n, k).await;
    let mut recovery = vec![];
    let mut samples = [vec![], vec![]];
    let start = Instant::now();
    for i in 0..100 {
        let s = open(dir.path()).await;
        s.turns
            .enqueue(
                &ids[0],
                TurnKind::Message,
                json!({"text":"reprise"}),
                None,
                0,
            )
            .await
            .unwrap();
        s.turns.claim("lost").await.unwrap().unwrap();
        drop(s);
        let t = Instant::now();
        let s = Arc::new(open(dir.path()).await);
        assert_eq!(s.turns.recover_on_boot().await.unwrap(), 1);
        s.effects.recover_on_boot().await.unwrap();
        recovery.push(t.elapsed().as_micros());
        let turn = s.turns.claim("retry").await.unwrap().unwrap();
        s.turns.complete(&turn).await.unwrap();
        for (phase, rows) in samples.iter_mut().enumerate() {
            let mut tasks = JoinSet::new();
            for id in &ids {
                tasks.spawn(cycle(s.clone(), id.clone(), 2 * i + phase, delay));
            }
            while let Some(row) = tasks.join_next().await {
                rows.push(row.unwrap());
            }
            assert_eq!(s.turns.pending_count().await.unwrap(), 0);
        }
        if i == 99 {
            resources(&s);
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    println!(
        "n={n} k={k} delay={delay:?} seconds={elapsed:.3} cycles_s={:.2} boot_us={:?}",
        200. * k as f64 / elapsed,
        percentiles(recovery)
    );
    let mut median = 0;
    for (phase, rows) in samples.iter().enumerate() {
        let stats: [_; 5] =
            std::array::from_fn(|j| percentiles(rows.iter().map(|r| r[j]).collect()));
        println!("phase={phase} count={} us={stats:?}", rows.len());
        median = stats[3][0];
    }
    median
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "mesures release sur disque"]
async fn costs() {
    for n in [64, 512] {
        for k in [1, 4] {
            let mut base = vec![];
            let mut slow = vec![];
            for _ in 0..3 {
                base.push(series(n, k, Duration::ZERO).await);
                slow.push(series(n, k, Duration::from_millis(5)).await);
            }
            println!(
                "queue {n} {k} {base:?} {slow:?} detected={}",
                degraded(&base, &slow)
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "endurance sur disque"]
async fn endurance() {
    let dir = tempfile::tempdir().unwrap();
    let s = Arc::new(open(dir.path()).await);
    let ids = seed(&s, 512, 4).await;
    let start = Instant::now();
    let mut i = 0;
    for mark in 0..=10 {
        while start.elapsed() < Duration::from_secs(mark * 30) {
            let mut tasks = JoinSet::new();
            for id in &ids {
                tasks.spawn(cycle(s.clone(), id.clone(), i, Duration::ZERO));
            }
            tasks.join_all().await;
            i += 1;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let count = s.turns.pending_count().await.unwrap();
        print!("t={:?} cycles={} pending={count} ", start.elapsed(), 4 * i);
        resources(&s);
        assert_eq!(count, 0);
    }
}

#[test]
fn nearest_rank_and_control() {
    let samples: Vec<_> = (1..=200).collect();
    assert_eq!(percentiles(samples), [100, 190, 198]);
    assert!(degraded(&[95, 100, 105], &[180, 175, 180]));
    assert!(!degraded(&[95, 100, 105], &[101, 106, 104]));
}
