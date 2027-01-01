use super::*;
use std::{fs, io::Write, path::PathBuf, time::Instant};

#[derive(Default, Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct Report {
    pub started: i64,
    pub elapsed_ms: u64,
    pub examined: usize,
    pub candidates: usize,
    pub observed: usize,
    pub rejected: usize,
    pub disputes: usize,
    pub remaining: usize,
    pub purged: usize,
    pub promoted: usize,
    pub corrections: usize,
    pub inference_calls: usize,
    pub errors: usize,
}

impl Report {
    pub fn summary(&self) -> String {
        format!(
            "{} examinées, {} observations simples, {} candidats, {} promotions, {} rejets, {} contradictions, {} suppressions, {} restantes. {} ms.",
            self.examined,
            self.observed,
            self.candidates,
            self.promoted,
            self.rejected,
            self.disputes,
            self.purged,
            self.remaining,
            self.elapsed_ms
        )
    }
}

fn mark(tx: &Transaction<'_>, id: i64) -> Result<()> {
    tx.execute("WITH RECURSIVE related(id) AS (SELECT ? UNION SELECT child FROM observation_links l JOIN related r ON l.parent=r.id WHERE l.kind IN ('evidence','lineage'))
    UPDATE observations SET pending=1,vector=NULL WHERE id IN related", [id])?;
    Ok(())
}
pub(super) fn mark_scope(tx: &Transaction<'_>, key: &str) -> Result<()> {
    tx.execute(
        "UPDATE observations SET pending=1,vector=NULL WHERE scope=?1 OR instr(scope,?1||'/')=1",
        [key],
    )?;
    Ok(())
}

impl Personal {
    pub async fn forget(&self, scope: &Scope, id: Option<i64>) -> Result<()> {
        let scope = scope.clone();
        self.events
            .commit_with_events(move |tx| {
                scope.validate(tx)?;
                if let Some(id) = id {
                    ensure(
                        tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM observations WHERE id=? AND scope=?)",
                            params![id, scope.key],
                            |r| r.get(0),
                        )?,
                        "trace absente",
                    )?;
                    mark(tx, id)?;
                } else {
                    ensure(
                        scope.key.starts_with("p:"),
                        "oubli collectif réservé au projet actif",
                    )?;
                    mark_scope(tx, &scope.key)?;
                }
                bump(tx)?;
                Ok((
                    (),
                    vec![event("forget_requested", &scope, id.unwrap_or_default())],
                ))
            })
            .await
            .map_err(|e| StoreError::other(e.to_string()))
    }
    pub async fn invalidate(&self, scope: &Scope, id: i64) -> Result<()> {
        let scope = scope.clone();
        self.events
            .commit_with_events(move |tx| {
                scope.validate(tx)?;
                ensure(
                    tx.execute("UPDATE observations SET state='invalid',vector=NULL,revision=revision+1 WHERE id=? AND scope=? AND pending=0", params![id, scope.key])? == 1,
                    "trace absente",
                )?;
                bump(tx)?;
                Ok(((), vec![event("invalidated", &scope, id)]))
            })
            .await
            .map_err(|e| StoreError::other(e.to_string()))
    }
    fn directory(&self) -> PathBuf {
        self.store.path().with_extension("personal")
    }
    fn file(&self, id: i64) -> PathBuf {
        self.directory().join(format!("{id}.md"))
    }

    /// Les projections n'entrent ni dans la collecte Markdown ni dans Git.
    /// Une publication interrompue retrouve son empreinte et sa destination.
    pub async fn publish(&self, scope: &Scope, id: i64) -> Result<PathBuf> {
        let result = self
            .recall(
                scope,
                Query {
                    id: Some(id),
                    ..Default::default()
                },
            )
            .await?;
        let t = result
            .rows
            .first()
            .ok_or_else(|| StoreError::other("trace absente"))?;
        ensure(
            t.origin == "owner" && t.state == "confirmed" && t.links.is_empty(),
            "seule une déclaration autonome est publiable",
        )?;
        let body = format!(
            "# {} · {}\n\n{}\n\nSource locale #{} · {}\n",
            t.category, t.entity, t.excerpt, id, t.saved_ms
        );
        let digest = hash(&body);
        let s = scope.clone();
        let revision = t.revision;
        let expected = digest.clone();
        self.store
            .write(move |tx| {
                s.validate(tx)?;
                ensure(
                    tx.query_row("SELECT EXISTS(SELECT 1 FROM observations WHERE id=? AND scope=? AND revision=? AND pending=0)", params![id, s.key, revision], |r| r.get(0))?,
                    "trace périmée",
                )?;
                tx.execute("INSERT OR IGNORE INTO personal_exports(id,digest) VALUES(?,?)", params![id, expected])?;
                Ok(())
            })
            .await?;
        let dir = self.directory();
        fs::create_dir_all(&dir)?;
        ensure(!dir.symlink_metadata()?.is_symlink(), "répertoire redirigé")?;
        let path = self.file(id);
        let temp = dir.join(format!("{id}.tmp"));
        // Ne reprendre qu'un temporaire intégral du même export.
        if temp.try_exists()? {
            ensure(
                temp.symlink_metadata()?.is_file() && hash(&fs::read_to_string(&temp)?) == digest,
                "export interrompu, temporaire incomplet",
            )?;
            if !path.try_exists()? {
                fs::hard_link(&temp, &path)?;
            }
            fs::remove_file(&temp)?;
        }
        if !path.try_exists()? {
            let mut f = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp)?;
            f.write_all(body.as_bytes())?;
            f.sync_all()?;
            let installed = fs::hard_link(&temp, &path);
            fs::remove_file(temp)?;
            installed?;
        }
        ensure(
            path.symlink_metadata()?.is_file() && hash(&fs::read_to_string(&path)?) == digest,
            "conflit Markdown, modification manuelle",
        )?;
        let published = digest.clone();
        let ok = self
            .store
            .write(move |tx| Ok(tx.execute("UPDATE personal_exports SET ready=1 WHERE id=? AND digest=? AND EXISTS(SELECT 1 FROM observations WHERE id=? AND revision=? AND pending=0)", params![id, published, id, revision])? == 1))
            .await?;
        if !ok {
            if path.try_exists()? && hash(&fs::read_to_string(&path)?) == digest {
                fs::remove_file(&path)?;
            }
            return Err(StoreError::other("publication annulée"));
        }
        Ok(path)
    }
    pub async fn purge(&self) -> Result<usize> {
        let now = self.clock.now_ms();
        let mut total = 0;
        loop {
            let batch = self
                .store
                .write(move |tx| {
                    let due = tx
                        .prepare("SELECT id FROM observations WHERE expires<=? AND pending=0 LIMIT 64")?
                        .query_map([now], |r| r.get(0))?
                        .collect::<std::result::Result<Vec<i64>, _>>()?;
                    if !due.is_empty() {
                        bump(tx)?;
                    }
                    for id in due {
                        mark(tx, id)?;
                    }
                    let mut st = tx.prepare("SELECT o.id,e.digest FROM observations o LEFT JOIN personal_exports e ON e.id=o.id WHERE o.pending=1 LIMIT 64")?;
                    Ok(st
                        .query_map([], |r| {
                            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
                        })?
                        .collect::<std::result::Result<Vec<_>, _>>()?)
                })
                .await?;
            if batch.is_empty() {
                break;
            }
            for (id, digest) in &batch {
                if let Some(digest) = digest {
                    let path = self.file(*id);
                    if self.directory().try_exists()? {
                        ensure(
                            !self.directory().symlink_metadata()?.is_symlink(),
                            "répertoire redirigé",
                        )?;
                        if path.try_exists()? {
                            ensure(
                                path.symlink_metadata()?.is_file()
                                    && hash(&fs::read_to_string(&path)?) == *digest,
                                "conflit Markdown, purge suspendue",
                            )?;
                            fs::remove_file(path)?;
                        }
                        let temp = self.directory().join(format!("{id}.tmp"));
                        if temp.try_exists()? {
                            fs::remove_file(temp)?;
                        }
                    }
                }
            }
            let n = self
                .store
                .write_durable(move |tx| {
                    let mut n = 0;
                    for (id, _) in batch {
                        tx.execute("INSERT OR IGNORE INTO personal_tombstones SELECT fingerprint FROM observations WHERE id=? AND pending=1", [id])?;
                        n +=
                            tx.execute("DELETE FROM observations WHERE id=? AND pending=1", [id])?;
                    }
                    Ok(n)
                })
                .await?;
            total += n;
            tokio::task::yield_now().await;
        }
        if total > 0 {
            self.store
                .write_durable(move |tx| {
                    if !tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM observations WHERE pending=1 OR expires<=?)",
                        [now],
                        |r| r.get::<_, bool>(0),
                    )? {
                        kv_set(tx, "personal.last_purge", &now.to_string())?;
                    }
                    Ok(())
                })
                .await?;
        }
        Ok(total)
    }
    pub async fn rebuild(&self) -> Result<()> {
        self.store
            .write(|tx| {
                tx.execute_batch("CREATE VIRTUAL TABLE IF NOT EXISTS obs_fts USING fts5(excerpt,entity,tokenize='unicode61 remove_diacritics 2'); DELETE FROM obs_fts; INSERT INTO obs_fts(rowid,excerpt,entity) SELECT id,excerpt,entity FROM observations WHERE pending=0;")?;
                Ok(())
            })
            .await
    }
    pub async fn last(&self) -> Result<Option<Report>> {
        self.store
            .read(|c| {
                let raw = c
                    .query_row(
                        "SELECT report FROM personal_runs ORDER BY id DESC LIMIT 1",
                        [],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?;
                Ok(raw.map(|s| serde_json::from_str(&s)).transpose()?)
            })
            .await
    }
    pub async fn due(&self) -> Result<bool> {
        let now = self.clock.now_ms();
        self.store.read(move |c|Ok(c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM observations WHERE pending=1)
          OR EXISTS(SELECT 1 FROM observations WHERE expires<=?2)
          OR EXISTS(SELECT 1 FROM readable_observations o WHERE o.state='fresh' AND o.retired_ms IS NULL AND (o.valid_from IS NULL OR o.valid_from<=?2) AND {LIVE})"),params![0,now],|r|r.get(0))?)).await
    }

    /// Le petit index partiel des traces fraîches sert de file durable.
    pub async fn consolidate(&self, limit: usize, budget_ms: u64, propose: bool) -> Result<Report> {
        let start = Instant::now();
        let mut report = Report {
            started: self.clock.now_ms(),
            purged: self.purge().await?,
            ..Default::default()
        };
        while report.examined < limit && start.elapsed().as_millis() < u128::from(budget_ms) {
            let count = (limit - report.examined).min(32);
            let now = report.started;
            let (n, candidates, disputes,rejected) = self
                .store
                .write(move |tx| {
                    let mut st = tx.prepare(&format!("SELECT o.id,o.category,o.origin,o.scope,o.source,o.account,o.version,o.excerpt,
                    o.valid_to<=?2 OR o.shielded=1 FROM readable_observations o WHERE o.state='fresh' AND o.retired_ms IS NULL AND (o.valid_from IS NULL OR o.valid_from<=?2) AND {LIVE} ORDER BY o.id LIMIT ?1"))?;
                    let rows = st.query_map(params![count as i64, now], |r| {
                        Ok(crate::consolidation::ScopedCandidate{
                            id:r.get(0)?,category:r.get(1)?,origin:r.get(2)?,scope:r.get(3)?,
                            source:r.get(4)?,account:r.get(5)?,version:r.get(6)?,excerpt:r.get(7)?,restricted:r.get::<_,Option<bool>>(8)?.unwrap_or(false)
                        })
                    })?;
                    let (mut n, mut candidates, mut disputes,mut rejected) = (0, 0, 0,0);
                    for row in rows.collect::<std::result::Result<Vec<_>, _>>()? {
                        let id=row.id;
                        let (outgoing,incoming)=disputes_for(tx,id,now)?;
                        disputes+=outgoing;
                        let conflict=outgoing>0 || incoming;
                        let state=match row.gate(propose && !conflict){
                            crate::Gate::Propose(_)=>{candidates+=1;"candidate"},
                            crate::Gate::Reject(_)=>{rejected+=1;"rejected"},
                            _=>"observed"
                        };
                        n += tx.execute(
                            "UPDATE observations SET state=?,revision=revision+1 WHERE id=? AND state='fresh' AND pending=0",
                            params![state,id],
                        )?;

                    }
                    if n > 0 {
                        bump(tx)?;
                    }
                    Ok((n,candidates,disputes,rejected))
                })
                .await?;
            report.examined += n;
            report.candidates += candidates;
            report.disputes += disputes;
            report.rejected += rejected;
            if n < count {
                break;
            }
            tokio::task::yield_now().await;
        }
        report.elapsed_ms = start.elapsed().as_millis() as u64;
        report.observed = report.examined - report.candidates - report.rejected;
        self.store
            .write(move |tx| {
                report.remaining = tx.query_row(
                    &format!("SELECT count(*) FROM readable_observations o WHERE o.state='fresh' AND o.retired_ms IS NULL AND (o.valid_from IS NULL OR o.valid_from<=?2) AND {LIVE}"),
                    params![0,report.started],
                    |r| r.get::<_, i64>(0),
                )? as usize;
                if report.examined + report.purged > 0 {
                    tx.execute(
                        "INSERT INTO personal_runs(report) VALUES(?)",
                        [serde_json::to_string(&report)?],
                    )?;
                }
                Ok(report)
            })
            .await
    }
}

/// Le lien est compté une fois chez son auteur. Les deux extrémités
/// affectent l'admissibilité, dans les mêmes limites que le rappel.
fn disputes_for(tx: &Transaction<'_>, id: i64, now: i64) -> Result<(usize, bool)> {
    let active = format!(
        "o.retired_ms IS NULL AND (o.valid_from IS NULL OR o.valid_from<=?2)
        AND (o.valid_to IS NULL OR o.valid_to>?2) AND {LIVE}"
    );
    let sql = format!(
        "SELECT
        (SELECT count(*) FROM observation_links l JOIN readable_observations o ON o.id=l.parent
          WHERE l.child=?1 AND l.kind='contradicts' AND {active}),
        EXISTS(SELECT 1 FROM observation_links l JOIN readable_observations o ON o.id=l.child
          WHERE l.parent=?1 AND l.kind='contradicts' AND {active})"
    );
    Ok(tx.prepare_cached(&sql)?.query_row(params![id, now], |r| {
        Ok((r.get::<_, i64>(0)? as usize, r.get(1)?))
    })?)
}
