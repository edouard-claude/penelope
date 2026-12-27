//! Catalogue OpenRouter et politique de cache. L’adaptateur fournit l’horloge et les E/S.
use serde_json::{Value, json};
use std::collections::HashSet;

const TTL: u64 = 3600;
const RETRY: u64 = 300;
pub const URL: &str = "https://openrouter.ai/api/v1/models";
pub type Entry = [String; 4];

#[derive(Default)]
pub struct Catalog {
    pub rows: Vec<Entry>,
    windows: std::collections::HashMap<String, u64>,
    at: u64,
    retry: u64,
    busy: bool,
    error: bool,
    volatile: bool,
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
    pub fn due(&self, t: u64) -> bool {
        !self.busy
            && (t < self.at || (t >= self.retry && (self.rows.is_empty() || t - self.at >= TTL)))
    }
    pub fn status(&self, now: u64) -> String {
        let seconds = now.saturating_sub(self.at);
        let age = crate::metrics::duration(seconds.saturating_mul(1000));
        match () {
            _ if self.busy => "Actualisation…".into(),
            _ if self.error && self.rows.is_empty() => "Catalogue indisponible".into(),
            _ if self.error => format!("Hors connexion · cache de {age}"),
            _ if self.volatile => "À jour · cache non enregistré".into(),
            _ if seconds < 60 => "À jour".into(),
            _ => format!("Actualisé il y a {age}"),
        }
    }
}

pub const LIMIT: usize = 8 * 1024 * 1024;

pub enum Operation {
    Read,
    Fetch,
    Save(String),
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

    pub async fn load(io: impl AsyncFn(Operation) -> Option<String>, now: fn() -> u64) -> Self {
        io(Operation::Read)
            .await
            .and_then(|s| Self::cached(&s, now()))
            .unwrap_or_default()
    }

    pub fn begin(&mut self) -> bool {
        !std::mem::replace(&mut self.busy, true)
    }

    pub async fn refresh(
        io: impl AsyncFn(Operation) -> Option<String>,
        now: fn() -> u64,
    ) -> Option<Self> {
        let Self { rows, windows, .. } = decode(&io(Operation::Fetch).await?)?;
        let at = now();
        let saved = io(Operation::Save(json!([at, rows, windows]).to_string()))
            .await
            .is_some();
        Some(Self {
            at,
            rows,
            windows,
            volatile: !saved,
            ..Self::default()
        })
    }

    pub fn complete(&mut self, result: Option<Self>, now: u64) {
        if let Some(catalog) = result {
            *self = catalog;
        } else {
            self.error = true;
            self.retry = now.saturating_add(RETRY);
            self.busy = false;
        }
    }
}

#[cfg(feature = "host")]
pub async fn io(op: Operation) -> Option<String> {
    use std::{env, fs, path::PathBuf};
    if matches!(op, Operation::Fetch) {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .ok()?;
        let mut response = client.get(URL).send().await.ok()?;
        if response.status() != 200 {
            return None;
        }
        let mut buf = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if buf.len() + chunk.len() > LIMIT {
                return None;
            }
            buf.extend_from_slice(&chunk);
        }
        return String::from_utf8(buf).ok();
    }
    let root = if cfg!(target_os = "macos") {
        PathBuf::from(env::var_os("HOME")?).join("Library/Caches")
    } else {
        env::var_os("XDG_CACHE_HOME")
            .or_else(|| env::var_os("LOCALAPPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".cache")
            })
    };
    let dir = root.join("PenelopeUI");
    let path = dir.join("openrouter-v1.json");
    match op {
        Operation::Read if fs::metadata(&path).ok()?.len() <= LIMIT as u64 => {
            fs::read_to_string(path).ok()
        }
        Operation::Save(data) if data.len() <= LIMIT => {
            fs::create_dir_all(&dir).ok()?;
            let tmp = dir.join(uuid::Uuid::new_v4().to_string());
            fs::write(&tmp, data)
                .and_then(|_| fs::rename(&tmp, path))
                .inspect_err(|_| {
                    let _ = fs::remove_file(tmp);
                })
                .ok()?;
            Some(String::new())
        }
        _ => None,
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

    #[cfg(feature = "host")]
    #[test]
    fn refreshed_prices_survive_reload_without_another_fetch() {
        let cache = std::cell::RefCell::new(String::new());
        let io = async |op| match op {
            Operation::Fetch => Some(
                json!({"data":[{"id":"test/model","architecture":{
                "input_modalities":["text"], "output_modalities":["text"]},
                "context_length":32000,"pricing":{"prompt":"0.00000015","completion":"0.000001"}}]})
                .to_string(),
            ),
            Operation::Save(text) => {
                cache.replace(text);
                Some(String::new())
            }
            Operation::Read => Some(cache.borrow().clone()),
        };
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let refreshed = Catalog::refresh(&io, || 100).await.unwrap();
                let loaded = Catalog::load(&io, || 105).await;
                assert_eq!(loaded.rows, refreshed.rows);
                assert_eq!(loaded.window(&loaded.rows[0][0]), Some(32000));
                assert_eq!(loaded.rows[0][2..], ["0.15", "1"]);
                assert!(!loaded.due(105));
                assert!(loaded.due(100 + TTL));
            });
    }

    #[test]
    fn stale_cache_remains_usable_during_retry() {
        let raw = r#"[100,[["test/id","title","0","1"]]]"#;
        assert!(Catalog::cached(raw, 99).is_none());
        assert!(Catalog::cached("broken", 100).is_none());
        let mut c = Catalog::cached(raw, 100 + TTL).unwrap();
        assert!(!c.due(99 + TTL));
        assert!(c.due(100 + TTL));
        assert!(c.begin());
        assert!(!c.begin());
        c.complete(None, 100 + TTL);
        assert_eq!(c.retry, 100 + TTL + RETRY);
        assert!(c.error);
        assert_eq!(c.status(100 + TTL), "Hors connexion · cache de 1 h");
        assert_eq!(c.search("title TEST").len(), 1);
        assert!(c.search("title unknown").is_empty());
        assert!(!c.due(c.retry - 1));
        assert_eq!(c.rows[0][0], "test/id");
        assert!(c.due(c.retry));
        assert!(c.begin());
        assert!(!c.due(c.retry));
        c.complete(Catalog::cached(raw, 123), 123);
        assert!(!c.busy());
        assert_eq!(c.status(123), "À jour");
    }
}
