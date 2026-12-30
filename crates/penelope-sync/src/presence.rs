//! Les sondes ne vont jamais dans le journal. Une réponse vaut pour un seul nonce.
//! Les certificats NATS séparent les sujets de réponse du Mac et du VPS.
use super::{Host, Journal, desktop};
use futures::StreamExt;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::{sync::watch, time::timeout};

use crate::activity::Phase;
#[derive(Clone)]
pub struct Pulse(
    watch::Sender<(u64, Instant, bool)>,
    watch::Sender<Option<(u64, Phase)>>,
);
impl Pulse {
    pub async fn start(j: &Journal, host: Host, probe: Option<String>) -> anyhow::Result<Self> {
        let client = j.client.clone();
        let mut requests = client.subscribe("penelope.probe.*").await?;
        let (tx, rx) = watch::channel((0, Instant::now(), false));
        let prefix = match host {
            Host::Mac => "mac",
            Host::Vps => "vps",
        };
        // La sonde ne doit jamais attendre le chargement des cartes. Seul un
        // compteur transite, jamais le contenu, les identifiants ou les décisions.
        let (counts, pending) = watch::channel(None);
        let (activity, phase) = watch::channel(None::<(u64, Phase)>);
        let mut updated = None::<Instant>;
        tokio::spawn(async move {
            while let Some(request) = requests.next().await {
                if rx.has_changed().is_err() {
                    break;
                }
                let Some(nonce) = request.subject.as_str().strip_prefix("penelope.probe.") else {
                    continue;
                };
                if nonce.len() != 32 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                let (seq, last, free) = *rx.borrow();
                if last.elapsed() > Duration::from_secs(12) {
                    continue;
                }
                let control = if host == Host::Mac {
                    let Some(ref addr) = probe else { continue };
                    if desktop::root().is_none() && !available(addr).await {
                        continue;
                    }
                    control_active()
                } else {
                    false
                };
                let mut body = json!({"seq":seq,"free":free,"control":control});
                if host == Host::Mac && desktop::root().is_some() {
                    if let Some((fence, code)) = *phase.borrow() {
                        body["activity"] = json!([fence, code]);
                    }
                    if updated.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)) {
                        updated = Some(Instant::now());
                        let counts = counts.clone();
                        tokio::spawn(async move {
                            let count = timeout(Duration::from_secs(3), desktop::pending_count())
                                .await
                                .ok()
                                .flatten();
                            counts.send_replace(count.map(|n| (Instant::now(), n)));
                        });
                    }
                    if let Some((at, n)) = *pending.borrow()
                        && at.elapsed() < Duration::from_secs(12)
                    {
                        body["pending"] = json!(n);
                    }
                }
                let _ = client
                    .publish(
                        format!("penelope.alive.{prefix}.{nonce}"),
                        body.to_string().into(),
                    )
                    .await;
            }
        });
        Ok(Self(tx, activity))
    }
    pub fn activity(&self, fence: u64, phase: Phase) {
        self.1.send_replace(Some((fence, phase)));
    }
    pub fn mark(&self, j: &Journal) {
        self.1.send_if_modified(|p| {
            if p.is_some_and(|(f, _)| j.state.active.values().all(|c| c.fence != f)) {
                *p = None;
                true
            } else {
                false
            }
        });
        let free = j.state.active.values().all(|claim| claim.host != Host::Vps);
        self.0.send_replace((j.state.seq, Instant::now(), free));
    }
}
async fn available(addr: &str) -> bool {
    timeout(Duration::from_millis(450), async {
        if let Some(dir) = desktop::root() {
            tokio::net::UnixStream::connect(dir.join("../Penelope/state/rpc.sock")).await?;
        }
        tokio::net::TcpStream::connect(addr).await
    })
    .await
    .is_ok_and(|v| v.is_ok())
}
fn control_active() -> bool {
    desktop::root()
        .and_then(|dir| dir.join("control.ready").metadata().ok())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(11))
}
fn route(head: u64, mac: Option<&Value>, vps: bool) -> Value {
    let (state, control) = match mac {
        Some(m) if m["seq"].as_u64().unwrap_or_default() >= head && m["free"] == true => {
            ("mac", m["control"] == true)
        }
        Some(_) => ("catchup", false),
        None if vps => ("vps", false),
        None => ("offline", false),
    };
    let mut result = json!({"state":state,"control":control,"vps":vps});
    if state == "mac"
        && let Some(n) = mac.and_then(|m| m["pending"].as_u64())
    {
        result["pending"] = json!(n);
    }
    result
}
pub async fn probe(j: &Journal) -> Value {
    let Ok(bytes) = super::random::<16>() else {
        return Value::Null;
    };
    let nonce = format!("{:032x}", u128::from_le_bytes(bytes));
    let Ok(mut replies) = j
        .client
        .subscribe(format!("penelope.alive.*.{nonce}"))
        .await
    else {
        return Value::Null;
    };
    let mut mac = None;
    let mut vps = false;
    let _ = j
        .client
        .publish(format!("penelope.probe.{nonce}"), Default::default())
        .await;
    let _ = timeout(Duration::from_millis(1200), async {
        while let Some(reply) = replies.next().await {
            if reply.subject.as_str().starts_with("penelope.alive.mac.") {
                mac = serde_json::from_slice(&reply.payload).ok();
            } else if reply.subject.as_str().starts_with("penelope.alive.vps.") {
                vps = true
            }
            if vps && mac.is_some() {
                break;
            }
        }
    })
    .await;
    let mut result = route(j.state.seq, mac.as_ref(), vps);
    if result["state"] == "mac"
        && j.state.active.len() == 1
        && let Some(active) = j.state.active.values().next()
        && active.host == Host::Mac
        && let Some(m) = mac
        && let Ok((f, code)) = serde_json::from_value::<(u64, Phase)>(m["activity"].clone())
        && f == active.fence
    {
        result["activity"] = json!(code);
    }
    result
}
#[test]
fn recovery_gate() {
    assert_eq!(route(42, None, false)["state"], "offline");
    assert_eq!(route(42, None, true)["state"], "vps");
    for (seq, free) in [(41, true), (42, false)] {
        let m = json!({"seq":seq,"free":free,"control":true});
        assert_eq!(route(42, Some(&m), true)["control"], false);
    }
    let active = json!({"seq":42,"free":true,"control":false,"pending":3});
    assert_eq!(route(42, Some(&active), true)["pending"], 3);
    assert!(route(43, Some(&active), true)["pending"].is_null());
    let m = json!({"seq":42,"free":true,"control":true});
    assert_eq!(route(42, Some(&m), true)["control"], true);
}
