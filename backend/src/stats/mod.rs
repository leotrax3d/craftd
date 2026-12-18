//! Per-server statistics: a sampler, downsampling and player sessions.
//!
//! # What is sampled
//!
//! Every 30 seconds, for each server with a container:
//!
//! - **Running (awake):** CPU, memory and network rates from one Docker
//!   stats request; online players and their names from RCON `list` (the
//!   server list ping if RCON does not answer); tick rate and tick time
//!   from RCON (Paper `tps` and `mspt`, otherwise vanilla `tick query`,
//!   see [`parse`]). A command a server answers with "Unknown or incomplete
//!   command" (or something unreadable) is remembered per server and not
//!   sent again for [`UNSUPPORTED_RETRY_SECS`]; that is not an error and
//!   never costs the connection. RCON goes over the shared,
//!   long-lived connection of [`crate::rcon::pool`]: a new connection per
//!   sample would show up in the server log every 30 seconds.
//! - **Sleeping (autopause), stopped, crashed:** only the state, for the
//!   uptime bar. Nothing is sent to the server, so autopause stays
//!   undisturbed and a sleeping server is never woken. Its RCON connection
//!   is closed.
//! - **Disk use** of the server directory is measured every
//!   [`DISK_EVERY_SECS`], not on every sample.
//!
//! Samples are written in one transaction per round.
//!
//! # Sessions
//!
//! Joins and leaves are derived from the sampled player names ([`sessions`]):
//! a name that appears opens a session, one that disappears closes it. A
//! visit shorter than the sampling interval can be missed, and times are
//! only as exact as the interval. When a server stops or falls asleep, all
//! its sessions end. Sessions that were open when craftd stopped end at the
//! server's last sample.
//!
//! # Downsampling
//!
//! Raw samples are kept 48 hours, 5-minute averages 30 days and hourly ones
//! a year (see [`crate::db::stats`]). A background job builds the coarser
//! rows and deletes expired ones every five minutes.

mod disk;
pub mod parse;
pub mod series;
pub mod sessions;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use uuid::Uuid;

use crate::{
    db::{
        self,
        servers::{ServerRecord, ServerType},
        stats::{self as store, Sample, UpState, SAMPLE_SECS},
    },
    docker::{Managed, ServerStatus},
    live::{self, CpuTracker},
    minecraft::ping,
    rcon::{self, Target},
    state::SharedState,
};

/// Let Docker and the servers settle before the first sample.
const STARTUP_DELAY: Duration = Duration::from_secs(15);
/// Samples are taken this many seconds after the start of each interval, so
/// timer jitter never moves one into the neighbouring bucket.
const PHASE_SECS: i64 = 5;
/// The disk use of a server directory is measured this often.
const DISK_EVERY_SECS: i64 = 15 * 60;
/// A command a server does not know is not sent again for this long.
const UNSUPPORTED_RETRY_SECS: i64 = 10 * 60;
/// Upper bound for everything one server's probe may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// RCON commands answer in milliseconds; a slow one is not worth waiting for.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(3);
/// How often old rows are compacted and deleted.
const COMPACT_EVERY: Duration = Duration::from_secs(300);

/// Starts the sampler and the compaction job. Returns immediately.
pub fn spawn(state: SharedState) {
    tokio::spawn({
        let state = state.clone();
        async move {
            if let Err(e) = store::close_stale(&state.db).await {
                tracing::error!("cannot close old player sessions: {e}");
            }
            tokio::time::sleep(STARTUP_DELAY).await;
            let sampler = Sampler::default();
            loop {
                let now = db::now();
                sampler.tick(&state, now - now % SAMPLE_SECS).await;
                tokio::time::sleep(Duration::from_secs(delay_secs(db::now()))).await;
            }
        }
    });
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(COMPACT_EVERY);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        interval.tick().await;
        loop {
            interval.tick().await;
            if let Err(e) = maintain(&state, db::now()).await {
                tracing::error!("statistics compaction failed: {e}");
            }
        }
    });
}

