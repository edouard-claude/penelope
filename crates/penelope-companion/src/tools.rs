//! Registre fermé partagé par la recherche, les écrans métier et le pont du Mac.
//! Chaque opération définit son contexte, sa saisie et son niveau de confirmation.

use serde_json::{Value, json};

pub struct Tool {
    pub group: &'static str,
    pub name: &'static str,
    pub method: &'static str,
    field: &'static str,
    pub hint: &'static str,
    pub write: bool,
}
macro_rules! tools {
    ($( $group:literal => [$(($name:literal,$method:literal,$field:literal,$hint:literal,$write:literal)),* $(,)?] ),* $(,)?) => {
        pub static TOOLS:&[Tool]=&[$($(Tool{group:$group,name:$name,method:$method,field:$field,hint:$hint,write:$write},)*)*];
    }
}
tools! {
    "Conversation"=>[
        ("Exporter le fil sur le Mac","export","","",true),
        ("Détail du dernier tour", "audit.show", "", "", false),
        ("Utiliser ce fil dans le terminal", "session.switch", "", "", true),

        ("Contexte du fil","context","","",false),
        ("Arrêter les traitements du fil","chat.stop","","",true),
        ("Modèle du fil","session.model","","",false),
        ("Estimer la purge du fil","session.purge_preview","","",false),
        ("Plan de travail du fil","wf.plan.show","","",false),
        ("État de la mission","mission.status","","",false),
    ],
    "Missions"=>[
        ("Demandes à valider","approvals","","",false),
        ("Tâches du Mac","jobs","","",false),
        ("Intentions en attente","intent.list","","",false),
        ("Annuler une intention","intent.cancel","id","Identifiant de l’intention",true),
        ("Autorisations permanentes","policies","","",false),
        ("Révoquer une autorisation","policy.revoke","id","Identifiant de la règle",true),
    ],
    "Workflows"=>[
        ("Valider le workflow du Mac", "wf.validate", "id", "Identifiant du workflow", false),
        ("Espaces de travail Git", "wf.worktrees", "", "", false),
        ("Piloter une exécution", "wf.control", "run", "Identifiant de l’exécution", true),

        ("Workflows du Mac","wf.list","","",false),
        ("Définition du workflow","wf.show","id","Identifiant du workflow",false),
        ("Exécutions du Mac","wf.runs","","",false),
        ("Trace d’une exécution","wf.trace","run","Identifiant de l’exécution",false),
    ],
    "Automatisations"=>[
        ("Planifier un workflow", "schedule.add", "workflow", "Identifiant du workflow sur le Mac", true),
        ("Rediriger vers le propriétaire", "schedule.move", "id", "Identifiant de la planification", true),

        ("Planifications du Mac","schedule.list","","",false),
        ("Mettre en pause","schedule.pause","id","Identifiant de la planification",true),
        ("Reprendre la planification","schedule.resume","id","Identifiant de la planification",true),
        ("Exécuter maintenant","schedule.run_now","id","Identifiant de la planification",true),
        ("Supprimer la planification","schedule.rm","id","Identifiant de la planification",true),
    ],
    "Mémoire"=>[
        ("Proposer de scinder un souvenir", "mem.split", "uid", "Identifiant du souvenir", true),

        ("Rechercher un souvenir","mem.search","query","Texte à rechercher",false),
        ("Souvenirs proposés","mem.candidates","","",false),
        ("Changements de mémoire","mem.diff","since","Depuis le (AAAA-MM-JJ)",false),
        ("Historique d’une note","mem.history","uid","Identifiant de la note",false),
        ("Signaux d’un souvenir","mem.signals","uid","Identifiant du souvenir",false),
        ("Restaurer une version","mem.restore","id","Numéro de version",true),
        ("Examiner les doublons","mem.reclaim","","",false),
        ("Réindexer la mémoire","mem.reindex","","",true),
        ("Retraiter les entrées rejetées","mem.retry_rejected","","",true),
    ],
    "Modèles"=>[
        ("État de la connexion Codex", "model.auth", "", "", false),

        ("Simuler le routage","model.route_test","text","Message de test sans inférence",false),
        ("Activer un profil","model.profile","name","Nom du profil existant",true),
        ("Rétablir le rôle par défaut","model.unset","target","Nom du rôle",true),
    ],
    "Skills"=>[
        ("Installer une skill", "skill.install", "source", "Dépôt GitHub et chemin de la skill", true),

        ("Détails d’une skill","skill.show","name","Nom de la skill",false),
        ("Restaurer la version précédente","skill.rollback","name","Nom de la skill",true),
    ],
    "Hooks"=>[
        ("Exécuter un test du hook", "hooks.test", "name", "Nom du hook", true),
("Détails du hook","hooks.show","name","Nom du hook",false)],
    "Vault de notes"=>[
        ("Vérifier les liens","vault.lint","","",false),
        ("Synchroniser le coffre","vault.sync","","",true),
    ],
    "Configuration"=>[("Personnaliser Pénélope","onboard.next","","",true)],
    "Moteur"=>[
        ("Emplacements du Mac", "paths", "", "", false),
        ("Créer une sauvegarde locale", "backup", "", "", true),
        ("Aperçu de l’import Hermes", "import.hermes", "", "", false),
        ("Réindexer l’historique", "history.reindex", "", "", true),
        ("Reconstruire les vues du journal", "store.rebuild", "", "", true),
        ("Arrêter le moteur", "shutdown", "", "", true),

        ("État de la configuration","config.status","","",false),
        ("Sessions du Mac","session.list","","",false),
        ("Vérifier le journal d’audit","audit.verify","","",false),
        ("Vérifier l’historique","history.verify","","",false),
        ("Métriques du moteur","metrics","","",false),
        ("Diagnostic du Mac","doctor","","",false),
    ],
}

