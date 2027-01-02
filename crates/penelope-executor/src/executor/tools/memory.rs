//! Mémoire, intentions et historique.

use super::*;

/// Plafond, en caractères, d'une valeur textuelle d'argument rendue par `history_expand` :
/// une commande, un chemin ou une requête tiennent ; le corps d'un `fs_write` est coupé,
/// le fichier se relit.
const EXPAND_ARGUMENT_CHARS: usize = 1_500;

/// Un message relu par `history_expand` : son texte et, s'il en porte, ses appels d'outils
/// (`appels`, nom et arguments). Jusqu'à #300 seul le texte était rendu : un message
/// assistant qui n'était qu'un `shell_exec` se relisait vide, et la commande lancée la
/// veille passait pour perdue.
pub(crate) fn expanded_message(e: &penelope_context::Entry) -> Value {
    let mut v = json!({
        "seq": e.seq,
        "role": e.message.role.as_str(),
        "texte": e.message.text(),
    });
    if !e.message.tool_calls.is_empty() {
        let calls: Vec<Value> = e
            .message
            .tool_calls
            .iter()
            .map(|c| {
                json!({
                    "outil": c.name,
                    "arguments": truncate_strings(
                        &penelope_observe::redact::redact_json(&c.arguments),
                        EXPAND_ARGUMENT_CHARS,
                    ),
                })
            })
            .collect();
        v["appels"] = json!(calls);
    }
    v
}

/// Coupe les chaînes d'une valeur JSON au-delà de `max` caractères, structure gardée.
fn truncate_strings(v: &Value, max: usize) -> Value {
    match v {
        Value::String(s) => match s.char_indices().nth(max) {
            Some((i, _)) => Value::String(format!(
                "{}… [tronqué : {} caractères]",
                &s[..i],
                s.chars().count()
            )),
            None => v.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(|x| truncate_strings(x, max)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), truncate_strings(x, max)))
                .collect(),
        ),
        _ => v.clone(),
    }
}

impl NativeToolExecutor {
    async fn memory_get(&self, args: &Value) -> ToolResult<Value> {
        let s = &self.services;
        if b_arg(args, "historique").unwrap_or(false) {
            return Ok(s.memory.timeline(&str_arg(args, "uid")?).await?);
        }
        let mut entries = match args.get("uid").and_then(|v| v.as_str()) {
            Some(uid) => s
                .memory
                .get(uid)
                .await?
                .into_iter()
                .filter(|e| e.retired_at.is_none())
                .collect(),
            None => s.memory.by_slug(&str_arg(args, "slug")?).await?,
        };
        // Un document ingéré se lit par passages, encadrés s'ils ne sont pas fiables.
        const MAX_PASSAGES: usize = 40;
        let total = entries.len();
        entries.truncate(MAX_PASSAGES);
        for e in entries.iter_mut() {
            if e.etype == penelope_memory::ingest::SOURCE_ETYPE
                && s.memory.origin_of(&e.uid).await? != Some(penelope_memory::Origin::Owner)
            {
                e.text = penelope_memory::provenance::frame_untrusted(&e.text, &e.file);
            }
        }
        Ok(if args.get("uid").is_some() {
            serde_json::to_value(entries.into_iter().next()).unwrap_or_default()
        } else {
            json!({
                "entrees": entries,
                "total": total,
                "tronque": total > MAX_PASSAGES,
            })
        })
    }

