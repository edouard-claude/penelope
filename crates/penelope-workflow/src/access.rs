//! Ce qu'un workflow demandera à faire (#545, #546) : ses commandes, ses appels d'outils,
//! ses contrôles et ses sous-workflows, tels qu'ils sont écrits. La lecture ne rend aucun
//! gabarit : les valeurs du run n'y entrent pas.
//!
//! C'est une description, jamais une autorisation. La politique décide à chaque appel.

use crate::foreach::Source;
use crate::model::{Step, StepKind, Workflow};
use serde_json::{Value, json};

/// Tous les outils ouverts à l'étape : aucun n'est nommé d'avance.
pub const ANY_TOOL: &str = "*";
/// Un sous-agent sans liste d'outils : ceux de son type (`args.agent`), en lecture à défaut.
pub const DEFAULT_TOOLS: &str = "outils par défaut";
/// Une livraison Git, qui a ses propres contrôles.
pub const DELIVERY: &str = "delivery";

/// Un accès déclaré par une étape.
#[derive(Debug, Clone, PartialEq)]
pub struct Access {
    /// L'étape, avec celle qui la contient (`tests/unitaires`).
    pub step: String,
    /// L'outil appelé, [`ANY_TOOL`] ou [`DELIVERY`] ; vide pour un sous-workflow.
    /// `tool_call` y reste tel quel : c'est l'exécuteur qui sait ce qu'il vise.
    pub tool: String,
    /// Arguments écrits dans le workflow, gabarits compris.
    pub args: Value,
    /// Les arguments ne sont connus qu'au moment de l'appel.
    pub dynamic: bool,
    /// Étape `shell` : la validation du plan répond à la demande par défaut.
    pub planned: bool,
    /// Le sous-workflow lancé.
    pub workflow: Option<String>,
}

impl Access {
    fn call(step: &str, tool: &str, args: Value) -> Access {
        Access {
            step: step.to_string(),
            tool: tool.to_string(),
            dynamic: args.to_string().contains("{{"),
            args,
            planned: false,
            workflow: None,
        }
    }

    /// Un outil proposé au modèle, qui choisira ses arguments.
    fn offered(step: &str, tool: &str) -> Access {
        Access {
            dynamic: true,
            ..Access::call(step, tool, json!({}))
        }
    }

    /// Les outils d'un sous-agent de type `kind` : les siens, ou ceux de son type.
    fn sub_agent(step: &str, kind: &str, tools: &[String]) -> Vec<Access> {
        if tools.is_empty() {
            return vec![Access {
                dynamic: true,
                ..Access::call(step, DEFAULT_TOOLS, json!({"agent": kind}))
            }];
        }
        tools
            .iter()
            // Un sous-agent n'en lance pas d'autre (#367).
            .filter(|t| t.as_str() != "sub_agent_spawn")
            .map(|t| Access::offered(step, t))
            .collect()
    }
}

impl Step {
    /// Les accès de cette étape sur `os`, enfants et contrôles compris.
    pub fn access(&self, os: &str) -> Vec<Access> {
        let mut out = Vec::new();
        collect(self, "", os, &mut out);
        out
    }
}

impl Workflow {
    /// Les accès de toutes les étapes sur `os`, enfants et contrôles compris.
    pub fn access(&self, os: &str) -> Vec<Access> {
        self.steps.iter().flat_map(|s| s.access(os)).collect()
    }
}

