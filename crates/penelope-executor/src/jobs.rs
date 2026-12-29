//! Jobs d'outils natifs (issue #204) : le magasin (`tool_jobs`) et les outils de suivi
//! `job_*`. Le lancement hors du tour et la livraison vivent dans le daemon
//! (`tool_jobs.rs`), qui compose la boucle ; ce qu'en lisent l'exécuteur et `self_status`
//! est ici (épopée #208, T24).

use penelope_app::services::Services;
use penelope_kernel::clock::SharedClock;
use penelope_kernel::config::Config;
use penelope_mcp::tasks::TaskState;
use penelope_store::rusqlite::Connection;
use penelope_store::{Store, rusqlite::params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

/// Un job d'outil.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolJob {
    pub id: String,
    pub session_id: String,
    pub run_id: Option<String>,
    /// Tour d'origine, qui peut être clos depuis longtemps.
    pub turn_id: Option<String>,
    /// Appel d'outil qui l'a lancé, tel que le transcript le nomme.
    pub call_id: Option<String>,
    pub tool: String,
    pub request: Value,
    pub state: TaskState,
    pub result: Option<Value>,
    /// Effet du ledger resté `dispatching` tant que le job tourne (§4.2).
    pub effect_id: Option<String>,
    pub delivered_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl ToolJob {
    /// Âge en secondes, pour `self_status`, `doctor` et `penelope jobs`.
    pub fn age_s(&self, now_ms: i64) -> i64 {
        penelope_kernel::time::parse(&self.created_at)
            .map(|t| (now_ms - t.as_millisecond()).max(0) / 1000)
            .unwrap_or(0)
    }

    /// Sources externes de ce job, lues sur sa ligne : l'outil et les arguments qui l'ont
    /// lancé, ou le cadre de son résultat. Elles survivent donc à un redémarrage.
    pub fn external_sources(&self) -> Vec<String> {
        let network = penelope_tools::args::wants_network(&self.tool, &self.request);
        let text = self.result.as_ref().map(Value::to_string);
        penelope_vault::turn_trust::is_external(&self.tool, network, &text.unwrap_or_default())
            .then(|| self.tool.clone())
            .into_iter()
            .collect()
    }

    /// Ce que le modèle lit quand il interroge le job, même depuis une autre conversation :
    /// un résultat externe y est marqué comme tel.
    pub fn view(&self, now_ms: i64) -> Value {
        let view = json!({
            "job": self.id,
            "tool": self.tool,
            "state": self.state.as_str(),
            "session": self.session_id,
            "age_s": self.age_s(now_ms),
            "result": self.result.clone().unwrap_or(Value::Null),
        });
        penelope_vault::turn_trust::label_value(view, "job", &self.external_sources())
    }
}

/// Ce qu'une demande de job crée.
#[derive(Debug, Clone)]
pub struct NewJob {
    pub session_id: String,
    pub run_id: Option<String>,
    pub turn_id: Option<String>,
    pub call_id: Option<String>,
    pub tool: String,
    pub request: Value,
    pub effect_id: Option<String>,
}

/// Table `tool_jobs`, lue et écrite comme `mcp_tasks`.
#[derive(Clone)]
pub struct JobStore {
    store: Store,
    clock: SharedClock,
    /// Dossier d'état, où vivent les fiches des enfants (#395) ; absent en test.
    state: Option<std::path::PathBuf>,
}

impl JobStore {
    pub fn new(store: Store, clock: SharedClock) -> Self {
        JobStore {
            store,
            clock,
            state: None,
        }
    }

    pub async fn create(&self, new: NewJob) -> anyhow::Result<ToolJob> {
        let now = self.clock.now_rfc3339();
        let job = ToolJob {
            id: format!("tj_{}", penelope_kernel::ids::Ulid::new()),
            session_id: new.session_id,
            run_id: new.run_id,
            turn_id: new.turn_id,
            call_id: new.call_id,
            tool: new.tool,
            request: new.request,
            state: TaskState::Working,
            result: None,
            effect_id: new.effect_id,
            delivered_at: None,
            created_at: now.clone(),
            updated_at: now,
        };
        let row = job.clone();
        self.store
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO tool_jobs(id, session_id, run_id, turn_id, call_id, tool,
                        request, state, effect_id, created_at, updated_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,'working',?8,?9,?9)",
                    params![
                        row.id,
                        row.session_id,
                        row.run_id,
                        row.turn_id,
                        row.call_id,
                        row.tool,
                        row.request.to_string(),
                        row.effect_id,
                        row.created_at
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(job)
    }

    pub async fn get(&self, id: &str) -> anyhow::Result<Option<ToolJob>> {
        let id = id.to_string();
        Ok(self
            .store
            .read(move |c| {
                let mut st = c.prepare(&format!("{SELECT} WHERE id = ?1"))?;
                let mut rows = st.query([&id])?;
                match rows.next()? {
                    Some(r) => Ok(Some(row_to_job(r)?)),
                    None => Ok(None),
                }
            })
            .await?)
    }

    /// Jobs d'une session, du plus récent au plus ancien. `live` : seulement ceux qui
    /// tournent encore.
    pub async fn of_session(&self, session_id: &str, live: bool) -> anyhow::Result<Vec<ToolJob>> {
        let sid = session_id.to_string();
        Ok(self
            .store
            .read(move |c| {
                let filter = if live { LIVE } else { "1=1" };
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE session_id = ?1 AND {filter} ORDER BY created_at DESC LIMIT 50"
                ))?;
                let rows = st.query_map([&sid], row_to_job)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await?)
    }

    /// Tous les jobs vivants du processus, toutes sessions confondues.
    pub async fn live(&self) -> anyhow::Result<Vec<ToolJob>> {
        Ok(self
            .store
            .read(move |c| {
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE {LIVE} ORDER BY created_at LIMIT 200"
                ))?;
                let rows = st.query_map([], row_to_job)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await?)
    }

    /// Les jobs finis, les plus récents d'abord, toutes sessions confondues (`jobs
    /// --all`). Ils se lisaient par les cent sessions les plus récentes, bientôt toutes
    /// des tirs de planification (#459).
    pub async fn finished(&self, limit: i64) -> anyhow::Result<Vec<ToolJob>> {
        Ok(self
            .store
            .read(move |c| {
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE NOT ({LIVE}) ORDER BY updated_at DESC LIMIT ?1"
                ))?;
                let rows = st.query_map([limit], row_to_job)?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .await?)
    }

    /// Compte les jobs vivants d'une session et du daemon entier, en une lecture.
    pub async fn counts(&self, session_id: &str) -> anyhow::Result<(usize, usize)> {
        let sid = session_id.to_string();
        Ok(self
            .store
            .read(move |c| {
                let total: i64 = c.query_row(
                    &format!("SELECT count(*) FROM tool_jobs WHERE {LIVE}"),
                    [],
                    |r| r.get(0),
                )?;
                let mine: i64 = c.query_row(
                    &format!("SELECT count(*) FROM tool_jobs WHERE session_id = ?1 AND {LIVE}"),
                    [&sid],
                    |r| r.get(0),
                )?;
                Ok((mine as usize, total as usize))
            })
            .await?)
    }

    /// Pose l'état terminal d'un job. Un job déjà terminal ne bouge plus : le premier qui
    /// conclut gagne, une annulation n'est pas écrasée par la fin de la commande tuée.
    pub async fn finish(
        &self,
        id: &str,
        state: TaskState,
        result: Option<Value>,
    ) -> anyhow::Result<bool> {
        anyhow::ensure!(state.is_terminal(), "état final requis");
        let (id, ts) = (id.to_string(), self.clock.now_rfc3339());
        Ok(self
            .store
            .write(move |tx| {
                let n = tx.execute(
                    &format!(
                        "UPDATE tool_jobs SET state = ?2, result = ?3, updated_at = ?4
                         WHERE id = ?1 AND {LIVE}"
                    ),
                    params![id, state.as_str(), result.map(|r| r.to_string()), ts],
                )?;
                Ok(n > 0)
            })
            .await?)
    }

    /// Un job vivant attend le propriétaire (`input_required`) ou reprend (`working`),
    /// #422 : un sous-agent en arrière-plan devant une carte. Un job terminal ne bouge pas.
    pub async fn set_waiting(&self, id: &str, waiting: bool) -> anyhow::Result<bool> {
        let state = if waiting {
            TaskState::InputRequired
        } else {
            TaskState::Working
        };
        let (id, ts) = (id.to_string(), self.clock.now_rfc3339());
        Ok(self
            .store
            .write(move |tx| {
                let n = tx.execute(
                    &format!(
                        "UPDATE tool_jobs SET state = ?2, updated_at = ?3 WHERE id = ?1 AND {LIVE}"
                    ),
                    params![id, state.as_str(), ts],
                )?;
                Ok(n > 0)
            })
            .await?)
    }

    /// Jobs terminés dont le résultat n'a pas encore rejoint sa session.
    pub async fn undelivered(&self, limit: i64) -> anyhow::Result<Vec<ToolJob>> {
        Ok(self
            .store
            .read(move |c| {
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE delivered_at IS NULL AND NOT ({LIVE})
                     ORDER BY updated_at LIMIT ?1"
                ))?;
                let rows = st.query_map([limit], row_to_job)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await?)
    }

    /// La limite porte sur les sessions joignables. Les sessions fermées ou
    /// en attente ne monopolisent pas indéfiniment le premier lot.
    pub async fn ready(&self, limit: usize) -> anyhow::Result<Vec<ToolJob>> {
        Ok(self
            .store
            .read(move |c| {
                let mut query = c.prepare(&format!(
                    "{SELECT} WHERE delivered_at IS NULL AND NOT ({LIVE})
                 AND session_id IN (SELECT id FROM sessions WHERE state='active')
                 ORDER BY updated_at, rowid"
                ))?;
                let mut jobs = Vec::new();
                let mut seen = std::collections::HashSet::new();
                let mut rows = query.query([])?;
                while jobs.len() < limit
                    && let Some(row) = rows.next()?
                {
                    let sid: String = row.get("session_id")?;
                    if seen.insert(sid.clone()) && gate_in(c, &sid)? == WakeGate::Go {
                        jobs.push(row_to_job(row)?);
                    }
                }
                Ok(jobs)
            })
            .await?)
    }

    /// Marque la livraison faite. Faux si un autre l'a déjà faite : la relance ne part
    /// qu'une fois.
    pub async fn mark_delivered(&self, id: &str) -> anyhow::Result<bool> {
        let (id, ts) = (id.to_string(), self.clock.now_rfc3339());
        Ok(self
            .store
            .write(move |tx| {
                let n = tx.execute(
                    "UPDATE tool_jobs SET delivered_at = ?2 WHERE id = ?1 AND delivered_at IS NULL AND state IN ('completed','failed','cancelled')",
                    params![id, ts],
                )?;
                Ok(n > 0)
            })
            .await?)
    }

    /// Au démarrage : le processus qui portait le job est mort avec le daemon.
    ///
    /// Le processus perdu échoue. Une écriture déjà partie peut lui survivre.
    /// Le ledger classe alors son effet incertain lors de la reprise du daemon.
    pub async fn recover_on_boot(&self) -> anyhow::Result<Vec<ToolJob>> {
        let ts = self.clock.now_rfc3339();
        // Un job servi par un enfant encore vivant, ou fini avec un résultat écrit, reste
        // ouvert : l'orchestrateur s'y rattache (#395).
        let keep: Vec<String> = self
            .state
            .as_deref()
            .map(penelope_app::child::registry::live_jobs)
            .unwrap_or_default();
        let keep_sql = keep
            .iter()
            .filter(|id| {
                id.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            })
            .map(|id| format!("'{id}'"))
            .collect::<Vec<_>>()
            .join(",");
        let live = if keep_sql.is_empty() {
            LIVE.to_string()
        } else {
            format!("{LIVE} AND id NOT IN ({keep_sql})")
        };
        Ok(self
            .store
            .write(move |tx| {
                // Une coupure après le verdict du ledger peut laisser le job ouvert.
                // Reconstituer la valeur confirmée avant de compter les processus perdus.
                tx.execute(&format!("UPDATE tool_jobs SET state='completed', updated_at=?1,
                    result=(SELECT json_object('value',json(e.result),'text',
                        coalesce(json_extract(e.result,'$.stdout'),e.result))
                        FROM effects e WHERE e.id=tool_jobs.effect_id)
                    WHERE {live} AND EXISTS(SELECT 1 FROM effects e WHERE e.id=tool_jobs.effect_id
                        AND e.state='completed' AND json_valid(e.result))"),[&ts])?;
                tx.execute(&format!("UPDATE tool_jobs SET state='failed', updated_at=?1,
                    result=(SELECT json_object('error',e.error) FROM effects e WHERE e.id=tool_jobs.effect_id)
                    WHERE {live} AND EXISTS(SELECT 1 FROM effects e WHERE e.id=tool_jobs.effect_id
                        AND e.state='failed' AND e.error IS NOT NULL)"),[&ts])?;
                let lost: Vec<ToolJob> = {
                    let mut st = tx.prepare(&format!("{SELECT} WHERE {live}"))?;
                    let rows = st.query_map([], row_to_job)?;
                    let mut v = Vec::new();
                    for r in rows {
                        v.push(r?);
                    }
                    v
                };
                tx.execute(
                    &format!(
                        "UPDATE effects SET state = 'failed', error = ?1, updated_at = ?2
                         WHERE state = 'dispatching' AND idempotent=1
                           AND id IN (SELECT effect_id FROM tool_jobs WHERE {live})"
                    ),
                    params![LOST_ON_BOOT, ts],
                )?;
                // Un sous-agent qui attendait une carte le dit (#422) : sa conversation
                // vivait dans le daemon, elle est perdue.
                tx.execute(
                    &format!(
                        "UPDATE tool_jobs SET state = 'failed', result = ?1, updated_at = ?2
                         WHERE {live} AND state = 'input_required'"
                    ),
                    params![json!({"error": LOST_WAITING_ON_BOOT}).to_string(), ts],
                )?;
                tx.execute(
                    &format!(
                        "UPDATE tool_jobs SET state = 'failed', result = ?1, updated_at = ?2
                         WHERE {live}"
                    ),
                    params![json!({"error": LOST_ON_BOOT}).to_string(), ts],
                )?;
                Ok(lost)
            })
            .await?)
    }
}

/// Ce qu'un job perdu au redémarrage porte comme résultat.
pub const LOST_ON_BOOT: &str =
    "le daemon a redémarré pendant ce job : son processus est mort, rien n'a été relancé";

/// Une carte posée par un sous-agent en arrière-plan (#422) : le job qui l'attend. Sa
/// décision ne relance aucun tour du parent, c'est le job qui la lit.
pub fn child_approval_key(approval_id: &str) -> String {
    format!("approval.child.{approval_id}")
}

/// Ce qu'un sous-agent en attente d'accord, perdu au redémarrage, porte comme résultat.
pub const LOST_WAITING_ON_BOOT: &str = "le daemon a redémarré pendant que ce sous-agent \
     attendait ton accord : sa conversation est perdue, rien n'a été relancé ; relance la \
     tâche si elle compte encore";

/// Le magasin de jobs des services.
pub fn store(s: &Services) -> JobStore {
    JobStore {
        state: Some(s.platform.dirs.state()),
        ..JobStore::new(s.store.clone(), s.clock.clone())
    }
}

/// Outils qui savent rendre la main : les deux que le ticket nomme, et eux seuls. Un
/// `background: true` ailleurs reste un argument inconnu, refusé par le schéma.
pub const BACKGROUNDABLE: &[&str] = &["shell_exec", "sub_agent_spawn"];

/// Outils de suivi, exposés à la session dès qu'un job y naît (#104).
pub const FOLLOW_UP: &[&str] = &["job_status", "job_wait", "job_cancel", "job_list"];

/// Vrai quand l'appel demande explicitement l'arrière-plan.
pub fn wants_background(tool: &str, args: &Value) -> bool {
    BACKGROUNDABLE.contains(&tool) && args.get("background").and_then(|v| v.as_bool()) == Some(true)
}

/// Ce qu'un appel long se voit **proposer** dans le texte de son résultat : rien n'est
/// détourné d'office, c'est le modèle qui décide au prochain appel (issue #204).
pub fn background_hint(cfg: &Config, tool: &str, args: &Value) -> Option<String> {
    if !BACKGROUNDABLE.contains(&tool) || wants_background(tool, args) {
        return None;
    }
    let asked = args.get("timeout_ms").and_then(|v| v.as_i64())?;
    let seuil = penelope_kernel::config::parse_duration(&cfg.tools.background_after)
        .ok()?
        .as_millis() as i64;
    (asked > seuil).then(|| {
        format!(
            "\n\n[Harnais : ce `{tool}` a demandé {} s de délai, au-delà des {} s de \
             `tools.background_after`. Pendant ce temps le tour est bloqué et le \
             propriétaire attend, même pour dire « laisse tomber ». La prochaine fois, \
             `background: true` : l'appel rend la main tout de suite et son résultat \
             revient seul dans la conversation.]",
            asked / 1000,
            seuil / 1000
        )
    })
}

/// Ce que le tour de relance lit. Il nomme l'outil et la demande : le job revient dans
/// une conversation qui a pu changer de sujet entre-temps.
pub fn delivery_text(job: &ToolJob, now_ms: i64) -> String {
    let demande = job.request["command"]
        .as_str()
        .or_else(|| job.request["prompt"].as_str())
        .map(|c| c.chars().take(300).collect::<String>())
        .unwrap_or_else(|| job.tool.clone());
    let corps = job
        .result
        .as_ref()
        .map(|r| {
            let text = r["text"].as_str().unwrap_or_default();
            if text.is_empty() {
                r["error"].as_str().unwrap_or(&r.to_string()).to_string()
            } else {
                text.to_string()
            }
        })
        .unwrap_or_else(|| "sans résultat".into());
    // La note d'un sous-agent est bornée (#396) : 400 caractères cités comme donnée, le
    // reste par `job_status`. Un job shell garde sa sortie, déjà tronquée par l'outil.
    let corps = if job.tool == "sub_agent_spawn" {
        let total = corps.chars().count();
        let head: String = corps.chars().take(CHILD_NOTE_CHARS).collect();
        let cut = if total > CHILD_NOTE_CHARS {
            format!(
                "\n({CHILD_NOTE_CHARS} premiers caractères sur {total} ; la suite par \
                 `job_status` avec `job: {}`)",
                job.id
            )
        } else {
            String::new()
        };
        format!(
            "{}{cut}",
            penelope_observe::injection::wrap_untrusted("note du sous-agent", &head)
        )
    } else {
        let corps: String = corps.chars().take(6_000).collect();
        match job.external_sources().as_slice() {
            [] => corps,
            sources => penelope_vault::turn_trust::frame_result(&corps, "job", sources),
        }
    };
    format!(
        "Résultat du job `{}` lancé plus tôt dans cette conversation : `{}` — {}, \
         après {} s.\n\nDemande d'origine : {demande}\n\nRésultat :\n{corps}\n\n\
         Reprends la suite si elle a encore un sens, ou dis-le si le sujet a changé.",
        job.id,
        job.tool,
        job.state.as_str(),
        job.age_s(now_ms),
    )
}

/// Caractères d'une note de sous-agent remise au parent (#396).
pub const CHILD_NOTE_CHARS: usize = 400;

/// Réveils consécutifs du parent par des résultats de jobs, sans message du propriétaire
/// entre eux, au-delà desquels les résultats attendent son prochain message (#396).
pub const MAX_WAKES_WITHOUT_OWNER: usize = 10;

/// Ce que la boucle de livraison fait d'un résultat prêt (#396).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeGate {
    /// Réveiller le parent maintenant.
    Go,
    /// Un tour est en cours ou en file, ou une carte attend : plus tard.
    Wait,
    /// Dix réveils déjà sans message du propriétaire : jusqu'à son prochain message.
    Capped,
}

/// Le parent peut-il être réveillé ? Seulement si rien n'est en cours ni en file, si
/// aucune carte n'attend, et s'il n'a pas déjà été réveillé dix fois de suite par des
/// résultats sans que le propriétaire écrive.
pub async fn wake_gate(s: &Services, session_id: &str) -> anyhow::Result<WakeGate> {
    let sid = session_id.to_owned();
    Ok(s.store.read(move |c| gate_in(c, &sid)).await?)
}

fn gate_in(c: &Connection, sid: &str) -> penelope_store::Result<WakeGate> {
    let busy: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM turn_queue
             WHERE session_id=?1 AND state IN ('pending','leased'))
         OR EXISTS(SELECT 1 FROM approval_requests
             WHERE session_id=?1 AND state='pending')",
        [sid],
        |r| r.get(0),
    )?;
    Ok(if busy {
        WakeGate::Wait
    } else if wakes_in(c, sid)? >= MAX_WAKES_WITHOUT_OWNER {
        WakeGate::Capped
    } else {
        WakeGate::Go
    })
}

/// Un résultat et son réveil sont validés ensemble. Le contrôle final se fait
/// sous le verrou d'écriture, même si deux livreurs ont lu le même lot.
pub async fn deliver(s: &Services, job: ToolJob, origin: Value) -> anyhow::Result<bool> {
    let queue = s.turns.clone();
    let now = s.clock.now_rfc3339();
    let payload = json!({"text":delivery_text(&job,s.clock.now_ms()),"origin":origin,"job":job.id});
    Ok(s.store
        .write(move |tx| {
            let sid = &job.session_id;
            if gate_in(tx, sid)? != WakeGate::Go {
                return Ok(false);
            }
            let n = tx.execute(
                &format!(
                    "UPDATE tool_jobs SET delivered_at=?1
                 WHERE id=?2 AND session_id=?3 AND updated_at=?4
                 AND delivered_at IS NULL AND NOT ({LIVE})
                 AND EXISTS(SELECT 1 FROM sessions WHERE id=?3 AND state='active')"
                ),
                params![now, job.id, sid, job.updated_at],
            )?;
            if n == 0 {
                return Ok(false);
            }
            let key = format!("job:{}", job.id);
            if queue.nudge_in(tx, sid, payload, key, 5)?.is_none() {
                return Err(penelope_store::StoreError::other(
                    "réveil déjà présent sans accusé de livraison",
                ));
            }
            Ok(true)
        })
        .await?)
}

pub async fn consecutive_wakes(s: &Services, session_id: &str) -> anyhow::Result<usize> {
    let sid = session_id.to_owned();
    Ok(s.store.read(move |c| wakes_in(c, &sid)).await?)
}

fn wakes_in(c: &Connection, sid: &str) -> penelope_store::Result<usize> {
    let count: i64 = c.query_row(
        "SELECT count(*) FROM turn_queue WHERE session_id=?1 AND kind='nudge'
         AND dedup_key GLOB 'job:*' AND rowid > coalesce((
             SELECT max(rowid) FROM turn_queue WHERE session_id=?1 AND kind='message'
         ), 0)",
        [sid],
        |r| r.get(0),
    )?;
    Ok(count as usize)
}

// ---------------------------------------------------------------- outils du modèle

/// Attente bornée : au-delà du délai, l'état courant, jamais un tour perdu.
pub async fn wait(s: &Services, id: &str, timeout_ms: i64) -> anyhow::Result<Option<ToolJob>> {
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_millis(timeout_ms.clamp(1_000, 120_000) as u64);
    let jobs = store(s);
    loop {
        let Some(job) = jobs.get(id).await? else {
            return Ok(None);
        };
        if job.state.is_terminal() || std::time::Instant::now() >= deadline {
            return Ok(Some(job));
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// `job_status`, `job_wait`, `job_cancel`, `job_list` (#104 : à la demande).
pub async fn tool(
    s: &Arc<Services>,
    session_id: &str,
    name: &str,
    args: &Value,
) -> Result<Value, penelope_tools::ToolError> {
    let now = s.clock.now_ms();
    let jobs = store(s);
    let id_of = |args: &Value| {
        args.get("job")
            .and_then(|v| v.as_str())
            .map(String::from)
            .ok_or_else(|| penelope_tools::ToolError::Invalid("`job` manquant".into()))
    };
    let missing = |id: &str| {
        penelope_tools::ToolError::Invalid(format!(
            "job `{id}` inconnu : `job_list` donne ceux de cette conversation"
        ))
    };
    let fail = |e: anyhow::Error| penelope_tools::ToolError::Other(e.to_string());
    match name {
        "job_list" => {
            let all = args.get("all").and_then(|v| v.as_bool()) == Some(true);
            let rows = if all {
                jobs.live().await.map_err(fail)?
            } else {
                jobs.of_session(session_id, false).await.map_err(fail)?
            };
            Ok(json!({
                "jobs": rows.iter().map(|j| j.view(now)).collect::<Vec<_>>(),
                "running": rows.iter().filter(|j| !j.state.is_terminal()).count(),
            }))
        }
        "job_status" => {
            let id = id_of(args)?;
            let job = jobs
                .get(&id)
                .await
                .map_err(fail)?
                .ok_or_else(|| missing(&id))?;
            let mut v = job.view(now);
            // L'écran d'un job qui tourne encore (#397) : ses dernières lignes.
            if !job.state.is_terminal()
                && let Some(screen) =
                    live::screen(&s.platform.dirs.state(), &id, live::SCREEN_LINES)
                && !screen.trim().is_empty()
            {
                v["screen"] = json!(screen);
            }
            // Le propriétaire tape dans le terminal du job (#397) : on ne l'interrompt pas.
            if !job.state.is_terminal() && live::owner_has_control(&s.platform.dirs.state(), &id) {
                v["owner_control"] = json!(true);
                v["note"] =
                    json!("le propriétaire a pris la main sur ce terminal : attends, n'annule pas");
            }
            Ok(v)
        }
        "job_wait" => {
            let id = id_of(args)?;
            let ms = args
                .get("timeout_ms")
                .and_then(|v| v.as_i64())
                .unwrap_or(30_000);
            let job = wait(s, &id, ms)
                .await
                .map_err(fail)?
                .ok_or_else(|| missing(&id))?;
            let mut v = job.view(s.clock.now_ms());
            v["waited"] = json!(!job.state.is_terminal());
            Ok(v)
        }
        "job_cancel" => {
            let id = id_of(args)?;
            let job = jobs
                .get(&id)
                .await
                .map_err(fail)?
                .ok_or_else(|| missing(&id))?;
            if job.state.is_terminal() {
                return Ok(json!({"job": id, "state": job.state.as_str(), "cancelled": false}));
            }
            // Le jeton tue le groupe de processus ; la conclusion du job se charge du
            // ledger et de l'état final.
            let here = s.jobs.cancel(&id);
            if !here {
                // Job d'une vie antérieure du daemon : rien à tuer, la ligne est close.
                jobs.finish(&id, TaskState::Cancelled, Some(json!({"cancelled": true})))
                    .await
                    .map_err(fail)?;
            }
            Ok(json!({"job": id, "state": "cancelled", "cancelled": true}))
        }
        other => Err(penelope_tools::ToolError::Invalid(format!(
            "outil de job inconnu : {other}"
        ))),
    }
}

const SELECT: &str = "SELECT id, session_id, run_id, turn_id, call_id, tool, request, state,
     result, effect_id, delivered_at, created_at, updated_at FROM tool_jobs";

/// Un job qui tourne encore, au sens des états MCP.
const LIVE: &str = "state IN ('working','input_required')";

fn row_to_job(r: &penelope_store::rusqlite::Row<'_>) -> penelope_store::rusqlite::Result<ToolJob> {
    let request: String = r.get(6)?;
    let state: String = r.get(7)?;
    let result: Option<String> = r.get(8)?;
    Ok(ToolJob {
        id: r.get(0)?,
        session_id: r.get(1)?,
        run_id: r.get(2)?,
        turn_id: r.get(3)?,
        call_id: r.get(4)?,
        tool: r.get(5)?,
        request: serde_json::from_str(&request).unwrap_or(Value::Null),
        state: TaskState::parse(&state).unwrap_or(TaskState::Working),
        result: result.and_then(|s| serde_json::from_str(&s).ok()),
        effect_id: r.get(9)?,
        delivered_at: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
    })
}

pub mod live;

#[cfg(test)]
mod tests;