pub fn desktop_only(method: &str) -> bool {
    matches!(
        method,
        "store.rebuild"
            | "shutdown"
            | "backup"
            | "history.reindex"
            | "import.hermes"
            | "skill.install"
            | "hooks.test"
            | "paths"
            | "audit.show"
    )
}
pub fn prepare(
    method: &str,
    arg: &str,
    session: impl FnOnce() -> Result<String, &'static str>,
) -> Result<(&'static str, Value), &'static str> {
    let tool = TOOLS
        .iter()
        .find(|t| t.method == method)
        .ok_or("Action inconnue")?;
    let arg = arg.trim();
    if tool.field.is_empty() != arg.is_empty() || arg.len() > 4096 {
        return Err("Saisie invalide");
    }
    let mut data = json!({});
    if !tool.field.is_empty() {
        data[tool.field] = json!(arg)
    }
    if tool.group == "Conversation" {
        data["session"] = json!(session()?);
    }
    match method {
        "backup" => data = json!({"snapshot":true}),
        "model.auth" => data = json!({"action":"status"}),
        "import.hermes" => data = json!({"apply":false,"test":false}),
        "schedule.move" => data["private"] = json!(true),
        "wf.control" => {
            let (op, run) = arg.split_once('|').ok_or("Opération requise")?;
            if !["pause", "resume", "cancel", "retry-step"].contains(&op) || run.is_empty() {
                return Err("Opération invalide");
            }
            data = json!({"op":op,"run":run});
        }
        "schedule.add" => {
            let (time, id) = arg.split_once('|').ok_or("Horaire requis")?;
            let (hr, min) = time.split_once(':').ok_or("Horaire invalide")?;
            let hr = hr.parse::<u8>().map_err(|_| "Heure requise")?;
            let min = min.parse::<u8>().map_err(|_| "Minute requise")?;
            if hr > 23 || min > 59 || id.is_empty() {
                return Err("Horaire ou workflow invalide");
            }
            data = json!({"kind":"cron","spec":{"expr":format!("{min} {hr} * * *")},"target":{"type":"workflow","workflowId":id,"params":{}}});
        }

        "model.profile" => data["action"] = json!("use"),
        "mem.reclaim" => data["dry_run"] = json!(true),
        "mem.restore" => data["id"] = json!(arg.parse::<u64>().map_err(|_| "Numéro attendu")?),
        _ => {}
    }
    Ok((tool.method, data))
}

#[test]

fn closed_contracts() {
    let mut seen = std::collections::HashSet::new();
    for t in TOOLS {
        assert!(seen.insert(t.method));
        assert!(
            prepare(
                t.method,
                match t.method {
                    "wf.control" => "pause|123",
                    "schedule.add" => "08:15|abc",
                    _ if t.field.is_empty() => "",
                    _ => "12",
                },
                || Ok("session".into())
            )
            .is_ok()
        )
    }
    assert!(prepare("config.set", "", || unreachable!()).is_err());
    assert_eq!(
        prepare("mem.reclaim", "", || unreachable!()).unwrap().1["dry_run"],
        true
    );
}

/// Une confirmation ne confère aucun droit. Vérifier les droits de l’appareil séparément.
pub fn confirmation_required(packet: &Value) -> bool {
    match packet["name"].as_str() {
        Some("tool") => TOOLS
            .iter()
            .any(|t| t.write && t.method == packet["operation"]),
        Some("launch_plan" | "welcome_save") => true,
        _ => false,
    }
}
impl Tool {
    pub fn needs_input(&self, input: &str) -> bool {
        !self.field.is_empty() && input.trim().is_empty()
    }
    pub fn request(
        &self,
        thread: &str,
        input: &str,
        time: &str,
        operation: &str,
        confirmed: bool,
    ) -> Option<Value> {
        if self.write && !confirmed {
            return None;
        }
        let arg = match self.method {
            "schedule.add" => format!("{time}|{}", input.trim()),
            "wf.control" => format!("{operation}|{}", input.trim()),
            _ => input.to_owned(),
        };
        Some(
            json!({"name":"tool","confirmed":confirmed,"operation":self.method,"input":arg,"thread":thread}),
        )
    }
    pub fn follow_up(&self, value: &Value) -> bool {
        value["question"].is_object()
            || value["done"] == true && value["rel"].is_string()
            || self.method == "wf.plan.show" && value["fingerprint"].is_string()
    }
}
pub fn follow_up_packet(
    value: &Value,
    session: &str,
    answer: &str,
    confirmed: bool,
) -> Option<Value> {
    let q = &value["question"];
    if !confirmed && (value["fingerprint"].is_string() || !q.is_object()) {
        return None;
    }
    Some(if value["fingerprint"].is_string() {
        json!({"name":"launch_plan","confirmed":confirmed,"thread":session,"fingerprint":value["fingerprint"],"version":value["draft"]["plan"]["version"]})
    } else if q.is_object() {
        json!({"name":"welcome_answer","rel":q["rel"],"n":q["n"],"input":answer})
    } else {
        json!({"name":"welcome_save","confirmed":confirmed,"rel":value["rel"]})
    })
}
#[test]
fn form_matches_host_contract() {
    for (method, time, op, ok) in [
        ("schedule.add", "23:59", "", true),
        ("schedule.add", "24:00", "", false),
        ("wf.control", "", "pause", true),
        ("wf.control", "", "drop", false),
    ] {
        let tool = TOOLS.iter().find(|t| t.method == method).unwrap();
        assert!(tool.request("t", "test", time, op, false).is_none());
        let packet = tool.request("t", "test", time, op, true).unwrap();
        assert_eq!(
            prepare(method, packet["input"].as_str().unwrap(), || unreachable!()).is_ok(),
            ok
        );
    }
}

#[test]
fn follow_up_confirms_mutations_only() {
    let question = json!({"question":{"rel":"q","n":2}});
    assert_eq!(
        follow_up_packet(&question, "t", "ok", false).unwrap()["name"],
        "welcome_answer"
    );
    for data in [json!({"fingerprint":"abc"}), json!({"done":true,"rel":"q"})] {
        assert!(follow_up_packet(&data, "t", "", false).is_none());
        assert!(follow_up_packet(&data, "t", "", true).is_some());
    }
}
