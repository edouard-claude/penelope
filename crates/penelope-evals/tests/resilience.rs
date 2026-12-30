//! Suite `resilience` (§17, CA 17) : crash, reprise, effets incertains.
//!
//! Chaque test simule un **vrai** redémarrage : les services sont détruits, puis
//! reconstruits sur le même répertoire. Rien n'est gardé en mémoire d'une vie à l'autre.

use penelope_app::services::Services;
use penelope_daemon::runtime::Daemon;
use penelope_kernel::clock::{SharedClock, TestClock};
use penelope_kernel::effects::{EffectKind, EffectSpec, Planned, UnknownDecision};
use penelope_kernel::session::SessionKind;
use penelope_kernel::turn::TurnKind;
use serde_json::json;
use std::sync::Arc;

/// Reconstruit les services sur une racine existante : c'est notre « redémarrage ».
async fn boot(root: &std::path::Path) -> Arc<Services> {
    let clock: SharedClock = Arc::new(TestClock::default());
    Arc::new(
        Services::for_tests(root.to_path_buf(), clock)
            .await
            .expect("bootstrap"),
    )
}

async fn a_session(s: &Services) -> String {
    s.sessions.create(SessionKind::Chat, None).await.unwrap();
    s.sessions.list(None, 10).await.unwrap()[0].id.to_string()
}

/// CA 17 : tuer le daemon pendant un tour ; au redémarrage, le tour reprend, rien
/// n'est perdu, rien n'est exécuté deux fois.
#[tokio::test]
async fn ca_17_1_a_turn_interrupted_mid_flight_is_requeued_once() {
    let dir = tempfile::tempdir().unwrap();

    // --- Vie n°1 : le tour est réclamé, puis le processus meurt.
    let sid = {
        let s = boot(dir.path()).await;
        let sid = a_session(&s).await;
        s.turns
            .enqueue(
                &sid,
                TurnKind::Message,
                json!({"text": "calcule la TVA"}),
                None,
                0,
            )
            .await
            .unwrap()
            .expect("tour créé");
        let claimed = s.turns.claim("runner-1").await.unwrap().expect("réclamé");
        assert_eq!(claimed.session_id, sid);
        // Verrou de session : un second runner ne prend rien.
        assert!(s.turns.claim("runner-2").await.unwrap().is_none());
        sid
    };

    // --- Vie n°2 : reprise.
    let s = boot(dir.path()).await;
    let d = Daemon::from_services(s.clone());
    let r = d.recover().await.unwrap();
    assert_eq!(r.turns_requeued, 1);
    assert_eq!(s.turns.pending_count().await.unwrap(), 1);

    // Le tour est réexécutable, et une seule fois.
    let again = s.turns.claim("runner-3").await.unwrap().expect("reprise");
    assert_eq!(again.session_id, sid);
    assert_eq!(again.payload["text"], "calcule la TVA");
    s.turns.complete(&again).await.unwrap();
    assert_eq!(s.turns.pending_count().await.unwrap(), 0);
    assert!(s.turns.claim("runner-4").await.unwrap().is_none());
}

/// #43 : l'écrivain est figé (sauvegarde, réindexation, veille du Mac) plus longtemps que
/// le bail. Le tour en cours n'est pas repris : ni double exécution, ni double livraison.
#[tokio::test]
async fn ca_17_7_a_frozen_writer_does_not_duplicate_a_turn_in_flight() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(TestClock::default());
    let s = Arc::new(
        Services::for_tests(dir.path().to_path_buf(), clock.clone() as SharedClock)
            .await
            .expect("bootstrap"),
    );
    let sid = a_session(&s).await;
    for t in ["premier", "second"] {
        s.turns
            .enqueue(&sid, TurnKind::Message, json!({"text": t}), None, 0)
            .await
            .unwrap()
            .expect("tour créé");
    }
    let en_cours = s.turns.claim("runner-1").await.unwrap().expect("réclamé");

    // L'écrivain part pour un long travail : la file d'écriture est bloquée, aucun
    // battement ne passe, et le bail (60 s) expire.
    let store = s.store.clone();
    let c = clock.clone();
    let fige = tokio::spawn(async move {
        store
            .write(move |_tx| {
                std::thread::sleep(std::time::Duration::from_millis(150));
                c.advance_ms(91_000);
                Ok(())
            })
            .await
            .unwrap();
    });
    fige.await.unwrap();

    // Le runner est vivant : personne ne lui vole son tour.
    assert!(
        s.turns.claim("runner-2").await.unwrap().is_none(),
        "un tour en cours chez un runner vivant n'est pas repris"
    );
    // L'écrivain repart : le battement retrouve son bail, et lui seul clôt le tour.
    s.turns.heartbeat(&en_cours).await.unwrap();
    s.turns.complete(&en_cours).await.unwrap();

    let suivant = s.turns.claim("runner-2").await.unwrap().expect("le second");
    assert_ne!(suivant.id.to_string(), en_cours.id.to_string());
    assert_eq!(suivant.attempts, 1, "le second tour n'a pas été retenté");
    assert_eq!(suivant.payload["text"], "second");
}

