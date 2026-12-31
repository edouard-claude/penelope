//! Purge RGPD d'une session et rétention des traces (issue #46).
//!
//! Deux mouvements, un seul principe : **la chaîne d'audit reste, le contenu part**.
//!
//! ```text
//!  session.purge <id>
//!     messages, messages_fts, message_context, lcm_*, artifacts (fichiers compris)
//!     llm_requests, turn_queue.payload, tg_updates.payload, mem_candidates.text/owner_quote
//!     effects.request/result, tg_outbox, approval_requests.payload, mcp_tasks, tool_jobs,
//!     workflow_runs et workflow_step_log des runs de la session (#78)
//!     prompt_snapshots que la session seule référençait, et usage.system_hash (#205)
//!     prompt_snapshots cités par ses conv.system et par aucune autre session (T17)
//!     approval_samples : les échantillons du jeu de décisions, supprimés (#233)
//!     events : payload remplacé, hash d'origine conservé (audit.purge)
//!     sessions nées d'un fork : nommées dans le rapport, elles perdent leur préfixe
//!
//!  rétention (une fois par jour)
//!     tours terminés, requêtes au modèle, updates Telegram, clés de travail,
//!     arguments et résultats d'effets tranchés, messages envoyés, demandes décidées,
//!     tâches MCP, jobs d'outils et sorties de runs terminés : au-delà de
//!     `retention.days`, vidés ;
//!     prompts système que plus aucune ligne ne cite ;
//!     payloads des `conv.attempt` (texte partiel), hash gardé dans event_purges (T17) ;
//!     pré-images de la mémoire au-delà de `retention.memory_history_days` ;
//!     échantillons du jeu de décisions au-delà de `observability.dataset.retention_days`,
//!     et d'elle seule : `retention.days` ne les touche pas (#233) ;
//!     médias rendus par les outils MCP hors workflow (`{data}/media/mcp`), au-delà de
//!     `retention.days` d'après leur date de fichier (#304).
//! ```
//!
//! Un effet vidé garde sa ligne, son état et sa clé d'idempotence : un rejeu reste
//! reconnu comme tel, seul le contenu est parti.
//!
//! Ce qui n'est **jamais** touché : `events` (la ligne et son hash), la mémoire durable
//! (le vault et ses fichiers ont leurs propres outils). `usage` garde ses lignes, ses
//! jetons et ses coûts : seul son `system_hash`, qui mène au texte d'un prompt, est coupé
//! à la purge d'une session (#205).

use penelope_app::services::Services;
use penelope_context::HistoryStore;
use penelope_kernel::event::EventDraft;
use penelope_kernel::time::InstantExt as _;
use penelope_store::rusqlite::params;
use serde_json::{Value, json};

/// Clés de travail effacées par la rétention : marqueurs d'un tour, d'une session ou d'un
/// run, sans valeur une fois la trace éteinte.
const EPHEMERAL_KEYS: &[&str] = &[
    "turn.",
    "session.model_last.",
    "session.tools.",
    "session.served.",
    "session.judged.",
    "memory.turn_outcomes.",
    "session.model_pin.",
    "session.title_asked.",
    "budget.alert.",
    "scheduler.watch.",
    "mcp.oauth.notified.",
    "mcp.invalid.",
    "tg.card.",
    "tg.form.",
    "tg.held.",
    "tg.await_",
    "notes.harvested.",
    "ingest.sha.",
    "memory_proposal.applied.",
    "episode.ingested.",
];

/// Clés que plus rien n'écrit ni ne lit, effacées quel que soit leur âge : le journal
/// d'événements les remplace (épopée #208, T16 : `conv.system` pour le préfixe retenu,
/// `conv.user` et sa clé de tour pour le message déjà écrit).
const RETIRED_KEYS: &[&str] = &["prompt.prefix.", "turn.recorded."];

