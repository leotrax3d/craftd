//! Live server status: container state, autopause, players and resource use.
//!
//! # How the status is determined
//!
//! - The container state (and health) comes from `docker inspect`.
//! - **Sleeping:** itzg's autopause suspends the JVM and creates
//!   `/data/.paused` (see [`crate::docker::SLEEP_MARKER`]); it removes the file
//!   when the server wakes. craftd sees the file through the bind mount, so
//!   one `lstat` is enough: no Docker exec, no connection to the server (which
//!   would wake it). The marker only counts while the container is running,
//!   so a stale file after a crash cannot make a stopped server look asleep.
//! - **Players** come from the Minecraft server list ping, and only for
//!   servers that are awake and healthy. Pinging a sleeping server would
//!   wake it.
//! - **CPU and memory** come from one non-streaming Docker stats request.
//!   CPU is computed from the difference to the previous sample, see
//!   [`CpuTracker`].

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use ts_rs::TS;
use uuid::Uuid;

use crate::{
    db::servers::ServerRecord,
    docker::{self, DockerError, Managed, ServerStatus},
    minecraft::ping,
    state::AppState,
};

/// Live data of one server, as polled by the UI.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ServerLive {
    pub id: String,
    pub status: ServerStatus,
    /// Only known while the server is running and answers the ping.
    pub players_online: Option<u32>,
    pub players_max: Option<u32>,
    /// Percent of one CPU core (200 means two busy cores). Known from the
    /// second sample on, while the server is running.
    pub cpu_percent: Option<f32>,
    pub memory_used_mb: Option<u32>,
    pub memory_limit_mb: Option<u32>,
}

/// State of a server whose container does not exist yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provision {
    /// The image is being pulled / the container created in the background.
    Pending,
    /// Setting up the container failed.
    Failed,
}

/// Servers whose container is being set up. In memory only: after a
/// restart of craftd a half-created server shows up as `missing`.
#[derive(Default)]
pub struct Provisioning(Mutex<HashMap<Uuid, Provision>>);

impl Provisioning {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Provision>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set(&self, id: Uuid, state: Provision) {
        self.lock().insert(id, state);
    }

    pub fn get(&self, id: Uuid) -> Option<Provision> {
        self.lock().get(&id).copied()
    }

    pub fn clear(&self, id: Uuid) {
        self.lock().remove(&id);
    }
}

/// Turns the cumulative CPU time Docker reports into a percentage.
///
/// Docker's one-shot stats carry no previous sample, so craftd remembers the
/// last one per server. Polls closer together than [`Self::MIN_INTERVAL`]
/// (several browsers at once) get the last computed value instead of noise.
#[derive(Default)]
pub struct CpuTracker(Mutex<HashMap<Uuid, CpuSample>>);

struct CpuSample {
    at: Instant,
    total_ns: u64,
    percent: Option<f32>,
}

impl CpuTracker {
    const MIN_INTERVAL: Duration = Duration::from_secs(1);

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, CpuSample>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn update(&self, id: Uuid, total_ns: u64, now: Instant) -> Option<f32> {
        let mut samples = self.lock();
        let percent = match samples.get(&id) {
            Some(prev) if now.duration_since(prev.at) < Self::MIN_INTERVAL => {
                return prev.percent;
            }
            // The counter restarts with the container.
            Some(prev) if total_ns >= prev.total_ns => {
                let elapsed_ns = now.duration_since(prev.at).as_nanos() as f64;
                Some(((total_ns - prev.total_ns) as f64 / elapsed_ns * 100.0) as f32)
            }
            _ => None,
        };
        samples.insert(
            id,
            CpuSample {
                at: now,
                total_ns,
                percent,
            },
        );
        percent
    }

    /// Drops the sample, e.g. when the server stops.
    pub fn forget(&self, id: Uuid) {
        self.lock().remove(&id);
    }
}

/// Status of a server without querying stats or players. Also returns the
/// verified container handle if there is one.
pub async fn resolve_status(
    state: &AppState,
    id: Uuid,
    rec: &ServerRecord,
) -> (ServerStatus, Option<Managed>) {
    let Some(container) = rec.container_id.as_deref() else {
        let status = match state.provisioning.get(id) {
            Some(Provision::Pending) => ServerStatus::Creating,
            Some(Provision::Failed) => ServerStatus::Failed,
            None => ServerStatus::Missing,
        };
        return (status, None);
    };
    match docker::guard(&*state.docker, container, id).await {
        Ok(c) => {
            let mut status = c.status();
            if status == ServerStatus::Running {
                status = docker::apply_sleep(status, sleep_marker_exists(state, id).await);
            }
            // The mark only counts while the container stays stopped.
            if status == ServerStatus::Stopped && rec.crashed_at.is_some() {
                status = ServerStatus::Crashed;
            }
            (status, Some(c))
        }
        Err(DockerError::NotFound) => (ServerStatus::Missing, None),
        Err(e) => {
            tracing::warn!(server = %id, "cannot determine server status: {e}");
            (ServerStatus::Unknown, None)
        }
    }
}

