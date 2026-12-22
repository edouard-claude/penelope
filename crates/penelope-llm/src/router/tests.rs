/// #74 : un message trivial ne passe pas par le classifieur, une vraie demande oui.
#[test]
fn trivial_messages_skip_the_classifier() {
    for m in [
        "ok",
        "OK !",
        "merci",
        "Merci beaucoup",
        "salut",
        "bonjour",
        "d'accord",
        "ça marche",
        "oui",
        "non",
        "parfait, merci",
        "bonne nuit",
    ] {
        assert!(is_trivial(m), "« {m} » doit être trivial");
    }
    for m in [
        "et ensuite ?",
        "corrige le bug de facturation",
        "bonjour, où en est la facturation",
        "lis ~/notes.md",
        "regarde https://example.com",
        "ok mais avant ça, relis le ticket 4821 et dis-moi",
        "",
    ] {
        assert!(!is_trivial(m), "« {m} » ne doit pas être trivial");
    }

    // Routage : un message trivial part sur le modèle par défaut, sans classifieur.
    let r = router();
    let cfg = cfg();
    let d = r
        .route_deterministic(
            &cfg,
            &RouteInput {
                message: "merci !".into(),
                ..Default::default()
            },
        )
        .expect("décision sans classifieur");
    assert_eq!(d.reason, RouteReason::Trivial);
    assert_eq!(d.alias, r.default_decision(&cfg).alias);
    assert!(
        r.route_deterministic(
            &cfg,
            &RouteInput {
                message: "corrige le bug de facturation".into(),
                ..Default::default()
            }
        )
        .is_none(),
        "une vraie demande passe par le classifieur"
    );
}
use super::*;
use crate::catalog::ModelInfo;

fn cfg() -> Config {
    Config::sample(1)
}

fn router() -> Router {
    let c = Catalog::new();
    c.upsert(vec![
        ModelInfo::minimal("deepseek/deepseek-v4-pro", "openrouter", 256_000),
        ModelInfo::minimal("deepseek/deepseek-v4-flash", "openrouter", 128_000),
        ModelInfo::minimal("z-ai/glm-5.2", "openrouter", 200_000),
        ModelInfo::minimal("google/gemini-3.1-flash-image", "openrouter", 1_000_000),
    ]);
    Router::new(c)
}

