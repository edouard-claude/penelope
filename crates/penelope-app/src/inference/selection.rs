//! La sélection ne donne jamais un droit. Un ticket lie le choix aux seuls
//! mots entrés par le propriétaire avant mise en file, sans recopier le texte.
use super::*;

pub(super) struct Ticket {
    digest: String,
    pub expires: i64,
    pub generation: u64,
    pub(super) route: Value,
}
fn key(sid: &str) -> String {
    format!("inference.choice.{sid}")
}
pub(super) fn private_key(project: &str) -> String {
    format!("inference.private.{}", canonical_hash(&json!(project)))
}
pub(super) async fn mode(s: &Services, sid: &str) -> Result<String> {
    let mode = s.kv_get(&key(sid)).await?.unwrap_or_default();
    if s.config.config().local_only() && !mode.starts_with("alias:") {
        return Ok("mlx".into());
    }
    // Les anciens profils ne peuvent introduire de choix distant implicite.
    let cfg = s.config.config();
    if mode.is_empty()
        && cfg.models.routing.hybrid.is_some()
        && let Some(alias) = cfg.models.active().overrides.get("chat_default")
        && cfg
            .models
            .aliases
            .get(alias)
            .is_some_and(|m| cfg.loopback_model(m))
        && crate::model_route::conversation_aliases(&cfg).contains(alias)
    {
        return Ok(format!("alias:{alias}"));
    }
    Ok(mode)
}
pub(super) async fn persist(s: &Services, sid: &str, mode: &str) -> Result<()> {
    let id = sid.to_owned();
    let mode = mode.to_owned();
    s.store
        .write(move |tx| {
            penelope_store::kv_set(tx, &format!("inference.rev.{id}"), &Ulid::new().to_string())?;
            penelope_store::kv_set(tx, &key(&id), &mode)?;
            if mode == "mlx" {
                tx.execute(
                    "DELETE FROM kv WHERE k=?1",
                    [format!("inference.mission.{id}")],
                )?;
            }
            Ok(())
        })
        .await?;
    Ok(())
}
pub(super) async fn revision(s: &Services, sid: &str) -> Result<String> {
    Ok(s.kv_get(&format!("inference.rev.{sid}"))
        .await?
        .unwrap_or_default())
}
pub(super) async fn binding(s: &Services, sid: &str) -> Result<(String, String)> {
    let session = s.sessions.require(sid).await?;
    let binding = s
        .kv_get(&project_key(sid))
        .await?
        .map(|v| serde_json::from_str::<Value>(&v))
        .transpose()?;
    let project = match binding.as_ref().and_then(|v| v.get("project")) {
        Some(Value::String(name)) => name.clone(),
        Some(Value::Null) => "personal".into(),
        None if binding.is_none() => session.workspace.unwrap_or_else(|| "personal".into()),
        _ => anyhow::bail!("projet inconnu"),
    };
    Ok((project.clone(), canonical_hash(&json!([project, binding]))))
}

