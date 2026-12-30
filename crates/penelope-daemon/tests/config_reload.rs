//! #313 : `config reload` reconstruit les fournisseurs, comme `config set` ; sans cela, un
//! `[providers.codex]` édité à la main n'était lu qu'au redémarrage.

use penelope_app::services::Services;
use penelope_daemon::rpc::Rpc;
use penelope_daemon::runtime::Daemon;
use penelope_kernel::api::{RpcRequest, method};
use penelope_kernel::clock::TestClock;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn config_reload_rebuilds_the_providers() {
    let dir = tempfile::tempdir().unwrap();
    let clock: penelope_kernel::clock::SharedClock = Arc::new(TestClock::default());
    let s = Arc::new(
        Services::for_tests(dir.path().to_path_buf(), clock)
            .await
            .unwrap(),
    );
    let core = Daemon::from_services(s.clone()).core;
    let rpc = Rpc::new(core.clone());
    s.platform
        .secrets
        .set("openrouter_api_key", "sk-or-test-0123456789")
        .unwrap();
    s.publish_config("test", |cfg| {
        cfg.providers.local.enabled = true;
        cfg.providers.local.base_url = "http://127.0.0.1:8080/v1".into();
        Ok(vec!["providers.local.enabled".into()])
    })
    .unwrap();
    assert!(core.provider_for("openrouter:a/b").await.is_err());
    assert!(core.provider_for("local:assistant").await.is_ok());
    let mut edited = (*s.config.config()).clone();
    edited.providers.local.enabled = false;
    std::fs::write(s.config.path(), edited.to_toml().unwrap()).unwrap();
    assert!(core.provider_for("local:assistant").await.is_ok());

    let reloaded = rpc
        .handle(RpcRequest::new(1, method::CONFIG_RELOAD, json!({})))
        .await;
    assert!(reloaded.error.is_none(), "{:?}", reloaded.error);
    assert!(core.provider_for("openrouter:a/b").await.is_err());
    assert!(core.provider_for("local:assistant").await.is_err());
}

#[tokio::test]
async fn personal_embedding_uses_local_provider_without_shared_cache() {
    use penelope_app::personal::command;
    let dir = tempfile::tempdir().unwrap();
    let s = Arc::new(
        Services::for_tests(dir.path().to_owned(), Arc::new(TestClock::default()))
            .await
            .unwrap(),
    );
    let core = Daemon::from_services(s.clone()).core;
    let model = Arc::new(penelope_llm::mock::MockProvider::new());
    model.set_embedder(Some(Arc::new(|t| match t {
        "train" => vec![1., 0.],
        "chemin de fer" => vec![0.85, 0.15],
        _ => vec![0., 1.],
    })));
    core.set_provider_override(model);
    s.publish_config("test", |cfg| {
        cfg.providers.local.enabled = true;
        cfg.providers.local.base_url = "http://127.0.0.1:8080/v1".into();
        cfg.models
            .aliases
            .insert("vecteur".into(), "local:demo".into());
        cfg.models
            .roles
            .insert("embedding".into(), "vecteur".into());
        cfg.memory.recall_timeout_ms = 1500;
        Ok(vec![
            "providers.local.enabled".into(),
            "models.roles.embedding".into(),
        ])
    })
    .unwrap();
    let id = s
        .sessions
        .create(penelope_kernel::session::SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    command(&s, &id, "déclarer fact trajet chemin de fer")
        .await
        .unwrap();
    let r = command(&s, &id, "chercher train").await.unwrap();
    assert_eq!(r["recall"]["semantic"], true);
    assert_eq!(r["recall"]["rows"][0]["excerpt"], "chemin de fer");
    command(&s, &id, "oublier 1 CONFIRMER").await.unwrap();
    assert_eq!(
        command(&s, &id, "chercher train").await.unwrap()["recall"]["rows"],
        json!([])
    );
    s.store
        .read(|c| {
            assert!(!c.prepare("SELECT 1 FROM embeddings_cache")?.exists([])?);
            Ok(())
        })
        .await
        .unwrap();
}
