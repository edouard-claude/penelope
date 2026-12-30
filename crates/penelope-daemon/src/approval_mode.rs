//! Mode d'approbation d'une session (issue #111) : ce qui part sans demande.
//!
//! ```text
//!  ask    demander tout : même une lecture du shell attend le propriétaire
//!  reads  lectures sans demande (défaut), le reste selon la politique et les règles
//!  auto   tout sans demande, sauf le destructif et ce qu'un serveur MCP impose
//! ```

use penelope_app::services::Services;

use penelope_agent::ApprovalMode;

fn key(session_id: &str) -> String {
    format!("session.approval_mode.{session_id}")
}

/// Mode d'une session : le sien s'il a été choisi, sinon `tools.approval_mode`. Un choix
/// illisible redemande tout : la configuration peut être plus large que lui (#545).
pub async fn of_session(s: &Services, session_id: &str) -> ApprovalMode {
    let k = key(session_id);
    match s.store.read(move |c| penelope_store::kv_get(c, &k)).await {
        Ok(Some(v)) => ApprovalMode::parse(&v).unwrap_or(ApprovalMode::Ask),
        Ok(None) => ApprovalMode::parse(&s.config.config().tools.approval_mode)
            .unwrap_or(ApprovalMode::Reads),
        Err(_) => ApprovalMode::Ask,
    }
}

/// Le port `SessionModes` de la boucle : le kv de la session (épopée #208, T09).
pub struct KvModes(pub std::sync::Arc<Services>);

#[async_trait::async_trait]
impl penelope_agent::SessionModes for KvModes {
    async fn of_session(&self, session_id: &str) -> ApprovalMode {
        of_session(&self.0, session_id).await
    }

    async fn of_turn(&self, session_id: &str, run_id: Option<&str>) -> ApprovalMode {
        let unattended = match run_id {
            Some(run) => penelope_app::mission::load(&self.0, session_id)
                .await
                .filter(|m| {
                    m.state == penelope_app::mission::State::Running
                        && m.public_id().as_deref() == Some(run)
                })
                .map(|_| true),
            None => penelope_app::mission::checked_running(&self.0, session_id).await,
        };
        match unattended {
            Some(true) => ApprovalMode::Unattended,
            Some(false) => of_session(&self.0, session_id).await,
            None => ApprovalMode::Ask,
        }
    }
}

/// Fixe le mode d'une session ; `None` : retour au mode de la configuration.
pub async fn set(
    s: &Services,
    session_id: &str,
    mode: Option<ApprovalMode>,
) -> penelope_store::Result<()> {
    let k = key(session_id);
    s.store
        .write(move |tx| {
            match mode {
                Some(m) => penelope_store::kv_set(tx, &k, m.as_str())?,
                None => {
                    tx.execute("DELETE FROM kv WHERE k = ?1", [&k])?;
                }
            }
            Ok(())
        })
        .await
}

/// Ce qui rend une règle inutile, pour `penelope policies` et `/policies` (issue #111) :
/// une famille qui ne peut rien couvrir, une lecture déjà autorisée d'office, ou aucun
/// usage depuis une semaine.
pub fn rule_note(r: &penelope_hitl::PolicyRule, now_ms: i64) -> Option<String> {
    use penelope_hitl::policy::CMD_PREFIX_OP;
    if r.tool.as_deref() == Some("shell_exec")
        && let Some(family) = r
            .arg_match
            .as_ref()
            .and_then(|p| p.get("command"))
            .and_then(|c| c.get(CMD_PREFIX_OP))
            .and_then(|f| f.as_str())
    {
        // Une famille se relit avec le découpage qui l'applique (issue #141) : composée,
        // vide ou faite d'affectations (`GITLAB_HOST=…`), elle ne couvrira jamais rien.
        if penelope_hitl::cmdline::family(family).is_none() {
            return Some(
                "ne peut jamais s'appliquer : famille issue d'une commande composée".into(),
            );
        }
        if matches!(family, "cd" | "export" | "set" | "unset" | "source" | ".") {
            return Some(format!(
                "inutile : « {family} » seul ne fait rien, il n'arrive qu'en commande composée"
            ));
        }
        let network = r.arg_match.as_ref().and_then(|p| p.get("network"))
            == Some(&serde_json::Value::Bool(true));
        if !network && penelope_tools::shell::is_read_command(family) {
            return Some("inutile : les lectures passent sans demande".into());
        }
    }
    let created = penelope_kernel::time::parse(&r.created_at)
        .map(|t| t.as_millisecond())
        .unwrap_or(now_ms);
    if r.hits == 0 && now_ms - created > 7 * 86_400_000 {
        return Some("jamais utilisée depuis sa création, il y a plus d'une semaine".into());
    }
    None
}

