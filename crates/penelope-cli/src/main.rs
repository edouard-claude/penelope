//! `penelope` : CLI et client RPC du daemon (§15).
//!
//! Sortie lisible par défaut, `--json` partout, codes de sortie documentés.

#![forbid(unsafe_code)]

mod client;
mod commands;
mod output;

use clap::Parser;
use penelope_kernel::api::exit_code;

// Le binaire installé en parallèle ne doit jamais retomber sur le profil
// de production ni gérer les services ou mises à jour de la V1.
fn passive(cli: &commands::Cli) -> bool {
    use commands::Command;
    let Some(root) = &cli.home else { return false };
    if matches!(&cli.command, Command::Model(commands::ModelCmd::Auth { provider, .. }) if provider != "chatgpt")
    {
        return false;
    }
    match &cli.command {
        // Ces commandes imposent elles-mêmes open_v2, y compris à la création.
        Command::V2Init | Command::V2Reminder(_) => true,
        Command::Daemon
        | Command::AgendaMcp
        | Command::Doctor
        | Command::Paths
        | Command::Status
        | Command::Model(commands::ModelCmd::Auth { .. })
        | Command::Session(
            commands::SessionCmd::Model { .. }
            | commands::SessionCmd::Project { .. }
            | commands::SessionCmd::New { .. }
            | commands::SessionCmd::Budget { .. },
        )
        | Command::Config(commands::ConfigCmd::Reload | commands::ConfigCmd::Status)
        | Command::Secret(
            commands::SecretCmd::List
            | commands::SecretCmd::Backend
            | commands::SecretCmd::Set { .. },
        )
        | Command::Chat { .. }
        | Command::History(commands::HistoryCmd::Verify { .. })
        | Command::Voice(_) => {
            root.is_absolute()
                && root.canonicalize().is_ok_and(|real| real == *root)
                && std::fs::read(root.join(".penelope-v2")).is_ok_and(|v| v == b"2\n")
        }
        _ => false,
    }
}

#[tokio::main]
async fn main() {
    let cli = commands::Cli::parse();
    if std::env::current_exe().is_ok_and(|exe| exe.ends_with("penelope-v2")) && !passive(&cli) {
        eprintln!("Profil V2 explicite (--home absolu) et commande locale requis.");
        std::process::exit(2);
    }
    // Le daemon installe sa propre journalisation (fichiers journaliers + stderr).
    if !matches!(cli.command, commands::Command::Daemon)
        && !matches!(&cli.command, commands::Command::Voice(args) if args.stdio)
    {
        penelope_observe::init_test();
    }

    let code = match commands::run(cli).await {
        Ok(()) => exit_code::OK,
        Err(e) => {
            let code = e.exit_code();
            eprintln!("erreur : {e}");
            if let Some(hint) = e.hint() {
                eprintln!("→ {hint}");
            }
            code
        }
    };
    std::process::exit(code);
}

#[test]
fn installed_selector_requires_v2_and_excludes_legacy_auth() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let allowed = |words: &str| {
        passive(&commands::Cli::parse_from(
            ["penelope-v2", "--home", root.to_str().unwrap()]
                .into_iter()
                .chain(words.split_whitespace()),
        ))
    };
    assert!(!allowed("model auth chatgpt --status"));
    std::fs::write(root.join(".penelope-v2"), "2\n").unwrap();
    for cmd in [
        "model auth chatgpt --status",
        "session model dialogue --session abc",
        "config reload",
        "secret list",
    ] {
        assert!(allowed(cmd));
    }
    assert!(!allowed("model auth codex"));
    assert!(!allowed("install"));
}
