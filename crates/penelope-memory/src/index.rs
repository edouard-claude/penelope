//! Index SQLite dérivé du vault (§6.2, §6.11, §6.12).
//!
//! Le vault est la vérité ; l'index est **reconstructible** (`penelope mem reindex`).
//! Seuls la provenance et les signaux ne sont pas reconstructibles : ils sont conservés
//! par `entry_uid`, qui est stable.

use crate::provenance::{Origin, Provenance};
use crate::vault::{Level, VaultEntry, When};
use penelope_kernel::clock::SharedClock;
use penelope_store::{
    Store, cosine_similarity, decode_embedding, encode_embedding, rusqlite::params,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod freshness;
mod search;
mod signals;

use freshness::age_days;

pub use search::Progress;
#[cfg(test)]
pub(crate) use search::Stall;

/// Entrée indexée.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexedEntry {
    pub uid: String,
    pub file: String,
    pub anchor: Option<String>,
    pub level: Level,
    pub etype: String,
    pub slug: Option<String>,
    pub text: String,
    pub quand: Option<When>,
    pub importance: Option<u8>,
    pub projet: Option<String>,
    pub confiance: Option<f64>,
    pub statut: String,
    pub depuis: Option<String>,
    /// Jour du dernier changement de contenu ou de la dernière validation (#451) : voir
    /// `index/freshness.rs`. Donné à `upsert`, c'est le jour à poser si l'entrée est
    /// nouvelle ou a changé.
    pub maj: String,
    /// Validation par le propriétaire (annotation `revue` du vault), plancher de `maj`.
    /// Lue du vault seulement : une entrée relue depuis l'index ne la porte pas.
    #[serde(skip)]
    pub revue: Option<String>,
    pub pinned: bool,
    pub declencheurs: Vec<String>,
    pub content_hash: String,
    pub retired_at: Option<String>,
}

impl IndexedEntry {
    pub fn from_vault(
        e: &VaultEntry,
        file: &str,
        level: Level,
        etype: &str,
        slug: Option<&str>,
        maj: &str,
    ) -> IndexedEntry {
        IndexedEntry {
            uid: e.uid.clone(),
            file: file.to_string(),
            anchor: (!e.section.is_empty()).then(|| e.section.clone()),
            level,
            etype: etype.to_string(),
            slug: slug.map(String::from),
            text: e.text.clone(),
            quand: e.annotations.quand.clone(),
            importance: e.annotations.importance,
            projet: e.annotations.projet.clone(),
            confiance: e.annotations.confiance,
            statut: "active".into(),
            depuis: e.annotations.depuis.clone(),
            maj: maj.to_string(),
            revue: freshness::validated_on(e.annotations.revue.as_deref()),
            pinned: matches!(level, Level::Profil | Level::Coeur),
            declencheurs: e.annotations.declencheurs.clone(),
            content_hash: penelope_kernel::canonical::sha256_hex(e.text.as_bytes()),
            retired_at: None,
        }
    }
}

/// Signaux d'une entrée (§6.8, non reconstructibles).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Signals {
    pub occurrences: u32,
    pub sessions: u32,
    pub days: u32,
    pub recalls: u32,
    pub useful_recalls: u32,
    pub successes: u32,
    pub contradictions: u32,
    pub last_recall: Option<String>,
    pub distinct_queries: Vec<String>,
    /// Apparitions dans les résultats du rappel automatique sans être retenue (#86).
    pub seen: u32,
}

/// Entrée avec son score de classement.
#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    pub entry: IndexedEntry,
    /// Priorité : pertinence pondérée par la récence, l'importance, le projet et la
    /// confiance. Ordonne les résultats et départage sous budget.
    pub score: f64,
    /// Pertinence seule, absolue entre 0 et 1 : la part des termes de la requête retrouvés,
    /// ou la similarité vectorielle calibrée, la plus forte des deux (#411). C'est elle que
    /// compare le seuil du rappel automatique : un souvenir ancien reste rappelable, il
    /// passe seulement après un récent (#86). Le rang RRF ne sert qu'à ordonner.
    pub relevance: f64,
    /// Facteur d'usage appliqué au score ([`usage_factor`], issue #105).
    pub usage: f64,
    pub fts_rank: Option<usize>,
    pub vec_rank: Option<usize>,
    pub similarity: f64,
}

