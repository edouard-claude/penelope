use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};
pub mod renew;
pub mod runtime;
pub mod tls;

fn home() -> Result<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME").context("HOME")?);
    ensure!(home.is_absolute());
    Ok(home)
}
fn mac() -> Result<PathBuf> {
    Ok(home()?.join("Library/Application Support/PenelopeSync"))
}
fn lock(root: &Path, name: &str) -> Result<File> {
    let file = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(root.join(name))?;
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
    Ok(file)
}

async fn execute(cmd: &mut Command, input: &[u8], seconds: u64) -> Result<Vec<u8>> {
    timeout(Duration::from_secs(seconds), async {
        let mut child = cmd
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(input).await?;
        }
        let result = child.wait_with_output().await?;
        ensure!(
            result.status.success(),
            "Échec du sous-processus ({})",
            result.status
        );
        Ok(result.stdout)
    })
    .await?
}

fn specification(base: &Path, home: &Path, role: &str, model: Option<String>) -> Result<Value> {
    let args = match role {
        "worker" => json!([base.join("mac.sh"), "worker", "mac"]),
        "runtime" | "renew" => json!([base.join("penelope-sync"), role]),
        "daemon" => json!([base.join("penelope"), "daemon"]),
        "audio" => json!([
            base.join("audio/bin/mlx_audio.server"),
            "--host",
            "127.0.0.1",
            "--port",
            "18183",
            "--allowed-origins",
            "http://127.0.0.1:18183"
        ]),
        "mlx" => json!([
            base.join("mlx/bin/mlx_lm.server"),
            "--host",
            "127.0.0.1",
            "--port",
            "18182",
            "--model",
            model.context("Modèle absent")?,
            "--log-level",
            "ERROR",
            "--chat-template-args",
            "{\"enable_thinking\":false}",
            "--prompt-cache-size",
            "6",
            "--prompt-cache-bytes",
            "3GB"
        ]),
        _ => bail!("Agent inconnu"),
    };
    let mut spec = json!({"Label":format!("app.penelope.sync.{role}"),"ProgramArguments":args,"RunAtLoad":true,"ThrottleInterval":10,"WorkingDirectory":base,"EnvironmentVariables":{"HF_HUB_OFFLINE":"1","HOME":home},"StandardErrorPath":base.join(format!("{role}.log")),"Umask":63});
    if role == "worker" {
        spec["ExitTimeOut"] = json!(penelope_sync::WORKER_EXIT_TIMEOUT)
    }
    if role == "renew" {
        spec["StartInterval"] = json!(43200);
        spec["StartCalendarInterval"] = json!({"Hour":10,"Minute":15})
    } else {
        spec["KeepAlive"] = json!(true)
    }
    Ok(spec)
}
pub async fn agent(role: &str, model: Option<String>) -> Result<()> {
    ensure!(cfg!(target_os = "macos"));
    let base = mac()?;
    let home = home()?;
    let spec = specification(&base, &home, role, model)?;
    let agents = home.join("Library/LaunchAgents");
    fs::create_dir_all(&agents)?;
    ensure!(agents.canonicalize()? == agents && base.canonicalize()? == base);
    let dest = agents.join(format!("app.penelope.sync.{role}.plist"));
    let xml = execute(
        Command::new("/usr/bin/plutil").args(["-convert", "xml1", "-o", "-", "--", "-"]),
        &serde_json::to_vec(&spec)?,
        5,
    )
    .await?;
    let mut tmp = tempfile::NamedTempFile::new_in(&agents)?;
    std::io::Write::write_all(&mut tmp, &xml)?;
    tmp.persist_noclobber(&dest)?;
    let uid = execute(Command::new("/usr/bin/id").arg("-u"), &[], 5).await?;
    let domain = format!("gui/{}", std::str::from_utf8(&uid)?.trim().parse::<u32>()?);
    execute(
        Command::new("/bin/launchctl")
            .args(["bootstrap", &domain])
            .arg(dest),
        &[],
        15,
    )
    .await?;
    Ok(())
}
#[test]
fn jobs_use_separate_roles_and_grace_periods() {
    let dir = Path::new("/tmp");
    let spec = |role| specification(dir, dir, role, None).unwrap();
    assert_eq!(
        spec("worker")["ExitTimeOut"],
        penelope_sync::WORKER_EXIT_TIMEOUT
    );
    assert_eq!(spec("runtime")["ProgramArguments"][1], "runtime");
    assert_eq!(spec("renew")["StartInterval"], 43200);
    assert!(spec("renew").get("KeepAlive").is_none());
    assert!(specification(dir, dir, "bogus", None).is_err());
}
