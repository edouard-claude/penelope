//! Le catalogue est partagé avec Telegram. Les commandes ne deviennent jamais des messages.
use crate::{Thread, Workspace};
use serde_json::{Value, json};
pub type Entry = [String; 5];
pub fn entries() -> Vec<Entry> {
    penelope_commands::all()
        .into_iter()
        .map(|c| [c.name, c.category, c.description, c.example, c.rpc].map(String::from))
        .collect()
}
mod intent;
pub mod owner;
pub const ALIASES: &[(&str, &str)] = &[
    ("contexte", "context"),
    ("statut", "status"),
    ("état", "status"),
    ("etat", "status"),
    ("titre", "title"),
    ("aide", "help"),
    ("modèles", "models"),
    ("modeles", "models"),
    ("modèle", "model"),
    ("modele", "model"),
    ("consommation", "usage"),
    ("approbations", "approvals"),
    ("diagnostic", "doctor"),
    ("workflows", "wf"),
    ("rappel", "recall"),
];
fn canonical(key: &str) -> &str {
    ALIASES
        .iter()
        .find(|(alias, _)| *alias == key)
        .map_or(key, |(_, cmd)| cmd)
}
pub fn matches_prefix(name: &str, prefix: &str) -> bool {
    name.starts_with(prefix)
        || ALIASES
            .iter()
            .any(|(alias, cmd)| *cmd == name && alias.starts_with(prefix))
}
pub use intent::{Intent, plan};
#[derive(Clone, PartialEq)]
pub struct Request {
    pub id: String,
    pub thread: String,
    pub key: String,
    pub input: String,
}
pub fn requires_confirmation(key: &str, arg: &str) -> bool {
    plan(key, arg) == Intent::Confirm
}
fn field(key: &str) -> Option<&'static str> {
    Some(match key {
        "title" | "fork" => "Titre du fil",
        "rewind" => "Nombre de tours",
        "projet" => "Projet ou aucun",
        "budget" => "Plafond en USD, off ou vide pour consulter",
        "mode" => "ask, reads, auto ou default",
        "mission" => "Objectif --check commande, status ou stop",
        "run" => "Identifiant du workflow suivi de paramètres clé=valeur",
        "resume" => "Identifiant de l’exécution",
        "appris" => "Nombre de jours",
        "accueil" => "profil, outils, style ou limites",
        "pratique" | "oublie" => "Identifiant de mémoire (UID)",
        "recall" => "Recherche dans la mémoire",
        "quiet" => "Plage horaire ou vide pour consulter",
        "skill" => "Nom de la skill à restaurer",
        "logs" => "Serveur MCP",
        "approvals" => "Demandes à valider",
        "purge" => "Recopie PURGER pour effacer le contenu de la session du Mac",
        _ => return None,
    })
}
pub fn limited_read(name: &str, arg: &str) -> bool {
    match name {
        "context" | "status" | "mode" | "quiet" | "mcp.connected" => arg.is_empty(),
        "budget" => matches!(arg, "" | "session"),
        "usage" => matches!(
            arg,
            "" | "turn"
                | "turns"
                | "tours"
                | "day"
                | "jours"
                | "model"
                | "models"
                | "modèles"
                | "modeles"
                | "session"
                | "sessions"
                | "role"
                | "roles"
                | "rôles"
        ),
        _ => false,
    }
}
pub fn prefix(draft: &str) -> Option<String> {
    let key = draft.strip_prefix('/')?;
    (!key.contains(char::is_whitespace)).then(|| key.to_lowercase())
}
#[test]
fn slash_only_at_start() {
    assert_eq!(prefix("/"), Some(String::new()));
    assert_eq!(prefix("/Mo"), Some("mo".into()));
    assert_eq!(prefix("/model "), None);
    assert_eq!(prefix("texte /"), None);
}

