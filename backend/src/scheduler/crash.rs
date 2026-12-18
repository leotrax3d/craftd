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
    docker::{self, ContainerEvent, EventKind, Managed, ServerStatus, STOP_TIMEOUT_SECS},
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
        turn_off_docker_restart(state, id, &managed).await;
    }
}

async fn turn_off_docker_restart(state: &SharedState, id: Uuid, managed: &Managed) {
    if managed.auto_restart() {
        match state.docker.disable_auto_restart(managed).await {
            Ok(()) => tracing::info!(server = %id, "turned off the Docker restart policy"),
            Err(e) => tracing::warn!(server = %id, "cannot turn off the restart policy: {e}"),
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
    // Docker must not restart the container behind craftd's back: that
    // would bypass the limit below.
    if let Some(container) = rec.container_id.as_deref() {
        if let Ok(managed) = docker::guard(&*state.docker, container, id).await {
            turn_off_docker_restart(state, id, &managed).await;
        }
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
    // A crash restart is a start like any other: containers from older
    // craftd versions get the current settings first.
    let managed = docker::refresh::recreate_if_outdated(state, id, &rec, &managed, false)
        .await
        .unwrap_or(managed);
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
    let reason = stop_and_explain(state, id).await;
    db::servers::set_crashed(&state.db, id, Some(now)).await?;
    db::servers::set_crash_reason(&state.db, id, reason.as_deref()).await?;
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

/// Makes sure the container stays down (Docker may have restarted it, see
/// the module docs) and reads why it crashed from its log.
async fn stop_and_explain(state: &SharedState, id: Uuid) -> Option<String> {
    let rec = db::servers::find(&state.db, id).await.ok()??;
    let managed = docker::guard(&*state.docker, rec.container_id.as_deref()?, id)
        .await
        .ok()?;
    turn_off_docker_restart(state, id, &managed).await;
    if managed.is_running() {
        tracing::warn!(server = %id, "container is running after giving up, stopping it");
        state.crash.expect_stop(id, db::now());
        if let Err(e) = state.docker.stop(&managed).await {
            tracing::error!(server = %id, "cannot stop the crashed server: {e}");
        }
    }
    read_reason(state, &managed).await
}

/// Lines of the container log read for the crash reason.
const REASON_TAIL: usize = 120;
/// The log of a stopped container ends by itself; this is only a safety net.
const REASON_READ_LIMIT: Duration = Duration::from_secs(5);
const REASON_READ_BYTES: usize = 128 * 1024;

async fn read_reason(state: &SharedState, managed: &Managed) -> Option<String> {
    let mut stream = state.docker.logs(managed, REASON_TAIL);
    let mut text = String::new();
    let read = async {
        while let Some(Ok(chunk)) = stream.next().await {
            text.push_str(&chunk);
            if text.len() > REASON_READ_BYTES {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(REASON_READ_LIMIT, read).await;
    extract_reason(&text)
}

/// Longest crash reason stored, in characters.
const REASON_MAX_CHARS: usize = 1500;
/// Lines kept after the line that starts the reason.
const REASON_MAX_LINES: usize = 12;
/// Lines that mark where an error starts (matched case-sensitively).
const ERROR_MARKERS: [&str; 6] = [
    "Incompatible mods found",
    "/ERROR]",
    "Exception in thread",
    "OutOfMemoryError",
    "Failed to start the minecraft server",
    "Mod resolution failed",
];

/// Picks the lines of a container log that explain why the server died: the
/// last line that looks like the start of an error and what follows it
/// (stack frames and the runner's own closing lines are left out). Without
/// such a line, the last few lines. `None` for an empty log.
pub fn extract_reason(log: &str) -> Option<String> {
    let lines: Vec<String> = log
        .lines()
        .map(clean_line)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let start = lines
        .iter()
        .rposition(|l| ERROR_MARKERS.iter().any(|m| l.contains(m)))
        .unwrap_or_else(|| lines.len().saturating_sub(5));
    let picked: Vec<&str> = lines[start..]
        .iter()
        .map(String::as_str)
        .filter(|l| !l.trim_start().starts_with("at ") && !l.contains("mc-server-runner"))
        .take(REASON_MAX_LINES)
        .collect();
    if picked.is_empty() {
        return None;
    }
    let text = picked.join("\n");
    Some(text.chars().take(REASON_MAX_CHARS).collect())
}

/// Removes ANSI escape sequences (colours) and other control characters.
fn clean_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next() == Some('[') {
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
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
    fn the_reason_starts_at_the_last_error_and_skips_noise() {
        let log = "[init] Starting\n\
            [17:52:39] [main/INFO]: Loading Minecraft 26.4\n\
            [17:52:39] [main/ERROR]: Incompatible mods found!\n\
            Some of your mods are incompatible\n\
            \tat net.fabricmc.Foo.bar(Foo.java:1)\n\
            \u{1b}[31m - Install almanac.\u{1b}[0m\n\
            2026-12-18T17:52:39Z\tWARN\tmc-server-runner\tMinecraft server failed\n";
        assert_eq!(
            extract_reason(log).as_deref(),
            Some(
                "[17:52:39] [main/ERROR]: Incompatible mods found!\n\
                 Some of your mods are incompatible\n - Install almanac."
            )
        );
    }

    #[test]
    fn without_an_error_line_the_reason_is_the_end_of_the_log() {
        let log: String = (1..=9).map(|i| format!("line {i}\n")).collect();
        assert_eq!(
            extract_reason(&log).as_deref(),
            Some("line 5\nline 6\nline 7\nline 8\nline 9")
        );
        assert_eq!(extract_reason(""), None);
        assert_eq!(extract_reason("\n  \n"), None);
        let huge = format!("[x/ERROR]: {}", "a".repeat(5000));
        assert_eq!(
            extract_reason(&huge).map(|r| r.chars().count()),
            Some(REASON_MAX_CHARS)
        );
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
