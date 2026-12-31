#![forbid(unsafe_code)]
mod autonomy;
#[path = "../../bench/answers/corpus.rs"]
mod corpus;
mod memory;
mod mlx;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn client(timeout: u64) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(timeout))
        .build()?)
}

async fn generate(prompt: &str, seed: u32, keys: [&str; 2]) -> Result<(Value, f64, u64)> {
    let schema = json!({"type":"object","additionalProperties":false,"required":keys,"properties":keys.map(|key|(key.to_owned(),json!({"type":["string","null"]}))).into_iter().collect::<serde_json::Map<_,_>>()});
    let payload = json!({"model":"qwen2:0.5b","prompt":prompt,"stream":false,"format":schema,"options":{"num_predict":80,"num_ctx":2048,"temperature":0.2,"seed":seed}});
    let start = Instant::now();
    let mut response = client(45)?
        .post("http://127.0.0.1:17423/api/generate")
        .json(&payload)
        .send()
        .await?;
    ensure!(response.status().is_success());
    let mut data = vec![];
    while let Some(chunk) = response.chunk().await? {
        ensure!(data.len() + chunk.len() <= 1 << 20);
        data.extend(chunk)
    }
    let record: Value = serde_json::from_slice(&data)?;
    let reply: Value =
        serde_json::from_str(record["response"].as_str().context("response")?).unwrap_or_default();
    Ok((
        reply,
        start.elapsed().as_secs_f64(),
        record["prompt_eval_count"].as_u64().unwrap_or_default()
            + record["eval_count"].as_u64().unwrap_or_default(),
    ))
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let local = args.iter().any(|s| s == "--local");
    match args.first().map(String::as_str) {
        Some("autonomy") => autonomy::run(local, args.iter().any(|s| s == "--pilot")).await,
        Some("memory") => {
            let split = match args.iter().position(|s| s == "--split") {
                Some(i) => args.get(i + 1).context("split")?.as_str(),
                None => "test",
            };
            ensure!(matches!(split, "test" | "calibration"));
            memory::run(local, split).await
        }
        Some("mlx") => mlx::run(args.iter().any(|s| s == "--long")).await,
        _ => anyhow::bail!("memory | autonomy | mlx"),
    }
}