/// Un `update_id` Telegram rejoué après le crash ne crée pas un second tour.
#[tokio::test]
async fn replayed_updates_do_not_duplicate_turns() {
    let dir = tempfile::tempdir().unwrap();
    let dedup = Some("tg:update:5501".to_string());

    let first = {
        let s = boot(dir.path()).await;
        let sid = a_session(&s).await;
        s.turns
            .enqueue(
                &sid,
                TurnKind::Message,
                json!({"text": "salut"}),
                dedup.clone(),
                0,
            )
            .await
            .unwrap()
    };
    assert!(first.is_some());

    let s = boot(dir.path()).await;
    let sid = s.sessions.list(None, 10).await.unwrap()[0].id.to_string();
    let second = s
        .turns
        .enqueue(&sid, TurnKind::Message, json!({"text": "salut"}), dedup, 0)
        .await
        .unwrap();
    assert!(second.is_none(), "le doublon doit être ignoré");
    assert_eq!(s.turns.pending_count().await.unwrap(), 1);
}

/// CA 17 : un effet terminé avant le crash est **rejoué**, pas ré-exécuté.
#[tokio::test]
async fn ca_17_2_a_completed_effect_is_replayed_not_reexecuted() {
    let dir = tempfile::tempdir().unwrap();
    let spec = || {
        EffectSpec::new(
            EffectKind::Mcp,
            "mcp__forge__create_pr",
            json!({"title": "corrige la TVA", "branch": "penelope/4312"}),
        )
        .run("r_1")
        .step("ouvrir_pr")
    };

    {
        let s = boot(dir.path()).await;
        let id = match s.effects.plan(spec()).await.unwrap() {
            Planned::Fresh(id) => id,
            other => panic!("{other:?}"),
        };
        s.effects.dispatching(&id).await.unwrap();
        s.effects
            .complete(&id, json!({"number": 91, "url": "https://forge/pr/91"}))
            .await
            .unwrap();
    }

    let s = boot(dir.path()).await;
    let d = Daemon::from_services(s.clone());
    assert!(d.recover().await.unwrap().is_clean());

    match s.effects.plan(spec()).await.unwrap() {
        Planned::Replayed(v) => assert_eq!(v["number"], 91),
        other => panic!("la PR aurait été créée deux fois : {other:?}"),
    }

    // Une tentative logique différente est un effet neuf, volontairement.
    match s.effects.plan(spec().attempt(1)).await.unwrap() {
        Planned::Fresh(_) => {}
        other => panic!("{other:?}"),
    }
}

/// CA 17 : un effet `dispatching` au moment du crash devient `unknown`, lève une
/// demande humaine et n'est **jamais** relancé tout seul.
#[tokio::test]
async fn ca_17_3_an_uncertain_effect_asks_instead_of_retrying() {
    let dir = tempfile::tempdir().unwrap();
    let spec = || {
        EffectSpec::new(
            EffectKind::Tool,
            "send_email",
            json!({"to": "client@exemple.fr"}),
        )
        .session("s_1")
    };

    {
        let s = boot(dir.path()).await;
        let id = match s.effects.plan(spec()).await.unwrap() {
            Planned::Fresh(id) => id,
            other => panic!("{other:?}"),
        };
        s.effects.dispatching(&id).await.unwrap();
    }

    let s = boot(dir.path()).await;
    let d = Daemon::from_services(s.clone());
    let r = d.recover().await.unwrap();
    assert_eq!(r.effects_unknown, 1);
    assert!(!r.is_clean());

    let pending = s.approvals.pending(10).await.unwrap();
    assert_eq!(pending.len(), 1, "une décision humaine est requise");
    assert_eq!(pending[0].kind, penelope_hitl::ApprovalKind::EffectUnknown);

    // Replanifier la même chose ne relance rien : la décision reste due.
    let id = match s.effects.plan(spec()).await.unwrap() {
        Planned::NeedsDecision(id) => id,
        other => panic!("relance silencieuse : {other:?}"),
    };

    // L'humain tranche : « c'est passé ».
    s.effects
        .resolve_unknown(&id, UnknownDecision::MarkCompleted(json!({"sent": true})))
        .await
        .unwrap();
    match s.effects.plan(spec()).await.unwrap() {
        Planned::Replayed(v) => assert_eq!(v["sent"], true),
        other => panic!("{other:?}"),
    }
}