async fn sleep_marker_exists(state: &AppState, id: Uuid) -> bool {
    let marker = state.paths.server_dir(id).join(docker::SLEEP_MARKER);
    // lstat: never follow a symlink the container may have planted.
    tokio::fs::symlink_metadata(marker).await.is_ok()
}

/// Addresses to try for the server list ping: the container on its Docker
/// network first, then the published port on this host.
pub fn ping_addrs(c: &Managed, host_port: i64) -> Vec<SocketAddr> {
    let mut addrs = Vec::new();
    if let Some(ip) = c.ip() {
        addrs.push(SocketAddr::new(ip, docker::MINECRAFT_PORT));
    }
    if let Ok(port) = u16::try_from(host_port) {
        addrs.push(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port));
    }
    addrs
}

fn bytes_to_mb(bytes: u64) -> u32 {
    u32::try_from(bytes / (1024 * 1024)).unwrap_or(u32::MAX)
}

/// Full live data of one server.
pub async fn collect(state: &AppState, id: Uuid, rec: &ServerRecord) -> ServerLive {
    let (status, managed) = resolve_status(state, id, rec).await;
    let mut live = ServerLive {
        id: rec.id.clone(),
        status,
        players_online: None,
        players_max: None,
        cpu_percent: None,
        memory_used_mb: None,
        memory_limit_mb: None,
    };
    let Some(container) = managed else {
        state.cpu.forget(id);
        return live;
    };
    if !matches!(
        status,
        ServerStatus::Running | ServerStatus::Starting | ServerStatus::Sleeping
    ) {
        state.cpu.forget(id);
        return live;
    }

    match state.docker.stats(&container).await {
        Ok(stats) => {
            live.memory_used_mb = Some(bytes_to_mb(stats.memory_used_bytes));
            live.memory_limit_mb = Some(bytes_to_mb(stats.memory_limit_bytes));
            if status == ServerStatus::Sleeping {
                state.cpu.forget(id);
            } else {
                live.cpu_percent = state.cpu.update(id, stats.cpu_total_ns, Instant::now());
            }
        }
        Err(e) => tracing::debug!(server = %id, "cannot read container stats: {e}"),
    }
    // Only awake servers are pinged: a connection would wake a sleeping one.
    if status == ServerStatus::Running {
        if let Some(players) = ping::ping_any(&ping_addrs(&container, rec.port)).await {
            live.players_online = Some(players.online);
            live.players_max = Some(players.max);
        }
    }
    live
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_percent_from_samples() {
        let tracker = CpuTracker::default();
        let id = Uuid::from_u128(1);
        let t0 = Instant::now();
        // First sample: nothing to compare with.
        assert_eq!(tracker.update(id, 1_000_000_000, t0), None);
        // 5 s later the container used 2.5 s of CPU time: 50 % of a core.
        let t1 = t0 + Duration::from_secs(5);
        let p = tracker.update(id, 3_500_000_000, t1).expect("percent");
        assert!((p - 50.0).abs() < 0.01, "{p}");
        // Two busy cores.
        let t2 = t1 + Duration::from_secs(5);
        let p = tracker.update(id, 13_500_000_000, t2).expect("percent");
        assert!((p - 200.0).abs() < 0.01, "{p}");
        // A second poll within a second returns the last value unchanged.
        let p = tracker
            .update(id, 99_000_000_000, t2 + Duration::from_millis(200))
            .expect("percent");
        assert!((p - 200.0).abs() < 0.01, "{p}");
        // The counter restarted (container restarted): no value for one round.
        let t3 = t2 + Duration::from_secs(5);
        assert_eq!(tracker.update(id, 1_000, t3), None);
        // Forgetting starts over.
        tracker.forget(id);
        assert_eq!(tracker.update(id, 5_000, t3), None);
    }

    #[test]
    fn provisioning_registry() {
        let reg = Provisioning::default();
        let id = Uuid::from_u128(1);
        assert_eq!(reg.get(id), None);
        reg.set(id, Provision::Pending);
        assert_eq!(reg.get(id), Some(Provision::Pending));
        reg.set(id, Provision::Failed);
        assert_eq!(reg.get(id), Some(Provision::Failed));
        reg.clear(id);
        assert_eq!(reg.get(id), None);
    }

    #[test]
    fn memory_conversion_saturates() {
        assert_eq!(bytes_to_mb(3 * 1024 * 1024 + 5), 3);
        assert_eq!(bytes_to_mb(u64::MAX), u32::MAX);
    }
}
