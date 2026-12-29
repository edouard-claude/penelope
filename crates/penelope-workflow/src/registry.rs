//! Registre des workflows (§12.1) : `bundled` < `{data}/workflows/` <
//! `<workspace>/.penelope/workflows/`, un fichier `<id>.workflow.json`, surveillés à chaud.
//!
//! **Un fichier invalide est rejeté** et la version précédente reste active (§12.6).

use crate::model::Workflow;
use crate::validate::{Known, Report};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    Bundled,
    User,
    Workspace,
}

impl Scope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Scope::Bundled => "bundled",
            Scope::User => "user",
            Scope::Workspace => "workspace",
        }
    }
    pub fn priority(&self) -> u8 {
        match self {
            Scope::Bundled => 0,
            Scope::User => 1,
            Scope::Workspace => 2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub workflow: Workflow,
    pub scope: Scope,
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError {
    pub path: PathBuf,
    pub report: Report,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} :\n{}", self.path.display(), self.report.render())
    }
}

#[derive(Default)]
struct State {
    // Par identifiant, la dernière entrée est active. Conserver aussi les sources
    // masquées pour rétablir leur dernière version valide dès un retrait (#547).
    workflows: BTreeMap<String, Vec<Entry>>,
    errors: Vec<LoadError>,
    generation: u64,
}

/// Registre publié par génération.
#[derive(Clone, Default)]
pub struct WorkflowRegistry {
    state: Arc<RwLock<State>>,
    // Deux relectures ne doivent pas republier leurs résultats dans l'ordre inverse.
    reload: Arc<Mutex<()>>,
}

