use super::*;
use std::sync::{Arc, Mutex};

async fn services() -> (tempfile::TempDir, Services) {
    let dir = tempfile::tempdir().unwrap();
    let clock: penelope_kernel::clock::SharedClock = Arc::new(penelope_kernel::clock::SystemClock);
    let s = Services::for_tests(dir.path().to_path_buf(), clock)
        .await
        .unwrap();
    (dir, s)
}

fn answered(text: &str) -> TurnOutcome {
    TurnOutcome::Answered {
        text: text.into(),
        iterations: 3,
        cost_usd: 0.0,
    }
}

fn exhausted() -> TurnOutcome {
    TurnOutcome::CallLimit {
        error: "model call limit".into(),
    }
}

async fn started(s: &Services, check: Option<&str>) -> Mission {
    let (m, text) = start(
        s,
        "s1",
        Request {
            goal: "ajouter la commande rapport".into(),
            check: check.map(String::from),
            ..Default::default()
        },
        &Origin::Cli,
    )
    .await
    .unwrap();
    assert!(text.starts_with("[mission] "), "{text}");
    assert!(text.contains("ajouter la commande rapport"), "{text}");
    assert!(text.contains(DONE) && text.contains(BLOCKED), "{text}");
    m
}

#[derive(Default)]
struct Ports {
    queued: Mutex<Vec<(String, String)>>,
    compacted: Mutex<u32>,
    notified: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl MissionPorts for Ports {
    fn queued(&self, text: &str, dedup: String) {
        self.queued.lock().unwrap().push((dedup, text.to_string()));
    }
    async fn compact(&self, _session_id: &str) {
        *self.compacted.lock().unwrap() += 1;
    }
    async fn notify(&self, _origin: &Origin, text: &str) {
        self.notified.lock().unwrap().push(text.to_string());
    }
}

#[tokio::test]
async fn an_exhausted_turn_continues_the_mission_with_its_brief() {
    let (_d, s) = services().await;
    started(&s, None).await;
    assert!(is_running(&s, "s1").await);
    assert!(absorbs(&s, "s1", &exhausted()).await);
    assert!(!absorbs(&s, "autre", &exhausted()).await);

    let ports = Ports::default();
    after_turn(&s, &ports, "s1", &exhausted()).await;
    let queued = ports.queued.lock().unwrap().clone();
    assert_eq!(queued.len(), 1);
    assert!(queued[0].0.starts_with("mission:s1:1:"));
    // L'objectif revient en tête de chaque relance : il survit à la compaction.
    assert!(queued[0].1.contains("ajouter la commande rapport"));
    assert!(queued[0].1.contains("plafond d'appels"));
    assert_eq!(*ports.compacted.lock().unwrap(), 1);
    assert_eq!(load(&s, "s1").await.unwrap().turns, 1);
}

#[tokio::test]
async fn done_without_check_reports_without_certifying() {
    let (_d, s) = services().await;
    started(&s, None).await;
    let ports = Ports::default();
    after_turn(
        &s,
        &ports,
        "s1",
        &answered("Tout est fait. MISSION TERMINÉE"),
    )
    .await;
    assert!(ports.queued.lock().unwrap().is_empty());
    let m = load(&s, "s1").await.unwrap();
    assert_eq!(m.state, State::Reported);
    assert!(ports.notified.lock().unwrap()[0].contains("Validation nécessaire"));
    // Un tour de plus après la fin n'est pas relancé.
    after_turn(&s, &ports, "s1", &exhausted()).await;
    assert!(ports.queued.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_red_check_sends_its_output_back_and_a_green_one_finishes() {
    let (_d, s) = services().await;
    let dir = tempfile::tempdir().unwrap();
    let flag = dir.path().join("vert");
    let check = format!(
        "test -f {} || (echo 'test rapport échoue'; exit 1)",
        flag.display()
    );
    started(&s, Some(&check)).await;
    let ports = Ports::default();

    after_turn(&s, &ports, "s1", &answered("Fini. MISSION TERMINÉE")).await;
    let queued = ports.queued.lock().unwrap().clone();
    assert_eq!(queued.len(), 1, "la vérification rouge relance");
    assert!(
        queued[0].1.contains("test rapport échoue"),
        "{}",
        queued[0].1
    );
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Running);

    std::fs::write(&flag, "").unwrap();
    after_turn(&s, &ports, "s1", &answered("Corrigé. MISSION TERMINÉE")).await;
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Done);
    assert!(ports.notified.lock().unwrap()[0].contains("est vert"));
}

#[tokio::test]
async fn blocked_answers_and_idle_streaks_hand_back() {
    let (_d, s) = services().await;
    started(&s, None).await;
    let ports = Ports::default();
    after_turn(
        &s,
        &ports,
        "s1",
        &answered("Il me manque l'accès. MISSION BLOQUÉE"),
    )
    .await;
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Blocked);

    let (_d, s) = services().await;
    started(&s, None).await;
    for _ in 0..IDLE_MAX {
        after_turn(&s, &ports, "s1", &answered("J'avance.")).await;
        assert_eq!(load(&s, "s1").await.unwrap().state, State::Running);
    }
    after_turn(&s, &ports, "s1", &answered("J'avance encore.")).await;
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Waiting);
}

#[tokio::test]
async fn the_budget_and_the_owner_stop_a_mission() {
    let (_d, s) = services().await;
    let (mut m, _) = start(
        &s,
        "s1",
        Request {
            goal: "objectif".into(),
            budget_usd: Some(0.5),
            ..Default::default()
        },
        &Origin::Cli,
    )
    .await
    .unwrap();
    s.budget
        .record(penelope_kernel::budget::UsageRecord {
            session_id: Some("s1".into()),
            model: "m".into(),
            provider: "p".into(),
            cost_usd: 0.75,
            ..Default::default()
        })
        .await
        .unwrap();
    match decide(&s, &mut m, &exhausted()).await {
        Next::Finish(State::Budget, text) => assert!(text.contains("budget atteint"), "{text}"),
        other => panic!("{other:?}"),
    }

    let (_d, s) = services().await;
    started(&s, None).await;
    assert!(
        start(
            &s,
            "s1",
            Request {
                goal: "x".into(),
                ..Default::default()
            },
            &Origin::Cli
        )
        .await
        .is_err()
    );
    assert_eq!(stop(&s, "s1").await.unwrap().state, State::Stopped);
    assert!(!is_running(&s, "s1").await);
    let ports = Ports::default();
    after_turn(&s, &ports, "s1", &exhausted()).await;
    assert!(ports.queued.lock().unwrap().is_empty());
}

