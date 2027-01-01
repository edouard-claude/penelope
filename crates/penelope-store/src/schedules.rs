//! Accès transactionnel à la table schedules. Le format des trois colonnes
//! JSON et le choix des échéances appartiennent aux appelants.
use rusqlite::{Connection, OptionalExtension, Transaction, params};

pub const SELECT: &str = "SELECT id, kind, spec, target, dedup, state, last_run, next_run, runs,
     last_error, failures_in_a_row, alerted_reason FROM schedules";

pub struct ScheduleRow {
    pub id: String,
    pub kind: String,
    pub spec: String,
    pub target: String,
    pub dedup: String,
    pub state: String,
    pub last_run: Option<String>,
    pub next_run: Option<String>,
}

impl ScheduleRow {
    pub fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            kind: r.get("kind")?,
            spec: r.get("spec")?,
            target: r.get("target")?,
            dedup: r.get("dedup")?,
            state: r.get("state")?,
            last_run: r.get("last_run")?,
            next_run: r.get("next_run")?,
        })
    }

    pub fn insert(&self, tx: &Transaction<'_>, now: &str) -> crate::Result<()> {
        tx.execute(
            "INSERT INTO schedules(id, kind, spec, target, dedup, state, next_run, created_at, updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?8)",
            params![self.id, self.kind, self.spec, self.target, self.dedup, self.state, self.next_run, now],
        )?;
        Ok(())
    }
}

pub fn get<T>(
    conn: &Connection,
    id: &str,
    decode: impl FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> crate::Result<Option<T>> {
    Ok(conn
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id], decode)
        .optional()?)
}

pub fn mark_run(
    tx: &Transaction<'_>,
    id: &str,
    last: &str,
    next: Option<&str>,
    error: Option<&str>,
    now: &str,
) -> crate::Result<()> {
    tx.execute(
        &format!(
            "UPDATE schedules SET last_run=?2, next_run=?3, runs=runs+1,
            last_error=?4, updated_at=?5, {} WHERE id=?1",
            streak("?4")
        ),
        params![id, last, next, error, now],
    )?;
    Ok(())
}

/// Tenue de la série dans un `UPDATE` dont le paramètre `error` porte l'erreur (NULL : un
/// succès) : un échec l'allonge, un succès la remet à zéro et oublie la dernière alerte
/// (#229).
pub fn streak(error: &str) -> String {
    format!(
        "failures_in_a_row = CASE WHEN {error} IS NULL THEN 0 ELSE failures_in_a_row + 1 END,
         alerted_reason = CASE WHEN {error} IS NULL THEN NULL ELSE alerted_reason END"
    )
}
