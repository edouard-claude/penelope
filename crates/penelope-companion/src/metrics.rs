//! Mesures du tour confirmé par le journal. Les anciens échanges restent sans compteur.
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<crate::context::Sample>,
    pub duration_ms: u64,
    pub tokens: Option<Tokens>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    cached: u64,
}

pub fn exact(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}')
        }
        out.push(c)
    }
    out
}
fn decimal(tenths: u64) -> String {
    if tenths.is_multiple_of(10) {
        (tenths / 10).to_string()
    } else {
        format!("{},{}", tenths / 10, tenths % 10)
    }
}

fn compact(n: u64) -> String {
    if n < 1000 {
        return n.to_string();
    }
    // Arrondir une seule fois et changer de suffixe si l’arrondi atteint 1 000.
    let mut unit = 1000_u64;
    for suffix in ["k", "M", "G", "T", "P", "E"] {
        let tenth = unit / 10;
        let rounded = n / tenth + u64::from(n % tenth >= tenth / 2);
        if rounded < 10000 {
            return format!("{}{suffix}", decimal(rounded));
        }
        unit *= 1000;
    }
    unreachable!()
}

pub fn tokens(value: &serde_json::Value) -> String {
    value.as_u64().map_or_else(|| "…".into(), compact)
}

pub fn duration(ms: u64) -> String {
    if ms < 1000 {
        return format!("{ms} ms");
    }
    if ms < 59950 {
        return format!("{} s", decimal((ms + 50) / 100));
    }
    let seconds = ms / 1000 + u64::from(ms % 1000 >= 500);
    let (large, small, major, minor) = if seconds < 3600 {
        (seconds / 60, seconds % 60, "m", "s")
    } else {
        let minutes = (seconds + 30) / 60;
        if minutes < 1440 {
            (minutes / 60, minutes % 60, "h", "m")
        } else {
            let hours = (seconds + 1800) / 3600;
            (hours / 24, hours % 24, "j", "h")
        }
    };
    if small == 0 {
        format!("{large} {major}")
    } else {
        format!("{large} {major} {small} {minor}")
    }
}
impl Tokens {
    pub fn total(&self) -> u64 {
        self.input.saturating_add(self.output)
    }
    pub fn cached(&self) -> Option<u64> {
        (1..=self.input)
            .contains(&self.cached)
            .then_some(self.cached)
    }
}

impl Metrics {
    pub fn summary(&self) -> String {
        let time = duration(self.duration_ms);
        match &self.tokens {
            Some(t) => format!("{} tokens · {time}", compact(t.total())),
            None => time,
        }
    }
}

#[test]
fn display_usage() {
    let m: Metrics = serde_json::from_str(
        r#"{"duration_ms":3250,"tokens":{"input":5761,"output":22,"cached":2000}}"#,
    )
    .unwrap();
    assert_eq!(m.summary(), "5,8k tokens · 3,3 s");
    assert_eq!(duration(74), "74 ms");
    assert_eq!(duration(59996), "1 m");
    assert_eq!(duration(182000), "3 m 2 s");
    assert_eq!(
        serde_json::from_str::<Metrics>(r#"{"duration_ms":125}"#)
            .unwrap()
            .summary(),
        "125 ms"
    );
}

#[test]
fn compact_units() {
    for (value, label) in [
        (0, "0"),
        (999, "999"),
        (1000, "1k"),
        (1250, "1,3k"),
        (12000, "12k"),
        (999949, "999,9k"),
        (999950, "1M"),
        (2500000, "2,5M"),
        (1000000000, "1G"),
        (u64::MAX, "18,4E"),
    ] {
        assert_eq!(compact(value), label);
    }
    for (value, label) in [
        (0, "0 ms"),
        (999, "999 ms"),
        (1000, "1 s"),
        (57847, "57,8 s"),
        (60000, "1 m"),
        (3599500, "1 h"),
        (3720000, "1 h 2 m"),
        (86400000, "1 j"),
        (180000000, "2 j 2 h"),
    ] {
        assert_eq!(duration(value), label);
    }
}

#[test]
fn cached_tokens_are_already_in_input() {
    let mut count = Tokens {
        input: 10,
        output: 2,
        cached: 4,
    };
    assert_eq!(count.total(), 12);
    assert_eq!(count.cached(), Some(4));
    count.cached = 11;
    assert_eq!(count.cached(), None);
    count.input = u64::MAX;
    assert_eq!(count.total(), u64::MAX);
}
