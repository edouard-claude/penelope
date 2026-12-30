//! Catalogue OpenRouter et politique de cache. L’adaptateur fournit l’horloge et les E/S.
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use std::collections::HashSet;

#[cfg(test)]
const TTL: u64 = 3600;
pub type Entry = [String; 4];

#[derive(Default)]
pub struct Catalog {
    pub rows: Vec<Entry>,
    windows: std::collections::HashMap<String, u64>,
    at: u64,

    busy: bool,
    error: bool,
}
pub(crate) fn valid(id: &str) -> bool {
    id.len() <= 160
        && id.matches('/').count() == 1
        && id.split('/').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
        })
}
fn price(v: &Value) -> String {
    let Some(n) = v
        .as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .map(|n| n * 1e6)
        .filter(|n| n.is_finite() && *n >= 0.)
    else {
        return "variable".into();
    };
    if n > 0. && n < 0.00000001 {
        return "<0.00000001".into();
    }
    format!("{n:.8}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}
#[cfg(test)]
fn parse(raw: &str) -> Option<Vec<Entry>> {
    Some(decode(raw)?.rows)
}
fn decode(raw: &str) -> Option<Catalog> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let mut windows = std::collections::HashMap::new();
    let mut seen = HashSet::new();
    let rows: Vec<_> = v["data"]
        .as_array()?
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            for field in ["input_modalities", "output_modalities"] {
                if !m["architecture"][field]
                    .as_array()?
                    .iter()
                    .any(|v| v == "text")
                {
                    return None;
                }
            }
            if !valid(id) || !seen.insert(id) {
                return None;
            }
            if let Some(n) = m["context_length"].as_u64().filter(|n| *n > 0) {
                windows.insert(id.to_owned(), n);
            }
            let p = &m["pricing"];
            Some([
                id.into(),
                m["name"].as_str().unwrap_or(id).into(),
                price(&p["prompt"]),
                price(&p["completion"]),
            ])
        })
        .collect();
    (!rows.is_empty()).then_some(Catalog {
        rows,
        windows,
        ..Default::default()
    })
}
impl Catalog {
    #[cfg(test)]
    fn cached(raw: &str, t: u64) -> Option<Self> {
        let mut v: Value = serde_json::from_str(raw).ok()?;
        let at = v[0].as_u64()?;
        let rows: Vec<Entry> = serde_json::from_value(v.get_mut(1)?.take()).ok()?;
        let windows = v
            .get_mut(2)
            .and_then(|w| serde_json::from_value(w.take()).ok())
            .unwrap_or_default();
        if at == 0 || at > t || rows.is_empty() || rows.iter().any(|r| !valid(&r[0])) {
            return None;
        }
        Some(Self {
            rows,
            windows,
            at,
            ..Default::default()
        })
    }
    pub fn window(&self, id: &str) -> Option<u64> {
        self.windows.get(id).copied()
    }
    pub fn snapshot(value: &Value) -> Option<Self> {
        let mut state = decode(&value.to_string())?;
        state.at = value["at"].as_u64()? / 1000;
        state.error = value["error"].is_string();
        Some(state)
    }
    pub fn status(&self, now: u64) -> String {
        let seconds = now.saturating_sub(self.at);
        let age = crate::metrics::duration(seconds.saturating_mul(1000));
        match () {
            _ if self.busy => "Actualisation…".into(),
            _ if self.error && self.rows.is_empty() => "Catalogue indisponible".into(),
            _ if self.error => format!("Hors connexion · cache de {age}"),
            _ if self.rows.is_empty() => "Aucun instantané".into(),
            _ if seconds < 60 => "À jour".into(),
            _ => format!("Actualisé il y a {age}"),
        }
    }
}

impl Catalog {
    pub fn loading() -> Self {
        Self {
            busy: true,
            ..Self::default()
        }
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn search(&self, query: &str) -> Vec<&Entry> {
        let query = query.to_lowercase();
        self.rows
            .iter()
            .filter(|entry| {
                let id = entry[0].to_lowercase();
                let title = entry[1].to_lowercase();
                query
                    .split_whitespace()
                    .all(|word| id.contains(word) || title.contains(word))
            })
            .collect()
    }

    pub fn begin(&mut self) -> bool {
        !std::mem::replace(&mut self.busy, true)
    }

    pub fn complete(&mut self, result: Option<Self>, _now: u64) {
        if let Some(catalog) = result {
            *self = catalog;
        } else {
            self.error = true;

            self.busy = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_new_providers_and_refreshes_prices() {
        let mut model = json!({"id":"test/new:beta","name":"New","architecture":{"input_modalities":["text"],"output_modalities":["text"]},"pricing":{"prompt":"0.000000035","completion":0.0000012}});
        let feed = |m: &Value| json!({"data":[m,m,{"id":"bad"}]}).to_string();
        let rows = parse(&feed(&model)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0], ["test/new:beta", "New", "0.035", "1.2"]);
        model["pricing"] = json!({"prompt":0,"completion":"-1"});
        assert_eq!(parse(&feed(&model)).unwrap()[0][2..], ["0", "variable"]);
        model["architecture"]["output_modalities"] = json!(["image"]);
        assert!(parse(&feed(&model)).is_none());
        assert!(parse(r#"{"data":[]}"#).is_none());
        assert!(parse("error").is_none());
    }

    #[test]
    fn snapshot_from_mac_contains_original_timestamp_and_price() {
        let v = json!({"at":100000,"data":[{"id":"test/model","architecture":{
                "input_modalities":["text"], "output_modalities":["text"]},
                "context_length":32000,"pricing":{"prompt":"0.00000015","completion":"0.000001"}}]});
        let loaded = Catalog::snapshot(&v).unwrap();
        assert_eq!(loaded.window(&loaded.rows[0][0]), Some(32000));
        assert_eq!(loaded.rows[0][2..], ["0.15", "1"]);
        assert_eq!(loaded.at, 100);
    }

    #[test]
    fn stale_cache_remains_usable_during_retry() {
        let raw = r#"[100,[["test/id","title","0","1"]]]"#;
        assert!(Catalog::cached(raw, 99).is_none());
        assert!(Catalog::cached("broken", 100).is_none());
        let mut c = Catalog::cached(raw, 100 + TTL).unwrap();
        assert!(c.begin());
        assert!(!c.begin());
        c.complete(None, 100 + TTL);
        assert!(c.error);
        assert_eq!(c.status(100 + TTL), "Hors connexion · cache de 1 h");
        assert_eq!(c.search("title TEST").len(), 1);
        assert!(c.search("title unknown").is_empty());
        assert_eq!(c.rows[0][0], "test/id");
        assert!(c.begin());
        c.complete(Catalog::cached(raw, 123), 123);
        assert!(!c.busy());
        assert_eq!(c.status(123), "À jour");
    }
}