#[test]
fn image_request_routes_to_image_model() {
    let d = router()
        .route_deterministic(
            &cfg(),
            &RouteInput {
                message: "génère une image de coucher de soleil".into(),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(d.reason, RouteReason::ImageGeneration);
}

/// #81 : une demande de code ou de rédaction n'est jamais envoyée au modèle d'image.
#[test]
fn only_an_explicit_image_request_goes_to_the_image_model() {
    let r = router();
    let routed = |m: &str| {
        r.route_deterministic(
            &cfg(),
            &RouteInput {
                message: m.into(),
                ..Default::default()
            },
        )
        .map(|d| d.reason)
    };
    for m in [
        "génère un script de déploiement",
        "régénère les tests",
        "génère le rapport de la semaine",
        "illustre ta réponse par un exemple",
        "illustre par un exemple",
        "dessine l'architecture en ASCII",
        "dessine-moi l'architecture en ASCII",
        "fais une image docker de l'appli",
        "génère une image du fichier `schema.png` depuis le code",
    ] {
        assert_eq!(routed(m), None, "{m} : le classifieur décide");
    }
    for m in [
        "génère une image d'un chat",
        "Crée une image de coucher de soleil",
        "fais-moi un dessin de phare",
        "generate an image of a cat on a roof",
        "draw me a picture of the sea",
    ] {
        assert_eq!(routed(m), Some(RouteReason::ImageGeneration), "{m}");
    }
}

#[test]
fn step_model_wins_over_everything() {
    let d = router()
        .route_deterministic(
            &cfg(),
            &RouteInput {
                message: "génère une image d'un chat".into(),
                step_model: Some("reasoning".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(d.reason, RouteReason::StepModel);
    assert_eq!(d.model_id, "openrouter:z-ai/glm-5.2");
}

#[test]
fn step_role_selects_its_alias() {
    let d = router()
        .route_deterministic(
            &cfg(),
            &RouteInput {
                role: Some("code".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(d.alias, "reasoning");
    assert_eq!(d.reason, RouteReason::Role);
}

#[test]
fn a_pinned_model_beats_sticky_and_classifier_but_not_images() {
    let pinned = StickyModel {
        alias: "reasoning".into(),
        model_id: "openrouter:z-ai/glm-5.2".into(),
    };
    let input = RouteInput {
        message: "ok vas-y".into(),
        pinned: Some(pinned.clone()),
        sticky: Some(StickyModel {
            alias: "main".into(),
            model_id: "openrouter:deepseek/deepseek-v4-pro".into(),
        }),
        ..Default::default()
    };
    let d = router().route_deterministic(&cfg(), &input).unwrap();
    assert_eq!(d.reason, RouteReason::Pinned);
    assert_eq!(d.alias, "reasoning");

    let mut no_classifier = cfg();
    no_classifier.models.routing.classifier = false;
    let d = router()
        .route_deterministic(&no_classifier, &input)
        .unwrap();
    assert_eq!(d.reason, RouteReason::Pinned);

    let image = RouteInput {
        message: "dessine-moi une image d'un phare au crépuscule".into(),
        ..input
    };
    let d = router().route_deterministic(&cfg(), &image).unwrap();
    assert_eq!(d.reason, RouteReason::ImageGeneration);
}

/// CA 10 : le modèle est collant, un changement n'a lieu qu'aux frontières.
#[test]
fn ca_10_1_sticky_model_survives_until_a_boundary() {
    let r = router();
    let sticky = StickyModel {
        alias: "main".into(),
        model_id: "openrouter:deepseek/deepseek-v4-pro".into(),
    };
    let input = RouteInput {
        message: "une question quelconque".into(),
        sticky: Some(sticky.clone()),
        ..Default::default()
    };
    let d = r.route_deterministic(&cfg(), &input).unwrap();
    assert_eq!(d.reason, RouteReason::Sticky);
    assert_eq!(d.model_id, sticky.model_id);

    // À la frontière, le classifieur reprend la main.
    let at_boundary = RouteInput {
        at_boundary: true,
        ..input
    };
    assert!(r.route_deterministic(&cfg(), &at_boundary).is_none());
}

/// CA 10 : un classifieur mocké `high` route vers `reasoning`.
#[test]
fn ca_10_2_high_complexity_routes_to_reasoning() {
    let d = router().route_with_classification(
        &cfg(),
        &Classification {
            complexity: Complexity::High,
            needs_tools: true,
            domain: "architecture".into(),
        },
    );
    assert_eq!(d.alias, "reasoning");
    assert_eq!(d.model_id, "openrouter:z-ai/glm-5.2");
    let d = router().route_with_classification(
        &cfg(),
        &Classification {
            complexity: Complexity::Low,
            needs_tools: false,
            domain: String::new(),
        },
    );
    assert_eq!(d.alias, "fast");
}

#[test]
fn classifier_output_is_schema_validated() {
    let s = classifier_schema();
    let good = serde_json::json!({"complexity":"high","needs_tools":true,"domain":"x"});
    assert!(penelope_kernel::schema::validate(&s, &good).is_empty());
    let bad = serde_json::json!({"complexity":"enorme"});
    assert!(!penelope_kernel::schema::validate(&s, &bad).is_empty());
}

/// CA 10 : une panne simulée du provider déclenche le repli.
#[test]
fn ca_10_3_fallback_chain_is_used_on_transient_failure() {
    let r = router();
    let chain = r.fallback_chain(&cfg(), "main");
    assert_eq!(chain.len(), 1);
    assert_eq!(chain[0].alias, "fast");
    assert_eq!(chain[0].reason, RouteReason::Fallback);

    assert!(Router::should_fallback(&LlmError::transient("503")));
    assert!(Router::should_fallback(&LlmError::new(
        LlmErrorKind::RateLimited,
        "429"
    )));
    assert!(
        !Router::should_fallback(&LlmError::new(LlmErrorKind::BadRequest, "schéma")),
        "une requête malformée ne doit pas déclencher de repli"
    );
    assert!(
        !Router::should_fallback(&LlmError::context_length("trop long")),
        "un dépassement de contexte se règle par compaction, pas par repli"
    );
}

/// #332 : un profil dont les étages sont vides n'appelle pas le classifieur, tout passe
/// par le principal ; une chaîne de repli se lit dans le profil actif.
#[test]
fn a_profile_without_tiers_skips_the_classifier() {
    let r = router();
    let mut c = cfg();
    let p = penelope_kernel::config::ModelProfile {
        primary: "reasoning".into(),
        fallback: [("reasoning".to_string(), vec!["fast".to_string()])].into(),
        ..Default::default()
    };
    c.models.profiles.insert("x".into(), p);
    c.models.profile = "x".into();
    let d = r
        .route_deterministic(
            &c,
            &RouteInput {
                message: "explique-moi la relativité générale en détail".into(),
                ..Default::default()
            },
        )
        .expect("aucun classifieur à appeler");
    assert_eq!(
        (d.alias.as_str(), d.reason),
        ("reasoning", RouteReason::Default)
    );
    let chain = r.fallback_chain(&c, "reasoning");
    assert_eq!(chain.len(), 1);
    assert_eq!(chain[0].alias, "fast");
}

#[test]
fn alias_validation_rejects_unknown_models() {
    let r = router();
    let mut c = cfg();
    r.validate_alias(&c, "main").unwrap();
    assert!(r.validate_alias(&c, "inexistant").is_err());
    c.models
        .aliases
        .insert("main".into(), "openrouter:pas/au/catalogue".into());
    let e = r.validate_alias(&c, "main").unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::UnknownModel);
}

#[test]
fn tool_support_follows_the_catalog() {
    let c = Catalog::new();
    let mut sans = ModelInfo::minimal("vieux/modele", "openrouter", 8192);
    sans.supported_parameters.clear();
    c.upsert(vec![
        ModelInfo::minimal("moderne/modele", "openrouter", 128_000),
        sans,
    ]);
    let r = Router::new(c);
    assert_eq!(r.supports_tools("vieux/modele"), Some(false));
    assert_eq!(r.supports_tools("moderne/modele"), Some(true));
    assert_eq!(r.supports_tools("inconnu/modele"), None);
}

#[test]
fn classifier_disabled_falls_back_to_default() {
    let mut c = cfg();
    c.models.routing.classifier = false;
    let d = router()
        .route_deterministic(&c, &RouteInput::default())
        .unwrap();
    assert_eq!(d.reason, RouteReason::Default);
    assert_eq!(d.alias, "main");
}

fn hybrid_config() -> Config {
    let mut cfg = Config::sample(42);
    cfg.providers.local.enabled = true;
    cfg.models.routing.hybrid = Some(penelope_kernel::config::HybridRouting {
        mode: penelope_kernel::config::HybridMode::Balanced,
        local: "local:assistant".into(),
        cloud: "openrouter:vendor/think".into(),
        local_chars: 30,
        local_ms: 1000,
        max_usd_per_million: 3.0,
    });
    cfg.validate().unwrap();
    cfg
}

#[test]
fn hybrid_requires_both_prices_and_a_recent_matching_latency_sample() {
    let cfg = hybrid_config();
    let cat = Catalog::new();
    let router = Router::new(cat.clone());
    let pick = |msg: &str, interactive| {
        router
            .hybrid(
                &cfg,
                &RouteInput {
                    message: msg.into(),
                    ..Default::default()
                },
                interactive,
            )
            .unwrap()
            .reason
    };
    let long = "Analyse en détail la cohérence de cette architecture";
    assert_eq!(pick(long, true), RouteReason::LocalPrice);
    let mut model = ModelInfo::minimal("vendor/think", "vendor", 8192);
    model.price_prompt = 1e-6;
    for price in [0.0, 4e-6, f64::NAN] {
        model.price_completion = price;
        cat.upsert(vec![model.clone()]);
        assert_eq!(pick(long, true), RouteReason::LocalPrice);
    }
    model.price_completion = 2e-6;
    cat.upsert(vec![model]);
    assert_eq!(pick(long, true), RouteReason::CloudLength);
    assert_eq!(pick(long, false), RouteReason::LocalTask);
    let short = "Liste mes rendez-vous";
    cat.observe_local("local:other", std::time::Duration::from_secs(2));
    assert_eq!(pick(short, true), RouteReason::LocalTask);
    cat.observe_local("local:assistant", std::time::Duration::from_secs(2));
    assert_eq!(pick(short, true), RouteReason::CloudLatency);
    assert_eq!(pick("merci", true), RouteReason::LocalTask);
    cat.observe_local("local:assistant", std::time::Duration::from_millis(100));
    assert_eq!(pick(short, true), RouteReason::LocalTask);
}

#[test]
fn strict_local_overrides_a_remote_pin_and_rejects_remote_endpoints() {
    let mut cfg = hybrid_config();
    cfg.models.routing.hybrid.as_mut().unwrap().mode =
        penelope_kernel::config::HybridMode::LocalOnly;
    let router = Router::new(Catalog::new());
    let input = RouteInput {
        pinned: Some(StickyModel {
            alias: "main".into(),
            model_id: "openrouter:vendor/think".into(),
        }),
        ..Default::default()
    };
    assert_eq!(
        router.hybrid(&cfg, &input, true).unwrap().model_id,
        "local:assistant"
    );
    for url in [
        "https://example.org:8080/v1",
        "http://127.0.0.1:8080@example.org/v1",
        "http://192.168.1.1:1234/v1",
        "http://0.0.0.0:80/v1",
    ] {
        cfg.providers.local.base_url = url.into();
        assert!(cfg.validate().is_err(), "{url}");
    }
    cfg.providers.local.base_url = "http://[::1]:8080/v1".into();
    cfg.validate().unwrap();
    let mut extra = cfg.providers.local.clone();
    extra.models = vec!["assistant".into()];
    extra.base_url = "https://example.org/v1".into();
    cfg.providers.extra.insert("remote".into(), extra);
    assert!(cfg.validate().is_err());
}

#[test]
fn hybrid_toml_round_trip_and_missing_cloud_secret() {
    let mut cfg = hybrid_config();
    for mode in [
        penelope_kernel::config::HybridMode::Balanced,
        penelope_kernel::config::HybridMode::LocalOnly,
    ] {
        cfg.models.routing.hybrid.as_mut().unwrap().mode = mode;
        let parsed = Config::from_toml(&cfg.to_toml().unwrap()).unwrap();
        assert_eq!(parsed.models.routing.hybrid.as_ref().unwrap().mode, mode);
        let set = crate::build_providers(
            &parsed,
            &penelope_platform::MemorySecretStore::new(),
            Catalog::new(),
            None,
        )
        .unwrap();
        assert!(set.resolve_loopback("local:assistant").is_ok());
        assert!(set.resolve_loopback("openrouter:vendor/think").is_err());
        assert!(set.openrouter.is_none());
    }
    let secrets =
        penelope_platform::MemorySecretStore::with(&[("openrouter_api_key", "test-only")]);
    let set = crate::build_providers(&cfg, &secrets, Catalog::new(), None).unwrap();
    assert!(set.openrouter.is_none());
    let mut legacy = Config::sample(42);
    legacy.providers.local.enabled = true;
    legacy.providers.local.base_url = "https://example.org/v1".into();
    let cached = crate::build_providers(&legacy, &secrets, Catalog::new(), None).unwrap();
    assert!(cached.resolve_loopback("local:assistant").is_err());
}