pub fn open_linked(a: &mut Workspace, v: &Value) -> Option<usize> {
    let key = v["thread"].as_str()?;
    let i = if let Some(i) = a.threads.iter().position(|t| t.session == key) {
        i
    } else {
        let name = a
            .link
            .titles
            .get(key)
            .cloned()
            .or_else(|| v["title"].as_str().map(String::from))
            .unwrap_or_else(|| "Conversation".into());
        a.link.removed.remove(key);
        a.link.titles.insert(key.into(), name.clone());
        a.threads.push(Thread {
            session: key.into(),
            name,
            draft: String::new(),
            posts: vec![],
        });
        a.threads.len() - 1
    };
    Some(i)
}

pub const TITLE_HINT: &str = "Choisis un titre sur une ligne, de 1 à 60 caractères.";
pub fn valid_title(title: &str) -> bool {
    !title.is_empty() && title.chars().count() <= 60 && !title.chars().any(char::is_control)
}

pub fn connected_servers() -> (&'static str, Value) {
    (
        "ui.read",
        json!({"name":"mcp.connected","input":"","details":true}),
    )
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct AvailableServer {
    pub name: String,
    pub sleeping: bool,
}

pub fn available_servers(data: &Value, details: bool) -> Result<Value, &'static str> {
    let servers = data["servers"].as_array().ok_or("Liste indisponible")?;
    let mut list = Vec::new();
    for row in servers {
        let Some(name) = row["name"].as_str() else {
            continue;
        };
        let sleeping = match row["state"].as_str() {
            Some("ready") => false,
            Some("configured")
                if row["lazy"] == true
                    && row["running"] == false
                    && row["tools"].as_u64().is_some_and(|n| n > 0) =>
            {
                true
            }
            _ => continue,
        };
        // Les anciens iPhone attendent une liste de chaînes.
        list.push(if details {
            json!(AvailableServer {
                name: name.into(),
                sleeping
            })
        } else if sleeping {
            json!(format!("{name} · En veille"))
        } else {
            json!(name)
        });
    }
    Ok(Value::Array(list))
}

pub fn decode_servers(data: Value) -> Result<Vec<AvailableServer>, &'static str> {
    // Un ancien Mac renvoie seulement les noms des serveurs démarrés.
    data.as_array()
        .ok_or("Liste indisponible")?
        .iter()
        .map(|row| match row {
            Value::String(name) => Ok(AvailableServer {
                name: name.clone(),
                sleeping: false,
            }),
            _ => serde_json::from_value(row.clone()).map_err(|_| "Liste indisponible"),
        })
        .collect()
}

#[test]
fn sleeping_servers_keep_their_place_without_exposing_configuration() {
    let data = json!({"servers":[
        {"name":"live","state":"ready","url":"private"},
        {"name":"lazy","state":"configured","running":false,"lazy":true,"tools":17},
        {"name":"empty","state":"configured","running":false,"lazy":true,"tools":0},
        {"name":"off","state":"disabled","lazy":true,"tools":17},
        {"name":"broken","state":"degraded"}
    ]});
    let view = available_servers(&data, true).unwrap();
    assert_eq!(
        view,
        json!([{"name":"live","sleeping":false},{"name":"lazy","sleeping":true}])
    );
    assert!(decode_servers(view).unwrap()[1].sleeping);
    assert_eq!(
        available_servers(&data, false).unwrap(),
        json!(["live", "lazy · En veille"])
    );
    assert!(!decode_servers(json!(["live"])).unwrap()[0].sleeping);
}