impl WorkflowRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Charge les workflows livrés.
    pub fn with_bundled(known: &Known) -> Self {
        let r = Self::new();
        {
            let mut g = r.state.write().unwrap_or_else(|p| p.into_inner());
            for w in crate::bundled::all() {
                let report = crate::validate::validate(&w, Some(&w.metadata.id), known);
                if report.is_valid() {
                    g.workflows.insert(
                        w.metadata.id.clone(),
                        vec![Entry {
                            workflow: w,
                            scope: Scope::Bundled,
                            path: None,
                        }],
                    );
                } else {
                    g.errors.push(LoadError {
                        path: PathBuf::from(format!("bundled/{}", w.metadata.id)),
                        report,
                    });
                }
            }
            g.generation = 1;
        }
        r
    }

    /// Réconcilie les sources du répertoire après une énumération complète (#547).
    /// Une source illisible ou invalide conserve sa dernière version valide.
    pub fn load_dir(&self, dir: &Path, scope: Scope, known: &Known) -> usize {
        self.try_load_dir(dir, scope, known).unwrap_or_default()
    }

    /// Une demande explicite de rafraîchissement doit signaler toute énumération
    /// incomplète au client, même si les anciennes définitions restent consultables.
    pub fn try_load_dir(&self, dir: &Path, scope: Scope, known: &Known) -> std::io::Result<usize> {
        let _reload = self.reload.lock().unwrap_or_else(|p| p.into_inner());
        let files = match read_directory(dir) {
            Ok(files) => files,
            Err(error) => {
                let mut g = self.state.write().unwrap_or_else(|p| p.into_inner());
                g.errors.retain(|e| e.path != dir);
                g.errors.push(load_error(dir, error.to_string()));
                return Err(error);
            }
        };
        let mut g = self.state.write().unwrap_or_else(|p| p.into_inner());
        g.errors
            .retain(|e| e.path != dir && e.path.parent() != Some(dir));
        let mut known = known.clone();
        g.workflows.retain(|id, sources| {
            sources.retain(|e| {
                e.scope != scope
                    || e.path
                        .as_ref()
                        .is_none_or(|path| path.parent() != Some(dir) || files.contains_key(path))
            });
            if sources.is_empty() {
                known.workflow_ids.remove(id);
            }
            !sources.is_empty()
        });

        // Les appels entre fichiers du même dossier se valident dans les deux sens
        // (#338). Le contenu lu une seule fois sert aussi à la publication.
        known.workflow_ids.extend(
            files
                .values()
                .filter_map(|file| Some(file.as_ref().ok()?.metadata.id.clone())),
        );
        let mut loaded = 0;
        for (path, file) in files {
            let workflow = match file {
                Ok(w) => w,
                Err(message) => {
                    g.errors.push(load_error(&path, message));
                    continue;
                }
            };
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let report =
                crate::validate::validate(&workflow, name.strip_suffix(".workflow.json"), &known);
            if !report.is_valid() {
                g.errors.push(LoadError { path, report });
                continue;
            }

            let sources = g.workflows.entry(workflow.metadata.id.clone()).or_default();
            sources.retain(|e| e.scope != scope || e.path.as_ref() != Some(&path));
            let index = sources.partition_point(|e| e.scope <= scope);
            if index == sources.len() {
                loaded += 1;
            }
            sources.insert(
                index,
                Entry {
                    workflow,
                    scope,
                    path: Some(path),
                },
            );
        }
        g.generation += 1;
        Ok(loaded)
    }

    pub fn get(&self, id: &str) -> Option<Workflow> {
        self.state
            .read()
            .ok()
            .and_then(|g| g.workflows.get(id)?.last().map(|e| e.workflow.clone()))
    }

    pub fn entry(&self, id: &str) -> Option<Entry> {
        self.state
            .read()
            .ok()
            .and_then(|g| g.workflows.get(id)?.last().cloned())
    }

    pub fn ids(&self) -> Vec<String> {
        self.state
            .read()
            .map(|g| g.workflows.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn all(&self) -> Vec<Entry> {
        self.state
            .read()
            .map(|g| {
                g.workflows
                    .values()
                    .filter_map(|v| v.last().cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn errors(&self) -> Vec<LoadError> {
        self.state
            .read()
            .map(|g| g.errors.clone())
            .unwrap_or_default()
    }

    pub fn generation(&self) -> u64 {
        self.state.read().map(|g| g.generation).unwrap_or(0)
    }

    /// Workflows lançables sur cet OS (§2.10).
    pub fn runnable_on(&self, os: &str) -> Vec<String> {
        self.all()
            .into_iter()
            .filter(|e| e.workflow.runs_on(os))
            .map(|e| e.workflow.metadata.id)
            .collect()
    }

    /// Écrit un workflow approuvé (§12.8).
    pub fn write(&self, dir: &Path, w: &Workflow, known: &Known) -> Result<PathBuf, String> {
        let report = crate::validate::validate(w, Some(&w.metadata.id), known);
        if !report.is_valid() {
            return Err(report.render());
        }
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{}.workflow.json", w.metadata.id));
        penelope_kernel::config::atomic_write(&path, w.to_json().as_bytes())
            .map_err(|e| e.to_string())?;
        Ok(path)
    }
}

fn read_directory(dir: &Path) -> std::io::Result<BTreeMap<PathBuf, Result<Workflow, String>>> {
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .ends_with(".workflow.json")
        {
            let path = entry.path();
            let workflow = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|raw| {
                    Workflow::from_json(&raw).map_err(|e| format!("JSON invalide : {e}"))
                });
            files.insert(path, workflow);
        }
    }
    Ok(files)
}

fn load_error(path: &Path, message: String) -> LoadError {
    LoadError {
        path: path.to_owned(),
        report: Report {
            issues: vec![crate::validate::Issue {
                path: "/".into(),
                message,
                severity: crate::validate::Severity::Error,
            }],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use serde_json::json;

    fn known() -> Known {
        Known {
            workflow_ids: [
                "deploy-generic",
                "ticket-to-deploy",
                "build-verify",
                "review",
                "backlog",
                "story",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            model_aliases: ["main", "fast", "reasoning", "code", "summarizer"]
                .into_iter()
                .map(String::from)
                .collect(),
            native_tools: Default::default(),
            mcp_tools: Default::default(),
            templates: Default::default(),
            max_depth: 3,
        }
    }

    fn sample(id: &str) -> Workflow {
        Workflow {
            metadata: Metadata {
                id: id.into(),
                name: id.into(),
                ..Default::default()
            },
            entry_step: "un".into(),
            settings: Settings::default(),
            start_condition: json!({"type":"always"}),
            steps: vec![Step {
                id: "un".into(),
                kind: "shell".into(),
                command: json!("echo ok"),
                transitions: vec![Transition::always(DONE)],
                ..Default::default()
            }],
        }
    }

    #[test]
    fn bundled_workflows_are_valid() {
        let r = WorkflowRegistry::with_bundled(&known());
        assert!(r.errors().is_empty(), "{:?}", r.errors());
        for id in [
            "build-verify",
            "review",
            "ticket-to-deploy",
            "deploy-generic",
            "story",
            "backlog",
        ] {
            assert!(r.get(id).is_some(), "workflow livré manquant : {id}");
        }
        // #425 : le code passe par une mission ; `tache` n'est plus livré.
        for id in crate::bundled::RETIRED {
            assert!(r.get(id).is_none(), "{id} ne doit plus être livré");
        }
    }

    #[test]
    fn user_files_override_bundled() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = sample("review");
        w.metadata.name = "Version maison".into();
        std::fs::write(dir.path().join("review.workflow.json"), w.to_json()).unwrap();

        let r = WorkflowRegistry::with_bundled(&known());
        assert_eq!(r.load_dir(dir.path(), Scope::User, &known()), 1);
        assert_eq!(r.get("review").unwrap().metadata.name, "Version maison");
        assert_eq!(r.entry("review").unwrap().scope, Scope::User);
        // #425 : un `tache` d'instance se charge toujours, même s'il n'est plus livré.
        std::fs::write(
            dir.path().join("tache.workflow.json"),
            sample("tache").to_json(),
        )
        .unwrap();
        r.load_dir(dir.path(), Scope::User, &known());
        assert_eq!(r.entry("tache").unwrap().scope, Scope::User);
    }

    #[test]
    fn removal_restores_the_latest_valid_hidden_source() {
        let r = WorkflowRegistry::with_bundled(&known());
        let user = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let mut w = sample("review");
        let u = r.write(user.path(), &w, &known()).unwrap();
        w.metadata.name = "Dépôt".into();
        let local = r.write(workspace.path(), &w, &known()).unwrap();
        r.load_dir(user.path(), Scope::User, &known());
        r.load_dir(workspace.path(), Scope::Workspace, &known());

        w.metadata.name = "Nouvelle version".into();
        r.write(user.path(), &w, &known()).unwrap();
        r.load_dir(user.path(), Scope::User, &known());
        assert_eq!(r.get("review").unwrap().metadata.name, "Dépôt");
        std::fs::write(&u, "{").unwrap();
        r.load_dir(user.path(), Scope::User, &known());
        std::fs::remove_file(local).unwrap();
        r.load_dir(workspace.path(), Scope::Workspace, &known());
        assert_eq!(r.get("review").unwrap().metadata.name, "Nouvelle version");
        assert_eq!(r.errors()[0].path, u);

        std::fs::remove_file(u).unwrap();
        r.load_dir(user.path(), Scope::User, &known());
        assert_eq!(r.entry("review").unwrap().scope, Scope::Bundled);
        assert!(r.errors().is_empty());
    }

    #[test]
    fn read_errors_do_not_count_as_deletions() {
        let r = WorkflowRegistry::new();
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("workflows");
        let path = r.write(&dir, &sample("test"), &known()).unwrap();
        r.load_dir(&dir, Scope::User, &known());
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        r.load_dir(&dir, Scope::User, &known());
        assert_eq!(r.errors()[0].path, path);
        assert!(r.get("test").is_some());

        let saved = root.path().join("archive");
        std::fs::rename(&dir, &saved).unwrap();
        r.load_dir(&dir, Scope::User, &known());
        assert!(r.errors().iter().any(|e| e.path == dir));
        assert!(r.get("test").is_some());

        std::fs::create_dir(&dir).unwrap();
        r.load_dir(&dir, Scope::User, &known());
        assert!(r.errors().is_empty());
        assert!(r.ids().is_empty());
    }

    /// CA 12 : un workflow invalide déposé par `scp` est rejeté avec un message précis ;
    /// l'ancienne version reste active.
    #[test]
    fn ca_12_3_invalid_file_is_rejected_and_previous_stays() {
        let dir = tempfile::tempdir().unwrap();
        let good = sample("demo");
        std::fs::write(dir.path().join("demo.workflow.json"), good.to_json()).unwrap();

        let r = WorkflowRegistry::new();
        assert_eq!(r.load_dir(dir.path(), Scope::User, &known()), 1);
        assert!(r.get("demo").is_some());
        let generation = r.generation();

        // Dépôt d'une version cassée : cible de transition inconnue.
        let mut bad = sample("demo");
        bad.steps[0].transitions = vec![Transition::always("etape_inexistante")];
        std::fs::write(dir.path().join("demo.workflow.json"), bad.to_json()).unwrap();

        assert_eq!(r.load_dir(dir.path(), Scope::User, &known()), 0);
        assert!(r.get("demo").is_some(), "l'ancienne version reste active");
        assert_eq!(
            r.get("demo").unwrap().steps[0].transitions[0].goto,
            DONE,
            "c'est bien l'ancienne définition"
        );
        assert_eq!(r.errors().len(), 1);
        let e = r.errors()[0].to_string();
        assert!(e.contains("cible inconnue"), "{e}");
        assert!(e.contains("/steps/0/transitions/0/goto"), "{e}");
        assert!(r.generation() > generation);
    }

    #[test]
    fn broken_json_is_reported_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("bon.workflow.json"),
            sample("bon").to_json(),
        )
        .unwrap();
        std::fs::write(dir.path().join("casse.workflow.json"), "{ pas du json").unwrap();
        let r = WorkflowRegistry::new();
        assert_eq!(r.load_dir(dir.path(), Scope::User, &known()), 1);
        assert_eq!(r.errors().len(), 1);
        assert!(r.errors()[0].to_string().contains("JSON invalide"));
    }

    #[test]
    fn id_must_match_the_file_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("autre-nom.workflow.json"),
            sample("demo").to_json(),
        )
        .unwrap();
        let r = WorkflowRegistry::new();
        assert_eq!(r.load_dir(dir.path(), Scope::User, &known()), 0);
        assert!(r.errors()[0].to_string().contains("nom du fichier"));
    }

    #[test]
    fn platform_filtering() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = sample("linux-only");
        w.metadata.platforms = vec!["linux".into()];
        std::fs::write(dir.path().join("linux-only.workflow.json"), w.to_json()).unwrap();
        let r = WorkflowRegistry::new();
        r.load_dir(dir.path(), Scope::User, &known());
        assert!(r.runnable_on("linux").contains(&"linux-only".to_string()));
        assert!(
            !r.runnable_on("macos").contains(&"linux-only".to_string()),
            "un workflow incompatible est chargé mais non lançable"
        );
        assert!(r.get("linux-only").is_some(), "il reste consultable");
    }

    #[test]
    fn write_refuses_invalid_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let r = WorkflowRegistry::new();
        let mut bad = sample("brouillon");
        bad.entry_step = "inexistante".into();
        assert!(r.write(dir.path(), &bad, &known()).is_err());
        assert!(!dir.path().join("brouillon.workflow.json").exists());

        let p = r.write(dir.path(), &sample("brouillon"), &known()).unwrap();
        assert!(p.exists());
    }

    /// #338 : un workflow qui en appelle un autre du même répertoire, rangé après lui, se
    /// charge du premier coup.
    #[test]
    fn a_workflow_may_call_a_sibling_loaded_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut caller = sample("appelant");
        caller.steps[0] = Step {
            id: caller.steps[0].id.clone(),
            kind: "workflow".into(),
            workflow_id: "zz-appele".into(),
            transitions: caller.steps[0].transitions.clone(),
            ..Default::default()
        };
        for w in [caller, sample("zz-appele")] {
            std::fs::write(
                dir.path().join(format!("{}.workflow.json", w.metadata.id)),
                w.to_json(),
            )
            .unwrap();
        }
        let r = WorkflowRegistry::with_bundled(&known());
        assert_eq!(r.load_dir(dir.path(), Scope::User, &known()), 2);
    }
}