    /// Mémoire.
    pub(super) async fn memory_tools(
        &self,
        name: &str,
        args: &Value,
        _cancel: &penelope_llm::CancelToken,
    ) -> ToolResult<ToolOutcome> {
        let s = &self.services;
        if s.personal()
            .scope(&self.env.session_id)
            .await?
            .key()
            .starts_with("p:")
        {
            return Err(ToolError::Denied(
                "Coffre global hors du projet. Consulter /projet :chercher dans le fil.".into(),
            ));
        }
        let cfg = s.config.config();

        let v = match name {
            "mem_search" => {
                let filter = penelope_memory::SearchFilter {
                    level: args
                        .get("level")
                        .and_then(|v| v.as_str())
                        .and_then(penelope_memory::Level::parse),
                    projet: args
                        .get("projet")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    include_episodic: b_arg(args, "include_episodic").unwrap_or(false),
                    // Recherche explicite : les documents ingérés en font partie, encadrés.
                    include_untrusted: true,
                    slug: args.get("slug").and_then(|v| v.as_str()).map(String::from),
                    limit: u_arg(args, "limit").unwrap_or(10),
                    ..Default::default()
                };
                let query = str_arg(args, "query")?;
                let vector = match &self.orchestrator {
                    Some(o) => o.embed_query(&query).await,
                    None => None,
                };
                let hits = s.memory.search(&query, vector, &filter, &[]).await?;
                // Rien trouvé : le périmètre et ce qui en sort, jamais un silence (issue #15).
                if hits.is_empty() {
                    return Ok(ToolOutcome::ok(
                        penelope_vault::vault_inventory::empty_search_note(s).await,
                    ));
                }
                // Retour d'usage (issues #37 et #105) : trouvé par une recherche, donc
                // servi ; utile si la réponse d'une conversation le reprend.
                let in_chat = matches!(
                    s.sessions.get(&self.env.session_id).await,
                    Ok(Some(ref x)) if x.kind == penelope_kernel::session::SessionKind::Chat
                );
                let uids: Vec<String> = hits.iter().map(|h| h.entry.uid.clone()).collect();
                penelope_vault::usage_feedback::served(
                    s,
                    &self.env.session_id,
                    in_chat,
                    &uids,
                    &query,
                )
                .await;
                let mut out = Vec::new();
                for h in &hits {
                    let untrusted = h.entry.etype == penelope_memory::ingest::SOURCE_ETYPE
                        && s.memory.origin_of(&h.entry.uid).await?
                            != Some(penelope_memory::Origin::Owner);
                    let texte = if untrusted {
                        penelope_memory::provenance::frame_untrusted(&h.entry.text, &h.entry.file)
                    } else {
                        h.entry.text.clone()
                    };
                    out.push(json!({
                        "uid": h.entry.uid, "texte": texte,
                        "niveau": h.entry.level.as_str(), "fichier": h.entry.file,
                        "type": h.entry.etype,
                        "score": (h.score * 1000.0).round() / 1000.0,
                    }));
                }
                json!(out)
            }
            "mem_neighbors" => penelope_vault::concepts::neighbors(s, &str_arg(args, "slug")?)
                .await
                .map_err(|e| ToolError::Other(e.to_string()))?,
            "mem_get" => self.memory_get(args).await?,
            "mem_note" => {
                let ctype = penelope_memory::CandidateType::parse(&str_arg(args, "type")?)
                    .ok_or_else(|| ToolError::Invalid("type inconnu".into()))?;
                let trust = self.turn_trust().await?;
                let citation = args.get("citation").and_then(|v| v.as_str());
                let raw = str_arg(args, "texte")?;
                let quote = trust.said(&raw, citation);
                let external = quote.is_none() && trust.is_contaminated();
                // Un tiers ne peut rien déposer dans le magasin de secrets.
                let texte = if external {
                    raw
                } else {
                    penelope_vault::secret_shelf::shelve(s, &raw)
                        .map_err(ToolError::Denied)?
                        .0
                };
                penelope_vault::vault_ops::write_filter(&texte).map_err(ToolError::Denied)?;
                let mut c = penelope_memory::Candidate::new(
                    ctype,
                    &texte,
                    penelope_memory::Origin::Agent,
                    "interactive",
                    &s.clock.now_rfc3339(),
                )
                .in_session(&self.env.session_id);
                if let Some(q) = &quote {
                    // La phrase part au modèle de tri : un secret n'y passe pas en clair.
                    c = c.said_by_owner(&penelope_observe::redact::redact(q));
                } else if external {
                    c = c.awaiting_confirmation(&trust.sources());
                }
                let origin = c.origin;
                if let Some(i) = u_arg(args, "importance") {
                    c = c.with_importance(i.clamp(1, 10) as u8);
                }
                if let Some(q) = args.get("quand").and_then(|v| v.as_str()) {
                    let w = penelope_memory::When::parse(q).map_err(ToolError::Invalid)?;
                    c = c.with_when(w);
                }
                let n = s
                    .candidates
                    .record(vec![c], cfg.memory.review_max_candidates.max(1))
                    .await?;
                json!({
                    "noted": n == 1,
                    "origine": origin.as_str(),
                    "remarque": match (citation, quote.as_deref()) {
                        _ if external => "source externe, en attente de confirmation dans `mem candidates`. Exclu du rêve. Demande au propriétaire de reformuler précisément ce qu'il souhaite retenir.",
                        (Some(c), Some(q)) if c == q => "citation vérifiée : consolidé comme une règle du propriétaire au prochain rêve",
                        (_, Some(_)) => "repris d'une phrase du propriétaire de ce tour : consolidé comme sa parole au prochain rêve",
                        (Some(_), None) => "citation absente ou sans rapport avec la note, soumise au tri comme déduction de l’agent",
                        (None, None) => "consolidé lors du prochain rêve",
                    },
                })
            }
            "mem_remember" => {
                // Un niveau inconnu tombait en silence dans `notes.md`, qui n'est pas
                // injecté d'office : la préférence semblait notée et ne servait pas (#224).
                let level = match str_arg(args, "niveau")?.as_str() {
                    "profil" => penelope_memory::Level::Profil,
                    "coeur" => penelope_memory::Level::Coeur,
                    "projet" => penelope_memory::Level::Projet,
                    "cure" => penelope_memory::Level::Cure,
                    other => {
                        return Err(ToolError::Invalid(format!(
                            "niveau inconnu « {other} » : profil, coeur, projet ou cure"
                        )));
                    }
                };
                let texte = str_arg(args, "texte")?;
                // L'entrée est signée de qui l'a dite (#447) : du propriétaire s'il l'a
                // dite dans ce tour, de l'agent sinon. Une session qui a lu une source
                // externe n'écrit rien ici hors des mots du propriétaire : ce
                // niveau est injecté d'office.
                let trust = self.turn_trust().await?;
                let origin = trust.origin_of(&texte);
                if !origin.can_be_promoted() {
                    return Err(ToolError::Denied(format!(
                        "cette session a lu du contenu externe ({}). Rien n'est écrit en mémoire. \
                         Demande au propriétaire de reformuler précisément le fait à retenir. \
                         `mem_note` le garde en attente de confirmation, hors du rêve.",
                        trust.sources()
                    )));
                }
                // Deux règles opposées ne cohabitent pas dans ce qui est injecté d'office :
                // le propriétaire tranche, pas le modèle (#224).
                if let Some(e) = penelope_vault::vault_ops::contradicted(s, level, &texte).await {
                    return Err(ToolError::Invalid(format!(
                        "contredit l'entrée {} « {} » : demande au propriétaire s'il la \
                         remplace ; s'il le confirme, `mem_forget` {} puis `mem_remember`",
                        e.uid, e.text, e.uid
                    )));
                }
                let vault = penelope_app::helpers::vault_dir(s);
                let prov = penelope_memory::Provenance::new(
                    origin,
                    &self.env.session_id,
                    "interactive",
                    &s.clock.now_rfc3339(),
                );
                // Une reformulation validée n'est pas forcément une citation exacte.
                let prov = if origin == penelope_memory::Origin::Owner
                    && trust.owner.iter().any(|m| m.trim() == texte.trim())
                {
                    prov.with_source(format!(
                        "verbatim:{}",
                        penelope_kernel::canonical::sha256_hex(texte.trim().as_bytes())
                    ))
                } else {
                    prov
                };
                let uid = penelope_vault::vault_ops::remember_with(s, &vault, level, &texte, prov)
                    .await
                    .map_err(ToolError::Denied)?;
                json!({"uid": uid, "niveau": level.as_str(), "origine": origin.as_str()})
            }
            "mem_forget" => {
                let vault = penelope_app::helpers::vault_dir(s);
                let done = penelope_vault::vault_ops::forget(s, &vault, &str_arg(args, "uid")?)
                    .await
                    .map_err(ToolError::Io)?;
                json!({"forgotten": done})
            }
            other => return Err(ToolError::Unknown(other.to_string())),
        };
        Ok(ToolOutcome::ok(v))
    }

