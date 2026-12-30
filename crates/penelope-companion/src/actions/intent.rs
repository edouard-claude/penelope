//! Politique d'interaction commune au clavier, à la palette et aux deux clients.
use crate::model::{Page, Page::Rules};
#[derive(PartialEq)]
pub enum Intent {
    New,
    Threads,
    Picker,
    Page(Page),
    Help,
    Welcome,
    Settings(usize),
    Direct,
    LocalTitle,
    Form,
    Confirm,
    Need(&'static str),
    Hint(&'static str),
}
pub fn plan(key: &str, arg: &str) -> Intent {
    use Intent::*;
    match key {
        "new" => New,
        "switch" if arg.starts_with("s_") => Direct,
        "sessions" | "switch" => Threads,
        "model" | "models" => Picker,
        "help" => Help,
        "schedules" => Page(Rules),
        "accueil" if arg.is_empty() => Welcome,
        "home" => Hint(penelope_commands::HOME_HINT),
        "note" if arg.is_empty() => Need("Saisis le texte de la note."),
        "note" => Direct,
        "mcp" if arg.starts_with("logs ") => Direct,
        "mcp" => Settings(0),
        "skill" if arg.is_empty() => Settings(4),
        "skill" if arg == "rollback" => Need("Indique le nom de la skill après rollback."),
        "skill" if !arg.starts_with("rollback ") => Direct,
        "secret" | "secrets" => Settings(1),
        "config" => Settings(2),
        "skills" => Settings(4),
        "logs" if arg.is_empty() => Settings(8),
        "oublie" if arg.is_empty() => Need("Indique le souvenir à rechercher."),
        "approvals" | "p" | "mien" | "retiens" | "forget" | "oublie" => Form,
        "title" if !arg.is_empty() && !super::valid_title(arg) => Hint(super::TITLE_HINT),
        "title" | "rewind" | "recall" | "pratique" | "skill" if arg.is_empty() => {
            Need(super::field(key).unwrap_or("Complète la commande."))
        }
        "mission"
            if !matches!(arg, "" | "status" | "stop")
                && !arg
                    .split_once(" --check ")
                    .is_some_and(|(a, b)| !a.trim().is_empty() && !b.trim().is_empty()) =>
        {
            Need("Indique un objectif puis --check suivi de la commande de vérification.")
        }
        "projet"
            if matches!(
                arg,
                ":veille liste"
                    | ":veille inbox"
                    | ":veille jour"
                    | ":veille décisions"
                    | ":veille stop"
                    | ":veille pause"
            ) =>
        {
            Direct
        }
        "projet"
            if matches!(
                arg.split_whitespace().next(),
                Some(
                    ":liste"
                        | ":source"
                        | ":profil"
                        | ":bilan"
                        | ":candidats"
                        | ":chercher"
                        | ":entité"
                        | ":avant"
                )
            ) =>
        {
            Direct
        }
        "quiet" | "mode" | "projet" if !arg.is_empty() => Confirm,
        "mission" if !matches!(arg, "" | "status") => Confirm,
        "budget"
            if arg.starts_with("session ")
                || arg == "off"
                || arg.replace(',', ".").parse::<f64>().is_ok() =>
        {
            Confirm
        }
        "upgrade" if matches!(arg, "install" | "rollback") => Confirm,
        "upgrade" if !matches!(arg, "" | "check") => {
            Hint("Utilise /upgrade, /upgrade install ou /upgrade rollback.")
        }
        "close" | "purge" | "fork" | "rewind" | "compact" | "skill" | "restart" | "dream" => {
            Confirm
        }
        "title" | "export" | "stop" | "projet" | "mission" | "mode" | "budget" | "usage"
        | "context" | "audit" | "accueil" | "recall" | "appris" | "pratique" | "intentions"
        | "policies" | "quiet" | "status" | "doctor" | "logs" | "upgrade" => Direct,
        _ => Hint("Commande inconnue."),
    }
}