pub fn find_thread(threads: &[Thread], arg: &str) -> Option<usize> {
    if arg.is_empty() {
        return None;
    }
    let q = arg.to_lowercase();
    let mut hits = threads
        .iter()
        .enumerate()
        .filter(|(_, t)| t.name.to_lowercase() == q || t.session == arg)
        .map(|(i, _)| i);
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Client {
    Desktop,
    Phone,
    Browser,
}
#[derive(PartialEq, Debug)]
pub enum Access {
    Command,
    Read,
    Blocked,
}
impl Client {
    pub fn controls(self, presence: &Value) -> bool {
        self != Self::Phone || (presence["state"] == "mac" && presence["control"] == true)
    }
    pub fn access(self, presence: &Value, req: &Request) -> Access {
        // Le renouvellement du bail d’administration ne doit pas interrompre
        // une lecture biométrique déjà en cours sur le canal de l’iPhone.
        if self == Self::Phone && presence["state"] == "mac" && limited_read(&req.key, &req.input) {
            Access::Read
        } else if self.controls(presence) {
            Access::Command
        } else {
            Access::Blocked
        }
    }
    pub fn resolve(self, presence: &Value, key: &str, arg: &str) -> Intent {
        match plan(key, arg) {
            Intent::Direct
                if key == "title" && (!self.controls(presence) || self == Self::Browser) =>
            {
                Intent::LocalTitle
            }
            intent => intent,
        }
    }
}

/// Suite à donner à une commande. Le canal décide où présenter chaque résultat.
pub enum Effect {
    None,
    Threads(String),
    Picker(String),
    Page(crate::Page),
    Help(String),
    Welcome,
    Hint(&'static str),
    Need(&'static str),
    Renamed,
    Submit(Request),
    Form(String),
}

pub struct Selection {
    pub focus: Option<usize>,
    pub effect: Effect,
}

impl Workspace {
    pub fn select_command(&mut self, client: Client, name: &str, arg: &str) -> Selection {
        let arg = arg.trim();
        let mut focus = None;
        let mut key = name;
        let mut intent = client.resolve(&self.link.presence, key, arg);
        if intent == Intent::New {
            focus = Some(self.fresh());
            if !arg.is_empty() {
                key = "title";
                intent = client.resolve(&self.link.presence, key, arg);
            }
        }
        let index = focus.unwrap_or(self.ti);
        let effect = match intent {
            Intent::New => Effect::None,
            Intent::Threads => match find_thread(&self.threads, arg) {
                Some(i) => {
                    focus = Some(i);
                    Effect::None
                }
                None => Effect::Threads(arg.into()),
            },
            Intent::Picker => Effect::Picker(arg.into()),
            Intent::Page(page) => Effect::Page(page),
            Intent::Help => Effect::Help(arg.trim_start_matches('/').into()),
            Intent::Welcome => Effect::Welcome,
            Intent::Hint(hint) => Effect::Hint(hint),
            Intent::Need(hint) => {
                self.threads[index].draft = format!("/{key} {arg}");
                Effect::Need(hint)
            }
            Intent::LocalTitle => {
                let thread = self.threads[index].session.clone();
                self.rename(&thread, arg);
                Effect::Renamed
            }
            Intent::Direct | Intent::Settings(_) => {
                Effect::Submit(Request::new(self.threads[index].session.clone(), key, arg))
            }
            Intent::Form | Intent::Confirm => Effect::Form(format!("{key} {arg}")),
        };
        Selection { focus, effect }
    }
}

#[test]
fn new_title_targets_the_new_session_even_before_navigation() {
    let mut w = Workspace::new();
    w.threads[0].name = "Ancien".into();
    let selected = w.select_command(Client::Desktop, "new", "  Projet  ");
    let Effect::Submit(req) = selected.effect else {
        panic!("titre attendu")
    };
    assert_eq!(selected.focus, Some(1));
    assert_eq!(req.key, "title");
    assert_eq!(req.input, "Projet");
    assert_eq!(req.thread, w.threads[1].session);
    let selected = w.select_command(Client::Phone, "new", "Projet");
    assert!(matches!(selected.effect, Effect::Renamed));
    assert_eq!(selected.focus, Some(1));
    assert_eq!(w.threads[1].name, "Projet");
    assert_eq!(w.threads[0].name, "Ancien");
    assert!(matches!(
        w.select_command(Client::Desktop, "title", &"x".repeat(61))
            .effect,
        Effect::Hint(_)
    ));
    assert!(matches!(
        w.select_command(Client::Phone, "title", "").effect,
        Effect::Need(_)
    ));
}

pub enum Parsed<'a> {
    Message,
    Unknown,
    Command(String, &'a str),
}
pub fn parse(line: &str) -> Parsed<'_> {
    let Some(raw) = line.strip_prefix('/') else {
        return Parsed::Message;
    };
    let (key, arg) = raw.split_once(char::is_whitespace).unwrap_or((raw, ""));
    let normalized = key.to_lowercase();
    let key = canonical(&normalized);
    if !entries().iter().any(|e| e[0] == key) {
        return Parsed::Unknown;
    }
    let arg = arg.trim();
    let arg = match key {
        "secret" if arg.starts_with("rm ") && arg.split_whitespace().count() == 2 => arg,
        "secret" | "secrets" => "",
        _ => arg,
    };
    Parsed::Command(key.to_owned(), arg)
}

pub enum Outcome<'a> {
    Open,
    Renamed(&'a str),
    SavedNote,
    Show,
}
impl Request {
    pub fn new(thread: String, key: &str, arg: &str) -> Self {
        Self {
            id: crate::live::id(),
            thread,
            key: key.to_string(),
            input: arg.to_string(),
        }
    }
    pub fn packet(&self) -> Value {
        json!({"name":self.key,"input":self.input,"thread":self.thread})
    }
    pub fn outcome<'a>(&self, value: &'a Value) -> Outcome<'a> {
        match self.key.as_str() {
            "switch" => Outcome::Open,
            "title" => value["title"]
                .as_str()
                .map_or(Outcome::Show, Outcome::Renamed),
            "note" => Outcome::SavedNote,
            _ => Outcome::Show,
        }
    }
}
pub fn proof_valid(key: &str, proof: &str) -> bool {
    key != "purge" || proof == "PURGER"
}
pub fn confirmed(key: &str, arg: &str, thread: &str, proof: &str) -> Option<Value> {
    (requires_confirmation(key, arg) && proof_valid(key, proof))
        .then(|| json!({"name":key,"input":arg,"thread":thread,"confirmed":true,"proof":proof}))
}