pub(super) async fn select(s: &Services, sid: &str, which: &str, p: &mut Preference) -> Result<()> {
    if let Some(alias) = which.strip_prefix("alias:") {
        let cfg = s.config.config();
        ensure!(
            crate::model_route::conversation_aliases(&cfg)
                .iter()
                .any(|a| a == alias),
            "alias réservé"
        );
        ensure!(
            cfg.models
                .aliases
                .get(alias)
                .is_some_and(|m| cfg.loopback_model(m)),
            "alias local inconnu"
        );
        persist(s, sid, which).await?;
        *p = Preference::default();
        return Ok(());
    }
    if which.starts_with("codex") {
        plan::session(s)?;
        *p = Preference::default();
        if which == "codex-once" {
            p.next = Some((s.clock.now_ms() + 120_000, "codex-once"));
        } else {
            persist(s, sid, which).await?;
        }
        return Ok(());
    }
    if which == "private" {
        let (project, _) = binding(s, sid).await?;
        s.kv_set(&private_key(&project), "1").await?;
        persist(s, sid, "mlx").await?;
    } else if which.starts_with("mission") {
        let id = crate::mission::read(s, sid)
            .await?
            .filter(|m| m.live())
            .and_then(|m| m.public_id())
            .context("mission inactive")?;
        if which == "mission" {
            catalog_refresh::endpoint(s)?;
        }
        let registration = if which == "mission-codex" {
            Some(plan::session(s)?)
        } else {
            None
        };
        let current = mode(s, sid).await?;
        persist(s, sid, &current).await?;
        s.kv_set(
            &format!("inference.mission.{sid}"),
            &json!({"id":id,"remote":which!="mission-local","registration":registration})
                .to_string(),
        )
        .await?;
    } else {
        if !matches!(which, "ask" | "refuse") {
            catalog_refresh::endpoint(s)?;
        }
        if which != "single" {
            persist(s, sid, which).await?;
        }
    }
    *p = Preference::default();
    if which == "single" {
        p.next = Some((s.clock.now_ms() + 120_000, "single"));
    }
    Ok(())
}
pub(super) async fn mission(s: &Services, sid: &str) -> Result<Value> {
    Ok(s.kv_get(&format!("inference.mission.{sid}"))
        .await?
        .map(|raw| serde_json::from_str(&raw))
        .transpose()?
        .unwrap_or_default())
}
pub(super) async fn stage(
    s: &Services,
    sid: &str,
    p: &mut Preference,
    mode: &str,
    text: &str,
) -> Result<()> {
    let mode = p.next.take().map_or(mode, |(_, choice)| choice);
    if !matches!(
        mode,
        "dialogue" | "single" | "codex" | "codex-once" | "auto" | "auto-tools"
    ) {
        return Ok(());
    }
    let cfg = s.config.config();
    let h = cfg
        .models
        .routing
        .hybrid
        .as_ref()
        .context("mode hybride absent")?;
    ensure!(!cfg.local_only(), "local_only");
    ensure!(p.pending.len() < 32, "file d’inférence pleine");
    let digest = canonical_hash(&json!(text));
    let generation = s.config.generation();
    let expires = s.clock.now_ms() + 120_000;
    let (_, binding) = binding(s, sid).await?;
    let (model, registration) = if mode.starts_with("codex") {
        (
            h.chatgpt.as_ref().context("Codex indisponible")?,
            Some(plan::session(s)?),
        )
    } else {
        (&h.cloud, None)
    };
    let route = json!({"registration":registration,"binding":binding,"mode":mode,"revision":revision(s,sid).await?,"generation":generation,"expires":expires,"model":model,"digest":digest});
    p.pending.push(Ticket {
        digest,
        expires,
        generation,
        route,
    });
    Ok(())
}
pub(crate) async fn attach_voice(s: &Services, sid: &str, payload: &mut Value) -> Result<()> {
    let selected = mode(s, sid).await?;
    if matches!(selected.as_str(), "dialogue" | "codex") {
        let mut p = Preference::default();
        stage(
            s,
            sid,
            &mut p,
            &selected,
            payload["text"].as_str().context("transcription absente")?,
        )
        .await?;
        if let Some(t) = p.pending.pop() {
            payload["inference"] = t.route;
        }
    }
    Ok(())
}

