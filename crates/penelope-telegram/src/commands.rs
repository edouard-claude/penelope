//! Catalogue de commandes Telegram (§14.6), déclaré via `setMyCommands`.

pub use penelope_commands::{Command, all, categories, find};
use serde_json::{Value, json};
/// Charge utile de `setMyCommands`.
pub fn to_bot_commands() -> Value {
    Value::Array(
        all()
            .iter()
            .map(|c| json!({"command": c.name, "description": c.description}))
            .collect(),
    )
}

/// Rendu de `/help`, groupé par catégorie.
pub fn help_text() -> String {
    let mut by_cat: std::collections::BTreeMap<&str, Vec<&Command>> = Default::default();
    let cmds = all();
    for c in &cmds {
        by_cat.entry(c.category).or_default().push(c);
    }
    let mut s = String::from("**Commandes**\n");
    for (cat, list) in by_cat {
        s.push_str(&format!("\n### {cat}\n"));
        for c in list {
            s.push_str(&format!(
                "- `/{}` — {}\n  `{}`\n",
                c.name, c.description, c.example
            ));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_covers_the_prd_table() {
        let names: Vec<&str> = all().iter().map(|c| c.name).collect();
        for expected in [
            "new",
            "sessions",
            "switch",
            "fork",
            "rewind",
            "compact",
            "export",
            "stop",
            "model",
            "models",
            "budget",
            "note",
            "retiens",
            "oublie",
            "recall",
            "appris",
            "pratique",
            "dream",
            "intentions",
            "mien",
            "mcp",
            "p",
            "skills",
            "skill",
            "wf",
            "run",
            "runs",
            "resume",
            "schedules",
            "approvals",
            "policies",
            "quiet",
            "status",
            "doctor",
            "config",
            "logs",
            "restart",
            "upgrade",
            "secret",
            "help",
        ] {
            assert!(
                names.contains(&expected),
                "commande manquante : /{expected}"
            );
        }
    }

    #[test]
    fn no_duplicate_commands() {
        let mut v: Vec<&str> = all().iter().map(|c| c.name).collect();
        let n = v.len();
        v.sort_unstable();
        v.dedup();
        assert_eq!(v.len(), n);
    }

    /// CA 15 : toute action Telegram a un équivalent CLI.
    #[test]
    fn ca_15_1_every_command_maps_to_an_rpc_method() {
        for c in all() {
            assert!(
                penelope_kernel::api::method::ALL.contains(&c.rpc),
                "/{} pointe vers une méthode RPC inconnue : {}",
                c.name,
                c.rpc
            );
        }
    }

    #[test]
    fn bot_commands_payload_is_valid() {
        let v = to_bot_commands();
        let a = v.as_array().unwrap();
        assert_eq!(a.len(), all().len());
        for c in a {
            let name = c["command"].as_str().unwrap();
            assert!(name.len() <= 32, "nom trop long pour Telegram : {name}");
            assert!(
                name.chars()
                    .all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_'),
                "nom invalide : {name}"
            );
            let d = c["description"].as_str().unwrap();
            assert!((1..=256).contains(&d.chars().count()), "description : {d}");
        }
    }

    #[test]
    fn help_groups_by_category_with_examples() {
        let h = help_text();
        assert!(h.contains("### Session"));
        assert!(h.contains("### Mémoire"));
        assert!(h.contains("/doctor"));
        for c in all() {
            assert!(h.contains(c.example), "exemple manquant pour /{}", c.name);
        }
    }

    #[test]
    fn lookup_by_name() {
        assert_eq!(find("doctor").unwrap().category, "Système");
        assert!(find("inexistante").is_none());
    }
}
