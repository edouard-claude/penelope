//! Ce qu'un run demandera, montré avant son lancement (#545, #546) : chaque accès écrit
//! dans le workflow et ses sous-workflows, en face de ce que la politique en dit
//! aujourd'hui.
//!
//! Purement indicatif : rien ne relit cette liste pour autoriser un appel, et la lire ne
//! compte pas comme un usage des règles. Les gabarits ne sont pas rendus et les secrets
//! sont masqués.

use super::*;
use penelope_agent::{CallScope, ToolExecutor, VerdictLayer};
use penelope_hitl::PolicyRule;
use penelope_kernel::risk::PolicyWindow;
use penelope_workflow::access::{ANY_TOOL, Access, DELIVERY};

/// Longueur d'une opération affichée.
const OPERATION_CHARS: usize = 160;

/// Étape dont le modèle choisit librement les outils.
const OPEN: &str = "tout outil";

/// Une ligne de l'inventaire.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Declared {
    pub step: String,
    pub tool: String,
    pub operation: String,
    pub network: bool,
    /// Ce que la politique en dit aujourd'hui, en mots.
    pub state: String,
    /// Les règles du propriétaire qui portent sur cet outil.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
}

impl Declared {
    fn line(&self) -> String {
        format!(
            "- `{}` · {}{}{} · {}",
            self.step,
            self.tool,
            if self.operation.is_empty() {
                String::new()
            } else {
                format!(" `{}`", self.operation.replace('`', "'"))
            },
            if self.network { " · réseau" } else { "" },
            self.state
        )
    }
}

/// L'inventaire en texte, `max` lignes d'accès nommés au plus. Les étapes sans outil nommé
/// tiennent en une ligne ; vide quand le workflow n'a qu'elles, donc rien à annoncer.
pub fn inventory_text(items: &[Declared], max: usize) -> String {
    let (open, named): (Vec<_>, Vec<_>) = items.iter().partition(|d| d.tool == OPEN);
    if named.is_empty() {
        return String::new();
    }
    let mut lines: Vec<String> = named.iter().take(max).map(|d| d.line()).collect();
    if named.len() > max {
        lines.push(format!(
            "- … et {} autre(s) : `penelope wf show`",
            named.len() - max
        ));
    }
    if !open.is_empty() {
        lines.push(format!(
            "- {} étape(s) où le modèle choisit ses outils, règles à chaque appel",
            open.len()
        ));
    }
    lines.join("\n")
}

/// Un run qui vient de partir, avec l'inventaire de ses accès (`access`).
pub async fn started(d: &Context, run: &Run) -> anyhow::Result<Value> {
    let mut v = serde_json::to_value(run)?;
    if let Some(wf) = workflow_of(&d.services, run).await {
        // Le run est parti : un inventaire illisible ne doit pas passer pour un échec.
        v["access"] = json!(inventory(d, &wf).await.ok());
    }
    Ok(v)
}

/// Les accès de `wf` et de ses sous-workflows, chacun avec son état.
pub async fn inventory(d: &Context, wf: &Workflow) -> anyhow::Result<Vec<Declared>> {
    let s = &d.services;
    let os = s.platform.os_name();
    let rules: Vec<PolicyRule> = s
        .policies
        .active_rules()
        .await?
        .into_iter()
        // Une fenêtre de run ou de session ne vaut pas pour un run à venir.
        .filter(|r| r.window == PolicyWindow::Always)
        .collect();
    let mut seen = vec![wf.metadata.id.clone()];
    let mut todo: std::collections::VecDeque<(String, bool, Access)> = wf
        .access(os)
        .into_iter()
        .map(|a| (String::new(), wf.settings.autonomous, a))
        .collect();
    let mut out = Vec::new();
    while let Some((prefix, autonomous, mut access)) = todo.pop_front() {
        access.step = format!("{prefix}{}", access.step);
        let Some(id) = &access.workflow else {
            out.push(declared(d, &access, &rules, autonomous).await?);
            continue;
        };
        let child = s.workflows.get(id);
        out.push(Declared {
            step: access.step.clone(),
            tool: "workflow".into(),
            operation: id.clone(),
            network: false,
            state: match (&child, seen.contains(id)) {
                (None, _) => "introuvable".into(),
                (_, true) => "déjà détaillé".into(),
                _ => "détaillé ci-dessous".into(),
            },
            rules: Vec::new(),
        });
        if let Some(child) = child.filter(|_| !seen.contains(id)) {
            seen.push(id.clone());
            let autonomous = autonomous || child.settings.autonomous;
            for a in child.access(os).into_iter().rev() {
                todo.push_front((format!("{} › ", access.step), autonomous, a));
            }
        }
    }
    Ok(out)
}