/// Filtres de recherche (`mem_search`).
#[derive(Debug, Clone, Default)]
pub struct SearchFilter {
    pub level: Option<Level>,
    pub etype: Option<String>,
    pub projet: Option<String>,
    pub slug: Option<String>,
    /// Inclure le niveau épisodique et le contenu non fiable (recherche explicite).
    pub include_episodic: bool,
    pub include_untrusted: bool,
    pub limit: usize,
    /// Injection d'office (rappel automatique) : sans entrées expirées.
    pub automatic: bool,
}

impl SearchFilter {
    pub fn explicit() -> Self {
        SearchFilter {
            include_episodic: true,
            include_untrusted: true,
            limit: 20,
            ..Default::default()
        }
    }
}

/// Facteurs de score (§6.7).
#[derive(Debug, Clone, Copy)]
pub struct ScoreParams {
    pub half_life_days: f64,
    pub rrf_k: f64,
}

impl Default for ScoreParams {
    fn default() -> Self {
        ScoreParams {
            half_life_days: 180.0,
            rrf_k: 60.0,
        }
    }
}

/// `decay = exp(−âge/demi-vie × ln 2)` ; 1 pour profil, cœur et épinglés.
pub fn decay(age_days: f64, half_life_days: f64, pinned: bool) -> f64 {
    if pinned {
        return 1.0;
    }
    if half_life_days <= 0.0 {
        return 1.0;
    }
    (-(age_days / half_life_days) * std::f64::consts::LN_2).exp()
}

/// `imp = 0,5 + importance/20` (neutre = 1 si absente).
pub fn importance_factor(importance: Option<u8>) -> f64 {
    match importance {
        Some(i) => 0.5 + (i as f64) / 20.0,
        None => 1.0,
    }
}

/// `proj` : 1,3 si projet actif, 0,85 si autre projet, 1 si non annoté.
pub fn project_factor(entry_project: Option<&str>, active: &[String]) -> f64 {
    match entry_project {
        None => 1.0,
        Some(p) => {
            if active.iter().any(|a| a == p) {
                1.3
            } else {
                0.85
            }
        }
    }
}

/// `conf = 0,5 + confiance/2` pour pratiques et exceptions, 1 sinon.
pub fn confidence_factor(confiance: Option<f64>) -> f64 {
    match confiance {
        Some(c) => 0.5 + c / 2.0,
        None => 1.0,
    }
}

/// Gain maximal du facteur d'usage (issue #105) : ×1,2 au plus, sous le facteur projet.
pub const USAGE_MAX_GAIN: f64 = 0.2;
/// Perte maximale : ×0,85 pour une entrée souvent servie sans servir, ou contredite.
pub const USAGE_MAX_LOSS: f64 = 0.15;
/// Rappels sous lesquels la part d'inutiles ne dit encore rien.
pub const USAGE_MIN_RECALLS: u32 = 5;

/// `usage` (issue #105) : la preuve d'usage d'une entrée, bornée à [0,85 ; 1,2].
///
/// ```text
///  gain  = 0,2 × (1 − e^(−(rappels utiles + succès) / 5))      dix rappels utiles : ×1,17
///  perte = 0,15 × max(part des rappels inutiles × min(1, rappels / 20),
///                     part des contradictions)             vingt rappels inutiles : ×0,85
/// ```
///
/// Le gain ne compte que ce qui a servi, pas ce qui a été servi : une entrée rappelée
/// souvent et jamais utile descend. La borne tient une entrée populaire derrière une
/// correspondance nettement meilleure (deux listes contre une, rang RRF) : l'usage
/// départage, il ne remplace pas la pertinence. Le seuil du rappel automatique compare
/// la pertinence seule, l'usage ne fait entrer aucun souvenir.
pub fn usage_factor(s: &Signals) -> f64 {
    let good = (s.useful_recalls + s.successes) as f64;
    let gain = USAGE_MAX_GAIN * (1.0 - (-good / 5.0).exp());
    let useless = if s.recalls >= USAGE_MIN_RECALLS {
        let wasted = s.recalls.saturating_sub(s.useful_recalls) as f64 / s.recalls as f64;
        wasted * (s.recalls as f64 / 20.0).min(1.0)
    } else {
        0.0
    };
    let judged = s.successes + s.contradictions;
    let contradicted = if judged > 0 {
        s.contradictions as f64 / judged as f64
    } else {
        0.0
    };
    let loss = USAGE_MAX_LOSS * useless.max(contradicted);
    (1.0 + gain - loss).clamp(1.0 - USAGE_MAX_LOSS, 1.0 + USAGE_MAX_GAIN)
}