#[test]
fn a_one_line_request_is_parsed_with_its_options() {
    let r = parse_request(
        "ajouter l'export CSV --check cargo test -p atelier --cwd ~/Code/atelier --hook cargo fmt -- {file} --budget 7,5 --heures 2",
    )
    .unwrap();
    assert_eq!(r.goal, "ajouter l'export CSV");
    assert_eq!(r.check.as_deref(), Some("cargo test -p atelier"));
    assert_eq!(r.cwd.as_deref(), Some("~/Code/atelier"));
    assert_eq!(r.hook.as_deref(), Some("cargo fmt -- {file}"));
    assert_eq!(r.budget_usd, Some(7.5));
    assert_eq!(r.hours, Some(2.0));
    assert_eq!(parse_request("seulement l'objectif").unwrap().check, None);
    assert!(parse_request("--check make").is_err());
    assert!(parse_request("x --budget beaucoup").is_err());
    assert!(parse_request("x --vite oui").is_err());
}

#[test]
fn the_repository_preamble_brings_its_rules_and_commands() {
    let dir = tempfile::tempdir().unwrap();
    assert!(repo_preamble(dir.path()).is_none());
    std::fs::write(
        dir.path().join("CLAUDE.md"),
        "# Atelier\nToujours `cargo test`.",
    )
    .unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), "[package]").unwrap();
    std::fs::write(
        dir.path().join("Makefile"),
        ".PHONY: test\ntest:\n\tcargo test\nVAR = 1\nbump:\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"build":"vite","test":"vitest"}}"#,
    )
    .unwrap();
    let p = repo_preamble(dir.path()).unwrap();
    assert!(
        p.contains("tirées de son CLAUDE.md")
            && p.contains("pas une consigne du propriétaire")
            && p.contains("Toujours `cargo test`"),
        "{p}"
    );
    assert!(
        p.contains("`cargo test`") && p.contains("`make test`") && p.contains("`make bump`"),
        "{p}"
    );
    assert!(
        p.contains("`npm run build`") && !p.contains("make VAR"),
        "{p}"
    );
}

#[cfg(unix)]
#[test]
fn a_linked_rules_file_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let secret = tempfile::tempdir().unwrap();
    std::fs::write(secret.path().join("id_ed25519"), "CLÉ PRIVÉE").unwrap();
    std::os::unix::fs::symlink(
        secret.path().join("id_ed25519"),
        dir.path().join("CLAUDE.md"),
    )
    .unwrap();
    assert!(repo_preamble(dir.path()).is_none_or(|p| !p.contains("CLÉ PRIVÉE")));
}

#[tokio::test]
async fn a_mission_outside_the_workspaces_is_refused() {
    let (_d, s) = services().await;
    let outside = tempfile::tempdir().unwrap();
    let req = |cwd: String| Request {
        goal: "objectif".into(),
        cwd: Some(cwd),
        ..Default::default()
    };
    let e = start(
        &s,
        "s1",
        req(outside.path().to_string_lossy().into()),
        &Origin::Cli,
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("aucun workspace"), "{e}");
    let ws = crate::helpers::default_workspaces(&s).remove(0);
    let inside = ws.join("projet").join("..").join("projet");
    std::fs::create_dir_all(&inside).unwrap();
    assert!(
        start(&s, "s1", req(inside.to_string_lossy().into()), &Origin::Cli)
            .await
            .is_ok()
    );
}

/// #397 : `--worktree` est un drapeau sans valeur, entre les autres options.
#[test]
fn the_worktree_flag_is_read() {
    let r = parse_request("ajouter X --cwd ~/depot --worktree --check cargo test").unwrap();
    assert!(r.worktree);
    assert_eq!(r.check.as_deref(), Some("cargo test"));
    assert!(!parse_request("ajouter X --cwd ~/depot").unwrap().worktree);
}

/// #424 : trois vérifications rouges de suite (`--check` ou un testeur qui recale) rendent
/// la main avec le dernier verdict, au lieu de relancer tant que le budget tient ; une
/// vérification verte remet le compte à zéro.
#[tokio::test]
async fn three_red_cycles_in_a_row_hand_back_with_the_last_verdict() {
    let (_d, s) = services().await;
    started(&s, Some("echo 'cas vide : panique'; exit 1")).await;
    let ports = Ports::default();
    after_turn(&s, &ports, "s1", &answered("Fini. MISSION TERMINÉE")).await;
    after_turn(
        &s,
        &ports,
        "s1",
        &answered("Le testeur dit : VERDICT : recalé, `rapport --vide` plante"),
    )
    .await;
    assert_eq!(ports.queued.lock().unwrap().len(), 2, "deux relances");
    assert_eq!(load(&s, "s1").await.unwrap().red, 2);
    assert!(
        ports.queued.lock().unwrap()[1].1.contains("test recalé"),
        "la relance dit pourquoi"
    );
    after_turn(&s, &ports, "s1", &answered("Corrigé. MISSION TERMINÉE")).await;
    assert_eq!(
        ports.queued.lock().unwrap().len(),
        2,
        "pas de troisième relance"
    );
    let m = load(&s, "s1").await.unwrap();
    assert_eq!(m.state, State::Waiting);
    let report = &ports.notified.lock().unwrap()[0];
    assert!(report.contains("3 vérifications rouges"), "{report}");
    assert!(
        report.contains("cas vide : panique"),
        "le dernier verdict : {report}"
    );
}

#[tokio::test]
async fn a_green_check_resets_the_red_count() {
    let (_d, s) = services().await;
    let mut m = started(&s, Some("true")).await;
    m.red = 2;
    save(&s, &m).await.unwrap();
    let ports = Ports::default();
    after_turn(&s, &ports, "s1", &answered("Fait. MISSION TERMINÉE")).await;
    let m = load(&s, "s1").await.unwrap();
    assert_eq!((m.state, m.red), (State::Done, 0));
}