/// Un outil déclaré idempotent peut, lui, repartir sans humain.
#[tokio::test]
async fn an_idempotent_tool_may_be_retried_without_a_human() {
    let dir = tempfile::tempdir().unwrap();
    let spec = || {
        EffectSpec::new(
            EffectKind::Mcp,
            "mcp__forge__get_issue",
            json!({"id": 4312}),
        )
        .idempotent(true)
    };

    {
        let s = boot(dir.path()).await;
        let id = match s.effects.plan(spec()).await.unwrap() {
            Planned::Fresh(id) => id,
            other => panic!("{other:?}"),
        };
        s.effects.dispatching(&id).await.unwrap();
    }

    let s = boot(dir.path()).await;
    let d = Daemon::from_services(s.clone());
    let r = d.recover().await.unwrap();
    assert_eq!(r.effects_unknown, 0, "un outil idempotent ne bloque pas");
    assert!(r.is_clean());
    assert!(s.approvals.pending(10).await.unwrap().is_empty());
}

/// §4.3 : coupure **avant** les en-têtes ⇒ `send_unknown`, coût possiblement facturé.
#[tokio::test]
async fn ca_17_4_llm_calls_are_classified_by_where_the_crash_happened() {
    let dir = tempfile::tempdir().unwrap();
    {
        let s = boot(dir.path()).await;
        // Partie, pas d'en-têtes.
        s.llm_state
            .plan(
                penelope_llm::PlannedCall {
                    id: "q_avant",
                    session_id: None,
                    run_id: None,
                    model: "anthropic/claude-sonnet-4.5",
                    provider: "openrouter",
                    keys: penelope_llm::RequestKeys::default(),
                },
                &json!({"m": 1}),
            )
            .await
            .unwrap();
        assert!(s.llm_state.dispatching("q_avant").await.unwrap());

        // Partie, en-têtes reçus : sûrement facturée.
        s.llm_state
            .plan(
                penelope_llm::PlannedCall {
                    id: "q_apres",
                    session_id: None,
                    run_id: None,
                    model: "anthropic/claude-sonnet-4.5",
                    provider: "openrouter",
                    keys: penelope_llm::RequestKeys::default(),
                },
                &json!({"m": 2}),
            )
            .await
            .unwrap();
        s.llm_state.dispatching("q_apres").await.unwrap();
        s.llm_state.response_started("q_apres").await.unwrap();

        // Jamais partie.
        s.llm_state
            .plan(
                penelope_llm::PlannedCall {
                    id: "q_jamais",
                    session_id: None,
                    run_id: None,
                    model: "anthropic/claude-sonnet-4.5",
                    provider: "openrouter",
                    keys: penelope_llm::RequestKeys::default(),
                },
                &json!({"m": 3}),
            )
            .await
            .unwrap();
    }

    let s = boot(dir.path()).await;
    let d = Daemon::from_services(s.clone());
    let r = d.recover().await.unwrap();
    assert_eq!(r.llm_unknown, 1);

    let avant = s.llm_state.get("q_avant").await.unwrap().unwrap();
    assert_eq!(avant.state, penelope_llm::state::LlmState::SendUnknown);
    assert!(avant.maybe_billed);

    let apres = s.llm_state.get("q_apres").await.unwrap().unwrap();
    assert_eq!(apres.state, penelope_llm::state::LlmState::Failed);
    assert!(apres.maybe_billed, "les en-têtes reçus ⇒ facturé");

    let jamais = s.llm_state.get("q_jamais").await.unwrap().unwrap();
    assert_eq!(jamais.state, penelope_llm::state::LlmState::Planned);

    // La politique décide du renvoi automatique, pas le hasard.
    assert!(s.llm_state.may_retry("openrouter"));
    assert!(!s.llm_state.may_retry("un-provider-inconnu"));
    let strict = penelope_llm::state::LlmStateMachine::new(s.store.clone(), s.clock.clone())
        .with_policy(penelope_llm::state::UnknownSendPolicy::AskHuman);
    assert!(!strict.may_retry("openrouter"));
}