/// Efface tout ce qu'une session a dit et fait dire, sauf la chaîne d'audit.
pub async fn session(s: &Services, session_id: &str, reason: &str) -> anyhow::Result<Value> {
    let sess = s.sessions.require(session_id).await?;
    let sid = session_id.to_string();
    let chat_id = sess.tg_chat_id;
    let since = sess.created_at.clone();
    // Sur un chat partagé par plusieurs sessions successives, la fenêtre s'arrête à
    // l'ouverture de la suivante.
    let until: Option<String> = match chat_id {
        Some(chat) => {
            let since = since.clone();
            s.store
                .read(move |c| {
                    Ok(c.query_row(
                        "SELECT min(created_at) FROM sessions
                         WHERE tg_chat_id = ?1 AND created_at > ?2",
                        params![chat, since],
                        |r| r.get::<_, Option<String>>(0),
                    )?)
                })
                .await?
        }
        None => None,
    };
    let until_or_max = until.unwrap_or_else(|| "9999".into());
    let data = s.platform.dirs.data();
    let log = s.events.clone();
    let why = reason.to_owned();
    let forks = forks_of(s, session_id).await?;
    if !forks.is_empty() {
        tracing::warn!(session = %session_id, ?forks, "{}", forks_warning(&forks));
    }

    let (counts, events) = s.events.commit_with_events(move |tx| {
            files::enqueue(tx,&sid,&data)?;
            let (events,audit)=log.purge_session_in(tx,&sid,&why)?;
            // Les caches de la conversation, prompts système compris (#205) : seule
            // `penelope-context` les écrit (T16).
            let caches = HistoryStore::purge_session_in(tx, &sid)?;
            let (messages, nodes, prompts) = (caches.messages, caches.nodes, caches.prompts);
            let artifacts = tx.execute("DELETE FROM artifacts WHERE session_id = ?1", [&sid])?;
            // Le jeu de décisions garde les lignes plus longtemps que le reste (#233) ; la
            // purge d'une session les emporte quand même.
            let samples =
                tx.execute("DELETE FROM approval_samples WHERE session_id = ?1", [&sid])?;
            // La ligne comptable reste, avec ses jetons et son coût : seule la clé qui
            // menait au texte est coupée.
            tx.execute(
                "UPDATE usage SET system_hash = NULL WHERE session_id = ?1",
                [&sid],
            )?;
            let requests = tx.execute("DELETE FROM llm_requests WHERE session_id = ?1", [&sid])?;
            tx.execute("DELETE FROM kv WHERE k IN (SELECT 'turn.intents.'||id FROM turn_queue WHERE session_id=?1)",[&sid])?;
            let turns = tx.execute(
                "UPDATE turn_queue SET payload = '{\"purged\":true}', last_error = NULL
                 WHERE session_id = ?1",
                [&sid],
            )?;
            let candidates = tx.execute(
                "UPDATE mem_candidates SET text = '(purgé)', source_ref = NULL, owner_quote = NULL
                 WHERE session_id = ?1",
                [&sid],
            )?;
            tx.execute(
                "UPDATE mem_provenance SET source_ref = NULL WHERE session_id = ?1",
                [&sid],
            )?;
            tx.execute(
                "UPDATE sessions SET title = '(session purgée)' WHERE id = ?1",
                [&sid],
            )?;
            let (updates, outbox) = purge_session_channel(tx, chat_id, &since, &until_or_max)?;
            let SessionWork {
                effects,
                approvals,
                tasks,
                jobs,
                steps,
                runs,
            } = purge_session_work(tx, &sid)?;
            Ok(((
                json!({
                    "messages": messages,
                    "lcm_nodes": nodes,
                    "artifacts": artifacts,
                    "llm_requests": requests,
                    "prompt_snapshots": prompts,
                    "turns": turns,
                    "candidates": candidates,
                    "tg_updates": updates,
                    "tg_outbox": outbox,
                    "effects": effects,
                    "approvals": approvals,
                    "approval_samples": samples,
                    "mcp_tasks": tasks,
                    "tool_jobs": jobs,
                    "workflow_steps": steps,
                    "workflow_runs": runs,
                }),
                events),vec![audit]
            ))
        })
        .await?;
    let files = files::drain(s, Some(session_id)).await?;

    let mut report = json!({
        "session": session_id,
        "reason": reason,
        "events": events,
        "files": files.removed,
        "files_absent":files.absent,
        "files_pending":files.pending,
        "tables": counts,
    });
    if !forks.is_empty() {
        report["forks"] = json!(forks);
        report["avertissement"] = json!(forks_warning(&forks));
    }
    if files.pending > 0 {
        tracing::warn!(restants = files.pending, "purge incomplète");
    } else {
        tracing::info!(session = %session_id, "session purgée");
    }
    Ok(report)
}

