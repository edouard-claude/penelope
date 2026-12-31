//! Le solde disponible inclut les appels en vol. Le relevé comptable
//! continue à ne compter que les consommations réellement enregistrées.
use super::UsageRecord;
use crate::config::Budget;
use penelope_store::{
    Result, StoreError, kv_get,
    rusqlite::{Connection, OptionalExtension, Transaction, params},
};

pub(super) fn limits(
    c: &Connection,
    cfg: &Budget,
    day: &str,
    sid: Option<&str>,
    run: Option<&str>,
) -> Result<(f64, f64, f64)> {
    let override_for = |key: &str, default: f64| -> Result<f64> {
        Ok(kv_get(c, key)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(default))
    };
    let daily = override_for(&format!("budget.daily.{day}"), cfg.daily_usd)?;
    let session = c
        .query_row("SELECT budget_usd FROM sessions WHERE id=?", [sid], |r| {
            r.get::<_, Option<f64>>(0)
        })
        .optional()?
        .flatten()
        .filter(|v| *v > 0.0)
        .unwrap_or(cfg.session_usd);
    let run = match run {
        Some(id) => override_for(&format!("budget.run.{id}"), cfg.run_usd)?,
        None => cfg.run_usd,
    };
    Ok((daily, session, run))
}

pub struct Reservation<'a> {
    pub request_id: &'a str,
    pub session: &'a str,
    pub run: Option<&'a str>,
    pub day: &'a str,
    pub estimate: Option<f64>,
    pub mission_limit: Option<f64>,
    pub main_turn: bool,
}

impl Reservation<'_> {
    /// À appeler exclusivement dans la transaction de départ de la requête.
    pub fn reserve(&self, tx: &Transaction, cfg: &Budget) -> Result<bool> {
        let (daily, session, run) = limits(tx, cfg, self.day, Some(self.session), self.run)?;
        let mut free = f64::INFINITY;
        let mut constrain = |column: &str, key: &str, limit: f64| -> Result<()> {
            if !limit.is_finite() || limit < 0.0 {
                return Err(StoreError::other("plafond invalide"));
            }
            if limit == 0.0 {
                return Ok(());
            }
            let sql = format!(
                "SELECT coalesce(sum(cost),0),count(*) FILTER(WHERE typeof(cost) NOT IN ('real','integer') OR cost<0)
                FROM (SELECT cost_usd AS cost FROM usage WHERE {column}=?1
                UNION ALL SELECT held_usd FROM call_reservations WHERE {column}=?1)"
            );
            let (total, invalid): (f64, i64) =
                tx.query_row(&sql, [key], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if invalid != 0 || !total.is_finite() {
                return Err(StoreError::other("dépense incohérente"));
            }
            free = free.min(limit - total);
            Ok(())
        };
        // Les devis ponctuels antérieurs à la table des réservations restent
        // imputables, même si la réponse est perdue.
        let prefix = format!("inference.reserve.{}.", self.session);
        let (pending,thread):(f64,f64)=tx.query_row(
            "SELECT coalesce(sum(CAST(v AS REAL)),0),coalesce(sum(CASE WHEN instr(k,?1)=1 THEN CAST(v AS REAL) ELSE 0 END),0) FROM kv WHERE k GLOB 'inference.reserve.*'",
            [prefix],|r|Ok((r.get(0)?,r.get(1)?)))?;
        if (daily > 0. && pending >= daily) || (session > 0. && thread >= session) {
            return Ok(false);
        }
        constrain(
            "day",
            self.day,
            if daily > 0. { daily - pending } else { daily },
        )?;
        if let Some(id) = self.run {
            constrain("run_id", id, run)?
        }
        let ceiling = match self.mission_limit {
            Some(m) if self.main_turn || session == 0.0 => m,
            Some(m) => m.min(session),
            None => session,
        };
        if ceiling > 0. && thread >= ceiling {
            return Ok(false);
        }
        constrain(
            "session_id",
            self.session,
            if ceiling > 0. {
                ceiling - thread
            } else {
                ceiling
            },
        )?;
        // Si le catalogue ne connaît pas le tarif, immobiliser le solde
        // disponible. Sans aucun plafond il n'y a pas de solde à protéger.
        let amount = self
            .estimate
            .unwrap_or(if free.is_finite() { free } else { 0.0 });
        if !amount.is_finite() || amount < 0.0 || free <= 0.0 || amount > free {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO call_reservations(request_id,session_id,run_id,day,held_usd) VALUES(?,?,?,?,?)",
            params![self.request_id,self.session,self.run,self.day,amount],
        )?;
        Ok(true)
    }
}

/// Une facture tardive corrige la ligne estimée, sans ajouter un appel.
/// Une tentative déjà rapprochée ou d'un autre parent est rejetée.
pub(super) fn reconcile(tx: &Transaction, id: &str, u: &UsageRecord) -> Result<bool> {
    if !u.cost_usd.is_finite() || u.cost_usd < 0.0 {
        return Err(StoreError::other("coût invalide"));
    }
    let usage: Option<i64> = tx.query_row(
        "SELECT usage_id FROM call_reservations WHERE request_id=? AND session_id=? AND run_id IS ?",
        params![id,u.session_id,u.run_id],
        |r|r.get(0),
    )?;
    let Some(row) = usage else { return Ok(false) };
    if u.estimated {
        return Err(StoreError::other("estimation déjà enregistrée"));
    }
    let old: f64 = tx.query_row(
        "SELECT cost_usd FROM usage WHERE id=? AND estimated=1",
        [row],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE usage SET cost_usd=?, estimated=0 WHERE id=?",
        params![u.cost_usd, row],
    )?;
    tx.execute(
        "UPDATE sessions SET spent_usd=spent_usd+? WHERE id=?",
        params![u.cost_usd - old, u.session_id],
    )?;
    tx.execute("DELETE FROM call_reservations WHERE request_id=?", [id])?;
    Ok(true)
}

pub(super) fn settle(tx: &Transaction, id: &str, u: &UsageRecord, row: i64) -> Result<()> {
    if u.estimated {
        // Le coût estimé figure déjà dans usage. Garder seulement le
        // complément afin que le total reste au moins égal à la réserve.
        tx.execute(
            "UPDATE call_reservations SET held_usd=max(0,held_usd-?),usage_id=? WHERE request_id=?",
            params![u.cost_usd, row, id],
        )?;
    } else {
        tx.execute("DELETE FROM call_reservations WHERE request_id=?", [id])?;
    }
    Ok(())
}