// Le curseur et les preuves V1 restent consultables après reprise, sans aucun pilote.
async fn archived(dir: &std::path::Path, state: &'static str) -> String {
    let s = boot(dir).await;
    let sid = s
        .sessions
        .create(SessionKind::WorkflowRun, None)
        .await
        .unwrap()
        .id
        .to_string();
    let key = sid.clone();
    s.store.write(move|tx|{
        tx.execute("INSERT INTO workflow_runs(id,workflow_id,session_id,state,current_step,iterations,step_outputs,started_at,updated_at) VALUES('r_old','ticket',?1,?2,'deux',1,?3,'2025-01-01','2025-01-02')",penelope_store::rusqlite::params![key,state,json!({"__last":{"ok":true}}).to_string()])?;
        tx.execute("INSERT INTO workflow_step_log(run_id,step_id,started_at,output) VALUES('r_old','un','2025-01-01',?1)",[json!({"ok":true}).to_string()])?;
        Ok(())
    }).await.unwrap();
    sid
}
#[tokio::test]
async fn a_legacy_turn_cannot_reactivate_an_archived_session() {
    let dir = tempfile::tempdir().unwrap();
    let sid = archived(dir.path(), "running").await;
    let s = boot(dir.path()).await;
    let d = Arc::new(Daemon::from_services(s.clone()));
    s.turns
        .enqueue(
            &sid,
            TurnKind::Message,
            json!({"text":"reprendre","origin":{"channel":"cli"}}),
            None,
            0,
        )
        .await
        .unwrap();
    let turn = s.turns.claim("legacy").await.unwrap().unwrap();
    let outcome =
        penelope_daemon::runner::process(&d, turn, std::time::Duration::from_secs(30)).await;
    assert!(
        matches!(outcome,penelope_agent::TurnOutcome::Failed{error} if error.contains("lecture seule"))
    );
    assert_eq!(s.turns.pending_count().await.unwrap(), 0);
    assert!(
        penelope_app::mission::start(
            &s,
            &sid,
            penelope_app::mission::Request {
                goal: "reprise".into(),
                ..Default::default()
            },
            &penelope_app::bus::Origin::Cli
        )
        .await
        .is_err()
    );
    assert!(
        penelope_app::mission::read(&s, &sid)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn ca_17_5_a_run_resumes_at_its_current_step() {
    let dir = tempfile::tempdir().unwrap();
    let sid = archived(dir.path(), "running").await;
    for _ in 0..2 {
        let s = boot(dir.path()).await;
        Daemon::from_services(s.clone()).recover().await.unwrap();
        let snapshot=s.store.read(|c|Ok(c.query_row("SELECT session_id,state,current_step,iterations,step_outputs,(SELECT COUNT(*) FROM workflow_step_log WHERE run_id=r.id) FROM workflow_runs r WHERE id='r_old'",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?,r.get::<_,String>(4)?,r.get::<_,i64>(5)?)))?)).await.unwrap();
        assert_eq!(
            snapshot,
            (
                sid.clone(),
                "running".into(),
                "deux".into(),
                1,
                json!({"__last":{"ok":true}}).to_string(),
                1
            )
        );
        assert_eq!(s.turns.pending_count().await.unwrap(), 0);
    }
}
#[tokio::test]
async fn ca_12_2_runs_are_recovered_at_their_current_step() {
    let dir = tempfile::tempdir().unwrap();
    archived(dir.path(), "paused").await;
    let s = boot(dir.path()).await;
    Daemon::from_services(s.clone()).recover().await.unwrap();
    let r = penelope_ops::session_ops::export(&s, "run", Some("r_old"))
        .await
        .unwrap();
    let text = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
    let rows: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows[0]["run"]["state"], "paused");
    assert_eq!(rows[0]["run"]["current_step"], "deux");
    assert_eq!(rows[0]["run"]["iterations"], 1);
    assert_eq!(rows[1]["step"]["output"]["ok"], true);
    assert_eq!(rows.iter().filter(|v| v["type"] == "step").count(), 1);
    assert!(
        penelope_ops::session_ops::export(&s, "run", Some("../escape"))
            .await
            .is_err()
    );
    assert_eq!(s.turns.pending_count().await.unwrap(), 0);
}