/// Seconds until the next sampling moment after `now`.
fn delay_secs(now: i64) -> u64 {
    let wait = (PHASE_SECS - now).rem_euclid(SAMPLE_SECS);
    u64::try_from(if wait == 0 { SAMPLE_SECS } else { wait }).unwrap_or(30)
}

/// Builds the coarser rows and deletes what is past its retention.
pub async fn maintain(state: &SharedState, now: i64) -> sqlx::Result<()> {
    store::compact(&state.db, now).await?;
    let removed = store::delete_expired(&state.db, now).await?;
    if removed > 0 {
        tracing::debug!(removed, "deleted expired statistics");
    }
    Ok(())
}

struct NetSample {
    at: Instant,
    rx: u64,
    tx: u64,
}

/// What the sampler remembers between rounds.
#[derive(Default)]
pub struct Sampler {
    /// Own CPU tracker: the interval between our samples is the average
    /// the chart shows, whatever the browsers poll.
    cpu: CpuTracker,
    net: Mutex<HashMap<Uuid, NetSample>>,
    /// Last disk measurement per server: time and megabytes.
    disk: Mutex<HashMap<Uuid, (i64, f64)>>,
    /// Commands a server does not know, with the time until which they are
    /// not asked again.
    unsupported: Mutex<HashMap<Uuid, HashMap<&'static str, i64>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the running server told us.
#[derive(Debug, Default, PartialEq)]
struct Probe {
    players: Option<u32>,
    /// Names of the players online, if known.
    names: Option<Vec<String>>,
    tps: Option<f64>,
    mspt: Option<f64>,
}

impl Sampler {
    /// Takes one sample of every server and stores them. `ts` is the
    /// bucket the samples belong to.
    pub async fn tick(&self, state: &SharedState, ts: i64) {
        let servers = match db::servers::list_with_container(&state.db).await {
            Ok(servers) => servers,
            Err(e) => {
                tracing::error!("statistics: cannot list servers: {e}");
                return;
            }
        };
        let rounds = servers.iter().map(|rec| self.sample(state, rec, ts));
        let samples: Vec<Sample> = futures_util::future::join_all(rounds)
            .await
            .into_iter()
            .flatten()
            .collect();
        if let Err(e) = store::insert_raw(&state.db, &samples).await {
            tracing::error!("statistics: cannot store samples: {e}");
        }
        self.retain(&servers);
        state
            .rcon
            .reap_idle(|id| servers.iter().any(|s| s.id == id.to_string()));
    }

    /// Forgets servers that no longer exist.
    fn retain(&self, servers: &[ServerRecord]) {
        let keep = |id: &Uuid| servers.iter().any(|s| s.id == id.to_string());
        lock(&self.net).retain(|id, _| keep(id));
        lock(&self.disk).retain(|id, _| keep(id));
        lock(&self.unsupported).retain(|id, _| keep(id));
    }

    async fn sample(&self, state: &SharedState, rec: &ServerRecord, ts: i64) -> Option<Sample> {
        let id = Uuid::parse_str(&rec.id).ok()?;
        let (status, managed) = live::resolve_status(state, id, rec).await;
        let up = match status {
            ServerStatus::Running | ServerStatus::Starting => UpState::Run,
            ServerStatus::Sleeping => UpState::Sleep,
            ServerStatus::Stopped => UpState::Stop,
            ServerStatus::Crashed => UpState::Crash,
            // In between states: no sample, shown as a gap.
            _ => return None,
        };
        let mut sample = Sample::new(id, ts, up);
        match managed {
            Some(container) if up == UpState::Run => {
                self.measure(state, id, rec, status, &container, &mut sample)
                    .await;
            }
            _ => {
                self.cpu.forget(id);
                lock(&self.net).remove(&id);
                // The connection points at a stopped or suspended process.
                state.rcon.close(id);
                if up == UpState::Sleep {
                    sample.players = Some(0.0);
                }
                if let Err(e) = store::close_all(&state.db, id, ts).await {
                    tracing::warn!(server = %id, "cannot close player sessions: {e}");
                }
            }
        }
        sample.disk_mb = self.disk_mb(state, id, ts).await;
        Some(sample)
    }