mod files;

pub fn file_summary(report: &Value) -> String {
    format!(
        "Fichiers supprimés {}, déjà absents {}, restant à supprimer {}.",
        report["files"], report["files_absent"], report["files_pending"]
    )
}

/// Le côté canal de la session, sur la fenêtre `[since, until[` de son chat : updates
/// reçus et messages envoyés. Rien sans chat.
fn purge_session_channel(
    tx: &penelope_store::rusqlite::Transaction<'_>,
    chat: Option<i64>,
    since: &str,
    until: &str,
) -> penelope_store::rusqlite::Result<(usize, usize)> {
    // Updates Telegram reçus pendant la session sur ce chat : leur payload porte le
    // texte intégral.
    let updates = match chat {
        Some(chat) => tx.execute(
            "UPDATE tg_updates SET payload = '{}'
             WHERE received_at >= ?1 AND received_at < ?3 AND payload <> '{}'
               AND ?2 IN (
                json_extract(payload, '$.message.chat.id'),
                json_extract(payload, '$.edited_message.chat.id'),
                json_extract(payload, '$.callback_query.message.chat.id')
             )",
            params![since, chat, until],
        )?,
        None => 0,
    };
    // Ce que l'assistante a dit sur Telegram pendant la session (#78).
    let outbox = match chat {
        Some(chat) => tx.execute(
            "DELETE FROM tg_outbox
             WHERE chat_id = ?1 AND created_at >= ?2 AND created_at < ?3",
            params![chat, since, until],
        )?,
        None => 0,
    };
    Ok((updates, outbox))
}

/// Lignes vidées par [`purge_session_work`], table par table.
struct SessionWork {
    effects: usize,
    approvals: usize,
    tasks: usize,
    jobs: usize,
    steps: usize,
    runs: usize,
}

fn purge_session_work(
    tx: &penelope_store::rusqlite::Transaction<'_>,
    sid: &str,
) -> penelope_store::rusqlite::Result<SessionWork> {
    // Ce que l'agent a fait (#78) : arguments et résultats d'outils, demandes
    // d'approbation, tâches MCP, sorties de workflows. Les lignes, leurs états et
    // les clés d'idempotence restent : un rejeu est toujours reconnu.
    const RUNS: &str = "SELECT id FROM workflow_runs WHERE session_id = ?1";
    tx.execute("DELETE FROM kv WHERE k IN (SELECT 'wf.checkpoint.' || id FROM workflow_runs WHERE session_id=?1)", [sid])?;
    let effects = tx.execute(
        &format!(
            "UPDATE effects SET request = '{{}}', result = NULL, error = NULL
             WHERE session_id = ?1 OR run_id IN ({RUNS})"
        ),
        [sid],
    )?;
    let approvals = tx.execute(
        &format!(
            "UPDATE approval_requests SET subject = '(purgé)', payload = '{{}}',
                reason = NULL,
                state = CASE state WHEN 'pending' THEN 'cancelled' ELSE state END
             WHERE session_id = ?1 OR run_id IN ({RUNS})"
        ),
        [sid],
    )?;
    let tasks = tx.execute(
        &format!(
            "UPDATE mcp_tasks SET request = '{{}}', result = NULL
             WHERE session_id = ?1 OR run_id IN ({RUNS})"
        ),
        [sid],
    )?;
    // #204 : un job d'outil porte la commande demandée et sa sortie. La ligne, son
    // état et son effet restent : la chaîne d'audit tient, le contenu part. Un job
    // encore en cours est déclaré annulé — la session n'existe plus pour l'accueillir.
    let jobs = tx.execute(
        &format!(
            "UPDATE tool_jobs SET request = '{{}}', result = NULL,
                state = CASE WHEN state IN ('working','input_required')
                             THEN 'cancelled' ELSE state END,
                delivered_at = COALESCE(delivered_at, updated_at)
             WHERE session_id = ?1 OR run_id IN ({RUNS})"
        ),
        [sid],
    )?;
    let steps = tx.execute(
        &format!(
            "UPDATE workflow_step_log SET output = NULL, error = NULL
             WHERE run_id IN ({RUNS})"
        ),
        [sid],
    )?;
    let runs = tx.execute(
        "UPDATE workflow_runs SET definition = NULL, params = '{}', step_outputs = '{}', result = NULL,
            error = NULL,
            state = CASE WHEN state IN ('running','paused','blocked')
                         THEN 'cancelled' ELSE state END,
            finished_at = COALESCE(finished_at, updated_at)
         WHERE session_id = ?1",
        [sid],
    )?;
    Ok(SessionWork {
        effects,
        approvals,
        tasks,
        jobs,
        steps,
        runs,
    })
}