#[cfg(test)]
mod list_allow_tests {
    use penelope_agent::declared_allow;

    fn cfg_with(allow: &[&str], network: &[&str]) -> penelope_kernel::config::Config {
        let mut c = penelope_kernel::config::Config::default();
        c.tools.shell_allow = allow.iter().map(|s| s.to_string()).collect();
        c.tools.shell_allow_network = network.iter().map(|s| s.to_string()).collect();
        c
    }

    fn allowed(cfg: &penelope_kernel::config::Config, command: &str, network: bool) -> bool {
        declared_allow(
            cfg,
            "shell_exec",
            &serde_json::json!({"command": command, "network": network}),
        )
        .is_some()
    }

    /// #150 : une autorisation déclarée suit la même règle qu'un « Toujours » — chaque
    /// étape, ou rien. Une famille déclarée ne couvre pas ses voisines.
    #[test]
    fn a_declared_family_covers_a_list_only_when_every_step_is_covered() {
        let c = cfg_with(&["cargo", "ls"], &[]);
        assert!(allowed(&c, "cargo test", false), "une commande simple");
        assert!(allowed(&c, "ls -la", false), "une lecture déclarée (#111)");
        assert!(
            allowed(&c, "cd /x && cargo build && ls", false),
            "`cd` et `ls` ne demandent rien, `cargo` est déclaré"
        );
        assert!(
            !allowed(&c, "cargo build && rm -rf cible", false),
            "`rm` n'est pas déclaré : la liste entière repart en carte"
        );
        assert!(
            !allowed(&c, "cargo build; rm -rf ~", false),
            "`;` reste composé (#67)"
        );
        // Le réseau garde sa liste à lui (#106).
        let n = cfg_with(&["yt-dlp"], &["yt-dlp"]);
        assert!(allowed(
            &n,
            "yt-dlp https://y && yt-dlp -o a https://y",
            true
        ));
        assert!(
            !allowed(&cfg_with(&["yt-dlp"], &[]), "yt-dlp https://y", true),
            "le réseau ne s'hérite pas de `tools.shell_allow`"
        );
    }

    #[test]
    fn retired_tools_have_no_declared_permission() {
        for name in ["workflow_plan", "workflow_start"] {
            assert!(declared_allow(&cfg_with(&[], &[]), name, &serde_json::json!({})).is_none());
        }
    }

    /// #545 : un choix de session illisible ne retombe pas sur une configuration plus large.
    #[tokio::test]
    async fn an_unreadable_session_mode_asks() {
        use penelope_agent::ApprovalMode;
        let dir = tempfile::tempdir().unwrap();
        let clock = std::sync::Arc::new(penelope_kernel::clock::SystemClock);
        let s = penelope_app::services::Services::for_tests(dir.path().to_path_buf(), clock)
            .await
            .unwrap();
        s.kv_set(&super::key("s1"), "?").await.unwrap();
        assert_eq!(super::of_session(&s, "s1").await, ApprovalMode::Ask);
        assert_eq!(super::of_session(&s, "s2").await, ApprovalMode::Reads);
    }

    /// #364, #368 : une mission en cours active le mode autonome sans accorder de droits, le
    /// temps de la mission seulement.
    #[tokio::test]
    async fn a_running_mission_makes_its_session_unattended() {
        use penelope_agent::{ApprovalMode, SessionModes};
        use penelope_app::services::Services;
        let dir = tempfile::tempdir().unwrap();
        let clock: penelope_kernel::clock::SharedClock =
            std::sync::Arc::new(penelope_kernel::clock::SystemClock);
        let s = std::sync::Arc::new(
            Services::for_tests(dir.path().to_path_buf(), clock)
                .await
                .unwrap(),
        );
        let modes = super::KvModes(s.clone());
        assert_ne!(modes.of_turn("s1", None).await, ApprovalMode::Unattended);
        let req = penelope_app::mission::Request {
            goal: "objectif".into(),
            ..Default::default()
        };
        penelope_app::mission::start(&s, "s1", req, &penelope_app::bus::Origin::Cli)
            .await
            .unwrap();
        assert_eq!(modes.of_turn("s1", None).await, ApprovalMode::Unattended);
        assert_ne!(modes.of_turn("s2", None).await, ApprovalMode::Unattended);
        penelope_app::mission::stop(&s, "s1").await.unwrap();
        assert_ne!(modes.of_turn("s1", None).await, ApprovalMode::Unattended);
    }
}