    /// Resource use, players and tick rate of an awake server.
    async fn measure(
        &self,
        state: &SharedState,
        id: Uuid,
        rec: &ServerRecord,
        status: ServerStatus,
        container: &Managed,
        sample: &mut Sample,
    ) {
        match state.docker.stats(container).await {
            Ok(stats) => {
                const MB: f64 = 1024.0 * 1024.0;
                sample.mem_mb = Some(stats.memory_used_bytes as f64 / MB);
                sample.mem_limit_mb = Some(stats.memory_limit_bytes as f64 / MB);
                sample.cpu = self
                    .cpu
                    .update(id, stats.cpu_total_ns, Instant::now())
                    .map(f64::from);
                (sample.rx_bps, sample.tx_bps) =
                    self.net_rates(id, stats.net_rx_bytes, stats.net_tx_bytes, Instant::now());
            }
            Err(e) => tracing::debug!(server = %id, "statistics: no container stats: {e}"),
        }
        // A server that is still starting does not answer yet.
        if status != ServerStatus::Running {
            return;
        }
        let probe = self.probe(state, id, rec, container, sample.ts).await;
        sample.players = probe.players.map(f64::from);
        sample.tps = probe.tps;
        sample.mspt = probe.mspt;
        let names = match (&probe.names, probe.players) {
            (Some(names), _) => Some(names.clone()),
            // Nobody online is certain even without names.
            (None, Some(0)) => Some(Vec::new()),
            _ => None,
        };
        if let Some(names) = names {
            self.update_sessions(state, id, sample.ts, &names).await;
        }
    }

    async fn update_sessions(&self, state: &SharedState, id: Uuid, ts: i64, online: &[String]) {
        let result = async {
            let open = store::open_sessions(&state.db, id).await?;
            let d = sessions::diff(&open, online);
            store::apply_sessions(&state.db, id, ts, &d.joined, &d.left).await
        }
        .await;
        if let Err(e) = result {
            tracing::warn!(server = %id, "cannot update player sessions: {e}");
        }
    }

    /// Bytes per second since the previous sample; `None` for the first one
    /// and after the counters restarted with the container.
    fn net_rates(&self, id: Uuid, rx: u64, tx: u64, now: Instant) -> (Option<f64>, Option<f64>) {
        let mut nets = lock(&self.net);
        let prev = nets.insert(id, NetSample { at: now, rx, tx });
        let Some(prev) = prev else {
            return (None, None);
        };
        let secs = now.duration_since(prev.at).as_secs_f64();
        if secs < 0.5 || rx < prev.rx || tx < prev.tx {
            return (None, None);
        }
        (
            Some((rx - prev.rx) as f64 / secs),
            Some((tx - prev.tx) as f64 / secs),
        )
    }

    /// Asks the awake server: RCON first, the list ping as a fallback for
    /// the player count.
    async fn probe(
        &self,
        state: &SharedState,
        id: Uuid,
        rec: &ServerRecord,
        container: &Managed,
        ts: i64,
    ) -> Probe {
        let via_rcon = tokio::time::timeout(
            PROBE_TIMEOUT,
            self.probe_rcon(state, id, rec, container, ts),
        );
        let mut probe = via_rcon.await.ok().flatten().unwrap_or_default();
        if probe.players.is_none() {
            probe.players = ping::ping_any(&live::ping_addrs(container, rec.port))
                .await
                .map(|p| p.online);
        }
        probe
    }

