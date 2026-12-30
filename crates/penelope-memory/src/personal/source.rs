use super::*;

/// Seules ces coordonnées sont remises au lecteur du connecteur, jamais le texte.
pub struct Locator {
    pub source: String,
    pub account: String,
    pub conversation: String,
    pub reference: String,
    pub version: String,
}

impl Personal {
    /// Port de relecture à la demande. Une version différente doit être observée
    /// séparément. Aucune attente d'E/S ne retient le lecteur SQLite.
    pub async fn reread<F: Future<Output = Result<Option<Observation>>>>(
        &self,
        scope: &Scope,
        id: i64,
        reader: impl FnOnce(Locator) -> F,
    ) -> Result<Option<String>> {
        let hit = self
            .recall(
                scope,
                Query {
                    id: Some(id),
                    ..Default::default()
                },
            )
            .await?;
        let row = hit
            .rows
            .first()
            .ok_or_else(|| StoreError::other("source inaccessible"))?;
        ensure(
            row.origin == "external"
                && self
                    .permit(scope, &row.source, &row.account)
                    .await?
                    .is_some(),
            "relecture interdite",
        )?;
        let location = Locator {
            source: row.source.clone(),
            account: row.account.clone(),
            conversation: row.conversation.clone(),
            reference: row.reference.clone(),
            version: row.version.clone(),
        };
        let Some(o) = reader(location).await? else {
            return Ok(None);
        };
        ensure(
            self.current(scope, &hit).await?
                && o.source == row.source
                && o.account == row.account
                && o.conversation == row.conversation
                && o.reference == row.reference
                && o.version == row.version
                && clean(&o.excerpt, 2048)
                && o.excerpt.contains(&row.excerpt),
            "version ou autorisation modifiée",
        )?;
        Ok(Some(o.excerpt))
    }
}
