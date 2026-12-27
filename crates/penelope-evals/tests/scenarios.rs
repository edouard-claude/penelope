//! Suite `scenarios` (règle R11, tâche T0) : chaque répertoire de
//! `crates/penelope-evals/scenarios/` est rejoué sans clé, sur des services de test, et
//! comparé à `expected.jsonl` (le monde après le run) et `surface.jsonl` (chaque requête
//! vue par le modèle).
//!
//! ```bash
//! cargo test -p penelope-evals --test scenarios                  # rejeu
//! UPDATE_SCENARIOS=1 cargo test -p penelope-evals --test scenarios   # régénère les attendus
//! RECORD_SCENARIO=tour-simple OPENROUTER_API_KEY=… cargo test -p penelope-evals --test scenarios
//! ```
//!
//! Un cas par répertoire ; `every_scenario_directory_has_a_case` refuse un répertoire
//! sans cas et un cas sans répertoire.

use penelope_evals::scenario;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scenarios")
}

macro_rules! scenario_cases {
    ($($case:ident => $dir:literal),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                if let Err(e) = scenario::check(&root().join($dir)).await {
                    panic!("{e}");
                }
            }
        )*
        const REGISTERED: &[&str] = &[$($dir),*];
    };
}

scenario_cases! {
    rpc_compagnon => "rpc-compagnon",
    tour_simple => "tour-simple",
    outil_lecture => "outil-lecture",
    outil_terminal => "outil-terminal",
    pipeline_propose_un_plan => "pipeline-propose-un-plan",
    code_dans_la_conversation => "code-dans-la-conversation",
    lectures_paralleles => "lectures-paralleles",
    niveau_1_et_groupe => "niveau-1-et-groupe",
    messages_fusionnes => "messages-fusionnes",
    reponse_vide_relancee => "reponse-vide-relancee",
    flux_coupe => "flux-coupe",
    compaction_puis_prolongation => "compaction-puis-prolongation",
    session_froide => "session-froide",
    depassement_prouve => "depassement-prouve",
    piece_jointe_refusee => "piece-jointe-refusee",
    fork_puis_divergence => "fork-puis-divergence",
    rewind => "rewind",
    purge => "purge",
    crash_deux_vies => "crash-deux-vies",
    approbation_apres_redemarrage => "approbation-apres-redemarrage",
    redemarrages_en_serie => "redemarrages-en-serie",
    redemarrage_telegram => "redemarrage-telegram",
    outils_niveau_1_et_compaction => "outils-niveau-1-et-compaction",
    message_pendant_un_lot => "message-pendant-un-lot",
    commandes_systeme => "commandes-systeme",
    commande_hooks => "commande-hooks",
    plugins_politique => "plugins-politique",
    commande_mission => "commande-mission",
    commande_secrets => "commande-secrets",
    hooks_avant_outil => "hooks-avant-outil",
    hooks_reecriture_approuvee => "hooks-reecriture-approuvee",
    hooks_fin_de_tour_et_mission => "hooks-fin-de-tour-et-mission",
    hooks_ouverture_et_message => "hooks-ouverture-et-message",
    commandes_sessions => "commandes-sessions",
    commandes_reglages => "commandes-reglages",
    commandes_approbations => "commandes-approbations",
    commandes_memoire => "commandes-memoire",
    commandes_workflows => "commandes-workflows",
    commande_planification_en_echec => "commande-planification-en-echec",
    commandes_extensions => "commandes-extensions",
    // Méthodes RPC (critère 7, R10), une famille par scénario.
    rpc_sessions => "rpc-sessions",
    rpc_config_et_modeles => "rpc-config-et-modeles",
    rpc_approbations => "rpc-approbations",
    rpc_planifications => "rpc-planifications",
    rpc_workflows => "rpc-workflows",
    rpc_memoire => "rpc-memoire",
    rpc_coffre_et_accueil => "rpc-coffre-et-accueil",
    rpc_controle_du_vault => "rpc-controle-du-vault",
    rpc_conversation => "rpc-conversation",
    rpc_mcp_et_import => "rpc-mcp-et-import",
    rpc_skills => "rpc-skills",
    rpc_exploitation => "rpc-exploitation",
    rpc_arret => "rpc-arret",
    outils_fichiers_et_shell => "outils-fichiers-et-shell",
    outils_vault_prefixe => "outils-vault-prefixe",
    outils_memoire => "outils-memoire",
    outils_memoire_contradiction => "outils-memoire-contradiction",
    outils_memoire_sans_citation => "outils-memoire-sans-citation",
    memoire_signaux_d_usage => "memoire-signaux-d-usage",
    outils_skills => "outils-skills",
    outils_soi => "outils-soi",
    outils_environnement => "outils-environnement",
    outils_historique => "outils-historique",
    outils_http_garde => "outils-http-garde",
    outils_workflows => "outils-workflows",
    outils_question => "outils-question",
    outils_canal => "outils-canal",
    outils_git => "outils-git",
    outils_git_prive => "outils-git-prive",
    outils_planification => "outils-planification",
    outils_historique_resumes => "outils-historique-resumes",
    // Une commande lancée avant un résumé se retrouve par un mot de ses arguments (#300).
    outils_historique_appels => "outils-historique-appels",
    outils_jobs => "outils-jobs",
    outils_workflow_run => "outils-workflow-run",
    outils_images => "outils-images",
    outils_sous_agent => "outils-sous-agent",
    // Cache de prompt (#236) : différence en fin, liste d'outils gelée, compaction.
    prefixe_mise_a_jour => "prefixe-mise-a-jour",
    outils_geles => "outils-geles",
    compaction_sur_le_prefixe => "compaction-sur-le-prefixe",
    // Les quatre dernières méthodes RPC, contre l'hôte masqué et un faux serveur local.
    rpc_diagnostic => "rpc-diagnostic",
    rpc_inference_locale => "rpc-inference-locale",
    rpc_profils_de_modeles => "rpc-profils-de-modeles",
    rpc_autorisation_mcp => "rpc-autorisation-mcp",
    rpc_mise_a_jour => "rpc-mise-a-jour",
    rpc_installation_skill => "rpc-installation-skill",
    // Trace des outils sur Telegram (#222) : une bulle, créée puis modifiée en place ;
    // résumée en une ligne, ou narrée par le modèle du rôle `trace` (#273).
    trace_des_outils => "trace-des-outils",
    trace_des_outils_resume => "trace-des-outils-resume",
    trace_des_outils_narre => "trace-des-outils-narre",
    // Plan approuvé exécuté en phases durables (#191), par Telegram puis par la RPC.
    plan_en_phases => "plan-en-phases",
    rpc_plans => "rpc-plans",
    livraison_dev => "livraison-dev",
    livraison_prod => "livraison-prod",
    // Expérience persévérance (#291) : l'indice `developer` est dans la surface, pas dans
    // le monde.
    indice_perseverance_codex => "indice-perseverance-codex",
    // Lecture d'une ressource MCP par le modèle (#293), le geste d'un tour réveillé par un
    // `mcp_subscribe`.
    outils_ressource_mcp => "outils-ressource-mcp",
    // Le gate « vas-y » vu depuis la conversation (#302) : clic, « vas-y » tapé, refus
    // de `workflow_start` avant toute carte, arrêt du tour au deuxième.
    plan_clic_puis_vas_y_tape => "plan-clic-puis-vas-y-tape",
    // Fenêtre de contexte (#322) : la méthode `context` après un tour, `/context` à vide.
    commande_contexte => "commande-contexte",
}