pub async fn attach(s: &Services, sid: &str, payload: &mut Value) {
    let mut p = s
        .inference
        .preference(sid, s.clock.now_ms(), s.config.generation())
        .await;
    if p.pending.is_empty() {
        return;
    }
    let text = payload["text"].as_str().unwrap_or_default();
    let digest = canonical_hash(&json!(
        penelope_observe::injection::composed_request(text).unwrap_or(text)
    ));
    if let Some(i) = p.pending.iter().position(|t| t.digest == digest) {
        payload["inference"] = p.pending.remove(i).route;
    }
}
pub(super) async fn describe(
    s: &Services,
    sid: &str,
    mode: &str,
    status: &mut Value,
) -> Result<String> {
    let cfg = s.config.config();
    let Some(h) = &cfg.models.routing.hybrid else {
        return Ok("Profil".into());
    };
    let m = mission(s, sid).await?;
    let available = !cfg.local_only() && catalog_refresh::endpoint(s).is_ok();
    status["openrouter"] = json!(available);
    let using_plan = mode.starts_with("codex");
    let plan_quote = if !cfg.local_only() && h.chatgpt.is_some() {
        plan::quote(s, sid, "?").await.ok()
    } else {
        None
    };
    let plan_status = if let Some(q) = &plan_quote {
        status["chatgpt"] = json!({"model":q.model,"window":q.window});
        "connecté, quota du forfait"
    } else if !cfg.local_only() && h.chatgpt.is_some() {
        "vérifier model auth chatgpt --status"
    } else {
        "indisponible"
    };
    let quote = if using_plan {
        plan_quote
    } else if available {
        quote(s, sid, "?").await.ok()
    } else {
        None
    };
    let grants = h
        .grants
        .iter()
        .filter(|g| {
            quote.as_ref().is_some_and(|q| {
                q.project == g.project
                    && q.model == g.model
                    && q.base == g.endpoint
                    && q.ceiling <= g.max_call_usd
            }) && g.mission.is_none()
                && g.session.as_deref().is_none_or(|id| id == sid)
                && g.expires_ms > s.clock.now_ms()
        })
        .collect::<Vec<_>>();
    let grant = grants.len() == 1;
    if grant {
        let g = grants[0];
        status["permissions"] = json!({"history":g.history,"transcripts":g.transcripts,"tools":g.tools,"results":g.results,"expires_ms":g.expires_ms,"max_call_usd":g.max_call_usd,"fallback":g.fallback,"children":g.children,"autonomous":g.autonomous});
    }
    if let Some(q) = quote {
        status["remote_window"] = json!(q.window);
        status["remote_ceiling_usd"] = json!(q.ceiling);
        status["remote_parameters"] = q.parameters;
        if matches!(
            mode,
            "dialogue" | "single" | "export" | "codex" | "codex-once"
        ) {
            status["window"] = json!(q.window);
        }
    }
    let locals: Vec<_> = crate::model_route::conversation_aliases(&cfg)
        .into_iter()
        .filter(|a| {
            cfg.models
                .aliases
                .get(a)
                .is_some_and(|m| cfg.loopback_model(m))
        })
        .collect();
    status["local_aliases"] = json!(locals);
    let choice = match mode {
        "codex" => "Dialogue ChatGPT",
        "codex-once" => "ChatGPT pour un tour",
        "dialogue" => "Dialogue distant",
        "single" => "Dialogue pour un tour",
        "auto" => "Auto",
        "auto-tools" => "Auto avec outils",
        "ask" => "Demander avant repli",
        "refuse" => "Local sans attente",
        "export" => "Export avec aperçu",
        _ => "Local",
    };
    let live = crate::mission::read(s, sid)
        .await?
        .filter(|m| m.live())
        .and_then(|m| m.public_id());
    let task = match m["remote"]
        .as_bool()
        .filter(|_| live.as_deref().is_some_and(|id| m["id"] == id))
    {
        Some(true) if m["registration"].is_string() => "Codex",
        Some(true) => "OpenRouter",
        Some(false) => "MLX",
        None => "défaut",
    };
    let cloud = if using_plan {
        "hors sélection"
    } else if !available {
        "interdit"
    } else if !grant {
        "droit, tarif ou budget à vérifier"
    } else {
        "droit valide, accès réseau et clé non testés"
    };
    status["dialogue"] = json!((available || using_plan) && grant);
    status["route"] = json!(mode);
    status["mission"] = json!(task);
    let why = s
        .kv_get(&crate::model_route::last_model_why_key(sid))
        .await?
        .unwrap_or_default();
    let spent = s.budget.spent_session(sid).await?;
    let aliases = locals.join(", ");
    let window = status["window"]
        .as_u64()
        .map_or_else(|| "inconnu".to_string(), |n| n.to_string());
    Ok(format!(
        "{choice} · MLX {} · OpenRouter {} ({cloud}) · Codex {plan_status} · alias {aliases} · contexte {window} · mission {task} · {spent:.4} USD · {why}",
        h.local, h.cloud
    ))
}
