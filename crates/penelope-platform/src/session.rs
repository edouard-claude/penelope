//! Narrow macOS adapters for per-user agents and Keychain reads.
use std::{io, process::Stdio, time::Duration};
use tokio::process::Command;

pub async fn output(cmd: &mut Command, seconds: u64) -> io::Result<std::process::Output> {
    tokio::time::timeout(
        Duration::from_secs(seconds),
        cmd.stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await?
}
pub async fn domain() -> io::Result<String> {
    let output = output(Command::new("/usr/bin/id").arg("-u"), 5).await?;
    let uid = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u32>()
        .map_err(io::Error::other)?;
    Ok(format!("gui/{uid}"))
}
pub async fn disabled(label: &str) -> io::Result<bool> {
    let domain = domain().await?;
    let state = output(
        Command::new("/bin/launchctl").args(["print-disabled", &domain]),
        5,
    )
    .await?;
    if !state.status.success()
        || !String::from_utf8_lossy(&state.stdout)
            .lines()
            .filter_map(|s| s.split_once("=>"))
            .any(|(k, v)| k.trim() == format!("\"{label}\"") && v.trim() == "disabled")
    {
        return Ok(false);
    }
    let live = output(
        Command::new("/bin/launchctl").args(["print", &format!("{domain}/{label}")]),
        5,
    )
    .await?;
    Ok(live.status.code().is_some_and(|c| c != 0))
}
pub async fn credential(service: &str) -> io::Result<String> {
    let item = output(
        Command::new("/usr/bin/security").args([
            "find-generic-password",
            "-a",
            "penelope",
            "-s",
            service,
            "-w",
        ]),
        16,
    )
    .await?;
    if !item.status.success() {
        return Err(io::Error::other("Trousseau indisponible"));
    }
    Ok(std::str::from_utf8(&item.stdout)
        .map_err(|_| io::Error::other("Valeur non textuelle"))?
        .trim()
        .to_owned())
}