#[test]
fn every_scenario_directory_has_a_case() {
    let dirs: Vec<String> = scenario::list(&root())
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();
    for d in &dirs {
        assert!(
            REGISTERED.contains(&d.as_str()),
            "scénario `{d}` sans cas dans tests/scenarios.rs : l'ajouter à `scenario_cases!`"
        );
    }
    for r in REGISTERED {
        assert!(
            dirs.iter().any(|d| d == r),
            "cas `{r}` sans répertoire scenarios/{r}/"
        );
    }
}

/// Le test des jetons de normalisation : deux rejeux de chaque scénario, dans le même
/// processus, donnent le même monde et la même surface, octet pour octet.
#[tokio::test]
async fn two_replays_of_every_scenario_are_identical() {
    let text = |lines: &[serde_json::Value]| {
        lines
            .iter()
            .map(|l| serde_json::to_string(l).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    };
    for dir in scenario::list(&root()) {
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        let first = scenario::replay(&dir).await.unwrap();
        let second = scenario::replay(&dir).await.unwrap();
        assert_eq!(
            text(&first.0),
            text(&second.0),
            "scénario {name} : le monde diffère entre deux rejeux"
        );
        assert_eq!(
            text(&first.1),
            text(&second.1),
            "scénario {name} : la surface diffère entre deux rejeux"
        );
    }
}

/// Le scénario des critères d'acceptation du journal (épopée #208, T22) : un tour avec
/// outil, niveau 1 et compaction d'urgence, puis un tour de plus.
const JOURNAL_CA: &str = "outils-niveau-1-et-compaction";

/// CA 4.5 (`source-de-verite.md` §2.1, invariant 1) : ce que le modèle lit est journalisé.
/// À chaque appel du scénario, la requête reçue par le fournisseur est, octet pour octet,
/// le pliage du journal d'avant sa réponse (`harness/visible.rs`) ; le contrôle tourne à
/// la fin de chaque scénario, celui-ci vérifie qu'il a porté sur le tour qui combine
/// outil, niveau 1 et compaction.
#[tokio::test]
async fn ca_4_5_model_visible_is_logged() {
    let audit = scenario::audit(&root().join(JOURNAL_CA)).await.unwrap();
    let v = &audit.visible;
    // Deux tours simples, trois appels au troisième (outil, dépassement, réponse), un au
    // quatrième.
    assert_eq!(v.compared, 6, "{v:?}");
    assert_eq!(v.transformed, 0, "aucun niveau 0, 2 ou 4 attendu : {v:?}");
    assert_eq!(v.unpinned, 0, "chaque appel cite sa requête : {v:?}");
    assert_eq!(v.within_turn.get("conv.tool_result"), Some(&1), "{v:?}");
    assert_eq!(v.within_turn.get("conv.summary"), Some(&1), "{v:?}");
}

/// CA 5.5 (`source-de-verite.md` §3.2) : aucun remplacement entre deux appels d'un même
/// tour, hors niveau 1 d'un résultat jamais envoyé et résumé d'un dépassement prouvé. Le
/// contrôle tourne à la fin de chaque scénario ; ici, il doit avoir admis les deux cas,
/// et seulement eux.
#[tokio::test]
async fn ca_5_5_replace_only_at_a_turn_boundary() {
    let audit = scenario::audit(&root().join(JOURNAL_CA)).await.unwrap();
    let kinds: Vec<&str> = audit
        .visible
        .within_turn
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(kinds, ["conv.summary", "conv.tool_result"]);
}

/// CA 4.6 (`source-de-verite.md` §2.1, invariant 3) : les tables de messages sont des
/// caches. Toutes les lignes non scellées effacées, `history reindex` les redonne à
/// l'identique, numéros compris, et `history verify` reste à zéro
/// (`harness/journal.rs`, à la fin de chaque scénario).
#[tokio::test]
async fn ca_4_6_reindex_is_lossless() {
    let audit = scenario::audit(&root().join(JOURNAL_CA)).await.unwrap();
    // Neuf messages, un résumé, des contextes figés, le plein texte : bien plus que rien.
    assert!(audit.reindexed >= 20, "{audit:?}");
}

/// #273 : le modèle du rôle `trace` ne voit que la liste déjà caviardée. Dans le scénario
/// `trace-des-outils-narre`, le jeton passé à `fs_search` arrive au rôle sous la forme
/// « [secret masqué] », et aucune requête vue par un modèle ne le porte en clair.
#[test]
fn the_trace_role_sees_the_masked_list_of_the_narrated_scenario() {
    let surface =
        std::fs::read_to_string(root().join("trace-des-outils-narre/surface.jsonl")).unwrap();
    let trace_calls: Vec<serde_json::Value> = surface
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["model"].as_str().is_some_and(|m| m.starts_with("local:")))
        .collect();
    assert_eq!(trace_calls.len(), 2, "un appel au rôle trace par tour");
    let messages = trace_calls[0]["messages"].as_array().unwrap();
    assert_eq!(
        messages.len(),
        10,
        "système, quatre exemples, la liste (#280)"
    );
    let user = messages[9]["text"].as_str().unwrap();
    assert!(user.contains("fs_search [secret masqué] fini"), "{user}");
    assert!(
        user.starts_with("1. fs_read notes.txt (×2) fini\n"),
        "{user}"
    );
    assert!(!user.contains("précédente"), "{user}");
    assert!(
        !surface.contains("ghp_0123"),
        "jeton en clair dans une requête"
    );
}