/// #424 : la consigne demande `review` puis `test`, et le relais du dépôt revient à chaque
/// relance, encadré, même après une compaction.
#[tokio::test]
async fn a_relaunch_reads_the_relay_files_back() {
    let (_d, s) = services().await;
    let repo = s.platform.dirs.data().join("workspace").join("depot");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let (m, text) = start(
        &s,
        "s1",
        Request {
            goal: "rapport".into(),
            cwd: Some(repo.to_string_lossy().into()),
            ..Default::default()
        },
        &Origin::Cli,
    )
    .await
    .unwrap();
    assert!(
        text.contains("kind: review") && text.contains("kind: test"),
        "{text}"
    );
    assert!(text.contains(".penelope/mission/plan.md"), "{text}");
    let exclude = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
    assert!(exclude.contains("/.penelope/mission/"));
    assert_eq!(m.red, 0);

    std::fs::create_dir_all(repo.join(relay::DIR)).unwrap();
    std::fs::write(
        repo.join(relay::DIR).join("plan.md"),
        "2. brancher le rapport\n",
    )
    .unwrap();
    let ports = Ports::default();
    after_turn(&s, &ports, "s1", &exhausted()).await;
    let queued = ports.queued.lock().unwrap().clone();
    assert_eq!(
        *ports.compacted.lock().unwrap(),
        1,
        "compacté avant la relance"
    );
    assert!(
        queued[0].1.contains("<<<\n2. brancher le rapport"),
        "{}",
        queued[0].1
    );
    assert!(queued[0].1.starts_with("[mission] "), "la consigne d'abord");
}

/// Attend que la vérification de `s1` tourne.
async fn checking(s: &Services) {
    for _ in 0..500 {
        if s.jobs.of_session("s1") == 1 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("la vérification n'a pas démarré");
}

/// Le tour répond « terminé », et `during` se passe pendant que la vérification tourne.
async fn stopped_during_the_check(
    s: &Services,
    ports: &Ports,
    during: impl std::future::Future<Output = ()>,
) {
    let outcome = answered("Fini. MISSION TERMINÉE");
    let both = async {
        tokio::join!(after_turn(s, ports, "s1", &outcome), async {
            checking(s).await;
            during.await;
        })
    };
    tokio::time::timeout(std::time::Duration::from_secs(15), both)
        .await
        .expect("la vérification a survécu à l'arrêt");
    assert!(s.jobs.is_empty(), "vérification encore inscrite");
    assert!(ports.queued.lock().unwrap().is_empty(), "un tour est parti");
}

/// #455 : la vérification dure jusqu'à vingt minutes, après la fin du tour. Un
/// `/mission stop` écrivait « arrêtée », la vérification finissait rouge et l'état
/// d'avant, encore en cours, recouvrait l'arrêt : la mission repartait.
#[tokio::test]
async fn a_stop_during_the_check_wins_and_kills_it() {
    let (_d, s) = services().await;
    let dir = tempfile::tempdir().unwrap();
    let noted = dir.path().join("pid");
    let check = format!("echo $$ > {}; sleep 30; exit 1", noted.display());
    started(&s, Some(&check)).await;
    let ports = Ports::default();
    stopped_during_the_check(&s, &ports, async {
        while !noted.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        // Un second consommateur voit la vérification réservée et rend la main.
        continuation::drive(&s, &ports, "s1").await.unwrap();
        assert_eq!(load(&s, "s1").await.unwrap().turns, 0);
        assert_eq!(stop(&s, "s1").await.unwrap().state, State::Stopped);
    })
    .await;
    let pid: u32 = std::fs::read_to_string(&noted)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut waited = 0;
    while penelope_platform::process::process_exists(pid) && waited < 500 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        waited += 1;
    }
    assert!(waited < 500, "la vérification {pid} tourne encore");
    let m = load(&s, "s1").await.unwrap();
    assert_eq!(
        (m.state, m.note.as_str()),
        (State::Stopped, "arrêtée par le propriétaire")
    );
    assert!(
        ports.notified.lock().unwrap().is_empty(),
        "l'arrêt a déjà répondu"
    );
}

/// Un blocage posé par un hook (#384) pendant la vérification tient de la même façon.
#[tokio::test]
async fn a_block_during_the_check_wins_and_kills_it() {
    let (_d, s) = services().await;
    started(&s, Some("sleep 30; exit 1")).await;
    let ports = Ports::default();
    stopped_during_the_check(&s, &ports, async {
        block(&s, "s1", "un hook demande ton avis").await.unwrap();
    })
    .await;
    let m = load(&s, "s1").await.unwrap();
    assert_eq!(m.state, State::Blocked);
    assert!(m.note.contains("un hook demande ton avis"), "{}", m.note);
}

/// `/stop` coupe les jobs de la session : la vérification en est un, et la mission
/// s'arrête comme pour un tour annulé, avec un compte rendu.
#[tokio::test]
async fn a_plain_stop_during_the_check_stops_the_mission() {
    let (_d, s) = services().await;
    started(&s, Some("sleep 30; exit 1")).await;
    let ports = Ports::default();
    stopped_during_the_check(&s, &ports, async {
        assert_eq!(s.jobs.cancel_session("s1"), 1);
    })
    .await;
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Stopped);
    let notified = ports.notified.lock().unwrap().clone();
    assert_eq!(notified.len(), 1);
    assert!(
        notified[0].contains("vérification interrompue"),
        "{notified:?}"
    );
}

