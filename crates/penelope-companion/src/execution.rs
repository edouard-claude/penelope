//! Le graphe d'une exécution est immuable. Seules les visites du moteur le colorent.
use super::*;
use serde_json::{Value, json};

fn node(flow: &Flow, v: &Value) -> Option<usize> {
    let id = v.as_str()?.strip_prefix("step-")?.parse::<usize>().ok()?;
    flow.nodes.iter().any(|n| n.id == id).then_some(id)
}
pub fn apply(r: &mut Run, data: &Value) -> bool {
    if data["id"] != r.id {
        return false;
    }
    let Some(visit) = data["visit"].as_u64().filter(|n| *n >= r.visit) else {
        return false;
    };
    let state = match data["state"].as_str() {
        Some("running") => Status::Running,
        Some("waiting" | "blocked") => Status::Waiting,
        Some("paused") => Status::Paused,
        Some("done") => Status::Done,
        Some("failed" | "cancelled") => Status::Stopped,
        _ => return false,
    };
    r.at = if state == Status::Done {
        0
    } else {
        node(&r.flow, &data["step"]).unwrap_or(r.at)
    };
    r.question = data["question"].as_str().map(String::from);
    r.state = state;
    r.visit = visit;
    if let Some(items) = data["history"].as_array() {
        r.history = items
            .iter()
            .filter(|v| v["ended"] == true)
            .filter_map(|v| {
                Some((
                    node(&r.flow, &v["step"])?,
                    v["result"].as_str().unwrap_or("Terminée").to_owned(),
                ))
            })
            .collect();
    }
    true
}

type Reply = Result<Value, &'static str>;
pub struct Publication {
    source: usize,
    flow: Flow,
    pub packet: Value,
}
impl Workspace {
    pub fn publication(
        &self,
        i: usize,
        rule: Option<usize>,
        available: bool,
    ) -> Result<Publication, String> {
        let flow = self.flows.get(i).ok_or("Workflow introuvable")?.clone();
        let mut packet =
            json!({"name":"wf_publish","flow":flow,"nonce":uuid::Uuid::new_v4().to_string()});
        let mut err = flow.json().err();
        if !available {
            err = Some("Contrôle du Mac indisponible.".into())
        }
        if let Some(j) = rule {
            let r = self.rules.get(j).ok_or("Règle introuvable")?;
            if i != r.flow {
                return Err("La règle ne correspond pas au workflow.".into());
            }
            if !r.on {
                err = Some("Active la règle avant publication.".into())
            }
            packet["schedule"] = json!({"when":r.when,"time":r.time});
            cron(&packet["schedule"])?;
        }

        if let Some(e) = err {
            return Err(e);
        }
        Ok(Publication {
            source: i,
            flow,
            packet,
        })
    }
    pub fn published(&mut self, publication: Publication, result: Reply) -> Option<usize> {
        let Publication {
            source: i, flow, ..
        } = publication;
        match result {
            Ok(v) if v["scheduled"] == true => {
                self.error = "Planification créée sur le Mac.".into()
            }
            Ok(v) if v["id"].is_string() => {
                let mut r = Run {
                    id: v["id"].as_str().unwrap_or_default().to_owned(),
                    source: i,
                    at: flow.entry,
                    flow,
                    state: Status::Running,
                    visit: 0,
                    question: None,
                    history: vec![],
                };
                if !apply(&mut r, &v) {
                    self.error = "Vérifie l’exécution dans Missions.".into();
                    return None;
                }
                let j = self.runs.len();
                self.runs.push(r);
                return Some(j);
            }
            Err(e) => self.error = e.into(),
            _ => self.error = "Réponse incomplète. Vérifie Missions avant de relancer.".into(),
        }

        None
    }
    pub fn register(&mut self, mut run: Run) -> usize {
        run.source = self.flows.len();
        self.flows.push(run.flow.clone());
        self.runs.push(run);
        self.runs.len() - 1
    }
}
pub fn schedule(id: &str, active: bool) -> Value {
    json!({"name":"wf_schedule","id":id,"active":active})
}
pub fn tracking(r: &Run, action: Option<(&str, &str)>, manual: bool) -> Value {
    let mut p = json!({"name":"wf_track","id":r.id,"background":!manual});
    if let Some((op, choice)) = action {
        p["op"] = json!(op);
        p["choice"] = json!(choice);
        p["question"] = json!(r.question);
        p["visit"] = json!(r.visit);
        p["step"] = json!(format!("step-{}", r.at));
    }
    p
}
pub async fn track(call: impl AsyncFn(Value) -> Reply, p: Value) -> Reply {
    let mut result = call(p.clone()).await;
    if result.as_ref().is_ok_and(|v| v["accepted"] == true) {
        result = call(json!({"name":"wf_track","id":p["id"]})).await;
    }
    result
}
pub async fn follow(call: impl AsyncFn(Value) -> Reply, id: String) -> Result<Run, &'static str> {
    let data = call(json!({"name":"wf_track","id":id})).await?;
    let value = call(json!({"name":"wf_open","workflow":data["workflow"]})).await?;
    let f: Flow = serde_json::from_value(value).map_err(|_| "Format incompatible.")?;
    let mut r = Run {
        id,
        at: f.entry,
        flow: f,
        state: Status::Running,
        question: None,
        history: vec![],
        source: 0,
        visit: 0,
    };
    if !apply(&mut r, &data) {
        return Err("État d’exécution inconnu.");
    }
    Ok(r)
}

