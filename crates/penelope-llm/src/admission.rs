//! Admission MLX partagée par les fournisseurs d'un catalogue. Un permis vit jusqu'au dernier octet.
use crate::{CancelToken, LlmError, LlmErrorKind, Result};
use penelope_kernel::config::Resources;
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Notify, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Reason {
    LocalReady,
    LocalUnavailable,
    MemoryPressure,
    QueueSaturated,
    ContextTooLarge,
    ThermalPressure,
    CpuPressure,
    CapacityUnknown,
    CloudApprovalRequired,
    ExportForbidden,
    PriceUnknown,
    BudgetExceeded,
    UserOverride,
    Cancelled,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Decision {
    RunLocal,
    WaitLocal(Reason),
    ReviewCloud,
    RunCloud,
    Refused(Reason),
    Cancelled,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Export {
    Forbidden,
    UnknownPrice,
    OverBudget,
    Pending,
    Approved,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Default)]
pub enum Target {
    #[default]
    Mlx,
    OpenRouter,
    Codex,
}
pub fn decide(target: Target, local: Reason, export: Export, cancelled: bool) -> Decision {
    use Decision::*;
    if cancelled {
        return Cancelled;
    }
    match target {
        Target::Mlx if local == Reason::LocalReady => RunLocal,
        Target::Mlx => WaitLocal(local),
        Target::OpenRouter | Target::Codex => match export {
            Export::Forbidden => Refused(Reason::ExportForbidden),
            Export::UnknownPrice => Refused(Reason::PriceUnknown),
            Export::OverBudget => Refused(Reason::BudgetExceeded),
            Export::Pending => ReviewCloud,
            Export::Approved => RunCloud,
        },
    }
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Sample {
    pub available_bytes: Option<u64>,
    pub pressure: Option<bool>,
    pub warning: Option<bool>,
    pub sensors: penelope_platform::sensors::Sensors,
    pub thermal: Option<bool>,
    pub swap: Option<String>,
    pub load: Option<f64>,
    pub timestamp_ms: u64,
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn probe() -> Sample {
    #[cfg(target_os = "macos")]
    {
        let read = |path: &str, args: &[&str]| {
            std::process::Command::new(path)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
        };
        let vm = read("/usr/bin/vm_stat", &[]).unwrap_or_default();
        let pages = |key: &str| {
            vm.lines()
                .find(|l| l.starts_with(key))?
                .split_once(':')?
                .1
                .trim()
                .trim_end_matches('.')
                .parse::<u64>()
                .ok()
        };
        let available_bytes =
            (|| {
                let size = vm
                    .split_once("page size of ")?
                    .1
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()?;
                Some(size.saturating_mul(
                    pages("Pages free:")?.saturating_add(pages("Pages inactive:")?),
                ))
            })();
        let stats = read(
            "/usr/sbin/sysctl",
            &[
                "-n",
                "kern.memorystatus_vm_pressure_level",
                "vm.swapusage",
                "vm.loadavg",
            ],
        )
        .unwrap_or_default();
        let mut lines = stats.lines();
        let level = lines.next().and_then(|s| s.parse::<u32>().ok());
        let sensors = penelope_platform::sensors::sample();
        Sample {
            available_bytes,
            // L'avertissement limite le parallélisme. Le niveau critique suspend tout.
            pressure: level.map(|n| n >= 4),
            warning: level.map(|n| n > 1),
            swap: lines.next().map(String::from),
            load: lines.next().and_then(|v| {
                v.trim_start_matches(['{', ' '])
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            }),
            timestamp_ms: now(),
            thermal: sensors.critical(),
            sensors,
        }
    }
    #[cfg(not(target_os = "macos"))]
    Sample {
        timestamp_ms: now(),
        ..Default::default()
    }
}
pub fn capacity(r: &Resources, s: &Sample, tokens: u64, time: u64) -> Reason {
    let fresh = time
        .checked_sub(s.timestamp_ms)
        .is_some_and(|age| age <= 5000);
    if fresh && s.thermal == Some(true) {
        return Reason::ThermalPressure;
    }
    if fresh && s.pressure == Some(true) {
        return Reason::MemoryPressure;
    }
    if fresh
        && r.max_load
            .zip(s.load)
            .is_some_and(|(limit, load)| load >= limit)
    {
        return Reason::CpuPressure;
    }
    let need = r
        .audio_bytes
        .saturating_add(r.resident_bytes)
        .saturating_add(tokens.saturating_mul(r.kv_bytes_per_token));
    let heavy = r.heavy_tokens.is_some_and(|limit| tokens >= limit);
    if heavy && fresh && s.warning == Some(true) {
        return Reason::MemoryPressure;
    }
    if heavy && r.kv_bytes_per_token == 0 {
        return Reason::CapacityUnknown;
    }
    match s.available_bytes.filter(|_| fresh) {
        Some(bytes) if bytes < need => Reason::MemoryPressure,
        None if heavy || need > 0 => Reason::CapacityUnknown,
        _ => Reason::LocalReady,
    }
}
fn concurrency(r: &Resources, s: &Sample, time: u64) -> usize {
    if s.warning == Some(true)
        || r.kv_bytes_per_token == 0
        || s.available_bytes.is_none()
        || !matches!(time.checked_sub(s.timestamp_ms), Some(0..=5000))
    {
        return 1;
    }
    r.slots.min(r.backend_slots).max(1)
}
#[derive(Clone, Default)]
pub struct Admission(Arc<Inner>);
#[derive(Default)]
struct Inner {
    state: Mutex<State>,
    notify: Notify,
    probe: tokio::sync::Mutex<()>,
}
#[derive(Default)]
struct State {
    next: u64,
    queue: Vec<(u64, Instant, bool, u64)>,
    active: usize,
    active_tokens: u64,
    sample: Sample,
    reason: Option<Reason>,
    resources: Resources,
    dir: Option<PathBuf>,
    manifests: std::collections::VecDeque<(String, serde_json::Value)>,
    last_tokens: u64,
    wait_ms: u64,
    pressure_until: Option<Instant>,
    last_interactive: Option<bool>,
}
impl State {
    fn defer_background(&self, time: u64) -> bool {
        self.sample.sensors.state.as_deref() == Some("serious")
            && time
                .checked_sub(self.sample.timestamp_ms)
                .is_some_and(|age| age <= 5000)
    }
    fn first(&self, at: Instant) -> Option<u64> {
        let time = now();
        self.queue
            .iter()
            // Laisser passer un petit tour si la tête ne tient pas en mémoire.
            // Une tâche vieillie qui tient seule peut attendre la vidange du KV.
            .filter(|(_, since, urgent, tokens)| {
                if !urgent && self.defer_background(time) {
                    return false;
                }
                let need = if at.duration_since(*since) >= Duration::from_secs(30) {
                    *tokens
                } else {
                    tokens.saturating_add(self.active_tokens)
                };
                capacity(&self.resources, &self.sample, need, time) == Reason::LocalReady
            })
            .min_by_key(|(id, since, urgent, _)| {
                // Give an aged job one slot between two interactive requests.
                let aged = at.duration_since(*since) >= Duration::from_secs(30);
                let priority = match (*urgent, aged, self.last_interactive) {
                    (false, true, Some(true)) => 0,
                    (true, _, _) | (false, true, None) => 1,
                    _ => 2,
                };
                (priority, *id)
            })
            .map(|x| x.0)
    }
}
pub(crate) struct Permit {
    gate: Admission,
    id: u64,
    started: bool,
    tokens: u64,
    lock: Option<std::fs::File>,
}
impl Drop for Permit {
    fn drop(&mut self) {
        let mut st = self.gate.0.state.lock().unwrap();
        if self.started {
            st.active -= 1;
            st.active_tokens = st.active_tokens.saturating_sub(self.tokens);
        } else {
            st.queue.retain(|e| e.0 != self.id);
        }
        self.lock.take();
        self.gate.0.notify.notify_waiters();
    }
}
tokio::task_local! {pub static INTERACTIVE:bool; pub static SCHEDULED:bool;}
impl Admission {
    pub fn configure(&self, r: Resources, dir: Option<PathBuf>) {
        let mut st = self.0.state.lock().unwrap();
        st.resources = r;
        st.dir = dir;
    }
    pub fn resources(&self) -> Resources {
        self.0.state.lock().unwrap().resources.clone()
    }
    pub(crate) fn rendered(&self, sid: Option<&str>, manifest: &crate::render::Manifest) {
        if let Some(id) = sid {
            let mut s = self.0.state.lock().unwrap();
            s.manifests.retain(|(old, _)| old != id);
            s.manifests
                .push_front((id.into(), serde_json::json!(manifest)));
            s.manifests.truncate(16);
        }
    }
    pub fn manifest(&self, sid: &str) -> serde_json::Value {
        self.0
            .state
            .lock()
            .unwrap()
            .manifests
            .iter()
            .find(|(id, _)| id == sid)
            .map(|(_, m)| m.clone())
            .unwrap_or_default()
    }
    pub(crate) fn failed(&self, reason: Reason) {
        self.0.state.lock().unwrap().reason = Some(reason);
    }
    pub fn status(&self) -> serde_json::Value {
        let st = self.0.state.lock().unwrap();
        serde_json::json!({"slots":concurrency(&st.resources,&st.sample,now()),"active_tokens":st.active_tokens,"queue":st.queue.len(),"active":st.active,"reason":st.reason,"sample":st.sample,"age_ms":now().checked_sub(st.sample.timestamp_ms).filter(|_|st.sample.timestamp_ms>0),"tokens":st.last_tokens,"wait_ms":st.wait_ms,"kv_bytes":(st.resources.kv_bytes_per_token>0).then(||st.resources.kv_bytes_per_token.saturating_mul(st.last_tokens))})
    }
    pub async fn measure(&self) {
        // Les adaptateurs de test isolés sans répertoire emploient une capacité synthétique.
        if self.0.state.lock().unwrap().dir.is_none() {
            return;
        }

        let _guard = self.0.probe.lock().await;
        if now().saturating_sub(self.0.state.lock().unwrap().sample.timestamp_ms) < 3000 {
            return;
        }
        let sample = tokio::task::spawn_blocking(probe).await.unwrap_or_default();
        self.0.state.lock().unwrap().sample = sample;
    }
    pub(crate) async fn acquire(&self, tokens: u64, cancel: &CancelToken) -> Result<Permit> {
        self.wait(tokens, cancel, Duration::from_secs(60)).await
    }
    pub(crate) async fn wait(
        &self,
        tokens: u64,
        cancel: &CancelToken,
        limit: Duration,
    ) -> Result<Permit> {
        let since = Instant::now();
        let id = {
            let mut s = self.0.state.lock().unwrap();
            s.next += 1;
            let id = s.next;
            s.queue.push((
                id,
                since,
                INTERACTIVE.try_with(|v| *v).unwrap_or(false),
                tokens,
            ));
            id
        };
        let mut permit = Permit {
            gate: self.clone(),
            id,
            started: false,
            tokens,
            lock: None,
        };
        let mut reason = Reason::CapacityUnknown;
        loop {
            let notified = self.0.notify.notified();
            if cancel.is_cancelled() {
                return Err(LlmError::new(
                    LlmErrorKind::Cancelled,
                    "annulé avant admission",
                ));
            }
            self.measure().await;
            if cancel.is_cancelled() {
                return Err(LlmError::new(
                    LlmErrorKind::Cancelled,
                    "annulé avant départ",
                ));
            }
            if since.elapsed() >= limit {
                return Err(LlmError::new(
                    LlmErrorKind::Other,
                    format!("MLX en attente ({reason:?}), réessayer ou annuler"),
                ));
            }
            reason = self.try_admit(&mut permit, tokens, since);
            if decide(Target::Mlx, reason, Export::Forbidden, false) == Decision::RunLocal {
                return Ok(permit);
            }
            let next = (Instant::now() + Duration::from_millis(500)).min(since + limit);
            let _ = tokio::time::timeout_at(next, notified).await;
        }
    }
    fn try_admit(&self, p: &mut Permit, tokens: u64, since: Instant) -> Reason {
        let mut s = self.0.state.lock().unwrap();
        let at = Instant::now();
        let total_tokens = s.active_tokens.saturating_add(tokens);
        let mut reason = capacity(&s.resources, &s.sample, total_tokens, now());
        let slots = concurrency(&s.resources, &s.sample, now());
        if s.sample.pressure == Some(true) && reason == Reason::MemoryPressure {
            s.pressure_until = Some(at + Duration::from_secs(5))
        }
        if s.pressure_until.is_some_and(|t| t > at) {
            reason = Reason::MemoryPressure
        }
        let interactive = s.queue.iter().find(|e| e.0 == p.id).is_some_and(|e| e.2);
        if reason == Reason::LocalReady && !interactive && s.defer_background(now()) {
            reason = Reason::ThermalPressure;
        }
        if reason == Reason::LocalReady && (s.first(at) != Some(p.id) || s.active >= slots) {
            reason = Reason::QueueSaturated
        }
        if reason == Reason::LocalReady
            && let Some(dir) = &s.dir
        {
            p.lock = (0..slots).find_map(|i| {
                let f = std::fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(dir.join(format!("mlx-{i}.lock")))
                    .ok()?;
                penelope_platform::try_exclusive(&f).then_some(())?;
                Some(f)
            });
            if p.lock.is_none() {
                reason = Reason::QueueSaturated
            }
        }
        s.reason = Some(reason);
        s.last_tokens = tokens;
        s.wait_ms = since.elapsed().as_millis() as u64;
        if reason == Reason::LocalReady {
            s.queue.retain(|e| e.0 != p.id);
            s.last_interactive = Some(interactive);
            s.active += 1;
            s.active_tokens = total_tokens;
            p.started = true;
            tracing::info!(
                tokens,
                wait_ms = s.wait_ms,
                queue = s.queue.len(),
                "MLX admis"
            );
        }
        reason
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aged_job_and_capacity() {
        let t = Instant::now();
        let mut s = State {
            queue: vec![(1, t, false, 1), (2, t, true, 1)],
            ..Default::default()
        };
        assert_eq!(s.first(t), Some(2));
        assert_eq!(s.first(t + Duration::from_secs(31)), Some(1));
        s.last_interactive = Some(false);
        assert_eq!(s.first(t + Duration::from_secs(31)), Some(2));
        s.last_interactive = Some(true);
        assert_eq!(s.first(t + Duration::from_secs(31)), Some(1));
        s.sample.sensors.state = Some("serious".into());
        s.sample.timestamp_ms = now();
        assert_eq!(s.first(t + Duration::from_secs(31)), Some(2));
        s.sample.timestamp_ms -= 6000;
        assert_eq!(s.first(t + Duration::from_secs(31)), Some(1));
        let r = Resources {
            audio_bytes: 50,
            kv_bytes_per_token: 2,
            heavy_tokens: Some(10),
            ..Default::default()
        };
        let mut sample = Sample {
            available_bytes: Some(70),
            ..Default::default()
        };
        assert_eq!(capacity(&r, &sample, 10, 0), Reason::LocalReady);
        assert_eq!(capacity(&r, &sample, 11, 0), Reason::MemoryPressure);
        assert_eq!(capacity(&r, &sample, 10, 5001), Reason::CapacityUnknown);
        sample.warning = Some(true);
        assert_eq!(capacity(&r, &sample, 10, 1), Reason::MemoryPressure);
        assert_eq!(capacity(&r, &sample, 1, 1), Reason::LocalReady);
        sample.pressure = Some(true);
        assert_eq!(capacity(&r, &sample, 1, 1), Reason::MemoryPressure);
        sample.thermal = Some(true);
        assert_eq!(capacity(&r, &sample, 1, 1), Reason::ThermalPressure);
    }
    #[tokio::test]
    async fn parallelism_requires_backend_capacity_and_cumulative_kv() {
        let a = Admission::default();
        let c = CancelToken::default();
        let mut r = Resources {
            slots: 3,
            backend_slots: 2,
            kv_bytes_per_token: 2,
            max_load: Some(6.),
            ..Default::default()
        };
        let mut sample = Sample {
            timestamp_ms: now(),
            available_bytes: Some(100),
            load: Some(7.),
            ..Default::default()
        };
        assert_eq!(capacity(&r, &sample, 1, now()), Reason::CpuPressure);
        sample.load = None;
        assert_eq!(concurrency(&r, &sample, now() + 6000), 1);
        assert_eq!(concurrency(&r, &sample, now()), 2);
        r.backend_slots = 1;
        assert_eq!(concurrency(&r, &sample, now()), 1);
        r.backend_slots = 2;
        a.configure(r, None);
        a.0.state.lock().unwrap().sample = sample;
        let mut heavy = Box::pin(a.acquire(51, &c));
        assert!(futures::poll!(&mut heavy).is_pending());
        let x = tokio::time::timeout(Duration::from_secs(1), a.acquire(30, &c))
            .await
            .unwrap()
            .unwrap();
        drop(heavy);
        assert!(
            tokio::time::timeout(Duration::from_millis(10), a.acquire(25, &c))
                .await
                .is_err()
        );
        let y = a.acquire(20, &c).await.unwrap();
        assert_eq!(a.status()["active"], 2);
        assert_eq!(a.status()["active_tokens"], 50);
        drop((x, y));
        assert_eq!(a.status()["active_tokens"], 0);
    }
    #[tokio::test(start_paused = true)]
    async fn a_slot_freed_at_the_deadline_cannot_start_a_request() {
        let limit = Duration::from_secs(1800);
        for ms in [1_799_999, 1_800_000, 1_800_001] {
            let a = Admission::default();
            let cancel = CancelToken::default();
            let busy = a.acquire(1, &cancel).await.unwrap();
            let mut next = Box::pin(a.wait(1, &cancel, limit));
            assert!(futures::poll!(&mut next).is_pending());
            tokio::time::advance(Duration::from_millis(ms)).await;
            drop(busy);
            assert_eq!(next.await.is_ok(), ms < 1_800_000);
            assert_eq!(a.status()["queue"], 0);
            assert_eq!(a.status()["active"], 0);
        }
    }
    #[tokio::test(start_paused = true)]
    async fn scheduled_wait_survives_75_seconds_and_runs_once_at_release() {
        let gate = Admission::default();
        let cancel = CancelToken::default();
        let first = gate.acquire(1, &cancel).await.unwrap();
        let start = Instant::now();
        let release = async {
            tokio::time::sleep(Duration::from_secs(75)).await;
            assert_eq!(gate.status()["queue"], 1);
            assert_eq!(gate.status()["active_tokens"], 1);
            drop(first);
        };
        let ((), second) = tokio::join!(release, gate.wait(2, &cancel, Duration::from_secs(1800)));
        let second = second.unwrap();
        assert_eq!(start.elapsed(), Duration::from_secs(75));
        assert_eq!(gate.status()["queue"], 0);
        assert_eq!(gate.status()["active_tokens"], 2);
        drop(second);
        assert_eq!(gate.status()["active"], 0);
    }

    #[tokio::test(start_paused = true)]
    async fn interactive_wait_survives_a_slow_slot_and_cancels_without_leaking() {
        let a = Admission::default();
        let c = CancelToken::default();
        let p = a.acquire(1, &c).await.unwrap();
        let limit = Duration::from_secs(1800);
        let mut next = Box::pin(INTERACTIVE.scope(true, a.wait(2, &c, limit)));
        assert!(
            tokio::time::timeout(Duration::from_secs(75), &mut next)
                .await
                .is_err()
        );
        assert_eq!(a.status()["queue"], 1);
        drop(p);
        let granted = tokio::time::timeout(Duration::from_secs(1), next)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(a.status()["active"], 1);
        assert!(a.status()["wait_ms"].as_u64().unwrap() >= 75000);
        let mut last = Box::pin(a.wait(2, &c, limit));
        assert!(
            tokio::time::timeout(Duration::from_secs(1), &mut last)
                .await
                .is_err()
        );
        c.cancel();
        assert!(last.await.is_err());
        drop(granted);
        assert_eq!(a.status()["queue"], 0);
        assert_eq!(a.status()["active"], 0);
    }
    #[tokio::test]
    async fn drop_and_cancel_release_every_slot() {
        let a = Admission::default();
        a.0.state.lock().unwrap().sample.timestamp_ms = now();
        let c = CancelToken::default();
        let p = a.acquire(1, &c).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(10), a.acquire(2, &c))
                .await
                .is_err()
        );
        assert_eq!(a.status()["queue"], 0);
        drop(p);
        assert_eq!(a.status()["active"], 0);
        c.cancel();
        assert!(a.acquire(1, &c).await.is_err());
        assert_eq!(a.status()["queue"], 0);
    }
}
