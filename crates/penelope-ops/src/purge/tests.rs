use super::*;
use penelope_kernel::session::SessionKind;
use penelope_llm::types::ChatMessage;
use std::sync::Arc;

mod audit;
mod samples;

async fn services() -> (
    tempfile::TempDir,
    Arc<Services>,
    penelope_kernel::clock::TestClock,
) {
    let dir = tempfile::tempdir().unwrap();
    let test_clock = penelope_kernel::clock::TestClock::default();
    let clock: penelope_kernel::clock::SharedClock = Arc::new(test_clock.clone());
    let s = Arc::new(
        Services::for_tests(dir.path().to_path_buf(), clock)
            .await
            .unwrap(),
    );
    (dir, s, test_clock)
}

/// Une session de conversation, comme celle qu'ouvre la CLI.
async fn chat(s: &Services) -> String {
    let sess = s
        .sessions
        .create(SessionKind::Chat, Some("CLI".into()))
        .await
        .unwrap();
    sess.id.to_string()
}

/// `history verify` : chaque session (ou `session`) dérivée du journal, comparée à ses
/// caches ; le rapport JSON de la méthode RPC.
async fn history_verify(s: &Services, session: Option<&str>) -> serde_json::Value {
    let report = s.context.history.verify(session, None).await.unwrap();
    serde_json::to_value(report).unwrap()
}