#[test]
fn limited_authority_does_not_enable_mutations() {
    let local = json!({"state":"mac","control":false});
    for (name, arg, access) in [
        ("context", "", Access::Read),
        ("compact", "", Access::Blocked),
        ("mode", "auto", Access::Blocked),
        ("mode", "", Access::Read),
        ("budget", "session 5", Access::Blocked),
        ("mcp.connected", "", Access::Read),
        ("purge", "", Access::Blocked),
    ] {
        let req = Request::new("ui-main".into(), name, arg);
        assert_eq!(Client::Phone.access(&local, &req), access);
        let admin = json!({"state":"mac","control":true});
        assert_eq!(
            Client::Phone.access(&admin, &req),
            if access == Access::Read {
                Access::Read
            } else {
                Access::Command
            }
        );
        assert_eq!(
            Client::Phone.access(&json!({"state":"catchup"}), &req),
            Access::Blocked
        );
        assert_eq!(
            Client::Phone.access(&json!({"state":"vps","control":true}), &req),
            Access::Blocked
        );
    }
    assert!(matches!(
        Client::Phone.resolve(&local, "title", "titre"),
        Intent::LocalTitle
    ));
    assert!(confirmed("purge", "", "ui-main", "").is_none());
    assert!(confirmed("purge", "", "ui-main", "PURGER").is_some());
    assert!(confirmed("bogus", "", "ui-main", "PURGER").is_none());
}

#[test]
fn known_commands_never_become_chat() {
    for entry in entries() {
        let name = &entry[0];
        let sample = entry[3].split_once(' ').map_or("", |(_, arg)| arg);
        for arg in ["", sample] {
            assert!(
                !matches!(plan(name, arg), Intent::Hint("Commande inconnue.")),
                "/{name}"
            );
            assert!(matches!(
                parse(&format!("/{name} {arg}")),
                Parsed::Command(..)
            ));
        }
    }
    assert!(matches!(
        parse("/secret password raw"),
        Parsed::Command(_, "")
    ));
    assert!(matches!(
        parse("/secret rm key"),
        Parsed::Command(_, "rm key")
    ));
    assert!(matches!(
        parse("/secret rm key value"),
        Parsed::Command(_, "")
    ));
    assert!(matches!(parse("/bogus"), Parsed::Unknown));
}
