#![forbid(unsafe_code)]
use clap::Parser;
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: penelope_sync::Command,
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    penelope_sync::run(Cli::parse().command).await
}