    /// Intentions.
    pub(super) async fn intent_tools(
        &self,
        name: &str,
        args: &Value,
        _cancel: &penelope_llm::CancelToken,
    ) -> ToolResult<ToolOutcome> {
        let s = &self.services;
        let cfg = s.config.config();

        let v = match name {
            "intent_create" => {
                let texte = str_arg(args, "texte")?;
                if let penelope_memory::intents::IntentKind::Temporal(when) =
                    penelope_memory::intents::classify_intent(&texte)
                {
                    return Err(ToolError::Invalid(format!(
                        "intention datée (« {when} ») : c'est un rappel, pas une intention. \
                         Utiliser `schedule_create` avec kind `cron`, spec `{{\"expr\": \"<minute> \
                         <heure> <jour> <mois> *\", \"once\": true}}` (sans `once` s'il se répète) \
                         et target `{{\"type\": \"notify\", \"template\": \"⏰ …\"}}` ; `time_now` \
                         donne la date du jour"
                    )));
                }
                let mut triggers: Vec<String> = args
                    .get("declencheurs")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                if triggers.is_empty() {
                    triggers = penelope_memory::intents::extract_triggers(&texte);
                }
                let ms = |d: &str| {
                    penelope_kernel::config::parse_duration(d)
                        .map(|x| x.as_millis() as i64)
                        .ok()
                };
                let i = s
                    .intents
                    .create(
                        &texte,
                        triggers,
                        None,
                        ms(&cfg.memory.intents.cooldown).unwrap_or(86_400_000),
                        cfg.memory.intents.fire_budget,
                        ms(&cfg.memory.intents.expiry),
                    )
                    .await?;
                serde_json::to_value(i).unwrap_or_default()
            }
            "intent_list" => serde_json::to_value(s.intents.all().await?).unwrap_or_default(),
            "intent_cancel" => json!({"cancelled": s.intents.cancel(&str_arg(args, "id")?).await?}),

            other => return Err(ToolError::Unknown(other.to_string())),
        };
        Ok(ToolOutcome::ok(v))
    }