/// #148 : les lignes déjà en file sont repassées au rédacteur, une seule fois. Le
/// `Grant` du 20/09 y était en hexadécimal, forme que `redact` ignorait.
#[tokio::test]
async fn messages_already_queued_are_redacted_again() {
    let (_dir, s, _clock) = services().await;
    let grant_hex = "7b22616363657373".repeat(200);
    let payload = format!(
        r#"{{"chat_id":1,"text":"❌ Connexion abandonnée : security: unknown command \"{grant_hex}"}}"#
    );
    let now = s.clock.now_rfc3339();
    let p2 = payload.clone();
    s.store
        .write(move |tx| {
            for (id, body) in [
                ("o_1", p2.as_str()),
                ("o_2", r#"{"chat_id":1,"text":"bonjour"}"#),
            ] {
                tx.execute(
                    "INSERT INTO tg_outbox(id, chat_id, method, payload, state, attempts,
                        not_before, created_at)
                     VALUES(?1, 1, 'sendMessage', ?2, 'sent', 0, ?3, ?3)",
                    params![id, body, now],
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();

    assert!(
        reredact_outbox(&s).await.unwrap() >= 1,
        "la ligne fautive est réécrite"
    );
    let rows: Vec<String> = s
        .store
        .read(|c| {
            let mut st = c.prepare("SELECT payload FROM tg_outbox ORDER BY id")?;
            let r = st.query_map([], |r| r.get::<_, String>(0))?;
            Ok(r.collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap();
    // Ce sont **ces deux lignes** qui comptent, jamais un total : le rédacteur est un
    // état de processus, qu'un autre test du même binaire alimente (issue #151). Les
    // attentes passent donc par `redact` elles aussi : quoi qu'il ait appris, une
    // ligne en file doit valoir exactement ce que le rédacteur en fait.
    let ordinaire = r#"{"chat_id":1,"text":"bonjour"}"#;
    assert!(
        !rows[0].contains("7b22616363657373"),
        "hexadécimal resté en file : {}",
        rows[0]
    );
    assert_eq!(rows[0], penelope_observe::redact(&payload));
    assert_eq!(
        rows[1],
        penelope_observe::redact(ordinaire),
        "un message ordinaire n'est pas réécrit autrement que par le rédacteur"
    );

    // Une seule fois : la passe suivante ne relit rien.
    assert_eq!(reredact_outbox(&s).await.unwrap(), 0);
}

/// #205 : un prompt système contient le profil et la mémoire rappelée. La purge
/// d'une session emporte les instantanés qu'elle seule référençait, garde ceux
/// qu'une autre session utilise encore, et coupe le renvoi depuis `usage` — la
/// ligne comptable reste, la clé du texte part.
#[tokio::test]
async fn purging_a_session_takes_the_prompts_only_it_used() {
    let (_dir, s, _clock) = services().await;
    let mine = chat(&s).await;
    let other = s
        .sessions
        .create(penelope_kernel::session::SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .0;
    let (a, b) = (mine.clone(), other.clone());
    s.store
        .write(move |tx| {
            for (h, text) in [("h_seul", "profil : Édouard"), ("h_partage", "règles")] {
                tx.execute(
                    "INSERT INTO prompt_snapshots(hash, rendered, first_seen_at,
                        last_seen_at, uses)
                     VALUES(?1,?2,'2026-06-01T00:00:00Z','2026-06-01T00:00:00Z',1)",
                    params![h, text],
                )?;
            }
            for (sid, h) in [(&a, "h_seul"), (&a, "h_partage"), (&b, "h_partage")] {
                tx.execute(
                    "INSERT INTO usage(ts, day, session_id, model, provider, prompt,
                        completion, cost_usd, system_hash)
                     VALUES('2026-06-01T00:00:00Z','2026-06-01',?1,'m','p',10,1,0.1,?2)",
                    params![sid, h],
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();

    session(&s, &mine, "essai").await.unwrap();

    let (kept, orphan, still_pointed) = s
        .store
        .read(move |c| {
            let kept: i64 = c.query_row(
                "SELECT count(*) FROM prompt_snapshots WHERE hash = 'h_partage'",
                [],
                |r| r.get(0),
            )?;
            let orphan: i64 = c.query_row(
                "SELECT count(*) FROM prompt_snapshots WHERE hash = 'h_seul'",
                [],
                |r| r.get(0),
            )?;
            let still: i64 = c.query_row(
                "SELECT count(*) FROM usage WHERE session_id = ?1 AND system_hash IS NOT NULL",
                [&mine],
                |r| r.get(0),
            )?;
            Ok((kept, orphan, still))
        })
        .await
        .unwrap();
    assert_eq!(orphan, 0, "l'instantané propre à la session est parti");
    assert_eq!(kept, 1, "celui qu'une autre session lit encore reste");
    assert_eq!(still_pointed, 0, "usage ne pointe plus vers le texte");
    let lines: i64 = s
        .store
        .read(move |c| {
            Ok(c.query_row(
                "SELECT count(*) FROM usage WHERE session_id = ?1",
                [&other],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(lines, 1, "la comptabilité de l'autre session est intacte");
}

/// #205 : la rétention n'efface qu'un instantané que plus personne ne cite.
#[tokio::test]
async fn retention_only_drops_prompts_nothing_points_to() {
    let (_dir, s, clock) = services().await;
    clock.set_ms(
        penelope_kernel::time::parse("2026-09-01T00:00:00Z")
            .unwrap()
            .as_millisecond(),
    );
    s.store
        .write(|tx| {
            for h in ["h_cite", "h_orphelin", "h_recent"] {
                let ts = if h == "h_recent" {
                    "2026-08-31T00:00:00Z"
                } else {
                    "2026-01-01T00:00:00Z"
                };
                tx.execute(
                    "INSERT INTO prompt_snapshots(hash, rendered, first_seen_at,
                        last_seen_at, uses)
                     VALUES(?1,'texte',?2,?2,1)",
                    params![h, ts],
                )?;
            }
            tx.execute(
                "INSERT INTO usage(ts, day, session_id, model, provider, prompt,
                    completion, cost_usd, system_hash)
                 VALUES('2026-01-01T00:00:00Z','2026-01-01','s1','m','p',10,1,0.1,'h_cite')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let report = retention(&s).await.unwrap();
    assert_eq!(report["prompt_snapshots"], 1, "{report}");
    let left: Vec<String> = s
        .store
        .read(|c| {
            let mut st = c.prepare("SELECT hash FROM prompt_snapshots ORDER BY hash")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            let mut v = Vec::new();
            for r in rows {
                v.push(r?);
            }
            Ok(v)
        })
        .await
        .unwrap();
    assert_eq!(left, vec!["h_cite".to_string(), "h_recent".to_string()]);
}

/// Le mot du transcript ne doit plus exister nulle part : neuf tables, l'index plein
/// texte et les fichiers.
async fn word_is_gone(s: &Services, word: &str) -> bool {
    let w = format!("%{word}%");
    s.store
        .read(move |c| {
            let tables = [
                ("messages", "content"),
                ("message_context", "context"),
                ("lcm_nodes", "summary"),
                ("artifacts", "head"),
                ("prompt_snapshots", "rendered"),
                ("turn_queue", "payload"),
                ("tg_updates", "payload"),
                ("mem_candidates", "text"),
                ("sessions", "title"),
                ("events", "payload"),
                // #78 : ce que l'agent a fait et dit.
                ("effects", "request"),
                ("effects", "result"),
                ("tg_outbox", "payload"),
                ("approval_requests", "payload"),
                ("mcp_tasks", "request"),
                ("mcp_tasks", "result"),
                // #204 : les arguments et le résultat d'un job d'outil.
                ("tool_jobs", "request"),
                ("tool_jobs", "result"),
                ("workflow_step_log", "output"),
                ("workflow_runs", "params"),
                ("workflow_runs", "step_outputs"),
            ];
            for (table, column) in tables {
                let n: i64 = c.query_row(
                    &format!("SELECT count(*) FROM {table} WHERE {column} LIKE ?1"),
                    [&w],
                    |r| r.get(0),
                )?;
                if n > 0 {
                    return Ok(false);
                }
            }
            let fts: i64 = c.query_row(
                "SELECT count(*) FROM messages_fts WHERE content LIKE ?1",
                [&w],
                |r| r.get(0),
            )?;
            Ok(fts == 0)
        })
        .await
        .unwrap()
}

/// Payloads `conv.*` du journal qui contiennent le mot.
async fn conv_payloads_with(s: &Services, word: &str) -> i64 {
    let w = format!("%{word}%");
    s.store
        .read(move |c| {
            Ok(c.query_row(
                "SELECT count(*) FROM events WHERE kind LIKE 'conv.%' AND payload LIKE ?1",
                [&w],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap()
}

/// T17 : purger une session dont une autre est née d'un fork le dit (la fille perd le
/// préfixe qu'elle lit dans le journal de sa mère) ; la fille se relit sans ce préfixe.
#[tokio::test]
async fn purging_a_forked_session_warns_about_its_forks() {
    let (_dir, s, _clock) = services().await;
    let sid = chat(&s).await;
    let h = &s.context.history;
    h.append(&sid, &ChatMessage::user("Quetzal"), 5, 0, false, None)
        .await
        .unwrap();
    h.append(&sid, &ChatMessage::assistant("noté"), 5, 0, false, None)
        .await
        .unwrap();
    let forked = crate::session_ops::fork(&s, &sid, None).await.unwrap();
    let child = forked["session"].as_str().unwrap().to_string();
    // La lecture préalable (méthode RPC `session.purge_preview`) : le fork nommé, rien
    // d'effacé.
    let preview = preview(&s, &sid).await.expect("lecture préalable");
    assert_eq!(preview["forks"][0]["id"], child, "{preview}");
    let warning = preview["avertissement"].as_str().unwrap();
    assert!(
        warning.starts_with("Cette session a un fork, il perdra son début : "),
        "{warning}"
    );
    assert!(warning.contains(&child), "{warning}");
    let read = h.read_journal(&child).await.unwrap().unwrap().unwrap();
    assert!(
        !read.entries.is_empty(),
        "la lecture préalable n'efface rien"
    );
    let report = session(&s, &sid, "essai").await.unwrap();
    assert_eq!(report["forks"], serde_json::json!([child]), "{report}");
    assert!(
        report["avertissement"]
            .as_str()
            .unwrap()
            .contains("il perdra son début"),
        "{report}"
    );
    let read = h.read_journal(&child).await.unwrap().unwrap().unwrap();
    assert!(read.entries.is_empty(), "le préfixe hérité est parti");
    let alone = session(&s, &child, "essai").await.unwrap();
    assert!(alone.get("forks").is_none(), "{alone}");
}

/// Arbitrage 3 : le nombre de forks en toutes lettres jusqu'à dix, en chiffres au-delà.
#[test]
fn the_fork_warning_counts_in_words_up_to_ten() {
    let ids = |n: usize| (1..=n).map(|i| format!("s_{i}")).collect::<Vec<_>>();
    assert_eq!(
        forks_warning(&ids(1)),
        "Cette session a un fork, il perdra son début : s_1."
    );
    assert!(
        forks_warning(&ids(2))
            .starts_with("Cette session a deux forks, ils perdront leur début : s_1, s_2")
    );
    assert!(forks_warning(&ids(10)).starts_with("Cette session a dix forks,"));
    assert!(forks_warning(&ids(11)).starts_with("Cette session a 11 forks,"));
}

/// T17 : la rétention purge le payload des `conv.attempt` anciens (texte partiel
/// compris), garde les récents ; `history verify` reste à zéro, `audit verify` ok.
#[tokio::test]
async fn retention_purges_old_attempts_by_payload() {
    use penelope_context::journal::{AttemptCause, AttemptPayload, ConvEvent};
    let (_dir, s, clock) = services().await;
    let sid = chat(&s).await;
    let h = &s.context.history;
    let attempt = |text: &str| {
        let e = ConvEvent::Attempt(AttemptPayload {
            turn: None,
            step: 1,
            cause: AttemptCause::StreamCut,
            model: None,
            provider: None,
            upstream: None,
            error: None,
            partial_text: Some(text.to_string()),
            partial_reasoning: None,
            usage: None,
            cost_usd: None,
            llm_request_id: None,
            retry_prompt: None,
        });
        EventDraft::new(e.kind(), e.payload()).session(&sid)
    };
    h.append(&sid, &ChatMessage::user("question"), 5, 0, false, None)
        .await
        .unwrap();
    s.events.append(attempt("brouillon ancien")).await.unwrap();
    h.append(&sid, &ChatMessage::assistant("réponse"), 5, 0, false, None)
        .await
        .unwrap();
    clock.advance_ms(91 * 86_400_000);
    s.events.append(attempt("brouillon récent")).await.unwrap();

    let report = retention(&s).await.unwrap();
    assert_eq!(report["conv_attempts"], 1, "{report}");
    assert_eq!(conv_payloads_with(&s, "brouillon ancien").await, 0);
    assert_eq!(conv_payloads_with(&s, "brouillon récent").await, 1);
    let again = retention(&s).await.unwrap();
    assert_eq!(again["conv_attempts"], 0, "idempotent");
    let verified = s.events.verify().await.unwrap();
    assert!(verified.ok, "chaîne rompue : {verified:?}");
    let v = history_verify(&s, None).await;
    assert_eq!(v["ok"], true, "{v}");
    let read = h.read_journal(&sid).await.unwrap().unwrap().unwrap();
    assert_eq!(read.entries.len(), 2, "la surface ne perd rien");
}

/// #46 : la rétention efface ce qui a passé l'âge, et rien d'autre.
/// La rétention garde ce qui dit d'où vient un texte tant qu'il peut être relu : marques
/// d'un run, fiche des notes, nom d'un fichier reçu (#542).
#[tokio::test]
async fn retention_keeps_the_provenance_of_what_remains() {
    let (_dir, s, clock) = services().await;
    clock.advance_ms(91 * 86_400_000);
    s.store
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO workflow_runs(id, workflow_id, session_id, state, started_at, updated_at,
                    finished_at)
                 VALUES('w1','wf','sr','done','2026-01-01','2026-01-01','2026-01-01');
                 INSERT INTO kv(k, v, ts) VALUES
                    ('wf.checkpoint.w1','1','2026-01-01'),
                    ('wf.external.w1.http_fetch','1','2026-01-01'),
                    ('notes.provenance.s','{}','2026-01-01');
                 INSERT INTO artifacts(id, session_id, run_id, kind, filename, bytes, head, tail, summary, sha256,
                    created_at)
                 VALUES('a1','s','w1','text','devis.csv',1,'','','','h','2026-01-01');",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    retention(&s).await.unwrap();
    let kept = |k: &'static str| {
        let s = &s;
        async move { s.kv_get(k).await.unwrap().is_some() }
    };
    assert!(!kept("wf.checkpoint.w1").await);
    assert!(kept("wf.external.w1.http_fetch").await);
    assert!(kept("notes.provenance.s").await);
    let artifact = s.context.history.get_artifact("a1").await.unwrap().unwrap();
    assert_eq!(artifact.filename.as_deref(), Some("devis.csv"));
}

#[tokio::test]
async fn retention_removes_what_is_past_its_age_only() {
    let (_dir, s, clock) = services().await;
    // L'horloge de test démarre au 1er janvier 2026 : on avance de 91 jours et tout ce
    // qui date du jour 1 a dépassé les 90 jours de rétention.
    let vieux = "2026-01-01T00:00:00Z";
    clock.advance_ms(91 * 86_400_000);
    s.store
        .write(move |tx| {
            let p = penelope_store::rusqlite::params![vieux];
            tx.execute(
                "INSERT INTO turn_queue(id, session_id, kind, payload, state, enqueued_at,
                    finished_at) VALUES('t_vieux','s','message','{}','done',?1,?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO turn_queue(id, session_id, kind, payload, state, enqueued_at)
                 VALUES('t_attente','s','message','{}','pending',?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO llm_requests(id, session_id, model, provider, state, body_hash,
                    created_at, updated_at)
                 VALUES('r_vieux','s','m','p','completed','h',?1,?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO tg_updates(update_id, received_at, processed, payload)
                 VALUES(1,?1,1,'{\"text\":\"salut\"}')",
                p,
            )?;
            // #462 : un update en échec (0) perd son contenu comme un update traité ; un
            // update retenu dans une rafale (2) le garde, il sera rejoué.
            tx.execute(
                "INSERT INTO tg_updates(update_id, received_at, processed, payload)
                 VALUES(2,?1,0,'{\"text\":\"raté\"}'), (3,?1,2,'{\"text\":\"retenu\"}')",
                p,
            )?;
            tx.execute(
                "INSERT INTO mem_history(uid, file, op, before, after, ts)
                 VALUES('u1','memoire.md','update','avant','apres',?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO kv(k, v, ts) VALUES('turn.intents.x','1',?1),('turn.intents.t_attente','rappel',?1)",
                p,
            )?;
            tx.execute("INSERT INTO workflow_runs(id,workflow_id,session_id,state,started_at,updated_at,finished_at)
                VALUES('w1','wf','s','paused',?1,?1,NULL),('w10','wf','s','done',?1,?1,?1)",p)?;
            tx.execute("INSERT INTO kv(k,v,ts) VALUES('wf.checkpoint.w1','1',?1),('wf.checkpoint.w10','1',?1)",p)?;
            // T16 : une clé retirée part quel que soit son âge.
            tx.execute(
                "INSERT INTO kv(k, v, ts)
                 VALUES('prompt.prefix.s','[]','2026-04-01T00:00:00Z')",
                [],
            )?;
            tx.execute(
                "INSERT INTO kv(k, v, ts) VALUES('upgrade.state','{}',?1)",
                p,
            )?;
            // #78 : un effet tranché perd son contenu, un effet incertain le garde.
            tx.execute(
                "INSERT INTO effects(id, session_id, idem_key, kind, tool, request, state,
                    result, created_at, updated_at)
                 VALUES('e_fait','s','k1','tool','fs_write','{\"c\":1}','completed',
                    '{\"ok\":true}',?1,?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO effects(id, session_id, idem_key, kind, tool, request, state,
                    created_at, updated_at)
                 VALUES('e_doute','s','k2','tool','git_push','{\"b\":1}','unknown',?1,?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO tg_outbox(id, chat_id, method, payload, state, created_at)
                 VALUES('o_vieux',1,'sendMessage','{}','sent',?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO tg_outbox(id, chat_id, method, payload, state, created_at)
                 VALUES('o_attente',1,'sendMessage','{}','pending',?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO approval_requests(id, kind, subject, risk, payload, created_at,
                    expires_at, state, decided_at)
                 VALUES('a_vieille','tool_call','x','write','{\"a\":1}',?1,?1,'approved',?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO mcp_tasks(id, server, task_ref, request, state, created_at,
                    updated_at) VALUES('mt_vieille','f','t','{}','completed',?1,?1)",
                p,
            )?;
            tx.execute(
                "INSERT INTO tool_jobs(id, session_id, tool, request, state, created_at,
                    updated_at)
                 VALUES('tj_vieux','s_1','shell_exec','{}','completed',?1,?1),('tj_non_livre','s_1','shell_exec','{}','failed',?1,?1)",
                p,
            )?;
            tx.execute("UPDATE tool_jobs SET delivered_at=?1 WHERE id='tj_vieux'",p)?;
            tx.execute(
                "INSERT INTO tool_jobs(id, session_id, tool, request, state, created_at,
                    updated_at)
                 VALUES('tj_en_cours','s_1','shell_exec','{}','working',?1,?1)",
                p,
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let report = retention(&s).await.unwrap();
    assert!(s.kv_get("wf.checkpoint.w1").await.unwrap().is_some());
    assert!(s.kv_get("wf.checkpoint.w10").await.unwrap().is_none());
    assert_eq!(report["effects"], 1, "{report}");
    assert_eq!(report["tg_outbox"], 1);
    assert_eq!(report["approvals"], 1);
    assert_eq!(report["mcp_tasks"], 1);
    assert_eq!(
        s.kv_get("turn.intents.t_attente").await.unwrap().as_deref(),
        Some("rappel")
    );
    assert!(s.kv_get("turn.intents.x").await.unwrap().is_none());
    assert_eq!(report["tool_jobs"], 1, "{report}");
    let reste: i64 = s
        .store
        .read(|c| Ok(c.query_row("SELECT count(*) FROM tool_jobs", [], |r| r.get(0))?))
        .await
        .unwrap();
    assert_eq!(reste, 2, "le job actif et le résultat non livré restent");
    let (fait, doute, attente): (Option<String>, String, i64) = s
        .store
        .read(|c| {
            Ok((
                c.query_row("SELECT result FROM effects WHERE id='e_fait'", [], |r| {
                    r.get(0)
                })?,
                c.query_row("SELECT request FROM effects WHERE id='e_doute'", [], |r| {
                    r.get(0)
                })?,
                c.query_row(
                    "SELECT count(*) FROM tg_outbox WHERE id='o_attente'",
                    [],
                    |r| r.get(0),
                )?,
            ))
        })
        .await
        .unwrap();
    assert_eq!(fait, None, "le résultat d'un effet tranché part");
    assert_eq!(doute, r#"{"b":1}"#, "un effet incertain garde tout");
    assert_eq!(attente, 1, "un message à envoyer reste");
    assert_eq!(report["turns"], 1, "{report}");
    assert_eq!(report["llm_requests"], 1);
    assert_eq!(report["tg_updates"], 2, "traité et en échec, pas le retenu");
    assert_eq!(report["mem_history"], 1);
    assert_eq!(
        report["kv"], 3,
        "une clé de travail, une clé retirée et le point de reprise du run terminé"
    );

    let (turns, keys): (i64, i64) = s
        .store
        .read(|c| {
            Ok((
                c.query_row("SELECT count(*) FROM turn_queue", [], |r| r.get(0))?,
                c.query_row("SELECT count(*) FROM kv WHERE k='upgrade.state'", [], |r| {
                    r.get(0)
                })?,
            ))
        })
        .await
        .unwrap();
    assert_eq!(turns, 1, "le tour en attente reste");
    assert_eq!(keys, 1, "une clé durable n'est pas balayée");
}

#[test]
fn media_paths_preserve_the_macos_root() {
    let root = "/Users/test/Library/Application Support/Penelope/media";
    let voice = format!("{root}/voice/01K.ogg");
    let content = json!({"path":voice}).to_string();
    assert_eq!(media_paths(&content, root), vec![voice]);
}

#[test]
fn media_paths_are_read_out_of_a_message() {
    let root = "/data/media";
    let content = r#"[{"type":"text","text":"voici"},
        {"type":"image","path":"/data/media/photos/01J.jpg"},
        {"type":"audio","path":"/data/media/voice/01K.ogg"}]"#;
    assert_eq!(
        media_paths(content, root),
        vec!["/data/media/photos/01J.jpg", "/data/media/voice/01K.ogg"]
    );
    assert!(media_paths(r#"{"text":"rien"}"#, root).is_empty());
}

/// #304 : la rétention retire les médias MCP plus vieux que `retention.days`, et les
/// dossiers de session vidés ; un média récent reste.
#[tokio::test]
async fn retention_removes_old_mcp_media_only() {
    let (_dir, s, clock) = services().await;
    clock.advance_ms(91 * 86_400_000);
    let root = penelope_app::media::mcp_root(&s.platform.dirs.data());
    let (old_dir, recent_dir) = (root.join("s_vieille"), root.join("s_recente"));
    for d in [&old_dir, &recent_dir] {
        std::fs::create_dir_all(d).unwrap();
    }
    let old = old_dir.join("a.png");
    std::fs::write(&old, b"x").unwrap();
    // Datée d'avant le 1er janvier 2026, où démarre l'horloge de test.
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_760_000_000))
        .unwrap();
    let recent = recent_dir.join("b.png");
    std::fs::write(&recent, b"y").unwrap();

    let report = retention(&s).await.unwrap();
    assert_eq!(report["mcp_media"], 1, "{report}");
    assert!(!old.exists() && !old_dir.exists());
    assert!(recent.exists());
}

/// #316 : le vocal envoyé, cité par le résultat de `send_voice`, part avec la purge de sa
/// session ; la rétention retire ceux qui ont passé l'âge.
#[tokio::test]
async fn sent_voice_notes_go_with_their_session_and_their_age() {
    let (_dir, s, clock) = services().await;
    let sid = chat(&s).await;
    let data = s.platform.dirs.data();
    let dir = penelope_app::media::voice_out_dir(&data, &sid);
    std::fs::create_dir_all(&dir).unwrap();
    let ogg = dir.join("01K.ogg");
    std::fs::write(&ogg, b"OggS").unwrap();
    let result = serde_json::json!({"sent": true, "path": ogg.to_string_lossy()});
    s.context
        .history
        .append(
            &sid,
            &ChatMessage::tool_result("c1", "send_voice", result.to_string()),
            5,
            0,
            false,
            None,
        )
        .await
        .unwrap();
    let report = session(&s, &sid, "essai").await.unwrap();
    assert_eq!(report["files"], 1, "{report}");
    assert!(!ogg.exists());

    clock.advance_ms(91 * 86_400_000);
    let old = penelope_app::media::voice_out_dir(&data, "s_vieille").join("a.ogg");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, b"OggS").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_760_000_000))
        .unwrap();
    let report = retention(&s).await.unwrap();
    assert_eq!(report["voice_out"], 1, "{report}");
    assert!(!old.exists() && !old.parent().unwrap().exists());
}

/// #469 : les flux des services (`<service>.err.log`), écrits par le système, n'étaient
/// tournés par personne. La passe quotidienne les borne : copie gardée, fichier vidé en
/// place, une fois par jour comme le reste de la rétention.
#[tokio::test]
async fn the_daily_pass_bounds_the_stream_logs_of_services() {
    let (_dir, s, clock) = services().await;
    let logs = s.platform.dirs.logs();
    std::fs::create_dir_all(&logs).unwrap();
    let over = penelope_observe::STREAM_LOG_MAX_BYTES as usize + 1;
    let big = logs.join("inference.err.log");
    let kept = logs.join("inference.err.log.1");
    let small = logs.join("penelope.out.log");
    std::fs::write(&big, vec![b'x'; over]).unwrap();
    std::fs::write(&small, "peu").unwrap();
    let len = |p: &std::path::Path| std::fs::metadata(p).unwrap().len() as usize;

    retention_tick(&s).await.unwrap();
    assert_eq!(len(&big), 0);
    assert_eq!(len(&kept), over);
    assert_eq!(std::fs::read(&small).unwrap(), b"peu");
    assert!(!logs.join("penelope.out.log.1").exists());

    // Pas avant la passe du lendemain.
    std::fs::write(&big, vec![b'y'; over + 10]).unwrap();
    clock.advance_hours(1);
    retention_tick(&s).await.unwrap();
    assert_eq!(len(&big), over + 10);
    clock.advance_days(1);
    retention_tick(&s).await.unwrap();
    assert_eq!(len(&big), 0);
    assert_eq!(len(&kept), over + 10, "une seule génération gardée");
}

#[tokio::test]
async fn explicit_purge_removes_only_the_target_sessions_replay_cache() {
    let (_dir, s, _clock) = services().await;
    let mut keys = Vec::new();
    for _ in 0..2 {
        let sid = chat(&s).await;
        let turn = s
            .turns
            .enqueue(
                &sid,
                penelope_kernel::turn::TurnKind::Message,
                serde_json::json!({"text":"agenda"}),
                None,
                0,
            )
            .await
            .unwrap()
            .unwrap();
        let key = format!("turn.intents.{turn}");
        s.kv_set(&key, "rappel").await.unwrap();
        keys.push((sid, key));
    }
    session(&s, &keys[0].0, "essai").await.unwrap();
    assert!(s.kv_get(&keys[0].1).await.unwrap().is_none());
    assert_eq!(
        s.kv_get(&keys[1].1).await.unwrap().as_deref(),
        Some("rappel")
    );
}

#[tokio::test]
async fn security_outbox_resumes_only_failed_batches() {
    let (dir, s, clock) = services().await;
    let now = s.clock.now_rfc3339();
    s.store.write(move |tx|{
        for i in 0..201 {
            tx.execute("INSERT INTO tg_outbox(id,chat_id,method,payload,created_at) VALUES(?1,1,'sendMessage',?2,?3)",
                       params![format!("test_{i:03}"),"7b22616363657373".repeat(200),now])?;
        }
        tx.execute_batch("CREATE TRIGGER pause BEFORE UPDATE ON tg_outbox WHEN OLD.id='test_150'
        BEGIN SELECT RAISE(ABORT,'contenu sensible'); END;")?;
        Ok(())
    }).await.unwrap();
    s.kv_set("outbox.reredacted.v1", "3").await.unwrap();
    let err = reredact_outbox(&s).await.unwrap_err();
    assert!(!err.to_string().contains("sensible"));
    assert!(s.kv_get("outbox.reredacted.v2").await.unwrap().is_none());
    s.store
        .write(|tx| {
            tx.execute_batch("DROP TRIGGER pause")?;
            Ok(())
        })
        .await
        .unwrap();
    drop(s);
    let s = Services::for_tests(dir.path().to_owned(), Arc::new(clock.clone()))
        .await
        .unwrap();
    assert_eq!(reredact_outbox(&s).await.unwrap(), 0);
    clock.advance_secs(301);
    assert_eq!(reredact_outbox(&s).await.unwrap(), 100);
    let left: i64 = s
        .store
        .read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM tg_outbox WHERE length(payload)>=3200",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(left, 0);
    assert_eq!(reredact_outbox(&s).await.unwrap(), 0);
}

#[tokio::test]
async fn security_logs_read_errors() {
    let (_dir, s, _) = services().await;
    let logs = s.platform.dirs.logs();
    std::fs::create_dir_all(&logs).unwrap();
    let file = logs.join("test.log");
    std::fs::write(&file, [255, 10]).unwrap();
    assert!(!crate::doctor::logs_secret_check(&s).ok);
    std::fs::File::create(&file)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    assert!(!crate::doctor::logs_secret_check(&s).ok);
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(&logs).unwrap();
    assert!(!crate::doctor::logs_secret_check(&s).ok);
    std::fs::write(logs, b"").unwrap();
    assert!(!crate::doctor::logs_secret_check(&s).ok);
}

#[tokio::test]
async fn security_sql_exhausts_cursor_and_keeps_alerts() {
    let (_dir, s, _) = services().await;
    let now = s.clock.now_rfc3339();
    s.store
        .write(move |tx| {
            tx.execute("ALTER TABLE tg_outbox RENAME TO offline", [])?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(!crate::doctor::stored_secret_check(&s).await.ok);
    s.store.write(move |tx|{
        tx.execute_batch("DROP TABLE approval_requests; CREATE TABLE approval_requests(id TEXT,payload TEXT,created_at TEXT)")?;
        for i in 0..5001 {
            tx.execute("INSERT INTO approval_requests VALUES(?1,?2,?3)",params![format!("a{i:04}"),if i==5000 {"ghp_0123456789abcdef0123456789abcdef0123"} else {"ok"},now])?;
        }
        Ok(())
    }).await.unwrap();
    let c = crate::doctor::stored_secret_check(&s).await;
    assert!(
        !c.ok
            && c.detail.contains("a5000")
            && c.detail.contains("partiel")
            && !c.detail.contains("ghp_"),
        "{c:?}"
    );
}

#[tokio::test]
async fn retry_retention_after_failure() {
    let (_dir, s, clock) = services().await;
    s.store
        .write(|tx| {
            tx.execute_batch("ALTER TABLE mem_history RENAME TO offline")?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(retention_tick(&s).await.is_err());
    assert_eq!(s.kv_get("retention.last").await.unwrap(), None);
    s.store
        .write(|tx| {
            tx.execute_batch("ALTER TABLE offline RENAME TO mem_history")?;
            Ok(())
        })
        .await
        .unwrap();
    clock.advance_hours(1);
    retention_tick(&s).await.unwrap();
    let success = s.kv_get("retention.last").await.unwrap().unwrap();
    assert_eq!(success, s.clock.now_ms().to_string());
    clock.advance_hours(23);
    retention_tick(&s).await.unwrap();
    assert_eq!(s.kv_get("retention.last").await.unwrap().unwrap(), success);
    clock.advance_hours(1);
    retention_tick(&s).await.unwrap();
    assert_ne!(s.kv_get("retention.last").await.unwrap().unwrap(), success);
}

#[tokio::test]
async fn retry_file_after_restart() {
    let (dir, s, clock) = services().await;
    let sid = chat(&s).await;
    let other = chat(&s).await;
    let root = s.platform.dirs.data().join("media/voice");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("one.ogg");
    let shared = root.join("two.ogg");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(&shared, "data").unwrap();
    for (id, file) in [
        (&sid, &path),
        (&sid, &shared),
        (&other, &shared),
        (&sid, &root.join("absent.ogg")),
    ] {
        s.context
            .history
            .append(
                id,
                &ChatMessage::user(format!("{} (vocal)", file.display())),
                5,
                0,
                false,
                None,
            )
            .await
            .unwrap();
    }
    let report = session(&s, &sid, "test").await.unwrap();
    assert_eq!(report["files_pending"], 1);
    assert_eq!(report["files_absent"], 1);
    assert!(!report.to_string().contains("one.ogg"));
    drop(s);
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, b"OggS").unwrap();
    let s = Services::for_tests(dir.path().to_owned(), Arc::new(clock))
        .await
        .unwrap();
    let report = session(&s, &sid, "reprise").await.unwrap();
    assert_eq!(report["files_pending"], 0);
    assert_eq!(report["files"], 1);
    assert!(!path.exists() && shared.exists());
}

#[tokio::test]
async fn interrupted_cleanup_revalidates_the_session() {
    let (dir, s, clock) = services().await;
    let sid = chat(&s).await;
    let other = chat(&s).await;
    let data = s.platform.dirs.data();
    let mine = penelope_app::media::voice_out_dir(&data, &sid).join("ok.ogg");
    let theirs = penelope_app::media::voice_out_dir(&data, &other).join("other.ogg");
    for path in [&mine, &theirs] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"OggS").unwrap();
    }
    let paths = [&mine, &theirs].map(|p| {
        p.strip_prefix(&data)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    });
    s.store
        .write(move |tx| {
            for name in paths {
                tx.execute("INSERT INTO purge_files VALUES(?1,?2)", params![sid, name])?;
            }
            Ok(())
        })
        .await
        .unwrap();
    drop(s);
    let s = Services::for_tests(dir.path().to_owned(), Arc::new(clock))
        .await
        .unwrap();
    retention_tick(&s).await.unwrap();
    assert!(!mine.exists() && theirs.exists());
    assert_eq!(files::drain(&s, None).await.unwrap().pending, 1);
}

/// Les images produites par Pénélope sont citées dans la conversation comme les photos
/// reçues : la purge les efface aussi, et garde celles d'une autre session.
#[tokio::test]
async fn a_purge_removes_generated_images() {
    let (_dir, s, _) = services().await;
    let (sid, other) = (chat(&s).await, chat(&s).await);
    let root = s.platform.dirs.data().join("media/generated");
    std::fs::create_dir_all(&root).unwrap();
    let (mine, theirs) = (root.join("a.png"), root.join("b.png"));
    for (id, path) in [(&sid, &mine), (&other, &theirs)] {
        std::fs::write(path, b"png").unwrap();
        let content = json!({"files": [path]}).to_string();
        let message = ChatMessage::user(content);
        s.context
            .history
            .append(id, &message, 5, 0, false, None)
            .await
            .unwrap();
    }
    let report = session(&s, &sid, "test").await.unwrap();
    assert_eq!(
        (&report["files"], &report["files_pending"]),
        (&json!(1), &json!(0))
    );
    assert!(!mine.exists() && theirs.exists());
}

#[tokio::test]
async fn personal_conflict_does_not_skip_regular_retention() {
    let (_dir, s, clock) = services().await;
    let m = s.personal();
    let scope = m.scope(&chat(&s).await).await.unwrap();
    let id = m
        .declare(&scope, "fact", "demo", "texte local", vec![])
        .await
        .unwrap();
    let path = m.publish(&scope, id).await.unwrap();
    std::fs::write(&path, "édition manuelle").unwrap();
    m.forget(&scope, Some(id)).await.unwrap();
    assert!(retention_tick(&s).await.is_err());
    assert_eq!(
        s.kv_get("retention.partial").await.unwrap().as_deref(),
        Some("1")
    );
    assert!(s.kv_get("retention.last").await.unwrap().is_none());
    assert!(s.kv_get("personal.last_purge").await.unwrap().is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "édition manuelle");
    std::fs::remove_file(&path).unwrap();
    clock.advance_hours(1);
    retention_tick(&s).await.unwrap();
    for key in ["personal.last_purge", "retention.last"] {
        assert_eq!(
            s.kv_get(key).await.unwrap(),
            Some(s.clock.now_ms().to_string())
        );
    }
}