/// Fusion de rangs réciproques (RRF).
pub fn rrf(fts_rank: Option<usize>, vec_rank: Option<usize>, k: f64) -> f64 {
    let f = fts_rank.map(|r| 1.0 / (k + r as f64 + 1.0)).unwrap_or(0.0);
    let v = vec_rank.map(|r| 1.0 / (k + r as f64 + 1.0)).unwrap_or(0.0);
    // Normalisé pour que deux rangs 0 donnent ~1.
    (f + v) * (k + 1.0)
}

/// Demi-vie lue à chaque recherche : `memory.half_life_days` s'applique à chaud (#86).
type HalfLife = std::sync::Arc<dyn Fn() -> f64 + Send + Sync>;
/// Seuils d'une entrée contestée, lus à chaque lecture : confiance et observations
/// (`memory.promotion.contested_*`, issue #230).
type Contested = std::sync::Arc<dyn Fn() -> (f64, u32) + Send + Sync>;

#[derive(Clone)]
pub struct MemoryIndex {
    store: Store,
    clock: SharedClock,
    params: ScoreParams,
    half_life: Option<HalfLife>,
    contested: Option<Contested>,
    /// Vecteurs décodés par les recherches : un filtre appliqué trop tard se voit ici.
    vectors_decoded: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl MemoryIndex {
    pub fn new(store: Store, clock: SharedClock) -> Self {
        MemoryIndex {
            store,
            clock,
            params: ScoreParams::default(),
            half_life: None,
            contested: None,
            vectors_decoded: Default::default(),
        }
    }

    /// Demi-vie de la récence relue à chaque recherche (configuration à chaud, #86).
    pub fn with_half_life(mut self, f: impl Fn() -> f64 + Send + Sync + 'static) -> Self {
        self.half_life = Some(std::sync::Arc::new(f));
        self
    }

    /// Seuils de contestation relus à chaque lecture (configuration à chaud, #230). Sans
    /// eux, les valeurs par défaut de la configuration.
    pub fn with_contested(mut self, f: impl Fn() -> (f64, u32) + Send + Sync + 'static) -> Self {
        self.contested = Some(std::sync::Arc::new(f));
        self
    }

    /// Seuils de contestation en vigueur : `(confiance, observations)`.
    pub fn contested_thresholds(&self) -> (f64, u32) {
        match &self.contested {
            Some(f) => f(),
            None => {
                let p = penelope_kernel::config::Promotion::default();
                (p.contested_confidence, p.contested_min_observations)
            }
        }
    }

    /// Vecteurs décodés depuis la création de l'index (diagnostic et tests, #87).
    pub fn vectors_decoded(&self) -> u64 {
        self.vectors_decoded
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    fn score_params(&self) -> ScoreParams {
        let mut p = self.params;
        if let Some(f) = &self.half_life {
            p.half_life_days = f();
        }
        p
    }

    /// Un tour parti sans mémoire (budget du rappel dépassé), compté par jour dans `kv`
    /// sous `memory.recall.misses.<jour>` (#411) ; `unattended` : personne n'attendait la
    /// réponse (planification, relance), compté en plus sous
    /// `memory.recall.misses.unattended.<jour>` (#450).
    pub async fn count_recall_miss(&self, unattended: bool) {
        let day = chrono::DateTime::from_timestamp_millis(self.clock.now_ms())
            .unwrap_or_default()
            .format("%Y-%m-%d")
            .to_string();
        let mut keys = vec![format!("memory.recall.misses.{day}")];
        if unattended {
            keys.push(format!("memory.recall.misses.unattended.{day}"));
        }
        let _ = self
            .store
            .write(move |tx| {
                for key in keys {
                    tx.execute(
                        "INSERT INTO kv(k, v, ts) VALUES (?1, '1', strftime('%Y-%m-%dT%H:%M:%fZ','now'))
                         ON CONFLICT(k) DO UPDATE SET v = CAST(v AS INTEGER) + 1, ts = excluded.ts",
                        [key],
                    )?;
                }
                Ok(())
            })
            .await;
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Insère ou met à jour une entrée, avec sa provenance. `maj` n'avance que si le
    /// contenu a changé (`freshness::UPSERT`).
    pub async fn upsert(&self, e: &IndexedEntry, prov: &Provenance) -> penelope_store::Result<()> {
        self.persist(e, prov, None).await
    }

    /// Retrait et insertion partagent la transaction, y compris les index de recherche.
    pub async fn supersede(
        &self,
        e: &IndexedEntry,
        prov: &Provenance,
    ) -> penelope_store::Result<()> {
        self.persist(
            e,
            prov,
            Some(prov.supersedes_uid.clone().unwrap_or_default()),
        )
        .await
    }

    async fn persist(
        &self,
        e: &IndexedEntry,
        prov: &Provenance,
        previous: Option<String>,
    ) -> penelope_store::Result<()> {
        let row = e.clone();
        let p = prov.clone();
        self.store
            .write(move |tx| {
                if let Some(old) = previous {
                    if old.is_empty() || old == row.uid || tx.execute(
                        "UPDATE mem_entries SET statut='retiree', retired_at=?2 WHERE uid=?1 AND statut != 'retiree'
                         AND NOT EXISTS (SELECT 1 FROM mem_entries WHERE uid=?3)",
                        params![old, p.observed_at, row.uid],
                    )? != 1 {
                        return Err(penelope_store::rusqlite::Error::QueryReturnedNoRows.into());
                    }
                    tx.execute("DELETE FROM mem_fts WHERE uid=?1", [&old])?;
                    tx.execute("DELETE FROM kv WHERE k GLOB 't2.snapshot.*'", [])?;
                }
                tx.execute(
                    freshness::UPSERT,
                    params![
                        row.uid,
                        row.file,
                        row.anchor,
                        row.level.as_str(),
                        row.etype,
                        row.slug,
                        row.text,
                        row.quand.as_ref().map(|q| q.render()),
                        row.importance.map(|i| i as i64),
                        row.projet,
                        row.confiance,
                        row.statut,
                        row.depuis,
                        row.maj,
                        row.pinned as i64,
                        serde_json::to_string(&row.declencheurs).unwrap_or_default(),
                        row.content_hash,
                        row.retired_at,
                        row.revue
                    ],
                )?;

                tx.execute("DELETE FROM mem_fts WHERE uid = ?1", [&row.uid])?;
                tx.execute(
                    "INSERT INTO mem_fts(text, declencheurs, uid) VALUES(?1,?2,?3)",
                    params![row.text, row.declencheurs.join(" "), row.uid],
                )?;

                tx.execute("DELETE FROM mem_links WHERE from_uid = ?1", [&row.uid])?;
                for target in crate::vault::links(&row.text) {
                    tx.execute(
                        "INSERT OR IGNORE INTO mem_links(from_uid, to_slug) VALUES(?1,?2)",
                        params![row.uid, target],
                    )?;
                }

                // La provenance n'est écrite qu'une fois : elle ne peut pas être
                // « améliorée » après coup par l'agent.
                tx.execute(
                    "INSERT OR IGNORE INTO mem_provenance(uid, origin, session_kind, observed_at,
                        supersedes_uid, source_ref, session_id)
                     VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![
                        row.uid,
                        p.origin.as_str(),
                        p.session_kind,
                        p.observed_at,
                        p.supersedes_uid,
                        p.source_ref,
                        p.session_id
                    ],
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO mem_signals(uid) VALUES(?1)",
                    [&row.uid],
                )?;
                Ok(())
            })
            .await
    }

    /// Retire une entrée (suppression manuelle dans le fichier). Le signal est conservé
    /// 30 jours pour permettre l'annulation (§6.12).
    pub async fn retire(&self, uid: &str) -> penelope_store::Result<()> {
        let (uid, now) = (uid.to_string(), self.clock.now_rfc3339());
        self.store
            .write(move |tx| {
                tx.execute(
                    "UPDATE mem_entries SET statut='retiree', retired_at=?2 WHERE uid=?1",
                    params![uid, now],
                )?;
                tx.execute("DELETE FROM mem_fts WHERE uid = ?1", [&uid])?;
                Ok(())
            })
            .await
    }

    /// Fichiers du vault qui ont encore une entrée vivante dans l'index.
    pub async fn files(&self) -> penelope_store::Result<Vec<String>> {
        self.store
            .read(|c| {
                let mut st = c.prepare(
                    "SELECT DISTINCT file FROM mem_entries WHERE statut != 'retiree' ORDER BY file",
                )?;
                let rows = st.query_map([], |r| r.get::<_, String>(0))?;
                Ok(rows.collect::<Result<_, _>>()?)
            })
            .await
    }

    /// Entrées vivantes et leur fichier : ce que `reindex` confronte au vault (#449).
    pub async fn live(&self) -> penelope_store::Result<Vec<(String, String)>> {
        self.store
            .read(|c| {
                let mut st = c.prepare(
                    "SELECT uid, file FROM mem_entries WHERE statut != 'retiree' ORDER BY file, uid",
                )?;
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                Ok(rows.collect::<Result<_, _>>()?)
            })
            .await
    }

    /// Retire d'un seul geste des entrées que le vault ne porte plus, comme
    /// [`Self::retire`] une à une : provenance et signaux restent, une ligne qui revient
    /// dans le vault retrouve les siens à la réindexation suivante (#449).
    pub async fn retire_all(&self, uids: &[String]) -> penelope_store::Result<()> {
        let (uids, now) = (uids.to_vec(), self.clock.now_rfc3339());
        self.store
            .write(move |tx| {
                for uid in &uids {
                    tx.execute(
                        "UPDATE mem_entries SET statut='retiree', retired_at=?2 WHERE uid=?1",
                        params![uid, now],
                    )?;
                    tx.execute("DELETE FROM mem_fts WHERE uid = ?1", [uid])?;
                }
                Ok(())
            })
            .await
    }

    /// Retire toutes les entrées vivantes d'un fichier, comme [`Self::retire`] une à une :
    /// c'est ce qui sort de l'index un fichier devenu exclu (issue #282). Rend le nombre
    /// d'entrées retirées.
    pub async fn retire_file(&self, file: &str) -> penelope_store::Result<usize> {
        let (file, now) = (file.to_string(), self.clock.now_rfc3339());
        self.store
            .write(move |tx| {
                tx.execute(
                    "DELETE FROM mem_fts WHERE uid IN
                       (SELECT uid FROM mem_entries WHERE file = ?1 AND statut != 'retiree')",
                    [&file],
                )?;
                let n = tx.execute(
                    "UPDATE mem_entries SET statut='retiree', retired_at=?2
                     WHERE file = ?1 AND statut != 'retiree'",
                    params![file, now],
                )?;
                Ok(n)
            })
            .await
    }

    pub async fn get(&self, uid: &str) -> penelope_store::Result<Option<IndexedEntry>> {
        let uid = uid.to_string();
        self.store
            .read(move |c| {
                let mut st = c.prepare(&format!("{SELECT} WHERE uid = ?1"))?;
                let mut rows = st.query([&uid])?;
                match rows.next()? {
                    Some(r) => Ok(Some(row_to_entry(r)?)),
                    None => Ok(None),
                }
            })
            .await
    }

    pub async fn by_slug(&self, slug: &str) -> penelope_store::Result<Vec<IndexedEntry>> {
        let slug = slug.to_string();
        self.store
            .read(move |c| {
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE slug = ?1 AND statut != 'retiree' ORDER BY uid"
                ))?;
                let rows = st.query_map([slug], row_to_entry)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await
    }

    pub async fn by_level(&self, level: Level) -> penelope_store::Result<Vec<IndexedEntry>> {
        let l = level.as_str();
        self.store
            .read(move |c| {
                let mut st = c.prepare(&format!(
                    "{SELECT} WHERE level = ?1 AND statut != 'retiree' ORDER BY uid"
                ))?;
                let rows = st.query_map([l], row_to_entry)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await
    }

    /// Entrées durables jamais rappelées depuis `cutoff` (`AAAA-MM-JJ`), ni récentes, ni
    /// datées d'une expiration, et vues au moins `min_seen` fois dans les résultats sans
    /// être retenues : candidates au retrait (retour d'usage, issues #37 et #86). Une
    /// entrée qu'aucune question n'a jamais approchée n'a pas eu sa chance.
    pub async fn unrecalled_since(
        &self,
        levels: &[Level],
        cutoff: &str,
        min_seen: u32,
    ) -> penelope_store::Result<Vec<IndexedEntry>> {
        let levels: Vec<String> = levels.iter().map(|l| l.as_str().to_string()).collect();
        let cutoff = cutoff.to_string();
        let min_seen = min_seen as i64;
        self.store
            .read(move |c| {
                let marks = vec!["?"; levels.len()].join(",");
                let mut st = c.prepare(&format!(
                    "{SELECT_PREFIXED} FROM mem_entries e
                     LEFT JOIN mem_signals g ON g.uid = e.uid
                     LEFT JOIN mem_flags f ON f.uid = e.uid
                     WHERE e.statut != 'retiree' AND e.retired_at IS NULL
                       AND e.level IN ({marks})
                       AND COALESCE(e.depuis, e.maj) < ?
                       AND (g.last_recall IS NULL OR substr(g.last_recall, 1, 10) < ?)
                       AND COALESCE(g.seen, 0) >= ?
                       AND f.expire IS NULL
                     ORDER BY COALESCE(e.depuis, e.maj), e.uid"
                ))?;
                let mut params: Vec<&dyn penelope_store::rusqlite::ToSql> = Vec::new();
                for l in &levels {
                    params.push(l);
                }
                params.push(&cutoff);
                params.push(&cutoff);
                params.push(&min_seen);
                let rows = st.query_map(params.as_slice(), row_to_entry)?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                Ok(v)
            })
            .await
    }

    pub async fn origin_of(&self, uid: &str) -> penelope_store::Result<Option<Origin>> {
        let uid = uid.to_string();
        self.store
            .read(move |c| {
                let s: Option<String> = c
                    .query_row(
                        "SELECT origin FROM mem_provenance WHERE uid = ?1",
                        [&uid],
                        |r| r.get(0),
                    )
                    .ok();
                Ok(s.and_then(|s| Origin::parse(&s)))
            })
            .await
    }

    /// Stocke un embedding.
    pub async fn put_embedding(
        &self,
        uid: &str,
        model: &str,
        vector: &[f32],
    ) -> penelope_store::Result<()> {
        let (uid, model, blob, dim, now) = (
            uid.to_string(),
            model.to_string(),
            encode_embedding(vector),
            vector.len() as i64,
            self.clock.now_rfc3339(),
        );
        self.store
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO mem_vec(uid, dim, model, embedding, updated_at)
                     VALUES(?1,?2,?3,?4,?5)
                     ON CONFLICT(uid) DO UPDATE SET dim=excluded.dim, model=excluded.model,
                        embedding=excluded.embedding, updated_at=excluded.updated_at",
                    params![uid, dim, model, blob, now],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn count(&self) -> penelope_store::Result<i64> {
        self.store
            .read(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM mem_entries WHERE statut != 'retiree'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
    }

    /// Reconstruit l'index plein texte depuis `mem_entries` (entrées actives), quand une
    /// sauvegarde l'a laissé hors de l'archive (#289). Renvoie le nombre de lignes.
    pub async fn rebuild_fts(&self) -> penelope_store::Result<usize> {
        self.store
            .write(|tx| {
                tx.execute("DELETE FROM mem_fts", [])?;
                let rows: Vec<(String, String, String)> = {
                    let mut st = tx.prepare(
                        "SELECT uid, text, declencheurs FROM mem_entries
                         WHERE statut != 'retiree'",
                    )?;
                    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                        .collect::<Result<_, _>>()?
                };
                for (uid, text, declencheurs) in &rows {
                    let triggers: Vec<String> =
                        serde_json::from_str(declencheurs).unwrap_or_default();
                    tx.execute(
                        "INSERT INTO mem_fts(text, declencheurs, uid) VALUES(?1,?2,?3)",
                        params![text, triggers.join(" "), uid],
                    )?;
                }
                Ok(rows.len())
            })
            .await
    }

    /// Efface l'index dérivé, **sans** toucher à la provenance ni aux signaux :
    /// c'est ce qui permet à `penelope mem reindex` de tout reconstruire du vault seul.
    pub async fn clear_derived(&self) -> penelope_store::Result<()> {
        self.store
            .write(|tx| {
                tx.execute("DELETE FROM mem_entries", [])?;
                tx.execute("DELETE FROM mem_fts", [])?;
                tx.execute("DELETE FROM mem_links", [])?;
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
                        tx.prepare("SELECT uid FROM mem_provenance WHERE session_id = ?1")?;
                    let rows = st.query_map([&sid], |r| r.get::<_, String>(0))?;
                    let mut v = Vec::new();
                    for r in rows {
                        v.push(r?);
                    }
                    v
                };
                for uid in &uids {
                    tx.execute(
                        "UPDATE mem_entries SET statut='retiree', retired_at=?2 WHERE uid=?1",
                        params![uid, now],
                    )?;
                    tx.execute("DELETE FROM mem_fts WHERE uid = ?1", [uid])?;
                }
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

/// Mots vides du français (et de l'anglais courant) : « comment » ramenait 330 lignes et
/// noyait le seul mot qui distingue la requête (#411).
const STOPWORDS: &[&str] = &[
    "les", "des", "une", "aux", "avec", "pour", "par", "sur", "dans", "sans", "sous", "chez",
    "est", "sont", "été", "être", "avoir", "fait", "faire", "comment", "quoi", "quel", "quelle",
    "quels", "quelles", "qui", "que", "dont", "où", "mais", "donc", "car", "plus", "moins", "tout",
    "tous", "toute", "toutes", "cette", "ces", "son", "sa", "ses", "mon", "mes", "ton", "tes",
    "notre", "nos", "votre", "vos", "leur", "leurs", "elle", "elles", "ils", "nous", "vous", "moi",
    "toi", "lui", "the", "and", "for", "with", "how", "what", "pas", "peux", "peut", "dois",
    "doit", "veux", "veut", "stp", "merci",
];

/// Au-delà, les termes d'un message ne sont plus cherchés (#450). La requête lexicale
/// coûte un parcours par terme (0,9 ms sur un index de 5 800 entrées) : un prompt planifié
/// de 3 900 caractères en donnait 450, soit 400 ms pour un budget de 150, et le tour
/// partait sans mémoire. Un message aussi long n'attend de toute façon rien de cette voie
/// (aucune entrée n'en couvre les termes) : c'est la voie vectorielle qui le sert.
pub const MAX_QUERY_TERMS: usize = 32;

/// Les termes d'une requête : mots de trois lettres et plus hors mots vides, mais aussi
/// les nombres et les sigles même courts (« 14 », « IA ») ; en minuscules (#411), chacun
/// une fois, les [`MAX_QUERY_TERMS`] premiers.
pub fn query_terms(q: &str) -> Vec<String> {
    let cleaned: String = q
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let mut terms: Vec<String> = cleaned
        .split_whitespace()
        .filter(|w| !matches!(*w, "AND" | "OR" | "NOT" | "NEAR"))
        .filter(|w| {
            let short = w.chars().count() <= 2;
            let number = w.chars().any(|c| c.is_ascii_digit());
            let acronym = w.chars().count() >= 2 && w.chars().all(|c| c.is_uppercase());
            (!short || number || acronym) && !STOPWORDS.contains(&w.to_lowercase().as_str())
        })
        .map(|w| w.to_lowercase())
        .collect();
    let mut seen = std::collections::HashSet::new();
    terms.retain(|t| seen.insert(t.clone()));
    terms.truncate(MAX_QUERY_TERMS);
    terms
}

/// La racine cherchée d'un terme : un mot long est coupé à cinq caractères, pour que
/// « déployer » trouve « déploiement » (le tokenizer ne racinise pas : `déploy` et
/// `déploi` divergent dès la sixième lettre).
fn stem(term: &str) -> String {
    if term.chars().count() > 5 && !term.chars().any(|c| c.is_ascii_digit()) {
        term.chars().take(5).collect()
    } else {
        term.to_string()
    }
}

/// Requête FTS assainie.
pub fn fts_query(q: &str) -> String {
    // Deux mots de même racine font le même parcours : une seule fois.
    let mut seen = std::collections::HashSet::new();
    query_terms(q)
        .iter()
        .map(|w| stem(w))
        .filter(|root| seen.insert(root.clone()))
        .map(|root| format!("\"{root}\"*"))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// Part des termes de la requête retrouvés dans un texte, par leur racine en début de mot :
/// une pertinence absolue, que le rang ne donne pas (#411).
pub fn coverage(terms: &[String], text: &str) -> f64 {
    if terms.is_empty() {
        return 0.0;
    }
    let words: Vec<String> = text
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .map(fold)
        .collect();
    let found = terms
        .iter()
        .filter(|t| {
            let root = fold(&stem(t));
            words.iter().any(|w| w.starts_with(&root))
        })
        .count();
    found as f64 / terms.len() as f64
}

/// Sans accents, pour comparer comme le tokenizer (`remove_diacritics`).
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' => 'i',
            'ô' | 'ö' | 'ó' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

/// Similarité cosinus ramenée à une pertinence : sous 0,25 rien (voisin quelconque), au-
/// delà de 0,60 tout. Le cosinus brut est presque toujours positif ; seul, il faisait
/// passer n'importe quel voisin (#411).
pub fn vector_relevance(similarity: f64) -> f64 {
    ((similarity - 0.25) / 0.35).clamp(0.0, 1.0)
}

/// Facteur d'une entrée qui n'est pas un fait consolidé : un passage de source ou une
/// note du journal passe derrière un souvenir à pertinence égale (#411).
pub fn provenance_factor(file: &str) -> f64 {
    if file.starts_with("sources/") || file.starts_with("journal/") {
        0.8
    } else {
        1.0
    }
}

/// Signaux d'une entrée, neutres si elle n'en a pas.
fn signals_row(
    c: &penelope_store::rusqlite::Connection,
    uid: &str,
) -> penelope_store::Result<Signals> {
    let mut st = c.prepare_cached(
        "SELECT occurrences, sessions, days, recalls, useful_recalls, successes,
                contradictions, last_recall, distinct_queries, seen
         FROM mem_signals WHERE uid = ?1",
    )?;
    let mut rows = st.query([uid])?;
    match rows.next()? {
        Some(r) => {
            let dq: String = r.get(8)?;
            Ok(Signals {
                occurrences: r.get::<_, i64>(0)? as u32,
                sessions: r.get::<_, i64>(1)? as u32,
                days: r.get::<_, i64>(2)? as u32,
                recalls: r.get::<_, i64>(3)? as u32,
                useful_recalls: r.get::<_, i64>(4)? as u32,
                successes: r.get::<_, i64>(5)? as u32,
                contradictions: r.get::<_, i64>(6)? as u32,
                last_recall: r.get(7)?,
                distinct_queries: serde_json::from_str(&dq).unwrap_or_default(),
                seen: r.get::<_, i64>(9)? as u32,
            })
        }
        None => Ok(Signals::default()),
    }
}

const COLUMNS: &str = "uid, file, anchor, level, etype, slug, text, quand, importance, projet,
     confiance, statut, depuis, maj, pinned, declencheurs, content_hash, retired_at";

const SELECT: &str = "SELECT uid, file, anchor, level, etype, slug, text, quand, importance,
     projet, confiance, statut, depuis, maj, pinned, declencheurs, content_hash, retired_at
     FROM mem_entries";

const SELECT_PREFIXED: &str = "SELECT e.uid, e.file, e.anchor, e.level, e.etype, e.slug, e.text,
     e.quand, e.importance, e.projet, e.confiance, e.statut, e.depuis, e.maj, e.pinned,
     e.declencheurs, e.content_hash, e.retired_at";

fn row_to_entry(
    r: &penelope_store::rusqlite::Row<'_>,
) -> penelope_store::rusqlite::Result<IndexedEntry> {
    let level: String = r.get(3)?;
    let quand: Option<String> = r.get(7)?;
    let declencheurs: String = r.get(15)?;
    Ok(IndexedEntry {
        uid: r.get(0)?,
        file: r.get(1)?,
        anchor: r.get(2)?,
        level: Level::parse(&level).unwrap_or(Level::Cure),
        etype: r.get(4)?,
        slug: r.get(5)?,
        text: r.get(6)?,
        quand: quand.and_then(|q| When::parse(&q).ok()),
        importance: r.get::<_, Option<i64>>(8)?.map(|i| i as u8),
        projet: r.get(9)?,
        confiance: r.get(10)?,
        statut: r.get(11)?,
        depuis: r.get(12)?,
        maj: r.get(13)?,
        revue: None,
        pinned: r.get::<_, i64>(14)? != 0,
        declencheurs: serde_json::from_str(&declencheurs).unwrap_or_default(),
        content_hash: r.get(16)?,
        retired_at: r.get(17)?,
    })
}

/// Utilisé par les tests d'intégration pour vérifier la liste de colonnes.
pub fn columns() -> &'static str {
    COLUMNS
}

/// Construit une entrée d'annotation minimale (utilitaire de test et d'import).
pub fn simple_entry(uid: &str, text: &str, level: Level, maj: &str) -> IndexedEntry {
    IndexedEntry {
        uid: uid.to_string(),
        file: "profil.md".into(),
        anchor: None,
        level,
        etype: "fait".into(),
        slug: None,
        text: text.to_string(),
        quand: None,
        importance: None,
        projet: None,
        confiance: None,
        statut: "active".into(),
        depuis: None,
        maj: maj.to_string(),
        revue: None,
        pinned: matches!(level, Level::Profil | Level::Coeur),
        declencheurs: Vec::new(),
        content_hash: penelope_kernel::canonical::sha256_hex(text.as_bytes()),
        retired_at: None,
    }
}

#[cfg(test)]
mod tests;
