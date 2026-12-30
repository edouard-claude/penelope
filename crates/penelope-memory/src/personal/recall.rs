use super::*;
use penelope_store::{cosine_similarity, decode_embedding, encode_embedding};

pub(super) const LIVE: &str = "(o.expires IS NULL OR o.expires>?2) AND NOT EXISTS(
 WITH RECURSIVE parents(id) AS (SELECT parent FROM observation_links WHERE child=o.id
 UNION SELECT l.parent FROM observation_links l JOIN parents p ON p.id=l.child)
 SELECT 1 FROM parents p LEFT JOIN readable_observations a ON a.id=p.id
 WHERE a.id IS NULL OR a.scope<>o.scope OR a.expires<=?2)";

#[derive(Clone, Default)]
pub struct Query {
    pub text: String,
    pub entity: Option<String>,
    pub id: Option<i64>,
    pub reference: Option<String>,
    pub owner_only: bool,
    pub known_at: Option<i64>,
    pub from: Option<i64>,
    pub until: Option<i64>,
    pub embedding: Option<(String, Vec<f32>)>,
    pub limit: usize,
    pub token_budget: u64,
}
#[derive(Debug, Serialize, Clone)]
pub struct Trace {
    pub id: i64,
    pub revision: i64,
    pub source: String,
    pub account: String,
    pub conversation: String,
    pub reference: String,
    pub version: String,
    pub origin: String,
    pub category: String,
    pub entity: String,
    pub event_ms: Option<i64>,
    pub observed_ms: i64,
    pub saved_ms: i64,
    pub checked_ms: i64,
    pub valid_from: Option<i64>,
    pub valid_to: Option<i64>,
    pub expires: Option<i64>,
    pub confirmed_ms: Option<i64>,
    pub confidence: u8,
    pub excerpt: String,
    pub state: String,
    pub links: Vec<(i64, String)>,
    pub score: f64,
}
#[derive(Debug, Serialize)]
pub struct Recall {
    pub rows: Vec<Trace>,
    pub tokens: u64,
    pub semantic: bool,
    pub revision: i64,
}
impl Trace {
    pub fn citation(&self) -> String {
        format!(
            "#{} [{} · {} · {}] {} / {} / {} / {} v{} · {} · {}",
            self.id,
            self.origin,
            self.state,
            self.confidence,
            self.source,
            self.account,
            self.conversation,
            self.reference,
            self.version,
            penelope_kernel::time::millis(self.event_ms.unwrap_or(self.observed_ms))
                .map(|v| v.to_string())
                .unwrap_or_default(),
            self.excerpt
        )
    }
}
fn revision(c: &Connection) -> Result<i64> {
    Ok(kv_get(c, "personal.revision")?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0))
}
fn evidence(c: &Connection, scope: &Scope, t: &mut Trace, now: i64, at: i64) -> Result<()> {
    let mut st = c.prepare_cached(&format!("SELECT l.parent,l.kind FROM observation_links l JOIN readable_observations o ON o.id=l.parent WHERE o.scope=?1 AND l.child=?3 AND {LIVE}"))?;
    t.links = st
        .query_map(params![scope.key, now, t.id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let mut st = c.prepare_cached(&format!("SELECT l.kind FROM observation_links l JOIN readable_observations o ON o.id=l.child WHERE o.scope=?1 AND l.parent=?3 AND o.saved_ms<=?4 AND {LIVE} ORDER BY o.saved_ms DESC,o.id DESC"))?;
    let children = st
        .query_map(params![scope.key, now, t.id, at], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if t.state == "invalid" {
        return Ok(());
    }
    if let Some(kind) = children
        .iter()
        .find(|k| matches!(k.as_str(), "replaces" | "cancels" | "confirms"))
    {
        t.state = match kind.as_str() {
            "replaces" => "replaced",
            "cancels" => "cancelled",
            _ => "confirmed",
        }
        .into();
    } else if children.iter().any(|k| k == "contradicts")
        || t.links.iter().any(|(_, k)| k == "contradicts")
    {
        t.state = "disputed".into();
    } else if t.valid_from.is_some_and(|d| d > at) {
        t.state = "future".into();
    } else if t.valid_to.is_some_and(|d| d <= at) {
        t.state = "expired".into();
    }
    Ok(())
}
impl Personal {
    pub async fn current(&self, scope: &Scope, result: &Recall) -> Result<bool> {
        let (scope, rev, now) = (scope.clone(), result.revision, self.clock.now_ms());
        let ids = result.rows.iter().map(|t| t.id).collect::<Vec<_>>();
        self.store
            .read(move |c| {
                scope.validate(c)?;
                if revision(c)? != rev {
                    return Ok(false);
                }
                let mut st = c.prepare(&format!(
                    "SELECT 1 FROM readable_observations o WHERE o.scope=?1 AND o.id=?3 AND {LIVE}"
                ))?;
                for id in ids {
                    if !st.exists(params![scope.key, now, id])? {
                        return Ok(false);
                    }
                }
                Ok(true)
            })
            .await
    }

    pub async fn recall(&self, scope: &Scope, q: Query) -> Result<Recall> {
        let (s, now) = (scope.clone(), self.clock.now_ms());
        let result = self
            .store
            .read(move |c| {
                s.validate(c)?;
                let revision = revision(c)?;
                let at = q.known_at.unwrap_or(now).min(now);
                let mut candidates = std::collections::BTreeMap::<i64, f64>::new();
                let mut semantic = false;
                let mut filters = format!("o.scope=?1 AND {LIVE} AND o.saved_ms<=?3 AND (?4 IS NULL OR o.entity=?4)
              AND (?5 IS NULL OR o.id=?5) AND (?6 IS NULL OR o.reference=?6)
              AND (?7 IS NULL OR coalesce(o.event_ms,o.observed_ms)>=?7)
              AND (?8 IS NULL OR coalesce(o.event_ms,o.observed_ms)<?8)");
                if q.owner_only {
                    filters.push_str(" AND o.origin='owner' AND o.state='confirmed'")
                }
                let args = params![s.key, now, at, q.entity, q.id, q.reference, q.from, q.until];
                let fts = crate::index::fts_query(&q.text);
                if !fts.is_empty() {
                    let mut st = c.prepare(&format!("SELECT o.id FROM obs_fts JOIN readable_observations o ON o.id=obs_fts.rowid WHERE obs_fts MATCH ?9 AND {filters} ORDER BY rank,o.id DESC LIMIT 128"))?;
                    let rows = st.query_map(
                        params![
                            s.key,
                            now,
                            at,
                            q.entity,
                            q.id,
                            q.reference,
                            q.from,
                            q.until,
                            fts
                        ],
                        |r| r.get(0),
                    )?;
                    for (rank, row) in rows.enumerate() {
                        candidates.insert(row?, 1.0 / (1.0 + rank as f64 * 0.04));
                    }
                } else if q.text.trim().is_empty() && q.embedding.is_none() {
                    let mut st = c.prepare(&format!("SELECT o.id FROM readable_observations o WHERE {filters} ORDER BY o.observed_ms DESC,o.id DESC LIMIT 128"))?;
                    for row in st.query_map(args, |r| r.get(0))? {
                        candidates.insert(row?, 1.0);
                    }
                }
                if let Some((model, v)) = &q.embedding {
                    let mut st = c.prepare(&format!("SELECT o.id,o.vector FROM readable_observations o WHERE {filters} AND o.model=?9 AND o.vector IS NOT NULL"))?;
                    let mut rows = st.query(params![
                        s.key,
                        now,
                        at,
                        q.entity,
                        q.id,
                        q.reference,
                        q.from,
                        q.until,
                        model
                    ])?;
                    let mut best = vec![];
                    while let Some(row) = rows.next()? {
                        let vector = decode_embedding(&row.get::<_, Vec<u8>>(1)?);
                        if vector.len() != v.len() {
                            continue;
                        }
                        semantic = true;
                        let score = cosine_similarity(v, &vector);
                        if score >= 0.65 {
                            best.push((score, row.get::<_, i64>(0)?));
                        }
                    }
                    best.sort_by(|a, b| b.0.total_cmp(&a.0));
                    for (score, id) in best.into_iter().take(64) {
                        *candidates.entry(id).or_default() += score as f64;
                    }
                }
                let mut st = c.prepare(&format!("SELECT id,revision,source,account,conversation,reference,version,origin,category,entity,event_ms,observed_ms,saved_ms,checked_ms,valid_from,valid_to,expires,confirmed_ms,confidence,excerpt,state FROM readable_observations o WHERE o.scope=?1 AND o.id=?3 AND {LIVE}"))?;
                let mut hits = vec![];
                for (id, score) in candidates {
                    let mut t = st.query_row(params![s.key, now, id], |r| {
                        Ok(Trace {
                            id: r.get(0)?,
                            revision: r.get(1)?,
                            source: r.get(2)?,
                            account: r.get(3)?,
                            conversation: r.get(4)?,
                            reference: r.get(5)?,
                            version: r.get(6)?,
                            origin: r.get(7)?,
                            category: r.get(8)?,
                            entity: r.get(9)?,
                            event_ms: r.get(10)?,
                            observed_ms: r.get(11)?,
                            saved_ms: r.get(12)?,
                            checked_ms: r.get(13)?,
                            valid_from: r.get(14)?,
                            valid_to: r.get(15)?,
                            expires: r.get(16)?,
                            confirmed_ms: r.get(17)?,
                            confidence: r.get(18)?,
                            excerpt: r.get(19)?,
                            state: r.get(20)?,
                            links: vec![],
                            score,
                        })
                    })?;
                    evidence(c, &s, &mut t, now, at)?;
                    if q.owner_only && t.state != "confirmed" {
                        continue;
                    }
                    t.score += f64::from(t.confidence) * 0.001
                        + match t.state.as_str() {
                            "confirmed" => 0.2,
                            "expired" | "replaced" | "cancelled" | "invalid" => -0.8,
                            _ => 0.,
                        };
                    hits.push(t);
                }
                hits.sort_by(|a, b| {
                    b.score
                        .total_cmp(&a.score)
                        .then(b.observed_ms.cmp(&a.observed_ms))
                        .then(b.id.cmp(&a.id))
                });
                let mut tokens = 0;
                let mut rows = vec![];
                for t in hits {
                    let cost = penelope_llm::TokenEstimator::raw_text_tokens(&t.citation()) + 2;
                    if tokens + cost
                        > if q.token_budget == 0 {
                            1600
                        } else {
                            q.token_budget.min(4096)
                        }
                    {
                        continue;
                    }
                    tokens += cost;
                    rows.push(t);
                    if rows.len() >= if q.limit == 0 { 8 } else { q.limit.min(32) } {
                        break;
                    }
                }
                Ok(Recall {
                    rows,
                    tokens,
                    semantic,
                    revision,
                })
            })
            .await?;
        ensure(self.current(scope, &result).await?, "rappel périmé")?;
        Ok(result)
    }
    pub async fn index_vector(&self, scope: &Scope, id: i64, model: &str, v: &[f32]) -> Result<()> {
        ensure(
            !v.is_empty()
                && v.len() <= 8192
                && v.iter().all(|x| x.is_finite())
                && model.starts_with("local:"),
            "vecteur local attendu",
        )?;
        let (s, model, vector, now) = (
            scope.clone(),
            model.to_owned(),
            encode_embedding(v),
            self.clock.now_ms(),
        );
        self.store
            .write(move |tx| {
                s.validate(tx)?;
                ensure(
                    tx.execute(&format!("UPDATE observations SET model=?4,vector=?5 WHERE id IN(SELECT o.id FROM readable_observations o WHERE o.scope=?1 AND o.id=?3 AND {LIVE})"), params![s.key, now, id, model, vector])? == 1,
                    "trace inaccessible",
                )
            })
            .await
    }
}