const TRIGGERS: [(&str, &str); 3] = [
    ("Chaque jour", "*"),
    ("En semaine", "1-5"),
    ("Chaque lundi", "1"),
];
pub fn triggers() -> impl Iterator<Item = &'static str> {
    TRIGGERS.iter().map(|&(label, _)| label)
}
pub fn cron(rule: &Value) -> Result<String, &'static str> {
    let day = TRIGGERS
        .iter()
        .find(|(label, _)| rule["when"] == *label)
        .ok_or("Déclencheur non pris en charge sur le Mac.")?
        .1;
    let bad = "Heure de planification invalide.";
    let (hour, min) = rule["time"]
        .as_str()
        .and_then(|t| t.split_once(':'))
        .ok_or(bad)?;
    let hour = hour.parse::<u8>().ok().filter(|v| *v < 24).ok_or(bad)?;
    let min = min.parse::<u8>().ok().filter(|v| *v < 60).ok_or(bad)?;
    Ok(format!("{min} {hour} * * {day}"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schedule_matches_the_host() {
        for label in triggers() {
            assert!(cron(&json!({"when":label,"time":"00:00"})).is_ok());
            assert!(cron(&json!({"when":label,"time":"24:00"})).is_err());
        }
        assert_eq!(
            cron(&json!({"when":"En semaine","time":"09:45"})).unwrap(),
            "45 9 * * 1-5"
        );
        assert!(cron(&json!({"when":"Webhook","time":"09:45"})).is_err());
    }
    #[test]
    fn immutable_run_and_stale_events() {
        let mut w = Workspace::new();
        let i = w.create_flow();
        assert!(w.publication(i, None, false).is_err());
        w.plan(i);
        assert!(w.publication(i, Some(0), true).is_err());
        w.rules[0].on = true;
        let packet = w.publication(i, Some(0), true).unwrap();
        assert_eq!(packet.packet["schedule"]["time"], "09:00");
        let publication = w.publication(i, None, true).unwrap();
        let old = w.flows[i].name.clone();
        w.flows[i].name = "Édition concurrente".into();
        let j = w
            .published(
                publication,
                Ok(json!({"id":"r","visit":3,"state":"waiting","step":"step-1","question":"ok?"})),
            )
            .unwrap();
        let r = &mut w.runs[j];
        assert_eq!(r.flow.name, old);
        assert!(!apply(r, &json!({"id":"wrong","state":"done","visit":4})));
        assert!(!apply(r, &json!({"id":"r","state":"done","visit":2})));
        let request = tracking(r, Some(("answer", "oui")), true);
        assert_eq!(request["visit"], 3);
        assert_eq!(request["question"], "ok?");
        assert_eq!(request["step"], "step-1");
        assert!(apply(r, &json!({"id":"r","state":"done","visit":4})));
        assert!(r.state == Status::Done);
    }
}
