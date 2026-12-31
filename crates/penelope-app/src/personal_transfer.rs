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
        self.read_checked(s, None, reader).await
    }
    async fn read_checked<T: Principle, F: Future<Output = Result<Vec<T>>>>(
        self,
        s: &Services,
        expected: Option<&str>,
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
                && expected.is_none_or(|name| name == row.source)
                && m.permit(&self.source, &row.source, &row.account)
                    .await?
                    .is_some()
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

#[derive(Default)]
pub struct Requests(std::sync::Mutex<std::collections::HashMap<String, Request>>);

struct Request {
    ticket: String,
    source_sid: String,
    source: Scope,
    target: Scope,
    mission: String,
    observation: i64,
    until: i64,
    grant: Option<Transfer>,
}

impl Requests {
    fn pending(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, std::collections::HashMap<String, Request>>> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("transfert fermé"))
    }
    fn take(&self, sid: &str, ticket: &str) -> Result<Request> {
        let mut requests = self.pending()?;
        ensure!(
            requests.get(sid).is_some_and(|r| r.ticket == ticket),
            "demande absente"
        );
        requests.remove(sid).context("demande fermée")
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Check {
    Issuer,
    Audience,
    Expiration,
}
impl Principle for Check {
    fn label(self) -> &'static str {
        match self {
            Self::Issuer => "vérification de l’émetteur",
            Self::Audience => "vérification de l’audience",
            Self::Expiration => "vérification de l’expiration",
        }
    }
}

async fn directory(s: &Services, scope: &Scope) -> Result<std::path::PathBuf> {
    let project = s
        .personal()
        .projects()
        .await?
        .into_iter()
        .find(|p| !p.archived && scope.key().strip_prefix("p:") == Some(&p.id))
        .context("projet absent")?;
    let dir = mission::dir_of(
        s,
        project.details["repo"]
            .as_str()
            .context("dépôt non configuré")?,
    )
    .context("hors espace autorisé")?;
    ensure!(dir.join(".git").is_dir(), "dépôt attendu");
    Ok(dir)
}

fn extract(dir: &std::path::Path, name: &str) -> Result<(String, Vec<Check>)> {
    use std::io::Read;
    ensure!(
        !name.starts_with('.')
            && !name.is_empty()
            && name.len() <= 128
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "nom simple attendu"
    );
    let path = dir.join(name);
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 65536,
        "fichier non admissible"
    );
    let mut raw = String::new();
    std::fs::File::open(path)?
        .take(65537)
        .read_to_string(&mut raw)?;
    ensure!(raw.len() <= 65536, "fichier trop grand");
    let checks = [
        ("verify issuer", Check::Issuer),
        ("verify audience", Check::Audience),
        ("verify expiration", Check::Expiration),
    ]
    .into_iter()
    .filter_map(|(line, c)| raw.lines().any(|l| l == line).then_some(c))
    .collect::<Vec<_>>();
    ensure!(!checks.is_empty(), "aucun principe transférable");
    Ok((
        penelope_kernel::canonical::sha256_hex(raw.as_bytes()),
        checks,
    ))
}

/// Référencement privé depuis le projet source. Ni chemin absolu ni
/// contenu libre ne sont copiés dans le registre des observations.
pub(super) async fn register(s: &Services, sc: &Scope, arg: &str) -> Result<i64> {
    let (account, name) = arg.split_once(' ').context("compte et fichier requis")?;
    let m = s.personal();
    let permit = m
        .permit(sc, "repo", account)
        .await?
        .context("dépôt non autorisé")?;
    let (version, _) = extract(&directory(s, sc).await?, name)?;
    Ok(m.observe(
        &permit,
        penelope_memory::personal::Observation {
            source: "repo".into(),
            account: account.into(),
            reference: name.into(),
            version,
            category: "method".into(),
            conversation: "auth".into(),
            excerpt: "Contrôles de validation JWT".into(),
            confidence: 60,
            ..Default::default()
        },
        vec![],
    )
    .await?)
}