/// Le chemin instrumenté varie, mais la raison du refus de mise à jour
/// doit toujours être comparée et le champ fautif nommé.
#[test]
fn rpc_upgrade_mask_preserves_the_reason_for_refusal() {
    let name = "rpc-mise-a-jour";
    let spec = scenario::load(&root().join(name)).unwrap().spec;
    let mut normaliser = scenario::normalise::Normaliser::new(0, &root())
        .with_masks(&spec.masks)
        .unwrap();
    let mut outcome = |path: &str, reason: &str| {
        serde_json::json!({"type":"outcome","error":{
            "message": normaliser.text(&format!("{path} {reason}"))
        }})
    };
    let plain = "/tmp/target/debug/deps/scenarios-abcd";
    let instrumented = "/tmp/target/llvm-cov-target/debug/deps/scenarios-1234";
    let expected = [outcome(plain, "est un binaire de compilation")];
    scenario::compare_world(
        name,
        &expected,
        &[outcome(instrumented, "est un binaire de compilation")],
    )
    .unwrap();
    let diff = scenario::compare_world(
        name,
        &expected,
        &[outcome(instrumented, "est indisponible")],
    )
    .unwrap_err();
    assert!(
        diff.contains(".error.message") && diff.contains("indisponible"),
        "{diff}"
    );
}