async fn declared(
    d: &Context,
    a: &Access,
    rules: &[PolicyRule],
    autonomous: bool,
) -> anyhow::Result<Declared> {
    let about: Vec<&PolicyRule> = rules
        .iter()
        .filter(|r| {
            r.tool.as_deref().is_none_or(|t| t == a.tool)
                && (r.server.is_none() || r.server == penelope_agent::server_of(&a.tool))
        })
        .collect();
    let state = match a.tool.as_str() {
        ANY_TOOL => "outils choisis pendant le run, règles à chaque appel".to_string(),
        DELIVERY => "contrôles propres à la livraison".to_string(),
        _ => state(d, a, &about, autonomous).await?,
    };
    Ok(Declared {
        step: a.step.clone(),
        tool: match a.tool.as_str() {
            ANY_TOOL => OPEN.into(),
            DELIVERY => "livraison".into(),
            t => t.to_string(),
        },
        operation: operation(&a.args),
        network: a.network(),
        state,
        rules: match a.tool.as_str() {
            ANY_TOOL | DELIVERY => Vec::new(),
            _ => about.iter().map(|r| describe(r)).collect(),
        },
    })
}

fn describe(r: &PolicyRule) -> String {
    let on = r
        .arg_match
        .as_ref()
        .map(|p| format!(", {}", penelope_hitl::policy::describe_pattern(p)))
        .unwrap_or_default();
    penelope_observe::redact(&format!("{} : {}{on}", r.id, r.decision.as_str()))
}

/// Les arguments en une ligne courte, secrets masqués.
fn operation(args: &Value) -> String {
    let args = penelope_observe::redact_json(args);
    let text = match (&args, args["command"].as_str()) {
        (_, Some(command)) => match args["cwd"].as_str() {
            Some(cwd) => format!("{command} (dans {cwd})"),
            None => command.to_string(),
        },
        (Value::Object(o), _) if !o.is_empty() => args.to_string(),
        _ => String::new(),
    };
    let text = penelope_observe::redact(&text.split_whitespace().collect::<Vec<_>>().join(" "));
    match text.chars().count() > OPERATION_CHARS {
        true => format!(
            "{}…",
            text.chars().take(OPERATION_CHARS).collect::<String>()
        ),
        false => text,
    }
}

async fn state(
    d: &Context,
    a: &Access,
    about: &[&PolicyRule],
    autonomous: bool,
) -> anyhow::Result<String> {
    let workspaces = penelope_executor::executor::default_workspaces(&d.services);
    // Aucune session ni aucun run : seules les règles permanentes répondent.
    let exec = release::executor(d, "", None, workspaces);
    let info = exec.describe_call(&a.tool, &a.args).await;
    let scope = CallScope {
        session: "",
        run: None,
    };
    let v = scope.preview(&d.agent, &exec, &info, &a.args).await?;
    // Le mode « tout sauf le destructif » ne vaut pas dans un run autonome.
    let session_only = v.layer == VerdictLayer::SessionMode && autonomous;
    let planned = a.planned
        && v.decision == PolicyDecision::Ask
        && v.layer == VerdictLayer::Default
        && !(d.services.config.config().sandbox.shell_network && !a.network());
    let by_args = about.iter().any(|r| r.arg_match.is_some())
        || matches!(a.tool.as_str(), "shell_exec" | "config_set");
    let text = match (&v.layer, v.decision) {
        _ if planned => "couvert par la validation du workflow".to_string(),
        (VerdictLayer::Rule { id }, PolicyDecision::Auto) if !a.dynamic => {
            format!("autorisé par la règle {id}")
        }
        (_, PolicyDecision::Deny) if !a.dynamic || !by_args => "refusé".into(),
        _ if a.dynamic && by_args => "selon les arguments".into(),
        (VerdictLayer::Rule { id }, PolicyDecision::Auto) => {
            format!("autorisé par la règle {id}")
        }
        (_, PolicyDecision::Auto) if !session_only => "automatique".into(),
        (_, PolicyDecision::AskTwice) => "demandera deux fois".into(),
        _ => "demandera ton accord".into(),
    };
    Ok(text)
}
