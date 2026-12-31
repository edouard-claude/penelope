use super::*;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
};
type Bundle = BTreeMap<String, String>;
const REMOTE: [&str; 3] = ["server", "vps", "gateway"];
const DAY: u64 = 86400;

struct Rotation {
    base: PathBuf,
    ca: PathBuf,
    local: bool,
}
fn hostname(base: &Path) -> Result<String> {
    let host = fs::read_to_string(base.join("renew.host"))?
        .trim()
        .to_owned();
    ensure!(
        host.len() <= 253
            && host.split('.').all(|s| !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')),
        "Nom DNS invalide"
    );
    Ok(host)
}
fn replace(path: &Path, data: &str) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("parent")?)?;
    tmp.write_all(data.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
fn openssl() -> Command {
    Command::new(if cfg!(target_os = "macos") {
        "/opt/homebrew/bin/openssl"
    } else {
        "/usr/bin/openssl"
    })
}
async fn valid(path: &Path, days: u64) -> bool {
    execute(
        openssl().args(["x509", "-in"]).arg(path).args([
            "-noout",
            "-checkend",
            &(days * DAY).to_string(),
        ]),
        &[],
        5,
    )
    .await
    .is_ok()
}
async fn x509(text: &str, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(
        execute(openssl().arg("x509").args(args), text.as_bytes(), 5).await?,
    )?)
}
impl Rotation {
    fn folder(&self, name: &str) -> PathBuf {
        if self.local {
            self.base.join("mac")
        } else {
            self.base.join("secrets").join(name)
        }
    }
    fn leaf(&self, name: &str) -> PathBuf {
        self.folder(name).join(format!("{name}.crt"))
    }
    async fn check(&self, name: &str, text: &str) -> Result<()> {
        ensure!(
            x509(text, &["-outform", "PEM"]).await? == text,
            "PEM non canonique"
        );
        let server = name == "server";
        let san = if server {
            format!("DNS:{}, IP Address:127.0.0.1", hostname(&self.base)?)
        } else {
            format!("email:{name}@penelope.invalid")
        };
        let ext = x509(text, &["-noout", "-ext", "subjectAltName"]).await?;
        ensure!(
            ext.lines().count() == 2 && ext.lines().last().map(str::trim) == Some(san.as_str()),
            "SAN invalide"
        );
        let issuer = if self.local {
            self.ca.join("clients.crt")
        } else {
            self.folder(if server { "vps" } else { "server" })
                .join("ca.crt")
        };
        for offset in [0, 90 * DAY] {
            let at = std::time::UNIX_EPOCH.elapsed()?.as_secs() + offset;
            execute(
                openssl()
                    .args([
                        "verify",
                        "-purpose",
                        if server { "sslserver" } else { "sslclient" },
                        "-CAfile",
                    ])
                    .arg(&issuer)
                    .args(["-attime", &at.to_string()]),
                text.as_bytes(),
                5,
            )
            .await?;
        }
        let key = execute(
            openssl()
                .args(["pkey", "-in"])
                .arg(self.folder(name).join(format!("{name}.key")))
                .arg("-pubout"),
            &[],
            5,
        )
        .await?;
        ensure!(
            x509(text, &["-noout", "-pubkey"]).await?.as_bytes() == key,
            "Clé incompatible"
        );
        if valid(&self.leaf(name), 0).await {
            let args = ["-noout", "-enddate", "-dateopt", "iso_8601"];
            ensure!(
                x509(text, &args).await?
                    > x509(&fs::read_to_string(self.leaf(name))?, &args).await?,
                "Échéance antérieure"
            );
        }
        Ok(())
    }
    async fn docker(&self, args: &[&str]) -> Result<()> {
        execute(
            Command::new("docker")
                .current_dir(&self.base)
                .arg("compose")
                .args(args),
            &[],
            20,
        )
        .await?;
        Ok(())
    }
    async fn reload(&self) -> Result<()> {
        self.docker(&[
            "exec",
            "-T",
            "journal",
            "nats-server",
            "-t",
            "-c",
            "/etc/nats/penelope.conf",
        ])
        .await?;
        self.docker(&["kill", "-s", "SIGHUP", "journal"]).await?;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if self.probe("vps").await.is_ok() {
                return Ok(());
            }
        }
        bail!("Journal indisponible")
    }
    async fn probe(&self, name: &str) -> Result<()> {
        tls::probe(
            &self.folder(name),
            name,
            "127.0.0.1",
            &fs::read_to_string(self.leaf("server"))?,
        )
        .await
    }
    async fn install(&self, bundle: &Bundle) -> Result<()> {
        let names = if self.local {
            &["mac"][..]
        } else {
            &REMOTE[..]
        };
        ensure!(
            bundle.len() == names.len() && names.iter().all(|n| bundle.contains_key(*n)),
            "Lot invalide"
        );
        for (name, text) in bundle {
            self.check(name, text).await?;
        }
        self.commit(bundle, async |rollback| {
            if self.local {
                execute(
                    Command::new(self.base.join("mac.sh")).arg("status"),
                    &[],
                    20,
                )
                .await?;
            } else {
                self.reload().await?;
                if !rollback {
                    self.probe("gateway").await?;
                    self.docker(&["exec", "-T", "standby", "sh", "/app/worker.sh", "status"])
                        .await?;
                }
            }
            Ok(())
        })
        .await
    }
    async fn commit(
        &self,
        bundle: &Bundle,
        reload: impl AsyncFn(bool) -> Result<()>,
    ) -> Result<()> {
        let mut old = Bundle::new();
        for name in bundle.keys() {
            old.insert(name.clone(), fs::read_to_string(self.leaf(name))?);
        }
        let apply = |items: &Bundle| -> Result<()> {
            for (name, text) in items {
                replace(&self.leaf(name), text)?;
            }
            Ok(())
        };
        let result = match apply(bundle) {
            Ok(()) => reload(false).await,
            Err(e) => Err(e),
        };
        if result.is_err() {
            apply(&old)?;
            reload(true).await?;
        }
        result
    }
    async fn remote(&self, bundle: &Bundle) -> Result<Value> {
        let host = hostname(&self.base)?;
        let bytes = execute(
            Command::new("ssh")
                .args([
                    "-F",
                    "/dev/null",
                    "-oBatchMode=yes",
                    "-oIdentitiesOnly=yes",
                    "-oStrictHostKeyChecking=yes",
                    "-oConnectTimeout=10",
                    "-oIdentityAgent=none",
                    "-i",
                ])
                .arg(self.base.join("renew_ed25519"))
                .args([&format!("root@{host}"), "renew"]),
            &serde_json::to_vec(bundle)?,
            85,
        )
        .await?;
        let status: Value = serde_json::from_slice(&bytes)?;
        ensure!(status["due"].is_boolean() && status["server"].is_string());
        Ok(status)
    }
    async fn issue(&self, names: &[&str]) -> Result<Bundle> {
        let tmp = tempfile::tempdir_in(&self.ca)?;
        fs::set_permissions(
            tmp.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )?;
        let mut bundle = Bundle::new();
        for &name in names {
            let ca = if name == "server" {
                "servers"
            } else {
                "clients"
            };
            for file in [
                format!("{name}.csr"),
                format!("{ca}.crt"),
                format!("{ca}.key"),
            ] {
                let dst = tmp.path().join(&file);
                if !dst.exists() {
                    std::os::unix::fs::symlink(self.ca.join(file), dst)?;
                }
            }
            execute(
                Command::new(self.base.join("pki.sh"))
                    .current_dir(tmp.path())
                    .env("PATH", "/opt/homebrew/bin:/usr/bin:/bin")
                    .args(["sign", name, &hostname(&self.base)?]),
                &[],
                20,
            )
            .await?;
            bundle.insert(
                name.into(),
                fs::read_to_string(tmp.path().join(format!("{name}.crt")))?,
            );
        }
        Ok(bundle)
    }
    async fn due(&self, days: u64) -> bool {
        for name in REMOTE {
            if !valid(&self.leaf(name), days).await {
                return true;
            }
        }
        false
    }
    async fn serve(&self) -> Result<()> {
        ensure!(!self.local && env::var("SSH_ORIGINAL_COMMAND")? == "renew");
        let mut bytes = Vec::new();
        std::io::stdin().take(8193).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 8192);
        let bundle: Bundle = serde_json::from_slice(&bytes)?;
        if !bundle.is_empty() {
            self.install(&bundle).await?;
        }
        println!(
            "{}",
            json!({"due":self.due(60).await,"server":fs::read_to_string(self.leaf("server"))?})
        );
        Ok(())
    }
    async fn renew(&self, force: bool) -> Result<()> {
        for name in ["servers.crt", "clients.crt"] {
            ensure!(
                valid(&self.ca.join(name), 210).await,
                "Rotation des autorités requise"
            );
        }
        let mut status = self.remote(&Bundle::new()).await?;
        if rotation_due(force, status["due"] == true) {
            status = self.remote(&self.issue(&REMOTE).await?).await?;
        }
        if force || !valid(&self.leaf("mac"), 60).await {
            self.install(&self.issue(&["mac"]).await?).await?;
        }
        tls::probe(
            &self.folder("mac"),
            "mac",
            &hostname(&self.base)?,
            status["server"].as_str().context("certificat")?,
        )
        .await?;
        ensure!(status["due"] == false);
        Ok(())
    }
    fn record(&self, ok: bool) -> Result<()> {
        let failure = self.base.join("renew.failed");
        let now = std::time::UNIX_EPOCH.elapsed()?.as_secs().to_string();
        if ok {
            replace(&self.base.join("renew.ok"), &now)?;
            if failure.try_exists()? {
                fs::remove_file(failure)?;
            }
        } else {
            replace(&failure, &format!("{now} Échec mTLS\n"))?;
        }
        Ok(())
    }
}
pub async fn run(mode: &str) -> Result<()> {
    let local = cfg!(target_os = "macos");
    let r = Rotation {
        local,
        base: if local {
            mac()?
        } else {
            PathBuf::from("/opt/penelope-sync")
        },
        ca: if local {
            home()?.join(".penelope-sync-ca")
        } else {
            PathBuf::new()
        },
    };
    let _lock = lock(&r.base, "renew.lock")?;
    let result = match (local, mode) {
        (false, "serve") => return r.serve().await,
        (false, "watch") => {
            async {
                r.probe("vps").await?;
                ensure!(!r.due(45).await, "Échéance proche");
                Ok(())
            }
            .await
        }
        (true, "force" | "daily") => r.renew(mode == "force").await,
        _ => bail!("Mode refusé"),
    };
    r.record(result.is_ok())?;
    if result.is_err() {
        let mut notify = if local {
            let mut cmd = Command::new("osascript");
            cmd.args(["-e","display notification \"Échec mTLS. Voir PenelopeSync/renew.failed.\" with title \"Pénélope\""]);
            cmd
        } else {
            let mut cmd = Command::new("logger");
            cmd.args(["-p", "daemon.alert", "-t", "penelope-mtls", "Échec mTLS"]);
            cmd
        };
        let _ = execute(&mut notify, &[], 5).await;
    }
    result
}
fn rotation_due(force: bool, due: bool) -> bool {
    force || due
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dns_and_schedule() -> Result<()> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("renew.host");
        for value in ["", "host:4222", "a..b", "-option", "us er", "u@host", "x/y"] {
            fs::write(&path, value)?;
            assert!(hostname(d.path()).is_err());
        }
        fs::write(path, "sync.example.org\n")?;
        assert_eq!(hostname(d.path())?, "sync.example.org");
        assert!(!rotation_due(false, false));
        assert!(rotation_due(true, false) && rotation_due(false, true));
        Ok(())
    }
    #[tokio::test]
    async fn reject_untrusted_and_restore_entire_bundle() -> Result<()> {
        let d = tempfile::tempdir()?;
        let r = Rotation {
            base: d.path().into(),
            ca: d.path().into(),
            local: false,
        };
        let mut bundle = Bundle::new();
        for name in REMOTE {
            fs::create_dir_all(r.folder(name))?;
            fs::write(r.leaf(name), "original")?;
            bundle.insert(name.into(), "nouveau".into());
        }
        assert!(r.install(&bundle).await.is_err());
        for name in REMOTE {
            assert_eq!(fs::read_to_string(r.leaf(name))?, "original");
        }
        let calls = std::cell::Cell::new(0);
        let result = r
            .commit(&bundle, async |rollback| {
                calls.set(calls.get() + 1);
                for name in REMOTE {
                    assert_eq!(
                        fs::read_to_string(r.leaf(name))?,
                        if rollback { "original" } else { "nouveau" }
                    );
                }
                ensure!(rollback);
                Ok(())
            })
            .await;
        assert!(result.is_err());
        assert_eq!(calls.get(), 2);
        r.record(false)?;
        assert!(r.base.join("renew.failed").exists());
        r.record(true)?;
        assert!(!r.base.join("renew.failed").exists());
        assert!(r.base.join("renew.ok").exists());
        Ok(())
    }
}
