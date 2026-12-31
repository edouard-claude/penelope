//! Planifications et skills.

use super::*;
use crate::runtime::context_of;

impl Rpc {
    pub(super) async fn schedules(&self, method: &str, p: &Value) -> anyhow::Result<Value> {
        let s = self.services();
        match method {
            method::SCHEDULE_LIST => Ok(json!(penelope_orchestrator::scheduler::listing(s).await?)),
            // Nouvelle destination, sans recréer la planification (#124) : `private`, ou
            // `chat_id` et `topic_id`.
            method::SCHEDULE_MOVE => {
                let id = required_str(p, "id")?;
                let to = destination(s, p)?;
                let to = penelope_orchestrator::scheduler::retarget(s, &id, &to)
                    .await
                    .map_err(anyhow::Error::msg)?;
                Ok(json!({"id": id, "destination": to}))
            }
            method::SCHEDULE_ADD => {
                let kind =
                    penelope_kernel::schedules::TriggerKind::parse_known(&required_str(p, "kind")?)
                        .map_err(anyhow::Error::msg)?;
                penelope_orchestrator::scheduler::create(
                    s,
                    kind,
                    p.get("spec").cloned().unwrap_or(json!({})),
                    p.get("target").cloned().unwrap_or(json!({})),
                    p.get("dedup").cloned().unwrap_or(json!({})),
                )
                .await
                .map_err(anyhow::Error::msg)
            }
            method::SCHEDULE_RUN_NOW => {
                let id = required_str(p, "id")?;
                let ports = self.daemon.slots.scheduler();
                penelope_orchestrator::scheduler::run_now(&context_of(&self.daemon), &ports, &id)
                    .await
            }
            method::SCHEDULE_PAUSE | method::SCHEDULE_RESUME | method::SCHEDULE_RM => {
                let id = required_str(p, "id")?;
                let state = match method {
                    method::SCHEDULE_PAUSE => "paused",
                    method::SCHEDULE_RESUME => "active",
                    _ => "deleted",
                };
                // Une faute de frappe ne passe pas pour une pause réussie (#221). Le
                // secret d'un webhook part avec sa planification (#294).
                if !penelope_orchestrator::scheduler::set_state(s, &id, state).await? {
                    anyhow::bail!("planification inconnue : {id}");
                }
                Ok(json!({"ok": true}))
            }
            other => Err(anyhow::anyhow!("méthode inconnue : {other}")),
        }
    }

    /// Skills.
    pub(super) async fn skills(&self, method: &str, p: &Value) -> anyhow::Result<Value> {
        let s = self.services();
        match method {
            method::SKILL_RELOAD => {
                // Skill déposée à l'instant : relue sans attendre la passe d'entretien.
                let generation = penelope_app::services::reload_skills(s).await?;
                Ok(json!({"generation": generation, "skills": s.skills.all().len()}))
            }
            method::SKILL_ROLLBACK => {
                let name = required_str(p, "name")?;
                let root = s.platform.dirs.skills();
                let path =
                    penelope_skills::rollback_skill(&root, &name).map_err(anyhow::Error::msg)?;
                penelope_app::services::reload_skills(s).await?;
                Ok(json!({"name": name, "restored": path}))
            }
            method::SKILL_LIST => Ok(json!(
                s.skills
                    .all()
                    .iter()
                    .map(|k| json!({
                        "name": k.name, "version": k.version, "scope": k.scope.as_str(),
                        "description": k.description
                    }))
                    .collect::<Vec<_>>()
            )),
            method::SKILL_INSTALL => skill_install(&self.daemon, p).await,
            method::SKILL_SHOW => {
                let name = required_str(p, "name")?;
                Ok(serde_json::to_value(s.skills.get(&name))?)
            }
            other => Err(anyhow::anyhow!("méthode inconnue : {other}")),
        }
    }
}

/// Installe des skills tierces et rend ce qui a été posé, avec ce qui manque (#146).
async fn skill_install(d: &Core, p: &Value) -> anyhow::Result<Value> {
    let source = required_str(p, "source")?;
    let force = p.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    let (src, installed, missing) =
        penelope_ops::skill_install::install(&d.services, &source, force).await?;
    Ok(json!({
        "source": src.label(),
        "installed": installed,
        "missing": missing,
        "report": penelope_ops::skill_install::report(&src, &installed, &missing),
    }))
}

/// Destination demandée d'une planification (#124) : `private`, ou
/// `chat_id` et `topic_id`.
fn destination(s: &Services, p: &Value) -> anyhow::Result<penelope_app::bus::Origin> {
    if p.get("private").and_then(|v| v.as_bool()) == Some(true) {
        return Ok(penelope_app::helpers::owner_origin_of(s));
    }
    s.channel
        .delivery
        .get()
        .ok_or_else(|| anyhow::anyhow!("canal indisponible"))?
        .parse_destination(p)
        .map_err(anyhow::Error::msg)
}
