//! Restarts crashed servers, with a limit.
//!
//! # What counts as a crash
//!
//! The container's main process exits with a code other than 0, and craftd
//! did not stop it itself. craftd's own stops (stop, kill, restart, backup
//! restore, delete) call [`CrashState::expect_stop`] first; the exit that
//! follows is ignored. A clean exit (code 0, e.g. `/stop` in the console)
//! leaves the server stopped and is not a crash.
//!
//! A server stopped with `docker stop` outside craftd usually exits with
//! 137/143 and is treated as a crash. Stop servers through craftd.
//!
//! # Restart limit
//!
//! Each server may be restarted `crash_max_attempts` times within
//! `crash_window_min` minutes (default 3 in 10). The next crash after that
//! sets `crashed_at`: the server shows as `crashed` and stays stopped until
//! someone starts it. Attempts are counted in memory; a craftd restart
//! starts counting again, but the `crashed` mark is in the database.
//!
//! # How it is detected
//!
//! From the Docker events stream (no polling, nothing to do while idle). The
//! containers' own Docker restart policy is switched off, otherwise Docker
//! and craftd would restart the server twice. Crashes while craftd was not
//! running are not handled afterwards.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex, MutexGuard,
    },
    time::Duration,
};

use futures_util::StreamExt;
use uuid::Uuid;

use crate::{
    db::{
        self,
        audit::{self, Action, NewEntry},
    },
    docker::{self, ContainerEvent, EventKind, ServerStatus, STOP_TIMEOUT_SECS},
    live,
    state::SharedState,
};

/// How long a stop requested by craftd is expected to take at most.
const EXPECTED_STOP_SECS: i64 = STOP_TIMEOUT_SECS + 30;
/// Pause before a crashed server is started again.
const RESTART_DELAY_MS: u64 = 5000;
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// What to do about a crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Start the server again; this is attempt number `attempt` (from 1).
    Restart { attempt: usize },
    /// Too many crashes: mark the server as crashed.
    GiveUp,
}

/// Decides about a crash at `now`, given the times of earlier restarts.
/// Restarts older than the window are forgotten; a restart is recorded.
pub fn decide(
    restarts: &mut VecDeque<i64>,
    now: i64,
    max_attempts: usize,
    window_secs: i64,
) -> Decision {
    while restarts.front().is_some_and(|t| now - t >= window_secs) {
        restarts.pop_front();
    }
    if restarts.len() < max_attempts {
        restarts.push_back(now);
        Decision::Restart {
            attempt: restarts.len(),
        }
    } else {
        Decision::GiveUp
    }
}

/// In-memory crash bookkeeping.
pub struct CrashState {
    /// Servers craftd is stopping on purpose, with the time of the request.
    expected: Mutex<HashMap<Uuid, i64>>,
    restarts: Mutex<HashMap<Uuid, VecDeque<i64>>>,
    restart_delay_ms: AtomicU64,
    /// craftd is shutting down: container exits are not crashes and do not
    /// change what is supposed to be running (see `scheduler::autostart`).
    shutting_down: AtomicBool,
}

impl Default for CrashState {
    fn default() -> Self {
        Self {
            expected: Mutex::default(),
            restarts: Mutex::default(),
            restart_delay_ms: AtomicU64::new(RESTART_DELAY_MS),
            shutting_down: AtomicBool::new(false),
        }
    }
}

impl CrashState {
    /// Shortens the pause before a restart (tests).
    #[cfg(test)]
    pub fn set_restart_delay(&self, delay: Duration) {
        let ms = u64::try_from(delay.as_millis()).unwrap_or(0);
        self.restart_delay_ms.store(ms, Ordering::Relaxed);
    }

    /// Call when craftd gets the signal to stop.
    pub fn set_shutting_down(&self) {
        self.shutting_down.store(true, Ordering::Relaxed);
    }

    fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Relaxed)
    }

    fn restart_delay(&self) -> Duration {
        Duration::from_millis(self.restart_delay_ms.load(Ordering::Relaxed))
    }

    fn expected(&self) -> MutexGuard<'_, HashMap<Uuid, i64>> {
        self.expected.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn restarts(&self) -> MutexGuard<'_, HashMap<Uuid, VecDeque<i64>>> {
        self.restarts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Call before stopping, killing or restarting a container: the exit
    /// that follows is not a crash. Forgotten when the container starts again.
    pub fn expect_stop(&self, server: Uuid, now: i64) {
        self.expected().insert(server, now);
    }

    pub fn clear_expected(&self, server: Uuid) {
        self.expected().remove(&server);
    }

    pub fn is_expected(&self, server: Uuid, now: i64) -> bool {
        self.expected()
            .get(&server)
            .is_some_and(|at| now - at <= EXPECTED_STOP_SECS)
    }

    fn decide(&self, server: Uuid, now: i64, max_attempts: usize, window_secs: i64) -> Decision {
        let mut all = self.restarts();
        decide(
            all.entry(server).or_default(),
            now,
            max_attempts,
            window_secs,
        )
    }

    pub fn forget(&self, server: Uuid) {
        self.expected().remove(&server);
        self.restarts().remove(&server);
    }
}