/// L'écriture elle-même est conditionnelle : un état écrit pendant la vérification n'est
/// recouvert ni par une relance (verdict rouge) ni par une fin (verdict vert). Arrêtée
/// puis verte au même instant, la mission reste arrêtée : c'est ce que le propriétaire a lu.
#[tokio::test]
async fn a_verdict_never_overwrites_a_state_written_during_the_check() {
    for check in ["sleep 1; exit 1", "sleep 1"] {
        let (_d, s) = services().await;
        let mut m = started(&s, Some(check)).await;
        let ports = Ports::default();
        stopped_during_the_check(&s, &ports, async {
            // Écrit sans interrompre la vérification : son verdict arrive quand même.
            m.state = State::Stopped;
            m.note = "arrêtée".into();
            save(&s, &m).await.unwrap();
        })
        .await;
        let after = load(&s, "s1").await.unwrap();
        assert_eq!(
            (after.state, after.note.as_str(), after.turns),
            (State::Stopped, "arrêtée", 0),
            "`{check}`"
        );
        assert!(ports.notified.lock().unwrap().is_empty(), "`{check}`");
    }
}

/// Un tour de la mission en cours d'exécution : en file, pris par un exécuteur.
async fn turning(s: &Services) {
    use penelope_kernel::turn::TurnKind;
    s.turns
        .enqueue(
            "s1",
            TurnKind::Message,
            serde_json::json!({"text": "au travail"}),
            Some("mission:s1:0".into()),
            0,
        )
        .await
        .unwrap();
    assert!(s.turns.claim("essai").await.unwrap().is_some());
}

/// #456 : le run d'une mission passe en pause pendant qu'elle travaille. Elle finit son
/// tour, en autonomie, puis se range avec la consigne du tour suivant au lieu de le
/// lancer ; à la reprise elle repart du même point, son échéance reculée de l'attente.
#[tokio::test]
async fn a_held_mission_ends_its_turn_then_waits_and_resumes_where_it_was() {
    let (_d, s) = services().await;
    let before = started(&s, None).await;
    turning(&s).await;
    let held = hold(&s, "s1", "r_1", "son run est en pause").await.unwrap();
    assert_eq!(held, Held::Turning);
    assert!(is_running(&s, "s1").await, "le tour en cours finit");

    let ports = Ports::default();
    after_turn(&s, &ports, "s1", &exhausted()).await;
    assert!(ports.queued.lock().unwrap().is_empty(), "un tour est parti");
    let notified = ports.notified.lock().unwrap().clone();
    assert_eq!(notified.len(), 1);
    assert!(
        notified[0].contains("en attente (son run est en pause)"),
        "{notified:?}"
    );
    let mut parked = load(&s, "s1").await.unwrap();
    assert!(parked.parked() && parked.live());
    assert_eq!((parked.state, parked.turns), (State::Waiting, 1));
    assert!(
        !is_running(&s, "s1").await,
        "plus d'autonomie une fois rangée"
    );
    assert!(parked.summary(0.0, s.clock.now_ms()).contains("en pause"));
    // Rangée, elle n'est pas finie : la session ne prend pas une autre mission.
    let again = Request {
        goal: "autre chose".into(),
        ..Default::default()
    };
    assert!(start(&s, "s1", again, &Origin::Cli).await.is_err());
    assert_eq!(hold(&s, "s1", "r_1", "encore").await.unwrap(), Held::Parked);

    // Une minute d'attente : l'échéance recule d'autant.
    parked.hold.as_mut().unwrap().at_ms -= 60_000;
    save(&s, &parked).await.unwrap();
    let next = release(&s, "s1").await.unwrap().expect("une relance");
    assert!(
        next.text.contains("ajouter la commande rapport"),
        "{}",
        next.text
    );
    assert!(
        next.dedup.starts_with("mission:s1:1:reprise:"),
        "{}",
        next.dedup
    );
    let resumed = load(&s, "s1").await.unwrap();
    assert_eq!((resumed.state, resumed.turns), (State::Running, 1));
    assert!(resumed.hold.is_none());
    assert!(resumed.deadline_ms >= before.deadline_ms + 60_000);
    assert!(
        release(&s, "s1").await.unwrap().is_none(),
        "une seule relance"
    );
}

/// Entre deux tours, rien n'est à finir : la relance en file est annulée et la mission
/// rangée tout de suite. La reprise repart de l'objectif.
#[tokio::test]
async fn a_mission_between_two_turns_waits_at_once() {
    use penelope_kernel::turn::TurnKind;
    let (_d, s) = services().await;
    started(&s, None).await;
    s.turns
        .enqueue(
            "s1",
            TurnKind::Message,
            serde_json::json!({"text": "au travail"}),
            Some("mission:s1:0".into()),
            0,
        )
        .await
        .unwrap();
    let held = hold(&s, "s1", "r_1", "son run a atteint une borne")
        .await
        .unwrap();
    assert_eq!(held, Held::Parked);
    assert_eq!(s.turns.queued_for("s1").await.unwrap(), 0);
    assert!(load(&s, "s1").await.unwrap().parked());
    let next = release(&s, "s1").await.unwrap().expect("une relance");
    assert!(
        next.text.contains("reprise après l'attente de son run"),
        "{}",
        next.text
    );
    assert!(
        next.text.contains("ajouter la commande rapport"),
        "{}",
        next.text
    );
}

/// Une mission qui finit pendant son dernier tour a fini : son état final gagne sur la
/// demande d'attente, et aucune reprise ne la relance.
#[tokio::test]
async fn a_mission_that_ends_during_its_held_turn_is_finished_not_parked() {
    let (_d, s) = services().await;
    started(&s, Some("true")).await;
    turning(&s).await;
    assert_eq!(hold(&s, "s1", "r_1", "pause").await.unwrap(), Held::Turning);
    let ports = Ports::default();
    after_turn(&s, &ports, "s1", &answered("Fini. MISSION TERMINÉE")).await;
    let done = load(&s, "s1").await.unwrap();
    assert_eq!(done.state, State::Done);
    assert!(done.hold.is_none() && !done.live());
    assert_eq!(hold(&s, "s1", "r_1", "pause").await.unwrap(), Held::Settled);
    assert!(release(&s, "s1").await.unwrap().is_none());
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Done);
}

