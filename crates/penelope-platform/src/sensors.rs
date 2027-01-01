//! Optional native sensor helper for the isolated Mac installation. A missing
//! measurement is never reported as zero. Only the OS signal controls admission.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Sensors {
    pub state: Option<String>,
    pub cpu_c: Option<f64>,
    pub gpu_c: Option<f64>,
    pub fans_rpm: Option<Vec<Option<u32>>>,
}

impl Sensors {
    pub fn critical(&self) -> Option<bool> {
        match self.state.as_deref()? {
            "critical" => Some(true),
            "nominal" | "fair" | "serious" => Some(false),
            _ => None,
        }
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        for (label, reading) in [("CPU", self.cpu_c), ("GPU", self.gpu_c)] {
            if let Some(c) = reading {
                parts.push(format!("{label} {c:.1} °C"));
            }
        }
        if let Some(fans) = &self.fans_rpm
            && !fans.is_empty()
        {
            let speeds = fans
                .iter()
                .map(|n| n.map_or_else(|| "?".to_owned(), |v| v.to_string()))
                .collect::<Vec<_>>();
            parts.push(format!("{} tr/min", speeds.join(" / ")));
        }
        if let Some(state) = &self.state {
            parts.push(format!("macOS {state}"));
        }
        parts.join(" · ")
    }
}

pub fn sample() -> Sensors {
    #[cfg(target_os = "macos")]
    if let Ok(exe) = std::env::current_exe()
        && let Some(bin) = exe.parent()
        && bin.ends_with(".local/penelope-v2/bin")
        && let Some(p) = crate::process::probe_command(
            &bin.join("penelope-sensors"),
            &[],
            std::time::Duration::from_millis(800),
        )
        && p.ok
        && let Ok(sample) = serde_json::from_str(&p.stdout)
    {
        return sample;
    }
    Sensors::default()
}

#[test]
fn missing_probes_and_stopped_fans_are_distinct() {
    let empty: Sensors = serde_json::from_str("{}").unwrap();
    assert_eq!(empty.critical(), None);
    assert!(empty.summary().is_empty());
    let mac: Sensors =
        serde_json::from_str(r#"{"state":"critical","cpu_c":87.4,"fans_rpm":[0,null,3200]}"#)
            .unwrap();
    assert_eq!(mac.critical(), Some(true));
    assert_eq!(
        mac.summary(),
        "CPU 87.4 °C · 0 / ? / 3200 tr/min · macOS critical"
    );
}
