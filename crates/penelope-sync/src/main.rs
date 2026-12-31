#![forbid(unsafe_code)]
use clap::{Parser, Subcommand};
mod maintenance;
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Operation,
}
#[derive(Subcommand)]
enum Operation {
    #[command(flatten)]
    Journal(penelope_sync::Command),
    /// Install a per-user launchd agent.
    Agent { role: String, model: Option<String> },
    /// Publish read-only local projections.
    Runtime,
    /// Test mTLS and the effective NATS access controls.
    CheckAccess,
    /// Rotate a leaf certificate bundle or monitor its expiry.
    Renew {
        #[arg(default_value = "daily")]
        mode: String,
    },
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Operation::Journal(cmd) => penelope_sync::run(cmd).await,
        Operation::Runtime => maintenance::runtime::run().await,
        Operation::Agent { role, model } => maintenance::agent(&role, model).await,
        Operation::CheckAccess => maintenance::tls::check_access().await,
        Operation::Renew { mode } => maintenance::renew::run(&mode).await,
    }
}