pub(super) async fn command(s: &Services, sid: &str, arg: &str) -> Result<serde_json::Value> {
    let requests = &s.inference.transfers;
    let (verb, args) = arg.split_once(' ').context("opération et cible requises")?;
    let now = s.clock.now_ms();
    requests.pending()?.retain(|_, r| r.until > now);
    match verb {
        "demander" => {
            let (source_sid, id) = args
                .split_once(' ')
                .context("fil source et observation requis")?;
            let observation = id.parse()?;
            let m = s.personal();
            let source = m.scope(source_sid).await?;
            let target = m.scope(sid).await?;
            ensure!(
                source.key().starts_with("p:")
                    && target.key().starts_with("p:")
                    && source.key() != target.key(),
                "deux projets requis"
            );
            let run = mission::read(s, sid).await?.context("mission requise")?;
            ensure!(
                run.state == mission::State::Running && now < run.deadline_ms,
                "mission inactive"
            );
            let mission = run.public_id().context("mission sans identifiant")?;
            let ticket = penelope_kernel::ids::Ulid::new().to_string();
            let text = format!(
                "Lecture unique #{} de {} vers {}, mission {}. Autoriser sous 60 s via :transfert autoriser {ticket} CONFIRMER",
                observation,
                source.key(),
                target.key(),
                mission
            );
            requests.pending()?.insert(
                sid.into(),
                Request {
                    ticket: ticket.clone(),
                    source_sid: source_sid.into(),
                    source,
                    target,
                    observation,
                    mission,
                    until: now.saturating_add(60000),
                    grant: None,
                },
            );
            Ok(serde_json::json!({"ticket":ticket,"text":text}))
        }
        "fermer" => {
            requests.take(sid, args)?;
            Ok(serde_json::json!({"text":"Demande fermée"}))
        }
        "autoriser" => {
            let ticket = args
                .strip_suffix(" CONFIRMER")
                .context("confirmation requise")?;
            let mut r = requests.take(sid, ticket)?;
            ensure!(r.grant.is_none(), "déjà autorisé");
            let grant =
                Transfer::authorize(s, &r.source_sid, sid, &r.mission, r.observation, true).await?;
            ensure!(
                grant.source == r.source && grant.target == r.target,
                "périmètre modifié"
            );
            r.grant = Some(grant);
            let mut queue = requests.pending()?;
            ensure!(!queue.contains_key(sid), "nouvelle demande en cours");
            queue.insert(sid.into(), r);
            Ok(
                serde_json::json!({"ticket":ticket,"text":format!("Lecture unique autorisée. Utiliser :transfert utiliser {ticket} ou poser la prochaine question locale de la mission.")}),
            )
        }
        "utiliser" => Ok(serde_json::json!({"text":consume(s,sid,args).await?})),
        _ => anyhow::bail!("opération de transfert inconnue"),
    }
}

async fn consume(s: &Services, sid: &str, ticket: &str) -> Result<String> {
    let r = s.inference.transfers.take(sid, ticket)?;
    let grant = r.grant.context("autorisation absente")?;
    ensure!(s.clock.now_ms() < r.until, "demande expirée");
    let dir = directory(s, &r.source).await?;
    let citation = grant
        .read_checked(s, Some("repo"), |reference, version| async move {
            let (actual, checks) = extract(&dir, &reference)?;
            ensure!(actual == version, "version modifiée");
            Ok(checks)
        })
        .await?;
    let labels = citation
        .principles
        .into_iter()
        .map(Check::label)
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "Source temporaire #{} (méthode externe non vérifiée, lecture fermée). {labels}.",
        citation.observation
    ))
}

pub(super) async fn for_mission(s: &Services, sid: &str) -> Option<String> {
    let ticket = s
        .inference
        .transfers
        .pending()
        .ok()?
        .get(sid)
        .filter(|r| r.grant.is_some())?
        .ticket
        .clone();
    consume(s, sid, &ticket).await.ok()
}