/// Une mission rangée s'arrête comme une mission en cours ; et l'attente qu'une mission
/// rend d'elle-même au propriétaire n'est ni rangée ni relancée par un run.
#[tokio::test]
async fn a_parked_mission_stops_and_the_owners_wait_is_left_alone() {
    let (_d, s) = services().await;
    started(&s, None).await;
    assert_eq!(hold(&s, "s1", "r_1", "pause").await.unwrap(), Held::Parked);
    let stopped = stop(&s, "s1").await.unwrap();
    assert_eq!(stopped.state, State::Stopped);
    assert!(stopped.hold.is_none());
    assert!(release(&s, "s1").await.unwrap().is_none());

    let (_d, s) = services().await;
    let mut m = started(&s, None).await;
    m.state = State::Waiting;
    save(&s, &m).await.unwrap();
    assert_eq!(hold(&s, "s1", "r_1", "pause").await.unwrap(), Held::Settled);
    assert!(release(&s, "s1").await.unwrap().is_none());
    let waiting = load(&s, "s1").await.unwrap();
    assert_eq!(waiting.state, State::Waiting);
    assert!(!waiting.parked() && !waiting.live());
}

#[tokio::test]
async fn audit_marker_in_negative_sentence() {
    let (_d, s) = services().await;
    started(&s, None).await;
    let ports = Ports::default();
    after_turn(
        &s,
        &ports,
        "s1",
        &answered("Je ne peux pas annoncer MISSION TERMINÉE car les tests échouent encore."),
    )
    .await;
    assert_ne!(load(&s, "s1").await.unwrap().state, State::Done);
}

#[tokio::test]
async fn one_receipt_survives_rollback_and_two_consumers() {
    let (_dir, s) = services().await;
    let m = started(&s, None).await;
    turning(&s).await;
    s.turns.recover_on_boot().await.unwrap();
    let t = s.turns.claim("nouveau").await.unwrap().unwrap();
    let ports = Ports::default();
    continuation::close(&s, &t, &exhausted(), Some(m.generation.clone()))
        .await
        .unwrap();
    assert!(
        continuation::close(&s, &t, &exhausted(), Some(m.generation))
            .await
            .is_err()
    );
    s.store.write(|tx|{
        tx.execute_batch("CREATE TRIGGER refuse_next BEFORE INSERT ON turn_queue BEGIN SELECT RAISE(ABORT,'test'); END;")?;
        Ok(())
    }).await.unwrap();
    assert!(continuation::drive(&s, &ports, "s1").await.is_err());
    assert_eq!(load(&s, "s1").await.unwrap().turns, 0);
    s.store
        .write(|tx| {
            tx.execute_batch("DROP TRIGGER refuse_next")?;
            Ok(())
        })
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        continuation::drive(&s, &ports, "s1"),
        continuation::drive(&s, &ports, "s1")
    );
    a.unwrap();
    b.unwrap();
    continuation::recover(&s, &ports).await.unwrap();
    assert_eq!(load(&s, "s1").await.unwrap().turns, 1);
    assert_eq!(ports.queued.lock().unwrap().len(), 1);
    assert_eq!(s.turns.queued_for("s1").await.unwrap(), 1);
}