/// Les sessions nées d'un fork de celle-ci : elles lisent leur préfixe dans son journal
/// (fork par référence, §2.6) et le perdent à sa purge.
async fn forks_of(s: &Services, session_id: &str) -> anyhow::Result<Vec<String>> {
    let sid = session_id.to_string();
    Ok(s.store
        .read(move |c| {
            let mut st = c.prepare(
                "SELECT DISTINCT session_id FROM events
                 WHERE kind = 'conv.fork' AND json_extract(payload, '$.parent') = ?1
                 ORDER BY session_id",
            )?;
            let rows = st.query_map([&sid], |r| r.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await?)
}

/// L'avertissement du propriétaire (arbitrage 3, design/v1/README.md §10) : « cette
/// session a deux forks, ils perdront leur début », suivi des sessions nommées.
pub fn forks_warning(forks: &[String]) -> String {
    const WORDS: [&str; 10] = [
        "un", "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf", "dix",
    ];
    let n = forks.len();
    let count = WORDS
        .get(n.wrapping_sub(1))
        .map_or_else(|| n.to_string(), |w| (*w).to_string());
    let (noun, tail) = if n == 1 {
        ("fork", "il perdra son début")
    } else {
        ("forks", "ils perdront leur début")
    };
    format!(
        "Cette session a {count} {noun}, {tail} : {}.",
        forks.join(", ")
    )
}

/// Ce que la purge d'une session emporterait chez ses forks, lu sans rien effacer :
/// `penelope session purge` et `/purge` le citent avant de demander confirmation.
pub async fn preview(s: &Services, session_id: &str) -> anyhow::Result<Value> {
    let sess = s.sessions.require(session_id).await?;
    let mut forks = Vec::new();
    let mut named = Vec::new();
    for id in forks_of(s, session_id).await? {
        let title = s
            .sessions
            .get(&id)
            .await?
            .map(|f| crate::helpers::session_label(&f));
        named.push(match &title {
            Some(t) => format!("{id} « {t} »"),
            None => id.clone(),
        });
        forks.push(json!({"id": id, "title": title}));
    }
    let mut out = json!({
        "session": session_id,
        "title": crate::helpers::session_label(&sess),
        "forks": forks,
    });
    if !named.is_empty() {
        out["avertissement"] = json!(forks_warning(&named));
    }
    Ok(out)
}

/// Rétention des tentatives (T17) : le texte partiel d'un `conv.attempt` ne survit pas à
/// la comptabilité qu'il accompagne. Le payload est remplacé, le hash d'origine gardé dans
/// `event_purges`, comme à la purge d'une session : `audit verify` compte ces lignes
/// `purged` et la chaîne tient.
fn purge_attempts(
    tx: &penelope_store::rusqlite::Transaction<'_>,
    cutoff: &str,
    now: &str,
) -> penelope_store::rusqlite::Result<usize> {
    const OLD: &str = "SELECT id FROM events
         WHERE kind = 'conv.attempt' AND ts < ?1 AND payload <> '{\"purged\":true}'";
    tx.execute(
        &format!(
            "INSERT OR IGNORE INTO event_purges(event_id, purged_at, original_hash, reason)
             SELECT id, ?2, hash, 'retention' FROM events WHERE id IN ({OLD})"
        ),
        params![cutoff, now],
    )?;
    tx.execute(
        &format!("UPDATE events SET payload = '{{\"purged\":true}}' WHERE id IN ({OLD})"),
        [cutoff],
    )
}

/// Chemins de médias cités dans un message (`"/…/media/voice/01J.ogg"`).
fn media_paths(content: &str, root: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = content;
    while let Some(i) = rest.find(root) {
        let tail = &rest[i..];
        // Sur Mac, la racine elle-même contient un espace (Application Support).
        let suffix = &tail[root.len()..];
        let len = suffix
            .find(['"', '\\', ' ', ')', '\''])
            .unwrap_or(suffix.len());
        if suffix.starts_with('/') && len <= 512 {
            out.push(tail[..root.len() + len].to_string());
        }
        rest = &suffix[len..];
    }
    out
}

/// Rétention : efface ce qui a passé l'âge. Renvoie le détail par table.
pub async fn retention(s: &Services) -> anyhow::Result<Value> {
    let cfg = s.config.config();
    let now = s.clock.now_ms();
    let cutoff = |days: u32| {
        penelope_kernel::time::millis(now - days as i64 * 86_400_000)
            .unwrap_or_default()
            .iso_millis()
    };
    let days = cfg.retention.days;
    let history_days = cfg.retention.memory_history_days;
    let general = (days > 0).then(|| cutoff(days));
    let stamp = s.clock.now_rfc3339();
    let history = (history_days > 0).then(|| cutoff(history_days));
    let samples_days = cfg.observability.dataset.retention_days;
    let samples_cutoff = (samples_days > 0).then(|| cutoff(samples_days));

    let report = s
        .store
        .write(move |tx| {
            let mut turns = 0;
            let mut requests = 0;
            let mut updates = 0;
            let mut keys = 0;
            let (mut effects, mut outbox, mut approvals) = (0, 0, 0);
            let (mut tasks, mut steps, mut runs) = (0, 0, 0);
            let mut jobs = 0;
            let mut prompts = 0;
            let mut attempts = 0;
            if let Some(c) = &general {
                attempts = purge_attempts(tx, c, &stamp)?;
                turns = tx.execute(
                    "DELETE FROM turn_queue
                     WHERE state IN ('done','failed','cancelled')
                       AND finished_at IS NOT NULL AND finished_at < ?1",
                    [c],
                )?;
                requests = tx.execute(
                    "DELETE FROM llm_requests
                     WHERE state IN ('completed','failed') AND updated_at < ?1",
                    [c],
                )?;
                updates = tx.execute(
                    "UPDATE tg_updates SET payload = '{}'
                     WHERE processed <> 2 AND received_at < ?1 AND payload <> '{}'",
                    [c],
                )?;
                // Un run suspendu peut rester sans activité plus longtemps que la rétention. Les
                // marques de provenance restent avec la ligne du run : sa sortie se relit (#542).
                keys+=tx.execute("DELETE FROM kv WHERE ts<?1 AND k LIKE 'wf.%' AND k NOT GLOB 'wf.external.*'
                    AND EXISTS(SELECT 1 FROM workflow_runs r WHERE r.state IN ('done','failed','cancelled')
                    AND r.finished_at<?1 AND instr('.'||kv.k||'.','.'||r.id||'.')>0)
                    AND NOT EXISTS(SELECT 1 FROM workflow_runs r WHERE r.state IN ('running','paused','blocked')
                    AND instr('.'||kv.k||'.','.'||r.id||'.')>0)",[c])?;
                for prefix in EPHEMERAL_KEYS {
                    keys += tx.execute(
                        "DELETE FROM kv WHERE ts IS NOT NULL AND ts < ?1 AND k LIKE ?2
                         AND NOT (k GLOB 'turn.intents.*' AND EXISTS(
                            SELECT 1 FROM turn_queue q WHERE q.id=substr(k,14)
                            AND q.state IN ('pending','leased','merged')))",
                        params![c, format!("{prefix}%")],
                    )?;
                }
                for prefix in RETIRED_KEYS {
                    keys += tx.execute("DELETE FROM kv WHERE k LIKE ?1", [format!("{prefix}%")])?;
                }
                // #78 : le contenu de ce qui est tranché. Un effet `unknown` attend une
                // décision : il garde tout. La ligne d'un effet reste pour l'idempotence.
                effects = tx.execute(
                    "UPDATE effects SET request = '{}', result = NULL, error = NULL
                     WHERE state IN ('completed','failed','ignored') AND updated_at < ?1
                       AND (request <> '{}' OR result IS NOT NULL OR error IS NOT NULL)",
                    [c],
                )?;
                outbox = tx.execute(
                    "DELETE FROM tg_outbox
                     WHERE state IN ('sent','failed') AND created_at < ?1",
                    [c],
                )?;
                approvals = tx.execute(
                    "UPDATE approval_requests SET payload = '{}', reason = NULL
                     WHERE state <> 'pending' AND payload <> '{}'
                       AND COALESCE(decided_at, expires_at) < ?1",
                    [c],
                )?;
                tasks = tx.execute(
                    "DELETE FROM mcp_tasks
                     WHERE state IN ('completed','failed','cancelled') AND updated_at < ?1",
                    [c],
                )?;
                // Un résultat en attente de livraison reste utile, même si sa
                // session a dormi au-delà de la fenêtre de rétention.
                jobs = tx.execute(
                    "DELETE FROM tool_jobs WHERE state IN ('completed','failed','cancelled')
                     AND delivered_at IS NOT NULL AND updated_at < ?1",
                    [c],
                )?;
                // #205 : un instantané de prompt suit la ligne d'`usage` qui le cite ; il
                // ne part qu'une fois que plus personne ne le désigne.
                prompts = HistoryStore::retire_prompts_in(tx, c)?;
                steps = tx.execute(
                    "UPDATE workflow_step_log SET output = NULL, error = NULL
                     WHERE (output IS NOT NULL OR error IS NOT NULL) AND run_id IN (
                        SELECT id FROM workflow_runs
                        WHERE state IN ('done','failed','cancelled') AND finished_at < ?1)",
                    [c],
                )?;
                runs = tx.execute(
                    "UPDATE workflow_runs SET step_outputs = '{}'
                     WHERE state IN ('done','failed','cancelled') AND finished_at < ?1
                       AND step_outputs <> '{}'",
                    [c],
                )?;
            }
            let mut history_rows = 0;
            if let Some(c) = &history {
                history_rows = tx.execute("DELETE FROM mem_history WHERE ts < ?1", [c])?;
            }
            let mut samples = 0;
            if let Some(c) = &samples_cutoff {
                samples = tx.execute("DELETE FROM approval_samples WHERE created_at < ?1", [c])?;
            }
            Ok(json!({
                "turns": turns,
                "llm_requests": requests,
                "tg_updates": updates,
                "kv": keys,
                "mem_history": history_rows,
                "effects": effects,
                "tg_outbox": outbox,
                "approvals": approvals,
                "mcp_tasks": tasks,
                "tool_jobs": jobs,
                "prompt_snapshots": prompts,
                "workflow_steps": steps,
                "workflow_runs": runs,
                "conv_attempts": attempts,
                "approval_samples": samples,
            }))
        })
        .await?;

    let mut report = report;
    if days > 0 {
        let root = penelope_app::media::mcp_root(&s.platform.dirs.data());
        let before = std::time::UNIX_EPOCH
            + std::time::Duration::from_millis((now - days as i64 * 86_400_000).max(0) as u64);
        report["mcp_media"] = json!(remove_older(&root, before)?);
        // Vocaux envoyés (#316) : rangés par session comme les médias MCP.
        let root = penelope_app::media::voice_out_root(&s.platform.dirs.data());
        report["voice_out"] = json!(remove_older(&root, before)?);
    }
    let total: i64 = report
        .as_object()
        .map(|o| o.values().filter_map(|v| v.as_i64()).sum())
        .unwrap_or(0);
    if total > 0 {
        tracing::info!(detail = %report, "rétention appliquée");
        s.events
            .append(EventDraft::new(
                "store.retention",
                json!({"days": days, "memory_history_days": history_days, "rows": report}),
            ))
            .await?;
    }
    Ok(report)
}

/// Efface les fichiers de `root` (un niveau de dossiers sous lui) modifiés avant
/// `before`, puis les dossiers vidés. Renvoie le nombre de fichiers effacés.
fn remove_older(root: &std::path::Path, before: std::time::SystemTime) -> std::io::Result<usize> {
    use std::{fs, io::ErrorKind};
    let mut removed = 0;
    let dirs = match fs::symlink_metadata(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
        Ok(m) if m.is_dir() => fs::read_dir(root)?,
        _ => return Err(ErrorKind::InvalidInput.into()),
    };
    for entry in dirs {
        let dir = entry?;
        if !dir.file_type()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(dir.path())? {
            let file = file?;
            if file.file_type()?.is_file() && file.metadata()?.modified()? < before {
                let relative = std::path::PathBuf::from(dir.file_name()).join(file.file_name());
                match penelope_platform::dirs::unlink_beneath(root, &relative) {
                    Ok(()) => removed += 1,
                    Err(e) if e.kind() == ErrorKind::NotFound => (),
                    Err(e) => return Err(e),
                }
            }
        }
        if let Err(e) = fs::remove_dir(dir.path())
            && !matches!(e.kind(), ErrorKind::DirectoryNotEmpty | ErrorKind::NotFound)
        {
            return Err(e);
        }
    }
    Ok(removed)
}

// La v1 pouvait être renseignée malgré des lots en échec, même avec un total positif.
pub(crate) const REDACTION_DONE: &str = "outbox.reredacted.v2";
const RETRY_MS: i64 = 300_000;

async fn recent_attempt(s: &Services, key: &str, interval: i64) -> anyhow::Result<bool> {
    Ok(s.kv_get(key)
        .await?
        .and_then(|t| t.parse::<i64>().ok())
        .is_some_and(|t| (0..interval).contains(&s.clock.now_ms().saturating_sub(t))))
}

/// Repasse le rédacteur sur les messages déjà en file (issue #148).
///
/// Le 20/09, cinq lignes de `tg_outbox` ont gardé un `Grant` Codex en hexadécimal :
/// `redact` ne reconnaissait pas cette forme, et la rétention les aurait laissées quatre-
/// vingt-dix jours. Les règles ont changé ; les lignes déjà écrites, non. Une passe, une
/// fois, les réécrit avec les règles du jour.
pub async fn reredact_outbox(s: &Services) -> anyhow::Result<usize> {
    const ATTEMPT: &str = "outbox.reredact.attempt";
    if s.kv_get(REDACTION_DONE).await?.is_some() || recent_attempt(s, ATTEMPT, RETRY_MS).await? {
        return Ok(0);
    }
    s.kv_set(ATTEMPT, &s.clock.now_ms().to_string()).await?;
    // La rédaction se fait **hors** transaction, et hors du thread écrivain (issue
    // #153) : elle traversait toute la file dans une seule écriture, et le premier texte
    // qui la faisait boucler emportait le processus au démarrage. Ici, une lecture, un
    // calcul dans la tâche courante, puis des écritures par paquets.
    let rows: Vec<(String, String)> = s
        .store
        .read(|c| {
            let mut st = c.prepare("SELECT id, payload FROM tg_outbox ORDER BY id")?;
            let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(r.collect::<Result<Vec<_>, _>>()?)
        })
        .await?;
    let changed: Vec<_> = rows
        .into_iter()
        .filter_map(|(id, payload)| {
            let red = penelope_observe::redact(&payload);
            (red != payload).then_some((id, red, payload))
        })
        .collect();
    let mut fixed = 0usize;
    let mut failed = 0;
    // Par paquets : une transaction par centaine de lignes, pour qu'un redémarrage au
    // milieu ne perde que le paquet en cours. La passe est idempotente — rédiger une
    // ligne déjà rédigée ne la change plus.
    for lot in changed.chunks(100) {
        let lot = lot.to_vec();
        let n = lot.len();
        match s
            .store
            .write(move |tx| {
                for (id, red, old) in &lot {
                    if tx.execute(
                        "UPDATE tg_outbox SET payload = ?2 WHERE id = ?1 AND payload = ?3",
                        params![id, red, old],
                    )? != 1
                    {
                        return Err(penelope_store::StoreError::other("file modifiée"));
                    }
                }
                Ok(())
            })
            .await
        {
            Ok(()) => fixed += n,
            // Un paquet qui échoue est dit, il n'arrête pas la passe : le drapeau n'est
            // posé qu'à la fin, la prochaine reprendra ce qui reste.
            Err(_) => failed += 1,
        }
    }
    anyhow::ensure!(
        failed == 0,
        "masquage incomplet, {failed} lot(s) à reprendre, {fixed} ligne(s) traitée(s)"
    );
    s.kv_set(REDACTION_DONE, &fixed.to_string()).await?;
    if fixed > 0 {
        tracing::warn!(
            lignes = fixed,
            "messages déjà en file réécrits par le rédacteur : les considérer comme exposés"
        );
    }
    Ok(fixed)
}

pub async fn retention_tick(s: &Services) -> anyhow::Result<()> {
    // Un conflit de projection ne doit pas empêcher la rétention des autres
    // fichiers. Conserver son erreur jusqu'au point de validation de la passe.
    let personal = s.personal().purge().await;
    // Même avec une rétention quotidienne déjà passée, reprendre une purge interrompue.
    if !recent_attempt(s, "purge.retry", RETRY_MS).await? {
        let pending = s
            .store
            .read(|c| {
                Ok(
                    c.query_row("SELECT EXISTS(SELECT 1 FROM purge_files)", [], |r| {
                        r.get::<_, bool>(0)
                    })?,
                )
            })
            .await?;
        if pending {
            s.kv_set("purge.retry", &s.clock.now_ms().to_string())
                .await?;
            let left = files::drain(s, None).await?.pending;
            if left > 0 {
                tracing::warn!(restants = left, "purge incomplète");
            }
        }
    }
    if recent_attempt(s, "retention.attempt", RETRY_MS).await?
        || (s.kv_get("retention.partial").await?.is_none()
            && recent_attempt(s, "retention.last", 86_400_000).await?)
    {
        personal?;
        return Ok(());
    }
    let now = s.clock.now_ms().to_string();
    s.store
        .write(move |tx| {
            penelope_store::kv_set(tx, "retention.attempt", &now)?;
            penelope_store::kv_set(tx, "retention.partial", "1")
        })
        .await?;
    let logs = s.platform.dirs.logs();
    tokio::task::spawn_blocking(move || {
        penelope_observe::bound_stream_logs(&logs, penelope_observe::STREAM_LOG_MAX_BYTES)
    })
    .await??;
    retention(s).await?;
    personal?;
    let end = s.clock.now_ms().to_string();
    s.store
        .write(move |tx| {
            tx.execute("DELETE FROM kv WHERE k='retention.partial'", [])?;
            penelope_store::kv_set(tx, "retention.last", &end)
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
