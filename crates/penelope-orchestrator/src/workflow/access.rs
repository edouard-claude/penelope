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
use penelope_workflow::access::{ANY_TOOL, Access, DEFAULT_TOOLS, DELIVERY};

/// Longueur d'une opération sur une carte ; la RPC et la CLI la donnent entière.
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
    fn head(&self) -> String {
        let network = if self.network { " · réseau" } else { "" };
        format!(
            "- `{}` · {}{network} · {}",
            self.step, self.tool, self.state
        )
    }

    /// Sur une ligne, l'opération coupée si besoin et disant de combien.
    fn line(&self) -> String {
        if self.operation.is_empty() {
            return self.head();
        }
        let flat = self.operation.replace('\n', " ⏎ ").replace('`', "'");
        let hidden = flat.chars().count().saturating_sub(OPERATION_CHARS);
        let shown: String = flat.chars().take(OPERATION_CHARS).collect();
        match hidden {
            0 => format!("{}\n  `{shown}`", self.head()),
            n => format!(
                "{}\n  `{shown}` … [{n} caractères non affichés]",
                self.head()
            ),
        }
    }

    fn cut(&self) -> bool {
        self.operation.replace('\n', " ⏎ ").chars().count() > OPERATION_CHARS
    }

    fn whole(&self) -> String {
        let operation = self.operation.replace("```", "ʼʼʼ");
        format!("{}\n```\n{operation}\n```", self.head())
    }
}

/// L'inventaire pour une carte : un texte borné, et l'inventaire entier dès que ce texte en
/// cache une partie. Le propriétaire ne valide jamais une opération qu'il ne peut pas lire.
#[derive(Debug, Default, PartialEq)]
pub struct Summary {
    pub text: String,
    pub whole: Option<String>,
}

/// Résume l'inventaire en `max` caractères environ. Les étapes sans outil nommé tiennent en
/// une ligne ; vide quand le workflow n'a qu'elles, donc rien à annoncer.
pub fn inventory_summary(items: &[Declared], max: usize) -> Summary {
    let (open, named): (Vec<_>, Vec<_>) = items.iter().partition(|d| d.tool == OPEN);
    if named.is_empty() {
        return Summary::default();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut size = 0;
    for d in &named {
        let line = d.line();
        size += line.chars().count();
        if size > max && !lines.is_empty() {
            break;
        }
        lines.push(line);
    }
    let left = named.len() - lines.len();
    let hidden = left > 0 || named.iter().any(|d| d.cut());
    if left > 0 {
        lines.push(format!("- … et {left} autre(s) accès non affiché(s)"));
    }
    if !open.is_empty() {
        lines.push(format!(
            "- {} étape(s) où le modèle choisit ses outils, règles à chaque appel",
            open.len()
        ));
    }
    Summary {
        text: lines.join("\n"),
        whole: hidden.then(|| {
            let all: Vec<String> = items.iter().map(Declared::whole).collect();
            all.join("\n\n")
        }),
    }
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
            out.extend(declared(d, &access, &rules, autonomous).await?);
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
) -> anyhow::Result<Vec<Declared>> {
    let row = |tool: &str, state: &str| Declared {
        step: a.step.clone(),
        tool: tool.to_string(),
        operation: operation(&a.args),
        network: a.tool == DELIVERY,
        state: state.to_string(),
        rules: Vec::new(),
    };
    match a.tool.as_str() {
        ANY_TOOL => Ok(vec![row(
            OPEN,
            "outils choisis pendant le run, règles à chaque appel",
        )]),
        DELIVERY => Ok(vec![row("livraison", "contrôles propres à la livraison")]),
        // Les outils du type de sous-agent, groupés par état : une ligne par outil noierait
        // les accès écrits.
        DEFAULT_TOOLS => {
            let kind = a.args["agent"].as_str().unwrap_or_default();
            let mut out: Vec<Declared> = Vec::new();
            for tool in step_agent::default_tools(&d.services, kind) {
                let offered = Access {
                    tool,
                    args: json!({}),
                    ..a.clone()
                };
                let one = call(d, &offered, rules, autonomous).await?;
                match out.iter_mut().find(|g| g.state == one.state) {
                    Some(group) => {
                        group.operation.push_str(&format!(", {}", one.tool));
                        group.rules.extend(one.rules);
                    }
                    None => out.push(Declared {
                        tool: "outils du sous-agent".into(),
                        operation: one.tool,
                        ..one
                    }),
                }
            }
            for group in &mut out {
                group.rules.sort();
                group.rules.dedup();
            }
            Ok(out)
        }
        _ => Ok(vec![call(d, a, rules, autonomous).await?]),
    }
}

/// Un appel nommé, lu comme le lira la politique : l'outil et les arguments que vise un
/// `tool_call`, pas l'enveloppe.
async fn call(
    d: &Context,
    a: &Access,
    rules: &[PolicyRule],
    autonomous: bool,
) -> anyhow::Result<Declared> {
    let workspaces = penelope_executor::executor::default_workspaces(&d.services);
    // Aucune session ni aucun run : seules les règles permanentes répondent.
    let exec = release::executor(d, "", None, workspaces);
    let info = exec.describe_call(&a.tool, &a.args).await;
    let args = penelope_agent::effective_arguments(&a.tool, &a.args);
    let tool = info.effective_name.clone();
    let server = penelope_agent::server_of(&tool);
    let about: Vec<&PolicyRule> = rules
        .iter()
        .filter(|r| {
            r.tool.as_deref().is_none_or(|t| t == tool)
                && (r.server.is_none() || r.server == server)
        })
        .collect();
    let scope = CallScope {
        session: "",
        run: None,
    };
    let v = scope.preview(&d.agent, &exec, &info, &args).await?;
    let declared_network = penelope_agent::wants_network(&tool, &args);
    let open_network = tool == "shell_exec" && d.services.config.config().sandbox.shell_network;
    // Le mode « tout sauf le destructif » ne vaut pas dans un run autonome.
    let session_only = v.layer == VerdictLayer::SessionMode && autonomous;
    let planned = a.planned
        && v.decision == PolicyDecision::Ask
        && v.layer == VerdictLayer::Default
        && (declared_network || !open_network);
    // L'outil visé, ou ce qui en décide, n'est connu qu'à l'appel.
    let by_args = about.iter().any(|r| r.arg_match.is_some())
        || matches!(tool.as_str(), "shell_exec" | "config_set" | "tool_call")
        || tool.contains("{{");
    let state = match (&v.layer, v.decision) {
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
    Ok(Declared {
        step: a.step.clone(),
        tool: penelope_observe::redact(&tool),
        operation: operation(&args),
        network: declared_network || open_network,
        state,
        rules: about.iter().map(|r| describe(r)).collect(),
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

/// L'opération entière, retours à la ligne compris, secrets masqués.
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
    penelope_observe::redact(&text)
}
