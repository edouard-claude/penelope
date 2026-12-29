//! Schéma des workflows (§12.2, §12.3, §12.4).

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DONE: &str = "$done";
pub const BLOCKED: &str = "$blocked";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub metadata: Metadata,
    #[serde(rename = "entryStep")]
    pub entry_step: String,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default = "default_start_condition", rename = "startCondition")]
    pub start_condition: Value,
    pub steps: Vec<Step>,
}

fn default_start_condition() -> Value {
    serde_json::json!({"type":"always"})
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Metadata {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub color: String,
    pub parameters: Vec<Parameter>,
    /// `macos`, `linux`, `windows` (§2.10).
    pub platforms: Vec<String>,
    /// Configuration propre au workflow (`settings.tracker` du §12.10, par exemple).
    pub config: Value,
}

impl Default for Metadata {
    fn default() -> Self {
        Metadata {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            version: "1.0.0".into(),
            color: "#3b82f6".into(),
            parameters: Vec::new(),
            platforms: Vec::new(),
            config: Value::Null,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Parameter {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub required: bool,
    pub default: Option<Value>,
    pub description: String,
}

impl Default for Parameter {
    fn default() -> Self {
        Parameter {
            id: String::new(),
            label: String::new(),
            kind: "string".into(),
            required: false,
            default: None,
            description: String::new(),
        }
    }
}

/// `settings.workspace` d'un run qui travaille dans son propre worktree git (#397).
pub const WORKTREE: &str = "worktree";
/// Le paramètre qui nomme le dépôt d'un run `worktree`.
pub const WORKTREE_REPO: &str = "repo";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    #[serde(rename = "watchAfterMs", skip_serializing_if = "Option::is_none")]
    pub watch_after_ms: Option<u64>,
    #[serde(rename = "maxIterations")]
    pub max_iterations: u32,
    pub budget: Budget,
    pub concurrency: Concurrency,
    /// `ephemeral`, `worktree` (un worktree git par run, #397) ou `persistent:<nom>`.
    pub workspace: String,
    /// Outil du tracker, pour les workflows livrés (§12.10).
    pub tracker: String,
    pub deploy_workflow: String,
    /// Formulaires des étapes `user` (`input: "form:<id>"`) : JSON Schema d'objet, un champ
    /// par écran sur Telegram.
    pub forms: std::collections::BTreeMap<String, Value>,
    /// Run autonome (#546) : aucun droit supplémentaire, même pour les sous-runs.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub autonomous: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            max_iterations: 40,
            budget: Budget::default(),
            concurrency: Concurrency::default(),
            workspace: "ephemeral".into(),
            tracker: String::new(),
            deploy_workflow: String::new(),
            forms: Default::default(),
            autonomous: false,
            watch_after_ms: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Budget {
    #[serde(rename = "maxUsd")]
    pub max_usd: f64,
    #[serde(rename = "maxTokens")]
    pub max_tokens: u64,
    #[serde(rename = "maxWallMs")]
    pub max_wall_ms: u64,
    /// Tokens servis depuis le cache, comptés à part des tokens facturés (#337) ; 0 : sans
    /// plafond.
    #[serde(rename = "maxCachedTokens", skip_serializing_if = "is_zero")]
    pub max_cached_tokens: u64,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl Default for Budget {
    fn default() -> Self {
        Budget {
            max_usd: 5.0,
            max_tokens: 2_000_000,
            max_wall_ms: 7_200_000,
            max_cached_tokens: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Concurrency {
    #[serde(rename = "maxConcurrent")]
    pub max_concurrent: u32,
    /// `parallel` | `hold` | `coalesce` | `drop`.
    pub admission: String,
}

impl Default for Concurrency {
    fn default() -> Self {
        Concurrency {
            max_concurrent: 1,
            admission: "hold".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Plan,
    Build,
    Verification,
    Waiting,
    Deploy,
    Done,
}

impl Phase {
    pub fn as_str(&self) -> &'static str {
        match self {
            Phase::Plan => "plan",
            Phase::Build => "build",
            Phase::Verification => "verification",
            Phase::Waiting => "waiting",
            Phase::Deploy => "deploy",
            Phase::Done => "done",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub phase: Phase,
    #[serde(rename = "subGroup")]
    pub sub_group: String,
    pub transitions: Vec<Transition>,
    pub budget: Option<Budget>,
    pub retry: Option<Retry>,
    #[serde(rename = "timeoutMs")]
    pub timeout_ms: Option<u64>,
    /// Alias de modèle.
    pub model: String,

    // --- agent / sub_agent ---
    #[serde(rename = "agentId")]
    pub agent_id: String,
    #[serde(rename = "subAgentType")]
    pub sub_agent_type: String,
    pub prompt: String,
    #[serde(rename = "nudgePrompt")]
    pub nudge_prompt: String,
    pub tools: Vec<String>,
    #[serde(rename = "outputSchema")]
    pub output_schema: Option<Value>,
    /// `agent` : `run` (défaut, la session du run) ou `fresh` : une session neuve par
    /// visite, qui ne voit ni la conversation du propriétaire ni les échanges des autres
    /// étapes, seulement sa consigne et les sorties rendues avant elle (#191).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub context: String,
    /// `agent`, `sub_agent` : appels au modèle d'un tour de l'étape, avant le tour de
    /// reprise (#337) ; absent : `workflows.step_max_calls`.
    #[serde(
        rename = "maxCalls",
        alias = "max_calls",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_calls: Option<u32>,
    /// Tours de reprise accordés à une étape arrivée au plafond sans `step_done()` (#337) ;
    /// absent : `workflows.step_max_turns`.
    #[serde(
        rename = "maxTurns",
        alias = "max_turns",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_turns: Option<u32>,

    // --- shell ---
    /// Chaîne, ou table par OS (`unix`, `macos`, `linux`, `windows`), §2.10.
    pub command: Value,
    pub cwd: String,
    #[serde(rename = "successExitCodes")]
    pub success_exit_codes: Vec<i32>,
    /// `shell` : la commande a besoin du réseau (clone, push, déploiement, dépendances).
    /// Déclaré dans le workflow, montré dans l'aperçu validé au lancement (issue #106).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub network: bool,
    /// `shell` : citer les valeurs substituées pour le shell. Vrai par défaut (issue #154) ;
    /// `false` pour le gabarit rare qui met une **liste d'arguments** dans une variable,
    /// où la citation ferait un seul argument de plusieurs.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub quote: bool,

    // --- tool ---
    pub tool: String,
    pub args: Value,

    // --- user ---
    pub template: String,
    pub choices: Vec<String>,
    /// `none` | `text` | `form:<schema>`.
    pub input: String,

    // --- parallel ---
    pub children: Vec<Step>,
    #[serde(rename = "maxConcurrency")]
    pub max_concurrency: Option<u32>,

    // --- workflow ---
    #[serde(rename = "workflowId")]
    pub workflow_id: String,
    pub params: Value,

    // --- foreach (#338) ---
    /// La liste à dérouler : un tableau, `{"file": …}`, `{"step": …, "path": …}` ou
    /// `{"tool": …, "args": …, "path": …}`, avec `filter` et `sortBy` optionnels. Figée
    /// au premier passage dans l'état du run.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub items: Value,
    /// `stop` (défaut), `skip` ou `retry:N` : ce que fait l'échec d'un élément.
    #[serde(
        rename = "onError",
        alias = "on_error",
        skip_serializing_if = "String::is_empty"
    )]
    pub on_error: String,
    /// Un point d'arrêt (validation du propriétaire) tous les N éléments faits.
    #[serde(
        rename = "pauseEvery",
        alias = "pause_every",
        skip_serializing_if = "Option::is_none"
    )]
    pub pause_every: Option<u32>,
    /// Un point d'arrêt après un élément qui remplit ce filtre : `{"changes": "epic"}`
    /// (le suivant change de valeur), ou une condition sur `{item, next}`.
    #[serde(
        rename = "pauseAfter",
        alias = "pause_after",
        skip_serializing_if = "Value::is_null"
    )]
    pub pause_after: Value,
    /// Libellé d'un élément sur les cartes : gabarit (`{{item.name}}`) ; défaut : son
    /// `title`, `name` ou `label`.
    #[serde(rename = "itemLabel", skip_serializing_if = "String::is_empty")]
    pub item_label: String,
    /// Le nom d'un élément dans le suivi (`story 12/53`) ; défaut : `élément`.
    #[serde(rename = "itemNoun", skip_serializing_if = "String::is_empty")]
    pub item_noun: String,
    /// Plafonds propres au sous-run de chaque élément.
    #[serde(rename = "itemBudget", skip_serializing_if = "Option::is_none")]
    pub item_budget: Option<Budget>,

    // --- wait ---
    pub on: Value,

    // --- verify ---
    #[serde(rename = "criteriaKey")]
    pub criteria_key: String,
    pub verifier: String,
    pub checks: Vec<Value>,

    // --- delivery ---
    /// `delivery` : `pull_request` (PR vers la branche de développement), `ci` (verdict de
    /// la CI du projet) ou `e2e` (vérification externe de l'environnement de dev), #192 ;
    /// `prod_report` (bilan vérifié) ou `prod_pull_request` (PR dev → prod approuvée), #193.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub delivery: String,
}

/// Défaut de [`Step::quote`] : citer (issue #154). Une fonction, parce que `serde` ne sait
/// pas donner `true` comme défaut d'un booléen.
fn yes() -> bool {
    true
}

/// `quote` n'est écrit que lorsqu'il s'écarte du défaut : un workflow n'a pas à porter une
/// propriété qu'il ne demande pas.
fn is_yes(v: &bool) -> bool {
    *v
}

impl Default for Step {
    fn default() -> Self {
        Step {
            id: String::new(),
            name: String::new(),
            kind: "agent".into(),
            phase: Phase::Build,
            sub_group: String::new(),
            transitions: Vec::new(),
            budget: None,
            retry: None,
            quote: true,
            timeout_ms: None,
            model: String::new(),
            agent_id: String::new(),
            sub_agent_type: String::new(),
            prompt: String::new(),
            nudge_prompt: String::new(),
            tools: Vec::new(),
            output_schema: None,
            context: String::new(),
            max_calls: None,
            max_turns: None,
            command: Value::Null,
            cwd: String::new(),
            success_exit_codes: vec![0],
            network: false,
            tool: String::new(),
            args: Value::Null,
            template: String::new(),
            choices: Vec::new(),
            input: "none".into(),
            children: Vec::new(),
            max_concurrency: None,
            workflow_id: String::new(),
            params: Value::Null,
            items: Value::Null,
            on_error: String::new(),
            pause_every: None,
            pause_after: Value::Null,
            item_label: String::new(),
            item_noun: String::new(),
            item_budget: None,
            on: Value::Null,
            criteria_key: "criteria".into(),
            verifier: String::new(),
            checks: Vec::new(),
            delivery: String::new(),
        }
    }
}

/// Référence littérale fournie par l'auteur du workflow (#550).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputCheck {
    #[serde(rename = "type")]
    kind: String,
    pub case: String,
    #[serde(default)]
    pub pointer: String,
    pub expected: Value,
}

impl Step {
    /// Les contrôles de sortie forment une étape pure. Ils n'empruntent ni la
    /// commande de la session ni les critères modifiables par le modèle.
    pub fn output_checks(&self) -> Result<Option<Vec<OutputCheck>>, String> {
        if !self.checks.iter().any(|c| c["type"] == "output_equals") {
            return Ok(None);
        }
        if self.kind != "verify" || !self.verifier.is_empty() {
            return Err("`output_equals` exige une étape `verify` sans modèle".into());
        }
        let mut checks = Vec::new();
        for (i, c) in self.checks.iter().enumerate() {
            let check: OutputCheck = serde_json::from_value(c.clone())
                .map_err(|e| format!("contrôle {} : attendu `output_equals` ({e})", i + 1))?;
            if check.kind != "output_equals"
                || check.case.trim().is_empty()
                || (!check.pointer.is_empty() && !check.pointer.starts_with('/'))
                || check.expected.is_null()
            {
                return Err(format!(
                    "contrôle {} : préciser un cas, un pointeur JSON valide et une référence non nulle",
                    i + 1
                ));
            }
            checks.push(check);
        }
        Ok(Some(checks))
    }

    /// Commande effective pour l'OS courant (§2.10).
    pub fn command_for_os(&self, os: &str) -> Option<String> {
        match &self.command {
            Value::String(s) => Some(s.clone()),
            Value::Object(m) => {
                // La clé la plus spécifique gagne.
                for key in [os, unix_family(os)] {
                    if key.is_empty() {
                        continue;
                    }
                    if let Some(Value::String(s)) = m.get(key) {
                        return Some(s.clone());
                    }
                }
                None
            }
            _ => None,
        }
    }
}

fn unix_family(os: &str) -> &'static str {
    match os {
        "macos" | "linux" | "freebsd" => "unix",
        _ => "",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Retry {
    pub max: u32,
    #[serde(rename = "backoffMs")]
    pub backoff_ms: u64,
}

impl Default for Retry {
    fn default() -> Self {
        Retry {
            max: 0,
            backoff_ms: 1000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    /// Étape cible, `$done` ou `$blocked`.
    pub goto: String,
    #[serde(default = "default_condition")]
    pub condition: Value,
    /// Marque d'échappement d'un sous-groupe (§12.7, sémantique OpenFox).
    #[serde(default)]
    pub tag: String,
}

fn default_condition() -> Value {
    serde_json::json!({"type":"always"})
}

impl Transition {
    pub fn always(goto: &str) -> Transition {
        Transition {
            goto: goto.to_string(),
            condition: default_condition(),
            tag: String::new(),
        }
    }
    pub fn on_result(goto: &str, result: &str) -> Transition {
        Transition {
            goto: goto.to_string(),
            condition: serde_json::json!({"type":"step_result","result":result}),
            tag: String::new(),
        }
    }
    pub fn is_always(&self) -> bool {
        self.condition.get("type").and_then(|t| t.as_str()) == Some("always")
    }
}

/// Résultat d'une étape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepResult {
    Success,
    Failure,
    Completed,
    Error,
    Passed,
    Failed,
    Partial,
    Blocked,
    Fired,
    Timeout,
    /// Choix d'un utilisateur : le libellé est le résultat.
    Choice(String),
}

impl StepResult {
    pub fn as_str(&self) -> &str {
        match self {
            StepResult::Success => "success",
            StepResult::Failure => "failure",
            StepResult::Completed => "completed",
            StepResult::Error => "error",
            StepResult::Passed => "passed",
            StepResult::Failed => "failed",
            StepResult::Partial => "partial",
            StepResult::Blocked => "blocked",
            StepResult::Fired => "fired",
            StepResult::Timeout => "timeout",
            StepResult::Choice(s) => s,
        }
    }
    pub fn parse(s: &str) -> StepResult {
        match s {
            "success" => StepResult::Success,
            "failure" => StepResult::Failure,
            "completed" => StepResult::Completed,
            "error" => StepResult::Error,
            "passed" => StepResult::Passed,
            "failed" => StepResult::Failed,
            "partial" => StepResult::Partial,
            "blocked" => StepResult::Blocked,
            "fired" => StepResult::Fired,
            "timeout" => StepResult::Timeout,
            other => StepResult::Choice(other.to_string()),
        }
    }
    pub fn is_ok(&self) -> bool {
        matches!(
            self,
            StepResult::Success | StepResult::Completed | StepResult::Passed | StepResult::Fired
        )
    }
}

/// Une source unique pour la validation du JSON et l'aiguillage exhaustif du pilote.
macro_rules! step_kinds {
    ($($kind:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum StepKind { $($kind),+ }
        pub const STEP_KINDS:&[&str]=&[$($name),+];
        impl<'a> TryFrom<&'a str> for StepKind {
            type Error=&'a str;
            fn try_from(raw:&'a str)->Result<Self,Self::Error>{
                match raw { $($name=>Ok(Self::$kind),)+ other=>Err(other) }
            }
        }
    };
}

step_kinds! {
    Agent=>"agent", SubAgent=>"sub_agent", Shell=>"shell", Tool=>"tool",
    User=>"user", Parallel=>"parallel", Workflow=>"workflow", ForEach=>"foreach",
    Wait=>"wait", Verify=>"verify", Delivery=>"delivery", Mission=>"mission",
}

/// Types autorisés comme enfants d'un `parallel` (§12.6).
pub const PARALLEL_CHILD_KINDS: &[&str] = &["sub_agent", "shell", "tool"];

impl Workflow {
    pub fn from_json(raw: &str) -> Result<Workflow, String> {
        serde_json::from_str(raw).map_err(|e| e.to_string())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn step(&self, id: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.id == id)
    }

    pub fn step_ids(&self) -> Vec<String> {
        self.steps.iter().map(|s| s.id.clone()).collect()
    }

    /// Le workflow peut-il tourner sur cet OS ? (§2.10)
    pub fn runs_on(&self, os: &str) -> bool {
        self.metadata.platforms.is_empty() || self.metadata.platforms.iter().any(|p| p == os)
    }

    /// Graphe texte, pour l'aperçu Telegram (§12.8, template `workflow_preview`).
    pub fn render_graph(&self) -> String {
        let mut s = String::new();
        for st in &self.steps {
            s.push_str(&format!(
                "{} [{}] ({}){}\n",
                st.id,
                st.kind,
                st.phase.as_str(),
                if st.network { " · réseau" } else { "" }
            ));
            // L’aperçu décrit la portée déclarée, sans interpoler les entrées du run.
            match st.kind.as_str() {
                "shell" => {
                    let cwd = if st.cwd.is_empty() {
                        "{{workdir}}"
                    } else {
                        &st.cwd
                    };
                    s.push_str(&format!(
                        "    {} · dossier {} · substitutions {}\n",
                        penelope_observe::redact_json(&st.command),
                        penelope_observe::redact(cwd),
                        if st.quote {
                            "citées"
                        } else {
                            "brutes, hors préautorisation"
                        }
                    ));
                }
                "tool" => s.push_str(&format!("    {} · règles à chaque appel\n", st.tool)),
                "agent" | "sub_agent" if !st.tools.is_empty() => s.push_str(&format!(
                    "    outils proposés (soumis aux règles) : {}\n",
                    st.tools.join(", ")
                )),
                "parallel" | "verify" | "foreach" | "mission" => {
                    for a in st.access(std::env::consts::OS) {
                        let what = a.workflow.as_ref().unwrap_or(&a.tool);
                        s.push_str(&format!(
                            "    {} · {what} {}\n",
                            a.step,
                            penelope_observe::redact_json(&a.args)
                        ));
                    }
                }
                _ => {}
            }
            for t in &st.transitions {
                let cond = t
                    .condition
                    .get("type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("always");
                s.push_str(&format!("    --{cond}--> {}\n", t.goto));
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn minimal() -> Workflow {
        Workflow {
            metadata: Metadata {
                id: "demo".into(),
                name: "Démonstration".into(),
                ..Default::default()
            },
            entry_step: "un".into(),
            settings: Settings::default(),
            start_condition: json!({"type":"always"}),
            steps: vec![Step {
                id: "un".into(),
                kind: "shell".into(),
                command: json!("echo bonjour"),
                transitions: vec![Transition::always(DONE)],
                ..Default::default()
            }],
        }
    }

    #[test]
    fn json_roundtrip() {
        let w = minimal();
        let back = Workflow::from_json(&w.to_json()).unwrap();
        assert_eq!(back, w);
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let raw = r#"{"metadata":{"id":"x"},"entryStep":"a","steps":[],"inconnu":1}"#;
        assert!(Workflow::from_json(raw).unwrap_err().contains("inconnu"));
    }

    #[test]
    fn os_specific_commands() {
        let mut s = Step {
            command: json!({"unix":"go test ./...","windows":"go test ./..."}),
            ..Default::default()
        };
        assert_eq!(s.command_for_os("macos").as_deref(), Some("go test ./..."));
        assert_eq!(
            s.command_for_os("windows").as_deref(),
            Some("go test ./...")
        );

        // La clé la plus spécifique gagne.
        s.command = json!({"unix":"générique","macos":"spécifique"});
        assert_eq!(s.command_for_os("macos").as_deref(), Some("spécifique"));
        assert_eq!(s.command_for_os("linux").as_deref(), Some("générique"));

        // Absence de commande pour l'OS courant.
        s.command = json!({"windows":"x"});
        assert!(s.command_for_os("macos").is_none());

        // Chaîne simple.
        s.command = json!("make build");
        assert_eq!(s.command_for_os("linux").as_deref(), Some("make build"));
    }

    #[test]
    fn platform_gating() {
        let mut w = minimal();
        assert!(w.runs_on("macos"), "sans `platforms`, tout OS est permis");
        w.metadata.platforms = vec!["linux".into()];
        assert!(!w.runs_on("macos"));
        assert!(w.runs_on("linux"));
    }

    #[test]
    fn step_results_roundtrip() {
        for r in [
            StepResult::Success,
            StepResult::Failure,
            StepResult::Completed,
            StepResult::Passed,
            StepResult::Partial,
            StepResult::Fired,
            StepResult::Timeout,
        ] {
            assert_eq!(StepResult::parse(r.as_str()), r);
        }
        assert_eq!(
            StepResult::parse("Déployer"),
            StepResult::Choice("Déployer".into())
        );
        assert!(StepResult::Success.is_ok());
        assert!(!StepResult::Failure.is_ok());
    }

    #[test]
    fn defaults_follow_the_prd() {
        let s = Settings::default();
        assert_eq!(s.max_iterations, 40);
        assert_eq!(s.budget.max_usd, 5.0);
        assert_eq!(s.budget.max_tokens, 2_000_000);
        assert_eq!(s.budget.max_wall_ms, 7_200_000);
        assert_eq!(s.concurrency.max_concurrent, 1);
        assert_eq!(s.concurrency.admission, "hold");
        assert_eq!(s.workspace, "ephemeral");
    }

    #[test]
    fn graph_rendering_lists_steps_and_transitions() {
        let g = minimal().render_graph();
        assert!(g.contains("un [shell] (build)"));
        assert!(g.contains("--always--> $done"));
    }

    #[test]
    fn transitions_helpers() {
        assert!(Transition::always("x").is_always());
        assert!(!Transition::on_result("x", "success").is_always());
    }
}