    async fn probe_rcon(
        &self,
        state: &SharedState,
        id: Uuid,
        rec: &ServerRecord,
        container: &Managed,
        ts: i64,
    ) -> Option<Probe> {
        let ip = container.ip()?;
        let password = db::servers::rcon_password(&state.db, id)
            .await
            .map_err(|e| tracing::warn!(server = %id, "cannot read rcon password: {e}"))
            .ok()??;
        let target = Target {
            pool: &state.rcon,
            id,
            addr: SocketAddr::new(ip, rcon::PORT),
            password: &password,
        };
        let skip: Vec<&'static str> = lock(&self.unsupported)
            .get(&id)
            .map(|cmds| {
                cmds.iter()
                    .filter(|(_, until)| ts < **until)
                    .map(|(cmd, _)| *cmd)
                    .collect()
            })
            .unwrap_or_default();
        let (probe, unsupported) = probe_client(&target, rec.server_type, &skip).await;
        if !unsupported.is_empty() {
            let mut all = lock(&self.unsupported);
            let cmds = all.entry(id).or_default();
            cmds.retain(|_, until| ts < *until);
            for cmd in unsupported {
                cmds.insert(cmd, ts + UNSUPPORTED_RETRY_SECS);
            }
        }
        Some(probe)
    }

    /// Megabytes in the server directory, measured every
    /// [`DISK_EVERY_SECS`]; `None` in between.
    async fn disk_mb(&self, state: &SharedState, id: Uuid, ts: i64) -> Option<f64> {
        let due = lock(&self.disk)
            .get(&id)
            .is_none_or(|(at, _)| ts - at >= DISK_EVERY_SECS);
        if !due {
            return None;
        }
        let dir = state.paths.server_dir(id);
        let bytes = tokio::task::spawn_blocking(move || disk::dir_size(&dir))
            .await
            .ok()?;
        let mb = bytes as f64 / (1024.0 * 1024.0);
        lock(&self.disk).insert(id, (ts, mb));
        Some(mb)
    }
}

/// Runs `list` and the tick commands over the server's RCON connection,
/// except those in `skip`. Also returns the tick commands the server did
/// not understand, so the caller can stop asking.
async fn probe_client(
    target: &Target<'_>,
    kind: ServerType,
    skip: &[&'static str],
) -> (Probe, Vec<&'static str>) {
    let mut probe = Probe::default();
    let Some(list) = run(target, "list").await else {
        return (probe, Vec::new());
    };
    if let Some((count, names)) = parse::parse_list(&list) {
        probe.players = Some(count);
        probe.names = Some(names);
    }
    let mut unsupported = Vec::new();
    (probe.tps, probe.mspt) = tick_rates(target, kind, skip, &mut unsupported).await;
    (probe, unsupported)
}

/// One command with a short timeout; `None` if the connection failed.
async fn run(target: &Target<'_>, command: &str) -> Option<String> {
    target
        .exec_within(command, COMMAND_TIMEOUT)
        .await
        .ok()
        .map(|out| out.text)
}

/// Runs a tick command unless it is in `skip` and parses its answer. An
/// answer that is not understood (usually "Unknown or incomplete command")
/// puts the command on `unsupported`. The connection stays open either way:
/// the server answered, nothing is wrong with the transport.
async fn ask<T>(
    target: &Target<'_>,
    command: &'static str,
    skip: &[&'static str],
    unsupported: &mut Vec<&'static str>,
    parse: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    if skip.contains(&command) {
        return None;
    }
    let text = run(target, command).await?;
    let parsed = parse(&text);
    if parsed.is_none() {
        unsupported.push(command);
    }
    parsed
}

/// Tick rate and tick time (milliseconds): Paper's `tps` and `mspt`, then
/// vanilla's `tick query` (also on Fabric, Forge and NeoForge).
async fn tick_rates(
    target: &Target<'_>,
    kind: ServerType,
    skip: &[&'static str],
    unsupported: &mut Vec<&'static str>,
) -> (Option<f64>, Option<f64>) {
    if kind == ServerType::Paper {
        let tps = ask(target, "tps", skip, unsupported, parse::parse_tps).await;
        let mspt = ask(target, "mspt", skip, unsupported, parse::parse_mspt).await;
        if tps.is_some() || mspt.is_some() {
            return (tps, mspt);
        }
    }
    match ask(
        target,
        "tick query",
        skip,
        unsupported,
        parse::parse_tick_query,
    )
    .await
    {
        Some((tps, mspt)) => (Some(tps), Some(mspt)),
        None => (None, None),
    }
}
