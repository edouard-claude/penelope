use serde_json::{Value, json};
use std::collections::HashSet;
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Atelier,
    Library,
    Editor,
    Live,
    Chat,
    Missions,
    Memory,
    Rules,
    Widgets,
}
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Node {
    pub id: usize,
    pub name: String,
    pub prompt: String,
    pub kind: usize,
    pub x: f64,
    pub y: f64,
    pub edges: Vec<usize>,
    pub labels: [String; 2],
}
pub const KINDS: [&str; 4] = ["Agent", "Sous-agent", "Décision", "Fin"];
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Flow {
    pub name: String,
    pub slug: String,
    pub nodes: Vec<Node>,
    pub entry: usize,
    pub limit: usize,
    pub thread: Option<usize>,
    pub next: usize,
}
pub const EXAMPLE: &str = "Crée un workflow de revue hebdomadaire : collecte les faits, rédige une synthèse, puis demande ma validation. Si je refuse, reviens à la rédaction.";
impl Node {
    pub fn new(id: usize, name: &str, kind: usize, pos: usize) -> Self {
        Self {
            id,
            name: name.into(),
            prompt: name.into(),
            kind,
            x: 0.,
            y: pos as f64 * 148.,
            edges: match kind {
                3 => vec![],
                2 => vec![0, 1],
                _ => vec![0],
            },
            labels: ["Valider".into(), "Réviser".into()],
        }
    }
}
impl Flow {
    pub fn new(name: &str, slug: &str, titles: &[&str], gate: bool) -> Self {
        let mut nodes = vec![];
        for (i, title) in titles.iter().enumerate() {
            let mut n = Node::new(i + 1, title, i.min(1), i);
            if i + 1 < titles.len() || gate {
                n.edges[0] = i + 2;
            }
            nodes.push(n)
        }
        if gate {
            let mut n = Node::new(nodes.len() + 1, "Validation humaine", 2, nodes.len());
            n.prompt = format!("Valides-tu le résultat de « {name} » ?");
            n.edges[1] = nodes.len();
            nodes.push(n)
        }
        let next = nodes.len() + 1;
        nodes.push(Node::new(0, "Terminé", 3, nodes.len()));
        Self {
            name: name.into(),
            slug: slug.into(),
            nodes,
            entry: 1,
            limit: 24,
            thread: None,
            next,
        }
    }
    pub fn node(&self, id: usize) -> &Node {
        self.nodes.iter().find(|n| n.id == id).unwrap()
    }
    pub fn edit(&mut self, id: usize) -> &mut Node {
        self.nodes.iter_mut().find(|n| n.id == id).unwrap()
    }
    pub fn insert(&mut self, from: usize, edge: usize, kind: usize) -> usize {
        let from = if from == 0 {
            self.nodes
                .iter()
                .find(|n| n.edges.contains(&0))
                .map_or(self.entry, |n| n.id)
        } else {
            from
        };
        let i = self.nodes.iter().position(|n| n.id == from).unwrap();
        let id = self.next;
        self.next += 1;
        let mut n = Node::new(id, KINDS[kind], kind, i + 1);
        n.y = self.nodes[i].y + 148.;
        n.x = self.nodes[i].x;
        n.edges[0] = self.nodes[i].edges[edge];
        if kind == 2 {
            n.edges[1] = from;
        }
        self.nodes[i].edges[edge] = id;
        for node in self.nodes.iter_mut().skip(i + 1) {
            node.y += 148.;
        }
        self.nodes.insert(i + 1, n);
        id
    }
    pub fn remove(&mut self, id: usize) -> bool {
        if id == 0 || self.nodes.len() <= 2 {
            return false;
        }
        let next = self.node(id).edges[0];
        if next == id || self.entry == id && next == 0 {
            return false;
        }
        if self.entry == id {
            self.entry = next;
        }
        self.nodes.retain(|n| n.id != id);
        for n in &mut self.nodes {
            for e in &mut n.edges {
                if *e == id {
                    *e = next;
                }
            }
        }
        true
    }
    pub fn validate_shape(&self) -> Result<(), &'static str> {
        let ids = self.nodes.iter().map(|n| n.id).collect::<HashSet<_>>();
        if !(2..=41).contains(&self.nodes.len())
            || ids.len() != self.nodes.len()
            || !ids.contains(&0)
            || self.entry == 0
            || !ids.contains(&self.entry)
            || self.nodes.iter().any(|n| {
                n.kind > 3
                    || (n.kind == 3) != (n.id == 0)
                    || n.edges.len() != [1, 1, 2, 0][n.kind]
                    || n.edges.iter().any(|e| !ids.contains(e))
            })
        {
            return Err("Définition incompatible avec le moteur.");
        }
        Ok(())
    }
    pub fn json(&self) -> Result<String, String> {
        self.validate_shape()?;
        if self.slug.is_empty()
            || self.slug.len() > 64
            || !self
                .slug
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || self.name.trim().is_empty()
        {
            return Err("Vérifie le nom et l’identifiant du workflow.".into());
        }
        if !(1..=1000).contains(&self.limit) {
            return Err("La limite doit être comprise entre 1 et 1 000.".into());
        }
        let mut reached = HashSet::from([self.entry]);
        let mut ends = HashSet::from([0]);
        for _ in 0..self.nodes.len() {
            for n in &self.nodes {
                if reached.contains(&n.id) {
                    reached.extend(n.edges.iter().copied())
                }
                if n.edges.iter().any(|e| ends.contains(e)) {
                    ends.insert(n.id);
                }
            }
        }
        if ends.len() != self.nodes.len() {
            return Err("Boucle sans sortie. Relie une branche à la fin.".into());
        }
        if reached.len() != self.nodes.len() {
            return Err("Une étape est inaccessible depuis le départ.".into());
        }
        let mut steps = Vec::new();
        for n in self.nodes.iter().filter(|n| n.id != 0) {
            if n.prompt.trim().is_empty()
                || n.name.trim().is_empty()
                || n.kind == 2
                    && (n.labels[0] == n.labels[1] || n.labels.iter().any(|s| s.trim().is_empty()))
            {
                return Err(format!("Vérifie les champs de l’étape {}", n.name));
            }
            let transitions = n
                .edges
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let dest = if *t == 0 {
                        "$done".into()
                    } else {
                        format!("step-{t}")
                    };
                    if n.kind == 2 {
                        json!(
                            { "goto" : dest, "condition" : { "type" : "step_result",
                            "result" : n.labels[i] } }
                        )
                    } else {
                        json!({ "goto" : dest })
                    }
                })
                .collect::<Vec<Value>>();
            let mut step = json!(
                { "id" : format!("step-{}", n.id), "name" : n.name, "type" : (["agent",
                "sub_agent", "user"] [n.kind]), "transitions" : transitions }
            );
            if n.kind == 2 {
                step["template"] = json!("question");
                step["name"] = json!(n.prompt);
                step["choices"] = json!(n.labels);
                step["input"] = json!("text");
            } else {
                step["prompt"] = json!(n.prompt)
            }
            steps.push(step)
        }
        Ok(serde_json::to_string_pretty(&json!(
            { "metadata" : { "id" : self.slug, "name" : self.name,
            "description" : self.name }, "settings" : { "maxIterations" :
            self.limit }, "entryStep" : format!("step-{}", self.entry),
            "steps" : steps }
        ))
        .unwrap())
    }
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Running,
    Waiting,
    Paused,
    Done,
    Stopped,
}
impl Status {
    pub fn text(self) -> &'static str {
        match self {
            Self::Running => "En cours",
            Self::Waiting => "À valider",
            Self::Paused => "En pause",
            Self::Done => "Terminé",
            Self::Stopped => "Arrêté",
        }
    }
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Run {
    pub flow: Flow,
    pub source: usize,
    pub at: usize,
    pub state: Status,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub visit: u64,
    #[serde(default)]
    pub question: Option<String>,
    pub history: Vec<(usize, String)>,
}
pub const MODELS: [(&str, &str, &[&str]); 6] = [
    (
        "review",
        "Revue parallèle",
        &[
            "Préparer le dépôt",
            "Lint, tests et relecture",
            "Consolider les résultats",
        ],
    ),
    (
        "build-verify",
        "Construction et vérification",
        &["Planifier", "Implémenter", "Vérifier les critères"],
    ),
    (
        "ticket-to-deploy",
        "Du ticket à la livraison",
        &["Lire le ticket", "Implémenter", "Tester", "Déployer"],
    ),
    (
        "deploy-generic",
        "Déploiement",
        &["Cloner", "Construire", "Déployer", "Vérifier"],
    ),
    (
        "backlog",
        "Traitement du backlog",
        &["Lire le tracker", "Traiter les stories", "Fin d’épique"],
    ),
    (
        "story",
        "Mission de code",
        &[
            "Lire la tâche",
            "Mission isolée",
            "Vérifier et publier",
            "Actualiser le tracker",
        ],
    ),
];
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cycle_without_exit() {
        let mut f = Flow::new("A", "test", &["Lire", "Écrire"], true);
        f.edit(2).edges[0] = 1;
        assert!(f.json().is_err())
    }
    #[test]
    fn snapshot_and_rewire() {
        let mut f = Flow::new("A", "test", &["Lire", "Écrire"], true);
        let snapshot = f.clone();
        let id = f.insert(1, 0, 2);
        assert_eq!(snapshot.node(1).edges, [2]);
        assert_eq!(f.node(1).edges, [id]);
        assert!(f.remove(id));
        assert!(f.json().is_ok())
    }
}