    /// Historique.
    pub(super) async fn history_tools(
        &self,
        name: &str,
        args: &Value,
        _cancel: &penelope_llm::CancelToken,
    ) -> ToolResult<ToolOutcome> {
        let s = &self.services;

        let reader = &self.env.session_id;
        let floor = s.context.history.project_floor(reader).await?;
        let v = match name {
            "history_grep" => {
                let scope = args
                    .get("scope")
                    .and_then(|v| v.as_str())
                    .unwrap_or("session");
                let session = Some(reader.as_str());
                let hits = s
                    .context
                    .history
                    .grep(&str_arg(args, "query")?, session, 20)
                    .await?;
                let hits = hits
                    .into_iter()
                    .filter(|h| floor == 0 || h.source == "raw" && h.seq > floor)
                    .collect::<Vec<_>>();
                let mut hits = serde_json::to_value(hits).unwrap_or_default();
                with_session_labels(s, &mut hits).await;
                if scope != "all" && hits.as_array().is_some_and(|h| h.is_empty()) {
                    json!({
                        "extraits": hits,
                        "note": "rien dans cette session",
                    })
                } else {
                    hits
                }
            }
            "history_describe" => {
                if !s
                    .context
                    .lcm
                    .get(&str_arg(args, "node_id")?)
                    .await?
                    .is_some_and(|n| {
                        n.session_id == *reader
                            && (floor == 0 || n.from_seq.is_some_and(|x| x > floor))
                    })
                {
                    return Err(ToolError::Invalid("observation inaccessible".into()));
                }
                let m = s.context.lcm.describe(&str_arg(args, "node_id")?).await?;
                serde_json::to_value(m).unwrap_or_default()
            }
            "history_expand" => {
                let node = s
                    .context
                    .lcm
                    .get(&str_arg(args, "node_id")?)
                    .await?
                    .ok_or_else(|| ToolError::Invalid("nœud introuvable".into()))?;
                if node.session_id != *reader
                    || (floor > 0 && node.from_seq.is_none_or(|x| x <= floor))
                {
                    return Err(ToolError::Invalid("observation inaccessible".into()));
                }
                let (from, to) = (node.from_seq.unwrap_or(0), node.to_seq.unwrap_or(i64::MAX));
                let page = u_arg(args, "page").unwrap_or(0);
                let entries = s.context.history.load(&node.session_id, from).await?;
                let msgs: Vec<Value> = entries
                    .iter()
                    .filter(|e| e.seq <= to)
                    .skip(page * 20)
                    .take(20)
                    .map(expanded_message)
                    .collect();
                json!({"node": node.id, "page": page, "messages": msgs})
            }
            "history_expand_query" => {
                let q = str_arg(args, "question")?;
                let terms = penelope_context::store::significant_terms(&q);
                let ranked = s
                    .context
                    .history
                    .grep_terms(&terms, Some(reader.as_str()), 20, 30)
                    .await?;
                let ranked = ranked
                    .into_iter()
                    .filter(|h| floor == 0 || h.hit.source == "raw" && h.hit.seq > floor)
                    .collect::<Vec<_>>();
                let mut hits = serde_json::to_value(ranked).unwrap_or_default();
                with_session_labels(s, &mut hits).await;
                json!({"question": q, "mots": terms, "extraits": hits})
            }
            "artifact_read" => {
                let cursor = u_arg(args, "cursor").unwrap_or(0) as u64;
                let id = str_arg(args, "id")?;
                let v = {
                    let a = s
                        .context
                        .history
                        .get_artifact(&id)
                        .await?
                        .ok_or_else(|| ToolError::Invalid("observation purgée".into()))?;
                    let version = args["sha256"].as_str().unwrap_or(&a.sha256);
                    let page = s
                        .context
                        .history
                        .read_version(&id, cursor, 16_000, Some((reader, version)))
                        .await?;
                    let page = page.ok_or_else(|| {
                        ToolError::Invalid("source révoquée ou version différente".into())
                    })?;
                    if cursor > 0 && page.2 && page.1 <= cursor {
                        return Err(ToolError::Invalid(format!(
                            "Fin de l’artefact à {} octets. Utilise les pages déjà lues et arrête la pagination.",
                            page.1
                        )));
                    }
                    page
                };
                let sources = penelope_vault::turn_trust::artifact_sources(s, &id, reader).await;
                let page = serde_json::to_value(v).unwrap_or_default();
                return Ok(super::super::meta::exposed_outcome(
                    page, "artefact", &sources,
                ));
            }

            other => return Err(ToolError::Unknown(other.to_string())),
        };
        Ok(ToolOutcome::ok(v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use penelope_context::Entry;
    use penelope_llm::types::{ChatMessage, ToolCall};

    fn entry(message: ChatMessage) -> Entry {
        Entry {
            seq: 2,
            message,
            eager: false,
            artifact_id: None,
            tokens: 10,
            episode: 0,
            compacted: true,
        }
    }

    /// #300 : `history_expand` rend les appels d'outils d'un message avec leurs arguments ;
    /// un jeton y est masqué, une longue valeur coupée, et un message sans appel n'a pas la
    /// clé `appels`.
    #[test]
    fn expanded_messages_carry_their_tool_calls() {
        let plain = expanded_message(&entry(ChatMessage::user("fais le rendu")));
        assert_eq!(plain["texte"], "fais le rendu");
        assert!(plain.get("appels").is_none());

        let command = "ffmpeg -i in.wav -af acompressor=threshold=-18dB,loudnorm=I=-16 out.wav";
        let calls = ChatMessage::assistant("").with_tool_calls(vec![
            ToolCall {
                id: "c1".into(),
                name: "shell_exec".into(),
                arguments: json!({"command": command, "cwd": "/w"}),
            },
            ToolCall {
                id: "c2".into(),
                name: "fs_write".into(),
                arguments: json!({
                    "path": "notes/jeton.md",
                    "content": format!("{} ghp_0123456789abcdefghijABCDEFGHIJ012345", "x".repeat(5_000)),
                }),
            },
        ]);
        let v = expanded_message(&entry(calls));
        assert_eq!(v["texte"], "");
        let appels = v["appels"].as_array().unwrap();
        assert_eq!(appels.len(), 2);
        assert_eq!(appels[0]["outil"], "shell_exec");
        assert_eq!(appels[0]["arguments"]["command"], command);
        assert_eq!(appels[0]["arguments"]["cwd"], "/w");
        assert_eq!(appels[1]["arguments"]["path"], "notes/jeton.md");
        let content = appels[1]["arguments"]["content"].as_str().unwrap();
        assert!(content.contains("… [tronqué : "), "{content}");
        assert!(content.ends_with(" caractères]"), "{content}");
        assert!(content.chars().count() < EXPAND_ARGUMENT_CHARS + 40);
        assert!(!v.to_string().contains("ghp_0123"), "le jeton est masqué");
    }
}
