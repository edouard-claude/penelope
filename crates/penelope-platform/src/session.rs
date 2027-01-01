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

use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
pub async fn checked(cmd: &mut Command, seconds: u64) -> io::Result<Vec<u8>> {
    let result = output(cmd, seconds).await?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "Échec de la commande ({})",
            result.status
        )));
    }
    Ok(result.stdout)
}
pub async fn with_input(cmd: &mut Command, input: &[u8], seconds: u64) -> io::Result<Vec<u8>> {
    use tokio::io::AsyncWriteExt;
    tokio::time::timeout(Duration::from_secs(seconds), async {
        let mut child = cmd
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(mut pipe) = child.stdin.take() {
            pipe.write_all(input).await?;
        }
        let result = child.wait_with_output().await?;
        if !result.status.success() {
            return Err(io::Error::other("Échec de l’adaptateur système"));
        }
        Ok(result.stdout)
    })
    .await?
}
pub async fn plist(value: &Value) -> io::Result<Vec<u8>> {
    with_input(
        Command::new("/usr/bin/plutil").args(["-convert", "xml1", "-o", "-", "--", "-"]),
        &serde_json::to_vec(value)?,
        6,
    )
    .await
}
pub async fn pid(label: &str) -> io::Result<Option<u32>> {
    let service = format!("{}/{label}", domain().await?);
    let raw = output(Command::new("/bin/launchctl").args(["print", &service]), 5).await?;
    Ok(String::from_utf8_lossy(&raw.stdout)
        .lines()
        .find_map(|s| s.trim().strip_prefix("pid = ")?.parse().ok()))
}
pub async fn bootout(label: &str) -> io::Result<()> {
    let target = format!("{}/{label}", domain().await?);
    let result = output(
        Command::new("/bin/launchctl").args(["bootout", &target]),
        40,
    )
    .await?;
    if !result.status.success()
        && output(Command::new("/bin/launchctl").args(["print", &target]), 5)
            .await?
            .status
            .success()
    {
        return Err(io::Error::other("Arrêt refusé"));
    }
    Ok(())
}
pub async fn bootstrap(path: &Path) -> io::Result<()> {
    checked(
        Command::new("/bin/launchctl")
            .arg("bootstrap")
            .arg(domain().await?)
            .arg(path),
        20,
    )
    .await?;
    Ok(())
}
pub fn legacy(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Penelope")
}

#[cfg(unix)]
pub async fn volume(image: &Path, mount: &Path, secret: &[u8], action: &str) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let reject = || io::Error::other("Volume privé non vérifié");
    let parent = mount.parent().ok_or_else(reject)?;
    if image.parent().ok_or_else(reject)?.canonicalize()? != image.parent().ok_or_else(reject)?
        || parent.canonicalize()? != parent
        || mount.is_symlink()
        || image.is_symlink()
    {
        return Err(reject());
    }
    if action == "create" {
        if image.try_exists()? {
            return Err(reject());
        }
        with_input(
            Command::new("/usr/bin/hdiutil")
                .args([
                    "create",
                    "-quiet",
                    "-size",
                    "8g",
                    "-type",
                    "SPARSEBUNDLE",
                    "-fs",
                    "APFS",
                    "-volname",
                    "Penelope-V2-Private",
                    "-encryption",
                    "AES-256",
                    "-stdinpass",
                ])
                .arg(image),
            secret,
            120,
        )
        .await?;
        fs::set_permissions(image, fs::Permissions::from_mode(0o700))?;
    }
    if !image.is_dir() || image.metadata()?.mode() & 0o077 != 0 {
        return Err(reject());
    }
    let mounted = || -> io::Result<bool> {
        Ok(mount.try_exists()? && mount.metadata()?.dev() != parent.metadata()?.dev())
    };
    let attached = async || -> io::Result<bool> {
        if !mounted()? {
            return Ok(false);
        }
        let bytes = checked(
            Command::new("/usr/bin/hdiutil").args(["info", "-plist"]),
            15,
        )
        .await?;
        let raw = with_input(
            Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-", "--", "-"]),
            &bytes,
            5,
        )
        .await?;
        let data: Value = serde_json::from_slice(&raw)?;
        Ok(data["images"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| {
                entry["image-path"].as_str() == image.to_str()
                    && entry["system-entities"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|part| part["mount-point"].as_str() == mount.to_str())
            }))
    };
    if action == "detach" {
        if mounted()? {
            if !attached().await? {
                return Err(reject());
            }
            checked(
                Command::new("/usr/bin/hdiutil")
                    .args(["detach", "-quiet"])
                    .arg(mount),
                120,
            )
            .await?;
            if mounted()? {
                return Err(reject());
            }
        }
        return Ok(());
    }
    if !mounted()? {
        if !mount.try_exists()? {
            fs::create_dir(mount)?;
            fs::set_permissions(mount, fs::Permissions::from_mode(0o700))?;
        }
        if mount.canonicalize()? != mount || fs::read_dir(mount)?.next().is_some() {
            return Err(reject());
        }
        with_input(
            Command::new("/usr/bin/hdiutil")
                .args([
                    "attach",
                    "-quiet",
                    "-nobrowse",
                    "-owners",
                    "on",
                    "-mountpoint",
                ])
                .arg(mount)
                .arg("-stdinpass")
                .arg(image),
            secret,
            120,
        )
        .await?;
    }
    if !attached().await? {
        return Err(reject());
    }
    if action == "create" {
        fs::set_permissions(mount, fs::Permissions::from_mode(0o700))?;
        fs::File::create_new(mount.join(".metadata_never_index"))?;
    }
    if mount.metadata()?.mode() & 0o077 != 0 {
        return Err(reject());
    }
    Ok(())
}
