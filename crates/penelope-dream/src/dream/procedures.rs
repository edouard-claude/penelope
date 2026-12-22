//! Détecte des habitudes de lecture, sans retenir de paramètres ou de contenu.
//! Les candidats passent par la porte de proposition, sans exécution automatique.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) async fn harvest(s: &Services) -> anyhow::Result<()> {
    let patterns = s
        .store
        .read(|db| {
            let mut st = db.prepare(
                "SELECT e.session_id,e.kind,
          CASE WHEN e.kind='tool.result' AND json_extract(e.payload,'$.ok')=1
               THEN json_extract(e.payload,'$.tool')
               WHEN e.kind='turn.finished' THEN json_extract(e.payload,'$.reason') END
          FROM (SELECT id,session_id,kind,payload FROM events ORDER BY id DESC LIMIT 2000) e
          JOIN sessions x ON e.session_id=x.id
          WHERE x.kind='chat' AND e.kind IN ('turn.started','tool.result','turn.finished')
          ORDER BY e.id",
            )?;
            let mut rows = st.query([])?;
            let mut open = BTreeMap::<String, Vec<String>>::new();
            let mut patterns = BTreeMap::<Vec<String>, BTreeSet<String>>::new();
            while let Some(row) = rows.next()? {
                let session: String = row.get(0)?;
                let kind: String = row.get(1)?;
                let label = row.get::<_, Option<String>>(2)?.unwrap_or_default();
                match kind.as_str() {
                    "turn.started" => {
                        open.insert(session, Vec::new());
                    }
                    "tool.result" => {
                        if let Some(seq) = open.get_mut(&session) {
                            if seq.len() < 6
                                && matches!(
                                    label.as_str(),
                                    "fs_read"
                                        | "fs_list"
                                        | "fs_search"
                                        | "web_search"
                                        | "http_fetch"
                                        | "memory_search"
                                        | "workflow_status"
                                )
                            {
                                seq.push(label);
                            } else {
                                open.remove(&session);
                            }
                        }
                    }
                    "turn.finished" => {
                        if let Some(seq) = open.remove(&session)
                            && label == "answered"
                            && seq.windows(2).any(|p| p[0] != p[1])
                        {
                            patterns.entry(seq).or_default().insert(session);
                        }
                    }
                    _ => {}
                }
            }
            Ok(patterns)
        })
        .await?;
    let now = s.clock.now_rfc3339();
    let mut count = 0;
    for (seq, sessions) in patterns {
        if sessions.len() < 2 {
            continue;
        }
        let key = format!("procedure:{}", seq.join("/"));
        if !s.candidates.texts_from(&key).await?.is_empty() {
            continue;
        }
        let text = format!("Créer une procédure pour {} ?", seq.join(" → "));
        let candidates = sessions
            .iter()
            .take(2)
            .map(|id| {
                let mut c = Candidate::new(
                    penelope_memory::CandidateType::ProcedureCandidate,
                    &text,
                    Origin::Agent,
                    "chat",
                    &now,
                )
                .in_session(id)
                .with_subject(&key);
                c.source_ref = Some(key.clone());
                c
            })
            .collect();
        s.candidates.record(candidates, 2).await?;
        count += 1;
        if count == 3 {
            break;
        }
    }
    Ok(())
}