/// Le journal d'événements reste vérifiable après le crash, et une altération se voit.
#[tokio::test]
async fn ca_17_6_the_event_chain_survives_and_detects_tampering() {
    use penelope_kernel::event::EventDraft;

    let dir = tempfile::tempdir().unwrap();
    {
        let s = boot(dir.path()).await;
        for i in 0..20 {
            s.events
                .append(EventDraft::new("turn.started", json!({"n": i})))
                .await
                .unwrap();
        }
    }

    let s = boot(dir.path()).await;
    let report = s.events.verify().await.unwrap();
    assert!(report.ok, "{report:?}");
    assert!(report.checked >= 20);
    assert_eq!(s.store.integrity().unwrap(), "ok");

    // Sauvegarde à chaud : la copie est lisible et vérifiable elle aussi.
    let backup = dir.path().join("copie.db");
    s.store.backup_to(&backup).unwrap();
    assert!(backup.is_file());

    // Altération directe d'une charge utile : la chaîne casse au bon endroit.
    s.store
        .write_blocking(|tx| {
            tx.execute(
                "UPDATE events SET payload = '{\"n\":999}' WHERE id = (SELECT MIN(id)+3 FROM events)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let broken = s.events.verify().await.unwrap();
    assert!(!broken.ok, "l'altération doit être détectée");
    assert!(broken.first_broken.is_some());
}

/// Un effet en vol dans le **même** processus n'est pas planifié deux fois.
#[tokio::test]
async fn double_planning_inside_one_process_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let s = boot(dir.path()).await;
    let spec = || EffectSpec::new(EffectKind::Tool, "shell_exec", json!({"cmd": "cargo test"}));

    let id = match s.effects.plan(spec()).await.unwrap() {
        Planned::Fresh(id) => id,
        other => panic!("{other:?}"),
    };
    // Tant qu'il n'est que `planned`, replanifier reprend le même effet : même
    // identifiant, donc une seule ligne dans le ledger.
    match s.effects.plan(spec()).await.unwrap() {
        Planned::Fresh(again) => assert_eq!(again.as_str(), id.as_str()),
        other => panic!("{other:?}"),
    }

    // Une fois parti, la seconde planification voit qu'il est en vol.
    s.effects.dispatching(&id).await.unwrap();
    match s.effects.plan(spec()).await.unwrap() {
        Planned::InFlight(other) => assert_eq!(other.as_str(), id.as_str()),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        s.effects
            .count_by_state(penelope_kernel::effects::EffectState::Dispatching)
            .await
            .unwrap(),
        1
    );
}

/// La configuration publiée avant le crash est celle qui revient au démarrage :
/// `mutate` écrit le fichier avant de publier la génération N+1 (§4.4).
#[tokio::test]
async fn the_configuration_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (path, generation) = {
        let s = boot(dir.path()).await;
        let d = Daemon::from_services(s.clone());
        let g = d
            .publish_config("test", |c| {
                c.context.compaction_threshold = 0.71;
                Ok(vec!["context.compaction_threshold".into()])
            })
            .unwrap();
        (s.config.path().to_path_buf(), g)
    };
    assert_eq!(generation, 2);

    let s = boot(dir.path()).await;
    let reloaded = penelope_kernel::config::ConfigStore::load_or_create(
        &path,
        Some(s.store.clone()),
        s.clock.clone(),
        42,
    )
    .unwrap();
    assert_eq!(
        reloaded.config().context.compaction_threshold,
        0.71,
        "la génération publiée doit être relue du disque"
    );
    assert_eq!(
        reloaded.generation(),
        1,
        "un démarrage repart à la génération 1"
    );
}

async fn running_mission(s: &Arc<Services>) -> String {
    let sid = a_session(s).await;
    penelope_app::mission::start(
        s,
        &sid,
        penelope_app::mission::Request {
            goal: "calculer un total".into(),
            ..Default::default()
        },
        &penelope_app::bus::Origin::Cli,
    )
    .await
    .unwrap();
    s.turns
        .enqueue(
            &sid,
            TurnKind::Message,
            json!({"text":"calculer un total"}),
            None,
            0,
        )
        .await
        .unwrap();
    sid
}

#[tokio::test]
async fn mission_legacy_gap_waits_instead_of_running_without_work() {
    let dir = tempfile::tempdir().unwrap();
    let sid = {
        let s = boot(dir.path()).await;
        let sid = running_mission(&s).await;
        let turn = s.turns.claim("old").await.unwrap().unwrap();
        // État 1.0.139 après clôture, sans génération ni décision persistée.
        let key = penelope_app::mission::key(&sid);
        let mut raw: serde_json::Value =
            serde_json::from_str(&s.kv_get(&key).await.unwrap().unwrap()).unwrap();
        raw.as_object_mut().unwrap().remove("generation");
        s.kv_set(&key, &raw.to_string()).await.unwrap();
        s.turns.complete(&turn).await.unwrap();
        sid
    };
    for _ in 0..2 {
        let s = boot(dir.path()).await;
        Daemon::from_services(s.clone()).recover().await.unwrap();
        let m = penelope_app::mission::load(&s, &sid).await.unwrap();
        assert_eq!(m.state, penelope_app::mission::State::Waiting);
        assert!(!m.note.is_empty());
        assert_eq!(s.turns.queued_for(&sid).await.unwrap(), 0);
    }
}

#[tokio::test]
async fn mission_failed_close_cannot_advance() {
    let dir = tempfile::tempdir().unwrap();
    let s = boot(dir.path()).await;
    let sid = running_mission(&s).await;
    let d = Arc::new(Daemon::from_services(s.clone()));
    let p = Arc::new(penelope_llm::mock::MockProvider::new());
    p.reply(r#"{"complexity":"low"}"#);
    p.reply("Je poursuis.");
    d.set_provider_override(p);
    let turn = s.turns.claim("runner").await.unwrap().unwrap();
    s.store
        .write(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER refuse_close BEFORE UPDATE OF state ON turn_queue
          WHEN NEW.state IN ('done','failed') BEGIN SELECT RAISE(ABORT,'test fermeture'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let out = penelope_daemon::runner::process(&d, turn, std::time::Duration::from_secs(5)).await;
    assert_eq!(
        penelope_app::mission::load(&s, &sid).await.unwrap().turns,
        0
    );
    assert!(matches!(
        out,
        penelope_app::outcome::TurnOutcome::Failed { .. }
    ));
}

/// Le tour est clos mais SQLite refuse la suite et la mise en attente. Le redémarrage doit publier
/// exactement une relance sans rejouer la réponse du modèle.
#[tokio::test]
async fn mission_failed_followup_retries_only_publication() {
    failed_publication(true).await;
}

#[tokio::test]
async fn mission_failed_followup_frees_owner_without_restart() {
    failed_publication(false).await;
}

async fn failed_publication(also_refuse_parking: bool) {
    let dir = tempfile::tempdir().unwrap();
    let sid = {
        let s = boot(dir.path()).await;
        let sid = running_mission(&s).await;
        let d = Arc::new(Daemon::from_services(s.clone()));
        let p = Arc::new(penelope_llm::mock::MockProvider::new());
        p.reply(r#"{"complexity":"low"}"#);
        p.reply("Je poursuis.");
        d.set_provider_override(p);
        let turn = s.turns.claim("runner").await.unwrap().unwrap();
        s.store
            .write(move |tx| {
                tx.execute_batch(
                    "CREATE TEMP TRIGGER refuse_next BEFORE INSERT ON turn_queue
                BEGIN SELECT RAISE(ABORT,'test publication'); END;",
                )?;
                if also_refuse_parking {
                    tx.execute_batch(
                        "CREATE TEMP TRIGGER refuse_parking BEFORE UPDATE OF k ON kv
                        BEGIN SELECT RAISE(ABORT,'test isolation'); END;",
                    )?;
                }
                Ok(())
            })
            .await
            .unwrap();
        let out =
            penelope_daemon::runner::process(&d, turn, std::time::Duration::from_secs(5)).await;
        assert!(
            matches!(out, penelope_app::outcome::TurnOutcome::Answered { .. }),
            "{out:?}"
        );
        assert_eq!(s.turns.queued_for(&sid).await.unwrap(), 0);
        assert_eq!(
            penelope_app::mission::load(&s, &sid).await.unwrap().turns,
            0
        );
        if !also_refuse_parking {
            assert_eq!(
                penelope_app::mission::load(&s, &sid).await.unwrap().state,
                penelope_app::mission::State::Waiting
            );
            assert!(
                s.kv_get(&format!("turn.followup.{sid}"))
                    .await
                    .unwrap()
                    .is_none()
            );
            s.store
                .write(|tx| {
                    tx.execute_batch("DROP TRIGGER refuse_next")?;
                    Ok(())
                })
                .await
                .unwrap();
            s.turns
                .enqueue(&sid, TurnKind::Message, json!({"text":"bonjour"}), None, 0)
                .await
                .unwrap();
            assert!(s.turns.claim("owner").await.unwrap().is_some());
            return;
        }
        assert!(
            s.kv_get(&format!("turn.followup.{sid}"))
                .await
                .unwrap()
                .is_some()
        );
        sid
    };
    for _ in 0..2 {
        let s = boot(dir.path()).await;
        Daemon::from_services(s.clone()).recover().await.unwrap();
        assert_eq!(
            penelope_app::mission::load(&s, &sid).await.unwrap().turns,
            1
        );
        assert_eq!(s.turns.queued_for(&sid).await.unwrap(), 1);
        assert!(
            s.kv_get(&format!("turn.followup.{sid}"))
                .await
                .unwrap()
                .is_none()
        );
    }
}

#[tokio::test]
async fn invalid_resume_does_not_call_the_model_or_advance_the_mission() {
    let dir = tempfile::tempdir().unwrap();
    let s = boot(dir.path()).await;
    let sid = running_mission(&s).await;
    let d = Arc::new(Daemon::from_services(s.clone()));
    let model = Arc::new(penelope_llm::mock::MockProvider::new());
    model.reply("inattendu");
    d.set_provider_override(model.clone());
    s.turns
        .enqueue(
            &sid,
            TurnKind::Resume,
            json!({"retry":true,"approval_id":"a"}),
            None,
            20,
        )
        .await
        .unwrap();
    let t = s.turns.claim("r").await.unwrap().unwrap();
    let stale = t.clone();
    let expected = d.run_turn(&t).await;
    let mut waiter = d.bus.wait_for(t.id.as_str());
    let out = penelope_daemon::runner::process(&d, t, std::time::Duration::from_secs(1)).await;
    assert_eq!(out, expected);
    assert_eq!(waiter.try_recv().unwrap(), out);
    // Le bail a déjà été libéré, un second rejet ne doit pas toucher au tour suivant.
    let late = penelope_daemon::runner::process(&d, stale, std::time::Duration::from_secs(1)).await;
    assert_eq!(late, out);
    assert_eq!(model.call_count(), 0);
    assert!(matches!(
        out,
        penelope_app::outcome::TurnOutcome::Failed { .. }
    ));
    assert_eq!(
        penelope_app::mission::load(&s, &sid).await.unwrap().turns,
        0
    );
    assert_eq!(
        s.turns.claim("r").await.unwrap().unwrap().kind,
        TurnKind::Message
    );
}

/// Après reprise, un tour orphelin ne doit jamais atteindre le fournisseur.
#[tokio::test]
async fn an_orphan_after_recovery_fails_before_inference() {
    let dir = tempfile::tempdir().unwrap();
    {
        let s = boot(dir.path()).await;
        s.turns
            .enqueue(
                "absente",
                TurnKind::Message,
                json!({"text":"suite","origin":{"channel":"cli"}}),
                None,
                0,
            )
            .await
            .unwrap()
            .unwrap();
        s.turns.claim("first").await.unwrap().unwrap();
    }
    let s = boot(dir.path()).await;
    assert_eq!(s.turns.recover_on_boot().await.unwrap(), 1);
    let turn = s.turns.claim("second").await.unwrap().unwrap();
    let d = Arc::new(Daemon::from_services(s.clone()));
    let provider = Arc::new(penelope_llm::mock::MockProvider::new());
    d.set_provider_override(provider.clone());
    let outcome =
        penelope_daemon::runner::process(&d, turn, std::time::Duration::from_secs(5)).await;
    assert!(
        matches!(outcome, penelope_agent::TurnOutcome::Failed { .. }),
        "{outcome:?}"
    );
    assert_eq!(provider.call_count(), 0);
    assert_eq!(s.turns.pending_count().await.unwrap(), 0);
}