fn collect(step: &Step, parent: &str, os: &str, out: &mut Vec<Access>) {
    let id = match parent {
        "" => step.id.clone(),
        p => format!("{p}/{}", step.id),
    };
    let shell = |command: Value, network: bool, planned: bool| {
        let mut args = json!({"command": command, "network": network});
        if !step.cwd.is_empty() {
            args["cwd"] = json!(step.cwd);
        }
        Access {
            planned,
            ..Access::call(&id, "shell_exec", args)
        }
    };
    match StepKind::try_from(step.kind.as_str()) {
        Ok(StepKind::Shell) => {
            if let Some(command) = step.command_for_os(os) {
                let planned = step.quote || !command.contains("{{");
                out.push(shell(json!(command), step.network, planned));
            }
        }
        Ok(StepKind::Tool) => out.push(Access::call(&id, &step.tool, step.args.clone())),
        Ok(StepKind::SubAgent) => {
            out.extend(Access::sub_agent(&id, &step.sub_agent_type, &step.tools));
        }
        Ok(StepKind::Agent) => {
            if step.tools.is_empty() {
                out.push(Access::offered(&id, ANY_TOOL));
            }
            out.extend(step.tools.iter().map(|t| Access::offered(&id, t)));
        }
        Ok(StepKind::Verify) => {
            for check in &step.checks {
                match check["type"].as_str().unwrap_or_default() {
                    "tool" => out.push(Access::call(
                        &id,
                        check["tool"].as_str().unwrap_or_default(),
                        check["args"].clone(),
                    )),
                    // La commande vient du plan ou du dépôt.
                    "project_tests" => out.push(Access::offered(&id, "shell_exec")),
                    _ => {
                        let probe = Step {
                            command: check["command"].clone(),
                            ..Default::default()
                        };
                        if let Some(command) = probe.command_for_os(os) {
                            let mut args = json!({"command": command, "network": false});
                            if let Some(cwd) = check["cwd"].as_str() {
                                args["cwd"] = json!(cwd);
                            }
                            out.push(Access {
                                planned: true,
                                ..Access::call(&id, "shell_exec", args)
                            });
                        }
                    }
                }
            }
            // Le vérificateur est un sous-agent, avec les outils de l'étape.
            if !step.verifier.is_empty() {
                out.extend(Access::sub_agent(&id, &step.verifier, &step.tools));
            }
        }
        Ok(StepKind::Mission) => {
            if let Some(command) = step.command.as_str().filter(|c| !c.trim().is_empty()) {
                out.push(shell(json!(command), false, false));
            }
            out.push(Access::offered(&id, ANY_TOOL));
        }
        Ok(StepKind::Delivery) => {
            out.push(Access::call(&id, DELIVERY, json!({"kind": step.delivery})));
        }
        Ok(StepKind::ForEach) => {
            if let Ok(Source::Tool { tool, args, .. }) = Source::parse(&step.items) {
                out.push(Access::call(&id, &tool, args));
            }
        }
        _ => {}
    }
    if !step.workflow_id.is_empty() {
        out.push(Access {
            workflow: Some(step.workflow_id.clone()),
            ..Access::call(&id, "", Value::Null)
        });
    }
    for child in &step.children {
        collect(child, &id, os, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rien de ce qu'une étape contient n'échappe à la liste : enfants d'un `parallel`,
    /// contrôles et vérificateur d'un `verify`, sous-agent sans liste d'outils, source d'une liste, sous-workflow, commande de mission.
    #[test]
    fn every_nested_access_is_listed() {
        let wf = Workflow::from_json(
            &json!({
                "metadata": {"id": "tout", "name": "Tout"},
                "entryStep": "a",
                "steps": [
                    {"id": "a", "type": "parallel", "children": [
                        {"id": "x", "type": "shell", "command": "make", "network": true},
                        {"id": "y", "type": "tool", "tool": "fs_write", "args": {"path": "{{workdir}}/p"}}]},
                    {"id": "b", "type": "verify", "checks": [
                        {"type": "shell", "command": "make test"},
                        {"type": "tool", "tool": "git_diff", "args": {}},
                        {"type": "project_tests"}]},
                    {"id": "c", "type": "foreach", "workflowId": "enfant",
                     "items": {"tool": "mcp__suivi__lister", "args": {}}},
                    {"id": "d", "type": "mission", "prompt": "va", "command": "make check"},
                    {"id": "e", "type": "shell", "command": "echo {{params.x}}", "quote": false},
                    {"id": "f", "type": "agent", "tools": ["fs_read"]},
                    {"id": "g", "type": "verify", "verifier": "verifier"},
                    {"id": "h", "type": "verify", "verifier": "verifier",
                     "tools": ["shell_exec", "sub_agent_spawn"]},
                    {"id": "i", "type": "sub_agent", "subAgentType": "test"}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let seen: Vec<_> = wf
            .access("macos")
            .iter()
            .map(|a| {
                let what = a.workflow.clone().unwrap_or(a.tool.clone());
                (a.step.clone(), what, a.dynamic, a.planned)
            })
            .collect();
        let row = |s: &str, t: &str, d, p| (s.to_string(), t.to_string(), d, p);
        assert_eq!(
            seen,
            vec![
                row("a/x", "shell_exec", false, true),
                row("a/y", "fs_write", true, false),
                row("b", "shell_exec", false, true),
                row("b", "git_diff", false, false),
                row("b", "shell_exec", true, false),
                row("c", "mcp__suivi__lister", false, false),
                row("c", "enfant", false, false),
                row("d", "shell_exec", false, false),
                row("d", ANY_TOOL, true, false),
                row("e", "shell_exec", true, false),
                row("f", "fs_read", true, false),
                row("g", DEFAULT_TOOLS, true, false),
                row("h", "shell_exec", true, false),
                row("i", DEFAULT_TOOLS, true, false),
            ]
        );
        assert_eq!(wf.access("macos")[0].args["network"], true);
        assert_eq!(wf.access("macos").last().unwrap().args["agent"], "test");
    }
}
