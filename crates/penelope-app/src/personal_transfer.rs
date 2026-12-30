//! Partage de lecture ponctuel entre projets. Un permis n'est ni clonable ni
//! sérialisable. Le port de lecture reçoit la référence exacte, jamais un répertoire.
use crate::{mission, services::Services};
use anyhow::{Context, Result, ensure};
use penelope_memory::personal::{Query, Scope};
use std::future::Future;

pub struct Transfer {
    source: Scope,
    target: Scope,
    target_session: String,
    mission: String,
    observation: i64,
    revision: i64,
    until: i64,
}

/// L'adaptateur projette sur un vocabulaire fermé de sa compétence. Aucun chemin,
/// extrait, paramètre libre ou identifiant de client n'est rendu dans la cible.
pub trait Principle: Copy {
    fn label(self) -> &'static str;
}
pub struct Citation<T: Principle> {
    pub observation: i64,
    pub principles: Vec<T>,
}
impl Transfer {
    /// Réservé au contrôleur après validation explicite du couple source/cible.
    pub async fn authorize(
        s: &Services,
        source_sid: &str,
        target_sid: &str,
        mission_id: &str,
        id: i64,
        approved: bool,
    ) -> Result<Self> {
        ensure!(approved, "lecture interprojets refusée");
        let m = s.personal();
        let source = m.scope(source_sid).await?;
        let target = m.scope(target_sid).await?;
        ensure!(
            source.key().starts_with("p:")
                && target.key().starts_with("p:")
                && source.key() != target.key(),
            "projets distincts requis"
        );
        let mut grant = Self {
            source,
            target,
            target_session: target_sid.into(),
            mission: mission_id.into(),
            observation: id,
            revision: 0,
            until: s.clock.now_ms().saturating_add(60000),
        };
        grant.check(s).await?;
        let rows = m
            .recall(
                &grant.source,
                Query {
                    id: Some(id),
                    ..Default::default()
                },
            )
            .await?;
        ensure!(rows.rows.len() == 1, "lecture source refusée");
        grant.revision = rows.revision;
        Ok(grant)
    }
    async fn check(&self, s: &Services) -> Result<()> {
        let m = mission::read(s, &self.target_session)
            .await?
            .context("mission absente")?;
        ensure!(
            m.state == mission::State::Running
                && m.public_id().as_ref() == Some(&self.mission)
                && s.clock.now_ms() < self.until.min(m.deadline_ms),
            "mission ou permis expiré"
        );
        ensure!(
            s.personal().scope(&self.target_session).await? == self.target,
            "projet modifié"
        );
        Ok(())
    }
    pub async fn read<T: Principle, F: Future<Output = Result<Vec<T>>>>(
        self,
        s: &Services,
        reader: impl FnOnce(String, String) -> F,
    ) -> Result<Citation<T>> {
        self.check(s).await?;
        let m = s.personal();
        let result = m
            .recall(
                &self.source,
                Query {
                    id: Some(self.observation),
                    ..Default::default()
                },
            )
            .await?;
        let row = result.rows.first().context("accès révoqué")?;
        ensure!(
            self.revision == result.revision
                && row.origin == "external"
                && matches!(
                    row.state.as_str(),
                    "observed" | "fresh" | "confirmed" | "candidate"
                ),
            "preuve à revalider"
        );
        let principles = reader(row.reference.clone(), row.version.clone()).await?;
        ensure!(
            principles.len() <= 16 && m.current(&self.source, &result).await?,
            "source révoquée"
        );
        self.check(s).await?;
        Ok(Citation {
            observation: row.id,
            principles,
        })
    }
}