/// Starts watching Docker events. Returns immediately.
pub fn spawn(state: SharedState) {
    tokio::spawn(async move { watch(state).await });
}

async fn watch(state: SharedState) {
    let mut backoff = Duration::from_secs(1);
    loop {
        // Also after a reconnect: containers may have been created meanwhile.
        disable_docker_restart_policies(&state).await;
        let mut events = state.docker.events();
        while let Some(item) = events.next().await {
            match item {
                Ok(event) => {
                    backoff = Duration::from_secs(1);
                    let state = state.clone();
                    tokio::spawn(async move { handle(&state, event).await });
                }
                Err(e) => {
                    tracing::warn!("Docker event stream failed: {e}");
                    break;
                }
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

/// Containers created before craftd handled crashes have a Docker restart
/// policy; switch it off.
async fn disable_docker_restart_policies(state: &SharedState) {
    let servers = match db::servers::list_with_container(&state.db).await {
        Ok(servers) => servers,
        Err(e) => {
            tracing::error!("cannot list servers: {e}");
            return;
        }
    };
    for rec in servers {
        let (Ok(id), Some(container)) = (Uuid::parse_str(&rec.id), rec.container_id.as_deref())
        else {
            continue;
        };
        let Ok(managed) = docker::guard(&*state.docker, container, id).await else {
            continue;
        };
        if managed.auto_restart() {
            match state.docker.disable_auto_restart(&managed).await {
                Ok(()) => tracing::info!(server = %id, "turned off the Docker restart policy"),
                Err(e) => tracing::warn!(server = %id, "cannot turn off the restart policy: {e}"),
            }
        }
    }
}

/// Handles one container event.
pub async fn handle(state: &SharedState, event: ContainerEvent) {
    let id = event.server_id;
    let result = match event.kind {
        EventKind::Start => on_start(state, id).await,
        EventKind::Die { exit_code } => on_die(state, &event, exit_code).await,
    };
    if let Err(e) = result {
        tracing::error!(server = %id, "crash handling failed: {e}");
    }
}

async fn on_start(state: &SharedState, id: Uuid) -> sqlx::Result<()> {
    state.crash.clear_expected(id);
    if let Some(rec) = db::servers::find(&state.db, id).await? {
        if rec.crashed_at.is_some() {
            db::servers::set_crashed(&state.db, id, None).await?;
        }
        // However it was started, it is supposed to run now.
        db::autostart::set_desired_running(&state.db, id, true).await?;
    }
    Ok(())
}

async fn on_die(
    state: &SharedState,
    event: &ContainerEvent,
    exit_code: Option<i64>,
) -> sqlx::Result<()> {
    let id = event.server_id;
    // Containers stop with the host; that says nothing about the server.
    if state.crash.is_shutting_down() {
        return Ok(());
    }
    let Some(rec) = db::servers::find(&state.db, id).await? else {
        return Ok(());
    };
    // The event only counts for the server's own container.
    if rec.container_id.as_deref() != Some(event.container_id.as_str()) {
        return Ok(());
    }
    let now = db::now();
    if state.crash.is_expected(id, now) {
        return Ok(());
    }
    // Exit code 0 is a clean exit (`/stop` in the console): not a crash, but
    // the server is not supposed to run any more. Unknown is not worth a
    // restart.
    let Some(code) = exit_code else {
        return Ok(());
    };
    if code == 0 {
        return db::autostart::set_desired_running(&state.db, id, false).await;
    }
    tracing::warn!(server = %id, code, "server exited unexpectedly");

    let max = usize::try_from(rec.crash_max_attempts).unwrap_or(0);
    let decision = if rec.crash_restart {
        state.crash.decide(id, now, max, rec.crash_window_min * 60)
    } else {
        Decision::GiveUp
    };
    let Decision::Restart { attempt } = decision else {
        return give_up(state, id, &rec.name, code, now).await;
    };

    tokio::time::sleep(state.crash.restart_delay()).await;
    // The situation may have changed during the pause.
    if state.crash.is_expected(id, db::now()) || state.backups.job(id).is_some() {
        return Ok(());
    }
    let Some(rec) = db::servers::find(&state.db, id).await? else {
        return Ok(());
    };
    let (status, managed) = live::resolve_status(state, id, &rec).await;
    let Some(managed) = managed.filter(|_| status == ServerStatus::Stopped) else {
        // Already started again, or gone.
        return Ok(());
    };
    match state.docker.start(&managed).await {
        Ok(()) => {
            tracing::info!(server = %id, attempt, max, "restarted crashed server");
            let details = format!("exit code {code}, attempt {attempt}/{max}");
            record(state, Action::ServerCrashRestart, id, &rec.name, details).await
        }
        Err(e) => {
            tracing::error!(server = %id, "cannot restart crashed server: {e}");
            give_up(state, id, &rec.name, code, db::now()).await
        }
    }
}

async fn give_up(
    state: &SharedState,
    id: Uuid,
    name: &str,
    code: i64,
    now: i64,
) -> sqlx::Result<()> {
    db::servers::set_crashed(&state.db, id, Some(now)).await?;
    db::autostart::set_desired_running(&state.db, id, false).await?;
    tracing::error!(server = %id, "server crashed and is not restarted again");
    record(
        state,
        Action::ServerCrashed,
        id,
        name,
        format!("exit code {code}"),
    )
    .await
}

async fn record(
    state: &SharedState,
    action: Action,
    id: Uuid,
    name: &str,
    details: String,
) -> sqlx::Result<()> {
    let entry = NewEntry::new(action, None)
        .target_server(id, name)
        .details(details);
    audit::record(&state.db, entry, db::now()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: i64 = 600;

    #[test]
    fn restarts_up_to_the_limit_then_gives_up() {
        let mut restarts = VecDeque::new();
        assert_eq!(
            decide(&mut restarts, 1000, 3, WINDOW),
            Decision::Restart { attempt: 1 }
        );
        assert_eq!(
            decide(&mut restarts, 1010, 3, WINDOW),
            Decision::Restart { attempt: 2 }
        );
        assert_eq!(
            decide(&mut restarts, 1020, 3, WINDOW),
            Decision::Restart { attempt: 3 }
        );
        assert_eq!(decide(&mut restarts, 1030, 3, WINDOW), Decision::GiveUp);
        // Giving up does not record anything: still blocked a bit later.
        assert_eq!(decide(&mut restarts, 1500, 3, WINDOW), Decision::GiveUp);
    }

    #[test]
    fn old_restarts_leave_the_window() {
        let mut restarts = VecDeque::new();
        for t in [1000, 1100, 1200] {
            assert!(matches!(
                decide(&mut restarts, t, 3, WINDOW),
                Decision::Restart { .. }
            ));
        }
        assert_eq!(decide(&mut restarts, 1599, 3, WINDOW), Decision::GiveUp);
        // The first restart (1000) is exactly one window old: forgotten.
        assert_eq!(
            decide(&mut restarts, 1600, 3, WINDOW),
            Decision::Restart { attempt: 3 }
        );
        // 1100 expires at 1700, 1200 at 1800.
        assert_eq!(decide(&mut restarts, 1650, 3, WINDOW), Decision::GiveUp);
        assert_eq!(
            decide(&mut restarts, 1700, 3, WINDOW),
            Decision::Restart { attempt: 3 }
        );
    }

    #[test]
    fn a_stable_server_never_runs_out_of_attempts() {
        // One crash every 20 minutes, forever.
        let mut restarts = VecDeque::new();
        for i in 0..50 {
            assert_eq!(
                decide(&mut restarts, i * 1200, 3, WINDOW),
                Decision::Restart { attempt: 1 }
            );
        }
    }

    #[test]
    fn limit_and_window_are_configurable() {
        let mut restarts = VecDeque::new();
        assert_eq!(
            decide(&mut restarts, 0, 1, 60),
            Decision::Restart { attempt: 1 }
        );
        assert_eq!(decide(&mut restarts, 30, 1, 60), Decision::GiveUp);
        assert_eq!(
            decide(&mut restarts, 60, 1, 60),
            Decision::Restart { attempt: 1 }
        );
        // Zero attempts: never restart.
        assert_eq!(decide(&mut VecDeque::new(), 0, 0, 60), Decision::GiveUp);
    }

    #[test]
    fn expected_stops_expire_and_clear() {
        let state = CrashState::default();
        let id = Uuid::from_u128(1);
        assert!(!state.is_expected(id, 100));
        state.expect_stop(id, 100);
        assert!(state.is_expected(id, 100));
        assert!(state.is_expected(id, 100 + EXPECTED_STOP_SECS));
        assert!(!state.is_expected(id, 101 + EXPECTED_STOP_SECS));
        state.clear_expected(id);
        assert!(!state.is_expected(id, 100));
        // Other servers are not affected.
        state.expect_stop(id, 100);
        assert!(!state.is_expected(Uuid::from_u128(2), 100));
    }
}
