#![forbid(unsafe_code)]
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::process::Command;

const CASES: [(&str, &str, &str, &str, &str); 4] = [
    (
        "kernel",
        "effects",
        "AND attempts=?6",
        "AND attempts>=?6",
        "old_attempt_cannot_complete_a_recovered_dispatch",
    ),
    (
        "kernel",
        "turn",
        "SET state='pending' WHERE state='leased'",
        "SET state='done' WHERE state='leased'",
        "recover_on_boot_releases_everything",
    ),
    (
        "hitl",
        "lib",
        "AND state='pending' AND expires_at>?6",
        "AND state!='expired' AND expires_at>?6",
        "ca_9_1_first_decision_wins",
    ),
    (
        "hitl",
        "lib",
        "AND expires_at>?6",
        "AND expires_at>=?6",
        "expiry",
    ),
];

async fn check(root: &Path, package: &str, name: &str) -> Result<Value> {
    let start = Instant::now();
    let args = [
        "test",
        "--offline",
        "--locked",
        "-p",
        package,
        "--lib",
        name,
    ];
    let result = tokio::time::timeout(
        Duration::from_secs(600),
        Command::new("cargo")
            .args(args)
            .current_dir(root)
            .env("CARGO_TARGET_DIR", root.join("target"))
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    let stdout = std::str::from_utf8(&result.stdout)?;
    let mut count = 0;
    let mut failures = vec![];
    for line in stdout.lines().filter_map(|l| l.strip_prefix("test ")) {
        if let Some((test, status @ ("ok" | "FAILED"))) = line.split_once(" ... ") {
            count += 1;
            if status == "FAILED" {
                failures.push(test)
            }
        }
    }
    ensure!(
        count > 0
            && result.status.code() == Some(if failures.is_empty() { 0 } else { 101 })
            && stdout.contains("test result:"),
        "Campagne invalide pour {name}"
    );
    Ok(
        json!({"command":(["cargo"].into_iter().chain(args).collect::<Vec<_>>()),"count":count,"failures":failures,"seconds":start.elapsed().as_secs_f64()}),
    )
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let revision = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .await?;
    ensure!(revision.status.success());
    let revision = std::str::from_utf8(&revision.stdout)?.trim();
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let tar = root.join("source.tar");
    ensure!(
        Command::new("git")
            .args(["archive", revision])
            .stdout(Stdio::from(fs::File::create(&tar)?))
            .status()
            .await?
            .success()
    );
    ensure!(
        Command::new("tar")
            .arg("-xf")
            .arg(tar)
            .current_dir(root)
            .status()
            .await?
            .success()
    );
    let mut survived = false;
    for (krate, module, old, new, test) in CASES {
        let package = format!("penelope-{krate}");
        let path = root.join(format!("crates/{package}/src/{module}.rs"));
        let clean = fs::read_to_string(&path)?;
        ensure!(clean.matches(old).count() == 1, "Mutation ambiguë {test}");
        let baseline = check(root, &package, test).await?;
        ensure!(baseline["failures"] == json!([]));
        fs::write(&path, clean.replace(old, new))?;
        let trial = check(root, &package, test).await?;
        fs::write(path, clean)?;
        survived |= trial["failures"] == json!([]);
        println!(
            "{}",
            json!({"revision":revision,"mutation":new,"baseline":baseline,"trial":trial})
        );
    }
    ensure!(!survived, "Mutation survivante");
    Ok(())
}
