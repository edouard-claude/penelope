//! Occupation du dernier appel du fil, jamais la somme des tokens facturés.
use crate::{Workspace, catalog::Catalog, metrics::tokens};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Sample {
    pub prompt: u64,
    pub window: u64,
    pub estimated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router: Option<String>,
}

impl Sample {
    pub fn local(report: &Value) -> Option<Self> {
        let prompt = report["last"]["prompt"].as_u64().filter(|n| *n > 0)?;
        let window = report["window"].as_u64().filter(|n| *n > 0)?;
        let estimated = match report["window_source"].as_str() {
            Some("provider" | "config") => false,
            Some(_) => true,
            None => report["window_known"] != true,
        };
        Some(Self {
            prompt,
            window,
            estimated,
            router: None,
        })
    }
    pub fn remote(model: &str, prompt: u64) -> Option<Self> {
        let id = model.strip_prefix("openrouter:").unwrap_or(model);
        (prompt > 0 && crate::catalog::valid(id)).then(|| Self {
            prompt,
            window: 0,
            estimated: false,
            router: Some(id.into()),
        })
    }
    pub fn gauge(&self, catalog: &Catalog) -> Gauge {
        let window = match &self.router {
            Some(id) => catalog.window(id).unwrap_or_default(),
            None => self.window,
        };
        if window == 0 {
            return Gauge::unknown();
        }
        let percent = ((u128::from(self.prompt) * 100 / u128::from(window)).min(100)) as u8;
        let tone = match percent {
            0..=74 => "green",
            75..=89 => "orange",
            _ => "red",
        };
        let prefix = if self.estimated { "≈ " } else { "" };
        let label = format!(
            "{prefix}{percent} % · {} / {} tokens",
            tokens(&json!(self.prompt)),
            tokens(&json!(window))
        );
        Gauge {
            percent,
            estimated: self.estimated,
            tone,
            label,
        }
    }
}

pub struct Gauge {
    pub estimated: bool,
    pub percent: u8,
    pub tone: &'static str,
    pub label: String,
}
impl Gauge {
    fn unknown() -> Self {
        Self {
            estimated: false,
            percent: 0,
            tone: "unknown",
            label: "Mesure indisponible".into(),
        }
    }
}
impl crate::Thread {
    fn last_measured(&self) -> Option<&crate::Post> {
        // Un envoi en attente ne doit pas effacer la dernière mesure.
        self.posts
            .iter()
            .rev()
            .find(|p| p.metrics.is_some())
            .or_else(|| self.posts.last())
    }
}
impl Workspace {
    pub fn context_key(&self, session: &str) -> Option<String> {
        Some(
            self.threads
                .iter()
                .find(|t| t.session == session)?
                .last_measured()?
                .key
                .clone(),
        )
    }
    pub fn record_context(
        &mut self,
        session: &str,
        key: Option<String>,
        action: &str,
        report: &Value,
    ) {
        let Some(key) = key else { return };
        if self.context_key(session).as_ref() != Some(&key) {
            return;
        }
        let sample = match action {
            "context" => {
                if self
                    .link
                    .context_updates
                    .get(session)
                    .is_some_and(|(k, sample)| k == &key && sample.is_none())
                {
                    return;
                }
                let Some(reading) = Sample::local(report) else {
                    return;
                };
                Some(reading)
            }
            "compact"
                if report["published"].as_u64().unwrap_or_default() > 0
                    || report["deferred"] == true =>
            {
                None
            }
            _ => return,
        };
        self.link
            .context_updates
            .insert(session.into(), (key, sample));
    }
    pub fn gauge(&self, catalog: &Catalog) -> Gauge {
        let thread = &self.threads[self.ti];
        if let Some((key, sample)) = self.link.context_updates.get(&thread.session)
            && thread.last_measured().is_some_and(|p| &p.key == key)
        {
            return sample.as_ref().map_or_else(
                || Gauge {
                    label: "Nouvelle mesure au prochain appel".into(),
                    ..Gauge::unknown()
                },
                |s| s.gauge(catalog),
            );
        }
        thread
            .last_measured()
            .and_then(|p| p.metrics.as_ref()?.context.as_ref())
            .map_or_else(Gauge::unknown, |s| s.gauge(catalog))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_are_bound_to_the_thread_and_last_turn() {
        let mut w = Workspace::default();
        let catalog = Catalog::default();
        let frame = |seq: u64, id: &str, n: u64| json!({"seq":seq,"turns":[{"session":"ui-main","id":id,"question":"Q","result":{"host":"mac","text":"R","state":"answered","metrics":{"duration_ms":120,"context":{"prompt":n,"window":100,"estimated":false}}}}]});
        w.receive(frame(1, "first", 80), false);
        assert_eq!(w.gauge(&catalog).percent, 80);
        let key = w.context_key("ui-main");
        let report = json!({"last":{"prompt":92},"window":100});
        w.record_context("ui-main", key.clone(), "context", &report);
        assert_eq!(w.gauge(&catalog).tone, "red");
        w.record_context("ui-main", key.clone(), "compact", &json!({"published":0}));
        assert_eq!(w.gauge(&catalog).percent, 92);
        w.record_context("ui-main", key.clone(), "compact", &json!({"published":1}));
        w.record_context("ui-main", key.clone(), "context", &report);
        assert_eq!(w.gauge(&catalog).tone, "unknown");
        w.receive(frame(2, "second", 12), false);
        w.record_context("ui-main", key, "context", &report);
        assert_eq!(w.gauge(&catalog).percent, 12);
        w.ti = w.fresh();
        assert_eq!(w.gauge(&catalog).tone, "unknown");
    }
    #[test]
    fn boundaries_are_not_rounded_up() {
        for (n, tone, pct) in [
            (7499, "green", 74),
            (7500, "orange", 75),
            (8999, "orange", 89),
            (9000, "red", 90),
            (u64::MAX, "red", 100),
        ] {
            let v = json!({"window":10000,"window_source":"config","last":{"prompt":n,"cached":123},"totals":{"prompt":999999}});
            let gauge = Sample::local(&v).unwrap().gauge(&Catalog::default());
            assert_eq!((gauge.tone, gauge.percent), (tone, pct));
        }
    }
    #[test]
    fn missing_and_fallback_are_explicit() {
        assert!(Sample::local(&json!({"window":100})).is_none());
        assert!(Sample::local(&json!({"window":0,"last":{"prompt":15}})).is_none());
        let s =
            Sample::local(&json!({"window":100,"last":{"prompt":15},"window_source":"fallback"}))
                .unwrap();
        assert!(s.gauge(&Catalog::default()).label.starts_with('≈'));
        assert_eq!(
            Sample::remote("openrouter:test/model", 100)
                .unwrap()
                .gauge(&Catalog::default())
                .tone,
            "unknown"
        );
        assert!(Sample::remote("local:/private/path", 1).is_none());
    }
}
