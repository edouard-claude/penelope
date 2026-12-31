use super::*;
const ADAPTER_SHA256: &str = "a1e6af42d39b3d3f4bdbef317e2fef2928de2a6bd0a3dbc79a1600213d788a11";
const LEGACY: [(&str, &str); 3] = [
    ("standard", "Qwen3.5-9B-4bit"),
    ("small", "Qwen3-1.7B-4bit"),
    ("heretic", "Qwen3.5-9B-heretic-v2-mlx-4Bit"),
];
fn folder(root: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        !name.is_empty()
            && !name.starts_with('.')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "Alias invalide"
    );
    let path = root.join(
        LEGACY
            .iter()
            .find(|(k, _)| *k == name)
            .map_or(name, |(_, folder)| *folder),
    );
    ensure!(
        path.join("config.json").is_file()
            && fs::read_dir(&path)?.flatten().any(|e| e
                .path()
                .extension()
                .is_some_and(|s| s == "safetensors")
                && e.path().is_file()),
        "Poids absents"
    );
    Ok(path)
}
fn selected(root: &Path) -> Result<PathBuf> {
    let file = root.join(".text-model");
    ensure!(!file.is_symlink());
    if file.try_exists()? {
        ensure!(file.metadata()?.len() < 256);
        return folder(root, fs::read_to_string(file)?.trim());
    }
    folder(root, "standard").or_else(|_| folder(root, "small"))
}
pub(super) fn arguments(app: &Installation, job: &str) -> Result<Vec<PathBuf>> {
    let runtime = app.base.join("runtime");
    private(&runtime)?;
    let engine = runtime.join(job);
    ensure!(engine.is_symlink());
    let executable = engine.read_link()?;
    let adapter = runtime.join("adapter.py");
    ensure!(
        executable.is_absolute()
            && adapter.canonicalize()? == adapter
            && adapter.metadata()?.len() < 65536
            && format!("{:x}", Sha256::digest(fs::read(&adapter)?)) == ADAPTER_SHA256
    );
    let mut args = vec![executable, "-B".into(), adapter, job.into()];
    let root = app.base.join("models");
    ensure!(root.canonicalize()? == root);
    if job == "mlx" {
        args.push(selected(&root)?)
    } else {
        for name in app.cfg["providers"]["extra"]["audio"]["models"]
            .as_array()
            .context("ASR/TTS")?
        {
            let name = name.as_str().context("audio")?;
            ensure!(
                !name.starts_with('.')
                    && !name.contains('/')
                    && root.join(name).is_dir()
                    && !name.is_empty()
            );
            args.push(name.into());
        }
    }
    Ok(args)
}
async fn probe(infer: bool) -> Result<Value> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(90))
        .build()?;
    let mut res=if infer{client.post("http://127.0.0.1:18282/v1/chat/completions").json(&json!({"model":"default_model","messages":[{"role":"user","content":"Reply OK"}],"temperature":0,"max_tokens":16,"stream":false}))}else{client.get("http://127.0.0.1:18282/v1/models")}.send().await?.error_for_status()?;
    let mut buf = vec![];
    while let Some(chunk) = res.chunk().await? {
        ensure!(buf.len() + chunk.len() <= 1 << 20);
        buf.extend(chunk);
    }
    Ok(serde_json::from_slice(&buf)?)
}
async fn verify(expected: &Path) -> Result<()> {
    let models = probe(false).await?;
    let loaded = Path::new(models["data"][0]["id"].as_str().context("MLX")?);
    ensure!(
        loaded.canonicalize()? == expected.canonicalize()?,
        "Sélection divergente"
    );
    Ok(())
}
pub(super) async fn control(app: &Installation, args: &[String]) -> Result<()> {
    let root = app.base.join("models");
    let old = selected(&root)?;
    verify(&old).await?;
    if args.is_empty() {
        println!("MLX OK {:?}", old.file_name());
        return Ok(());
    }
    ensure!(args.len() == 1);
    let next = folder(&root, &args[0])?;
    let context = app.cfg["providers"]["local"]["context_window"]
        .as_u64()
        .unwrap_or(40960);
    let cfg = document(&next.join("config.json").canonicalize()?)?;
    let capacity = cfg["max_position_embeddings"]
        .as_u64()
        .or_else(|| cfg["text_config"]["max_position_embeddings"].as_u64())
        .context("Fenêtre du modèle inconnue")?;
    ensure!(
        context <= capacity,
        "Fenêtre configurée trop grande pour ces poids"
    );
    if next == old {
        return Ok(());
    }
    app.arguments("mlx")?;
    let file = root.join(".text-model");
    let previous = if file.exists() {
        Some(fs::read(&file)?)
    } else {
        None
    };
    app.stop("mlx").await?;
    let result = async {
        replace(&file, args[0].as_bytes())?;
        app.start("mlx").await?;
        verify(&next).await?;
        ensure!(
            probe(true).await?["choices"][0]["message"]["content"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()),
            "Réponse vide"
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    if result.is_err() {
        if let Some(data) = previous {
            replace(&file, &data)?
        } else if file.exists() {
            fs::remove_file(file)?;
        }
        app.stop("mlx").await?;
        app.start("mlx").await?;
        verify(&old).await?;
    }
    result
}
#[test]
fn model_selection() {
    let d = tempfile::tempdir().unwrap();
    let root = &d.path().canonicalize().unwrap();
    let dir = root.join(LEGACY[1].1);
    fs::create_dir(&dir).unwrap();
    assert!(selected(root).is_err());
    for f in ["config.json", "a.safetensors"] {
        fs::write(dir.join(f), "").unwrap();
    }
    assert_eq!(selected(root).unwrap(), dir);
    let path = root.join(".text-model");
    for v in ["../bad", "standard", ""] {
        replace(&path, v.as_bytes()).unwrap();
        assert!(selected(root).is_err())
    }
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("bad", path).unwrap();
    assert!(selected(root).is_err());
}
#[test]
fn verify_optional_adapter() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/mlx/adapter.py");
    assert_eq!(
        format!("{:x}", Sha256::digest(fs::read(path).unwrap())),
        ADAPTER_SHA256
    );
}