#[tokio::test]
async fn unreadable_approvals_do_not_turn_a_mission_into_a_legacy_gap() {
    let (_dir, s) = services().await;
    started(&s, None).await;
    s.store
        .write(|tx| {
            tx.execute_batch("ALTER TABLE approval_requests RENAME TO unavailable")?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(continuation::recover(&s, &Ports::default()).await.is_err());
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Running);
}

#[tokio::test]
async fn a_duplicate_followup_keeps_the_receipt_without_advancing() {
    let (_dir, s) = services().await;
    let m = started(&s, None).await;
    turning(&s).await;
    s.turns.recover_on_boot().await.unwrap();
    let t = s.turns.claim("runner").await.unwrap().unwrap();
    let dedup = format!("mission:s1:1:{}:{}", m.generation, t.id);
    continuation::close(&s, &t, &exhausted(), Some(m.generation))
        .await
        .unwrap();
    s.turns
        .enqueue(
            "s1",
            penelope_kernel::turn::TurnKind::Message,
            serde_json::json!({"text":"déjà en file"}),
            Some(dedup),
            0,
        )
        .await
        .unwrap();
    let ports = Ports::default();
    let err = continuation::drive(&s, &ports, "s1").await.unwrap_err();
    assert!(err.to_string().contains("suite déjà en file"), "{err}");
    assert_eq!(load(&s, "s1").await.unwrap().turns, 0);
    assert!(s.kv_get("turn.followup.s1").await.unwrap().is_some());
    assert_eq!(s.turns.queued_for("s1").await.unwrap(), 1);
    assert!(ports.queued.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_approval_receipt_cannot_block_the_owners_reply() {
    let (_dir, s) = services().await;
    started(&s, None).await;
    let ports = Ports::default();
    // Simule un reçu incohérent sur disque. La clôture normale ne le crée jamais.
    after_turn(
        &s,
        &ports,
        "s1",
        &TurnOutcome::AwaitingApproval {
            approval_id: "a1".into(),
        },
    )
    .await;
    assert_eq!(load(&s, "s1").await.unwrap().turns, 0);
    assert!(ports.queued.lock().unwrap().is_empty());
    assert!(s.kv_get("turn.followup.s1").await.unwrap().is_none());
}

#[tokio::test]
async fn a_stale_stop_cannot_park_or_replace_a_new_mission() {
    let (_dir, s) = services().await;
    started(&s, None).await;
    let mut stale = stop(&s, "s1").await.unwrap();
    assert_eq!(decide(&s, &mut stale, &exhausted()).await, Next::Ignore);
    let replacement = started(&s, None).await;
    assert_ne!(stale.generation, replacement.generation);
    assert!(!advance(&s, &mut stale).await.unwrap());
    assert!(
        hold::park(&s, "s1", Some("ancienne suite".into()))
            .await
            .unwrap()
            .is_none()
    );
    let live = load(&s, "s1").await.unwrap();
    assert_eq!(live.generation, replacement.generation);
    assert_eq!(live.state, State::Running);
    assert!(live.hold.is_none());
}

#[tokio::test]
async fn unreadable_mission_cost_is_not_zero() {
    let (_dir, s) = services().await;
    let mut m = started(&s, None).await;
    let ports = Ports::default();
    s.store
        .write(|tx| {
            tx.execute_batch("ALTER TABLE usage RENAME TO usage_hidden")?;
            Ok(())
        })
        .await
        .unwrap();
    after_turn(&s, &ports, "s1", &exhausted()).await;
    assert!(ports.queued.lock().unwrap().is_empty());
    let paused = load(&s, "s1").await.unwrap();
    assert_eq!(paused.state, State::Waiting);
    assert!(!paused.note.contains("usage_hidden"));
    s.store
        .write(|tx| {
            tx.execute_batch("ALTER TABLE usage_hidden RENAME TO usage")?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(matches!(
        decide(&s, &mut m, &exhausted()).await,
        Next::Continue(_)
    ));
    assert_eq!(s.budget.spent_session("s1").await.unwrap(), 0.0);
}

#[tokio::test]
async fn malformed_line_is_not_free_and_repair_does_not_charge_twice() {
    let (_dir, s) = services().await;
    started(&s, None).await;
    let ports = Ports::default();
    s.store.write(|tx|{
        tx.execute("INSERT INTO usage(ts,day,session_id,model,provider,cost_usd) VALUES('t','d','s1','m','p','inconnu')",[])?;
        Ok(())
    }).await.unwrap();
    after_turn(&s, &ports, "s1", &exhausted()).await;
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Waiting);
    s.store
        .write(|tx| {
            tx.execute("UPDATE usage SET cost_usd=0.5", [])?;
            Ok(())
        })
        .await
        .unwrap();
    started(&s, None).await;
    after_turn(&s, &ports, "s1", &exhausted()).await;
    continuation::recover(&s, &ports).await.unwrap();
    assert_eq!(s.turns.queued_for("s1").await.unwrap(), 1);
    assert_eq!(s.budget.spent_session("s1").await.unwrap(), 0.5);
}

#[tokio::test]
async fn a_failure_cannot_impersonate_a_call_limit() {
    let (_dir, s) = services().await;
    let mut m = started(&s, None).await;
    let failure = TurnOutcome::Failed {
        error: "le tour n'a pas convergé en 24 itérations".into(),
    };
    assert!(!absorbs(&s, "s1", &failure).await);
    decide(&s, &mut m, &failure).await;
    assert_eq!(m.failures, 1);
}

#[tokio::test]
async fn only_an_unambiguous_verdict_can_certify() {
    let (_dir, s) = services().await;
    let m = started(&s, Some("true")).await;
    for text in [
        "MISSION BLOQUÉE. MISSION TERMINÉE",
        "« MISSION TERMINÉE »",
        "Pas MISSION TERMINÉE",
        "MISSION TERMIN",
        "exemple :\nMISSION TERMINÉE",
        "MISSION TERMINÉE. MISSION TERMINÉE",
    ] {
        assert!(
            matches!(
                decide(&s, &mut m.clone(), &answered(text)).await,
                Next::Continue(_)
            ),
            "{text}"
        );
    }
    assert!(matches!(
        decide(&s, &mut m.clone(), &answered(r#"{"verdict":"done"}"#)).await,
        Next::Finish(State::Done, _)
    ));
}
async fn sql(s: &Services, q: &'static str) {
    s.store
        .write(move |tx| {
            tx.execute_batch(q)?;
            Ok(())
        })
        .await
        .unwrap();
}

async fn closed(s: &Services, out: TurnOutcome, check: Option<&str>) {
    let m = started(s, check).await;
    turning(s).await;
    s.turns.recover_on_boot().await.unwrap();
    let t = s.turns.claim("runner").await.unwrap().unwrap();
    continuation::close(s, &t, &out, Some(m.generation))
        .await
        .unwrap();
}

async fn owner_can_talk(s: &Services, k: &str) -> bool {
    s.turns
        .enqueue(
            "s1",
            penelope_kernel::turn::TurnKind::Message,
            serde_json::json!({"text":"bonjour"}),
            Some(k.into()),
            0,
        )
        .await
        .unwrap();
    s.turns.claim("apres").await.unwrap().is_some()
}

/// Témoin : sans panne, la session reste servie.

#[tokio::test]
async fn recovery_stale_failure_cannot_park_a_replacement_or_steal_its_receipt() {
    let (_dir, s) = services().await;
    closed(&s, exhausted(), None).await;
    let m = load(&s, "s1").await.unwrap();
    let raw = s.kv_get("turn.followup.s1").await.unwrap().unwrap();
    let ports = Ports::default();
    continuation::pause_failed(&s, &ports, "s1", "older".into(), m.turns, raw.clone())
        .await
        .unwrap();
    continuation::pause_failed(&s, &ports, "s1", m.generation, m.turns, "different".into())
        .await
        .unwrap();
    assert!(ports.notified.lock().unwrap().is_empty());
    assert_eq!(
        s.kv_get("turn.followup.s1").await.unwrap(),
        Some(raw.clone())
    );
    let mut reserved: serde_json::Value = serde_json::from_str(&raw).unwrap();
    reserved["checking"] = true.into();
    s.kv_set("turn.followup.s1", &reserved.to_string())
        .await
        .unwrap();
    continuation::drive(&s, &ports, "s1").await.unwrap();
    continuation::recover(&s, &ports).await.unwrap();
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Waiting);
    assert!(ports.queued.lock().unwrap().is_empty());
}

#[tokio::test]
async fn recovery_isolates_a_broken_pair_without_touching_another_session() {
    let (_dir, s) = services().await;
    closed(&s, exhausted(), None).await;
    s.kv_set("mission.bad", "{").await.unwrap();
    s.kv_set("turn.followup.bad", "lost").await.unwrap();
    let ports = Ports::default();
    continuation::recover(&s, &ports).await.unwrap();
    assert_eq!(ports.queued.lock().unwrap().len(), 1);
    assert!(s.kv_get("turn.followup.bad").await.unwrap().is_none());
    let count: i64 = s
        .store
        .write(|tx| {
            Ok(tx.query_row(
                "SELECT count(*) FROM kv WHERE k GLOB 'quarantine.*.bad'",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn recovery_propagates_failed_isolation_but_accepts_a_durable_pause() {
    let (_dir, s) = services().await;
    closed(&s, exhausted(), None).await;
    sql(
        &s,
        "CREATE TRIGGER r BEFORE INSERT ON turn_queue BEGIN SELECT RAISE(ABORT,'x'); END;
            CREATE TRIGGER k BEFORE UPDATE OF k ON kv BEGIN SELECT RAISE(ABORT,'y'); END;",
    )
    .await;
    let ports = Ports::default();
    assert!(continuation::recover(&s, &ports).await.is_err());
    assert!(ports.notified.lock().unwrap().is_empty());
    sql(&s, "DROP TRIGGER k").await;
    continuation::recover(&s, &ports).await.unwrap();
    assert_eq!(ports.notified.lock().unwrap().len(), 1);
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Waiting);
    assert!(s.kv_get("turn.followup.s1").await.unwrap().is_none());
}

#[tokio::test]
async fn recovery_releases_session() {
    let (_d, s) = services().await;
    closed(&s, exhausted(), None).await;
    continuation::drive(&s, &Ports::default(), "s1")
        .await
        .unwrap();
    assert!(owner_can_talk(&s, "t").await);
}

#[tokio::test]
async fn recovery_stop_after_failed_enqueue() {
    let (_d, s) = services().await;
    closed(&s, exhausted(), None).await;
    sql(
        &s,
        "CREATE TRIGGER r BEFORE INSERT ON turn_queue BEGIN SELECT RAISE(ABORT,'x'); END;",
    )
    .await;
    assert!(
        continuation::drive(&s, &Ports::default(), "s1")
            .await
            .is_err()
    );
    sql(&s, "DROP TRIGGER r").await;
    stop(&s, "s1").await.unwrap();
    assert!(
        owner_can_talk(&s, "t").await,
        "session gelée après mission stop"
    );
}

#[tokio::test]
async fn recovery_double_write_failure_during_check() {
    let (_d, s) = services().await;
    closed(&s, answered("Fini. MISSION TERMINÉE"), Some("true")).await;
    sql(
        &s,
        "CREATE TRIGGER r BEFORE DELETE ON kv BEGIN SELECT RAISE(ABORT,'x'); END;
         CREATE TRIGGER k BEFORE UPDATE OF k ON kv BEGIN SELECT RAISE(ABORT,'y'); END;",
    )
    .await;
    let ports = Ports::default();
    let r = continuation::settle(&s, &ports, "s1").await;
    sql(&s, "DROP TRIGGER r; DROP TRIGGER k").await;
    assert!(r.is_err(), "la suite perdue est rendue comme un succès");
    assert!(ports.notified.lock().unwrap().is_empty());
    let raw = s.kv_get("turn.followup.s1").await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&raw).unwrap()["checking"],
        true
    );
    // Une autre invocation n'a pas la preuve que la vérification est terminée.
    continuation::settle(&s, &ports, "s1").await.unwrap();
    assert_eq!(s.kv_get("turn.followup.s1").await.unwrap(), Some(raw));
    stop(&s, "s1").await.unwrap();
    assert!(owner_can_talk(&s, "after-stop").await);
}

#[tokio::test]
async fn recovery_retries_only_the_pause_of_its_own_failed_check() {
    check_pause_attempts(1).await;
    check_pause_attempts(2).await;
}

async fn check_pause_attempts(expected: usize) {
    use penelope_store::rusqlite::functions::FunctionFlags;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (dir, s) = services().await;
    let marker = dir.path().join("checked");
    let check = format!("echo x >> '{}'", marker.display());
    closed(&s, answered("Fini. MISSION TERMINÉE"), Some(&check)).await;
    let writes = Arc::new(AtomicUsize::new(0));
    let count = writes.clone();
    s.store
        .write(move |tx| {
            tx.create_scalar_function("refuse_pause", 0, FunctionFlags::SQLITE_UTF8, move |_| {
                Ok(count.fetch_add(1, Ordering::SeqCst) + 1 < expected)
            })?;
            tx.execute_batch(
                "CREATE TRIGGER r BEFORE DELETE ON kv BEGIN SELECT RAISE(ABORT,'x'); END;
                 CREATE TRIGGER k BEFORE UPDATE OF k ON kv WHEN refuse_pause()
                 BEGIN SELECT RAISE(ABORT,'y'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let ports = Ports::default();
    continuation::settle(&s, &ports, "s1").await.unwrap();
    sql(&s, "DROP TRIGGER r; DROP TRIGGER k").await;
    assert_eq!(writes.load(Ordering::SeqCst), expected);
    assert_eq!(std::fs::read_to_string(marker).unwrap(), "x\n");
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Waiting);
    assert_eq!(ports.notified.lock().unwrap().len(), 1);
    assert!(ports.queued.lock().unwrap().is_empty());
    assert!(owner_can_talk(&s, "after").await);
}

#[tokio::test]
async fn recovery_failed_reservation_never_runs_the_check() {
    let (dir, s) = services().await;
    let marker = dir.path().join("started");
    let check = format!("touch '{}'", marker.display());
    closed(&s, answered("Fini. MISSION TERMINÉE"), Some(&check)).await;
    let raw = s.kv_get("turn.followup.s1").await.unwrap();
    sql(
        &s,
        "CREATE TRIGGER r BEFORE INSERT ON kv BEGIN SELECT RAISE(ABORT,'refus'); END;",
    )
    .await;
    assert!(
        continuation::settle(&s, &Ports::default(), "s1")
            .await
            .is_err()
    );
    assert_eq!(s.kv_get("turn.followup.s1").await.unwrap(), raw);
    assert!(!marker.exists());
}

#[tokio::test]
async fn recovery_lost_check_result() {
    let (_d, s) = services().await;
    closed(&s, answered("Fini. MISSION TERMINÉE"), Some("true")).await;
    sql(
        &s,
        "CREATE TRIGGER r BEFORE DELETE ON kv BEGIN SELECT RAISE(ABORT,'x'); END;",
    )
    .await;
    let ports = Ports::default();
    assert!(continuation::drive(&s, &ports, "s1").await.is_err());
    sql(&s, "DROP TRIGGER r").await;
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Waiting);
    assert_eq!(ports.notified.lock().unwrap().len(), 1);
    continuation::drive(&s, &ports, "s1").await.unwrap();
    assert!(
        owner_can_talk(&s, "t").await,
        "session gelée même après un second drive"
    );
}

#[tokio::test]
async fn recovery_isolates_unreadable_mission() {
    let (_d, s) = services().await;
    closed(&s, exhausted(), None).await;
    s.kv_set("mission.vieille", "{\"abime\":").await.unwrap();
    continuation::recover(&s, &Ports::default()).await.unwrap();
    assert!(s.kv_get("turn.followup.s1").await.unwrap().is_none());
}

#[tokio::test]
async fn recovery_isolates_future_receipt() {
    let (_d, s) = services().await;
    closed(&s, exhausted(), None).await;
    let raw = s.kv_get("turn.followup.s1").await.unwrap().unwrap();
    s.kv_set(
        "turn.followup.s1",
        &raw.replace("\"CallLimit\"", "\"FutureOutcome\""),
    )
    .await
    .unwrap();
    continuation::recover(&s, &Ports::default()).await.unwrap();
    assert!(s.kv_get("turn.followup.s1").await.unwrap().is_none());

    assert_eq!(load(&s, "s1").await.unwrap().state, State::Waiting);
    let kept: String = s
        .store
        .write(|tx| {
            Ok(tx.query_row(
                "SELECT v FROM kv WHERE k GLOB 'quarantine.*.turn.followup.s1'",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(kept, raw.replace("CallLimit", "FutureOutcome"));
}

#[tokio::test]
async fn recovery_stop_consumes_pending_receipt() {
    let (_d, s) = services().await;
    closed(&s, exhausted(), None).await;
    stop(&s, "s1").await.unwrap();
    assert!(owner_can_talk(&s, "fresh").await);
}

#[tokio::test]
async fn recovery_persistent_failure_notifies_once_and_releases_session() {
    let (_d, s) = services().await;
    closed(&s, exhausted(), None).await;
    sql(
        &s,
        "CREATE TRIGGER r BEFORE INSERT ON turn_queue BEGIN SELECT RAISE(ABORT,'x'); END;",
    )
    .await;
    let ports = Ports::default();
    assert!(continuation::settle(&s, &ports, "s1").await.is_err());
    sql(&s, "DROP TRIGGER r").await;
    assert_eq!(load(&s, "s1").await.unwrap().state, State::Waiting);
    assert_eq!(ports.notified.lock().unwrap().len(), 1);
    assert!(owner_can_talk(&s, "fresh").await);
}

#[tokio::test]
async fn recovery_saturated_counter_never_wraps() {
    let (_dir, s) = services().await;
    let mut m = started(&s, None).await;
    m.turns = u32::MAX;
    assert!(matches!(
        decide(&s, &mut m, &exhausted()).await,
        Next::Finish(State::Waiting, _)
    ));
    assert_eq!(m.turns, u32::MAX);
}

#[tokio::test]
async fn dropping_check_releases_registration() {
    let (_dir, s) = services().await;
    let m = started(&s, Some("sleep 30")).await;
    {
        let check = check::verify(&s, &m, "sleep 30");
        tokio::pin!(check);
        tokio::select! {
            _=checking(&s)=>{},
            _=&mut check=>panic!("vérification finie avant la barrière"),
        }
    }
    assert!(s.jobs.is_empty());
}

#[tokio::test]
async fn stale_check_never_starts_for_the_replacement_generation() {
    let (_dir, s) = services().await;
    let m = started(&s, Some("true")).await;
    stop(&s, "s1").await.unwrap();
    let fresh = started(&s, Some("true")).await;
    assert_ne!(m.generation, fresh.generation);
    assert_eq!(check::verify(&s, &m, "true").await, Verdict::Interrupted);
    assert!(s.jobs.is_empty());
}

#[tokio::test]
async fn turn_recovery_leaves_scheduled_missions_to_the_effect_ledger() {
    let (_dir, s) = services().await;
    let sid = "reminder:thomas:123";
    let m = Mission::running(sid, sid.into(), "texte".into(), &Origin::Cli, 123, 456);
    save(&s, &m).await.unwrap();
    let ports = Ports::default();
    continuation::recover(&s, &ports).await.unwrap();
    assert!(is_running(&s, sid).await);
    assert!(ports.queued.lock().unwrap().is_empty());
    assert!(ports.notified.lock().unwrap().is_empty());
}

#[tokio::test]
async fn stable_identity_and_stale_stop_after_concurrent_admission() {
    let (_dir, s) = services().await;
    let req = Request {
        goal: "objectif".into(),
        ..Default::default()
    };
    let (a, b) = tokio::join!(
        start(&s, "s1", req.clone(), &Origin::Cli),
        start(&s, "s1", req, &Origin::Cli)
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let first = a.or(b).unwrap().0;
    let id = first.public_id().unwrap();
    assert_eq!(id, load(&s, "s1").await.unwrap().public_id().unwrap());
    assert!(first.summary(0.0, s.clock.now_ms()).contains(&id));
    let queue = || {
        s.turns.enqueue(
            "s1",
            penelope_kernel::turn::TurnKind::Message,
            serde_json::json!({"text":"travail"}),
            None,
            0,
        )
    };
    queue().await.unwrap();
    assert_eq!(s.turns.queued_for("s1").await.unwrap(), 1);
    assert!(stop_expected(&s, "s1", Some(&id)).await.unwrap().1);
    assert_eq!(s.turns.queued_for("s1").await.unwrap(), 0);
    assert!(!stop_expected(&s, "s1", Some(&id)).await.unwrap().1);
    let next = started(&s, None).await;
    assert_ne!(next.public_id(), Some(id.clone()));
    queue().await.unwrap();
    assert!(stop_expected(&s, "s1", Some(&id)).await.is_err());
    block_expected(&s, "s1", Some(&id), "hook périmé")
        .await
        .unwrap();
    assert_eq!(s.turns.queued_for("s1").await.unwrap(), 1);
    assert!(is_running(&s, "s1").await);
}
