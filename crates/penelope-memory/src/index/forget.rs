//! Un oubli explicite survit à la reconstruction de l'index dérivé.
use super::*;

fn suppress(
    tx: &penelope_store::rusqlite::Transaction<'_>,
    uid: &str,
    now: &str,
) -> penelope_store::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO kv(k,v,ts) VALUES('memory.forgotten.' || ?1,'1',?2)",
        params![uid, now],
    )?;
    tx.execute(
        "UPDATE mem_entries SET statut='retiree', retired_at=?2 WHERE uid=?1",
        params![uid, now],
    )?;
    tx.execute("DELETE FROM mem_fts WHERE uid=?1", [uid])?;
    Ok(())
}

impl MemoryIndex {
    pub async fn forget_uid(&self, uid: &str) -> penelope_store::Result<()> {
        let (uid, now) = (uid.to_owned(), self.clock.now_rfc3339());
        self.store
            .write(move |tx| {
                suppress(tx, &uid, &now)?;
                tx.execute("DELETE FROM kv WHERE k GLOB 't2.snapshot.*'", [])?;
                Ok(())
            })
            .await
    }
    /// Retire toutes les entrées dérivées d'une session (`/forget`, §6.5).
    pub async fn forget_session(&self, session_id: &str) -> penelope_store::Result<Vec<String>> {
        let sid = session_id.to_string();
        let now = self.clock.now_rfc3339();
        self.store
            .write(move |tx| {
                let uids: Vec<String> = {
                    let mut st =
                        tx.prepare("SELECT uid FROM mem_provenance WHERE session_id = ?1
                        UNION SELECT e.uid FROM mem_evidence e JOIN mem_candidates c ON c.id=e.candidate_id WHERE c.session_id=?1")?;
                    let rows = st.query_map([&sid], |r| r.get::<_, String>(0))?;
                    let mut v = Vec::new();
                    for r in rows {
                        v.push(r?);
                    }
                    v
                };
                for uid in &uids {
                    suppress(tx, uid, &now)?;
                }
                tx.execute("DELETE FROM kv WHERE k GLOB 't2.snapshot.*'", [])?;
                tx.execute(
                    "UPDATE mem_candidates SET state='rejected',
                     reject_reason='session oubliée' WHERE session_id = ?1",
                    [&sid],
                )?;
                Ok(uids)
            })
            .await
    }
}
