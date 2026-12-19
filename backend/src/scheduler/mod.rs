//! Runs schedules when they are due, announces restarts and restarts
//! crashed servers.
//!
//! # How it works
//!
//! One task reads the `schedules` table, does what is due, and sleeps until
//! the next thing that needs it: a schedule that is due, an announcement
//! before a restart, or at most [`TICK`]. Editing a schedule wakes it early
//! ([`Wake`]). With nothing scheduled soon it wakes once a minute and reads
//! one indexed query.
//!
//! - **Kinds:** backup, restart and RCON command ([`runner`]). A schedule
//!   fires at wall-clock times in its own IANA time zone ([`timing`]).
//! - **Restart announcements** go out 10 minutes, 1 minute and 10 seconds
//!   before the restart ([`announce`]).
//! - **Persistence:** schedules, their next run and their run history are in
//!   SQLite and survive restarts.
//! - **Missed runs are not made up.** If craftd was not running when a
//!   schedule was due (or the host was suspended for more than
//!   [`MAX_LATE_SECS`]), that run is recorded as `missed` and the schedule
//!   moves on to its next time. A restart is never run retroactively.
//! - **Sleeping servers** (autopause) are left alone: restarts and commands
//!   are skipped instead of waking the server.
//! - **Crashes** are handled by [`crash`].
//! - **Autostart** after a restart of craftd or the host: [`autostart`].

pub mod announce;
pub mod autostart;
pub mod crash;
pub mod runner;
pub mod timing;

use std::{collections::HashMap, time::Duration};

use tokio::sync::Notify;
use uuid::Uuid;

use crate::{
    db::{
        self,
        audit::{self, Action, NewEntry},
        schedules::{self, RunRow, RunStatus, ScheduleKind, ScheduleRow},
    },
    state::SharedState,
};
use announce::Progress;
use runner::Outcome;
use timing::Spec;

/// The longest the loop sleeps.
pub const TICK: Duration = Duration::from_secs(60);
/// A schedule that could not start (server busy or starting) tries again
/// after this many seconds.
pub const RETRY_SECS: i64 = 300;
/// A run later than this is not made up (see the module docs).
pub const MAX_LATE_SECS: i64 = 120;
/// Let the server settle (Docker, first requests) before the first run.
const STARTUP_DELAY: Duration = Duration::from_secs(10);
/// Look this far ahead for restarts to announce.
const HORIZON_SECS: i64 = announce::LEAD_SECS[0] + 1;

/// Wakes the scheduler after a schedule was created or changed.
#[derive(Default)]
pub struct Wake(Notify);

impl Wake {
    pub fn wake(&self) {
        self.0.notify_one();
    }
}

/// Starts the scheduler and the crash watcher. Returns immediately.
pub fn spawn(state: SharedState) {
    crash::spawn(state.clone());
    autostart::spawn(state.clone());
    let started_at = db::now();
    tokio::spawn(async move {
        tokio::time::sleep(STARTUP_DELAY).await;
        let mut progress: HashMap<i64, Progress> = HashMap::new();
        loop {
            let now = db::now();
            let sleep = match tick(&state, now, started_at, &mut progress).await {
                Ok(sleep) => sleep,
                Err(e) => {
                    tracing::error!("scheduler tick failed: {e}");
                    TICK
                }
            };
            tokio::select! {
                () = tokio::time::sleep(sleep) => {}
                () = state.scheduler.0.notified() => {}
            }
        }
    });
}

/// Handles everything due at `now` and returns how long to sleep.
/// `started_at` is when craftd started: runs due before it were missed.
pub async fn tick(
    state: &SharedState,
    now: i64,
    started_at: i64,
    announced: &mut HashMap<i64, Progress>,
) -> sqlx::Result<Duration> {
    let rows = schedules::upcoming(&state.db, now + HORIZON_SECS).await?;
    let mut wake_at = now + i64::try_from(TICK.as_secs()).unwrap_or(60);
    let mut seen = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(run_at) = row.next_run_at else {
            continue;
        };
        seen.push(row.id);
        if run_at <= now {
            announced.remove(&row.id);
            due(state, row, run_at, now, started_at).await;
            // Look again soon: it may be due again (or retried) shortly.
            wake_at = wake_at.min(now + 1);
            continue;
        }
        if row.kind == ScheduleKind::Restart && row.announce {
            let before = announced
                .get(&row.id)
                .filter(|p| p.run_at == run_at)
                .copied()
                .unwrap_or_else(|| Progress::new(run_at));
            let (send, after) = announce::due(before, now);
            announced.insert(row.id, after);
            if let Some(index) = send {
                let state = state.clone();
                let row = row.clone();
                tokio::spawn(async move { runner::announce(&state, &row, index).await });
            }
            wake_at = wake_at.min(announce::next_event(after));
        } else {
            wake_at = wake_at.min(run_at);
        }
    }
    announced.retain(|id, _| seen.contains(id));
    let secs = (wake_at - now).max(1);
    Ok(Duration::from_secs(u64::try_from(secs).unwrap_or(1)))
}

/// Handles a schedule that is due: skips it if it is too late, otherwise
/// moves it to its next run and executes it.
async fn due(state: &SharedState, row: ScheduleRow, run_at: i64, now: i64, started_at: i64) {
    let next = match timing::next_run(&Spec::from_row(&row), now) {
        Ok(next) => next,
        Err(e) => {
            tracing::error!(schedule = row.id, "cannot compute the next run: {e}");
            now + 3600
        }
    };
    // Claim the run. Fails if the schedule was edited since it was read.
    match schedules::advance(&state.db, row.id, run_at, next).await {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => {
            tracing::error!(schedule = row.id, "cannot update schedule: {e}");
            return;
        }
    }
    if run_at < started_at || now - run_at > MAX_LATE_SECS {
        tracing::info!(schedule = row.id, "missed run is not made up");
        record(state, &row, now, RunStatus::Missed, None).await;
        return;
    }
    // Backups only start a background job, so they run right here. Restarts
    // wait for Docker and commands for RCON: those must not hold up the loop.
    if row.kind == ScheduleKind::Backup {
        match runner::start_backup(state, &row).await {
            Ok(task) => {
                let state = state.clone();
                tokio::spawn(async move {
                    let outcome = task.await.unwrap_or(Outcome::Failed("internal"));
                    finish(&state, row, next, now, outcome).await;
                });
            }
            Err(outcome) => finish(state, row, next, now, outcome).await,
        }
    } else {
        let state = state.clone();
        tokio::spawn(async move {
            let outcome = runner::execute(&state, &row).await;
            finish(&state, row, next, now, outcome).await;
        });
    }
}

async fn finish(state: &SharedState, row: ScheduleRow, next: i64, started: i64, outcome: Outcome) {
    if outcome == Outcome::Retry {
        tracing::info!(schedule = row.id, "server busy, trying again later");
        // Only if nobody changed the schedule in the meantime.
        let _ = schedules::advance(&state.db, row.id, next, started + RETRY_SECS).await;
        return;
    }
    if let Err(e) = schedules::set_last_run(&state.db, row.id, started).await {
        tracing::error!(schedule = row.id, "cannot update schedule: {e}");
    }
    let (status, message) = outcome.status();
    record(state, &row, started, status, message).await;
}

/// Writes the run history entry and, for runs that did something, the audit
/// log entry.
async fn record(
    state: &SharedState,
    row: &ScheduleRow,
    started: i64,
    status: RunStatus,
    message: Option<&str>,
) {
    let finished = db::now();
    let run = RunRow {
        schedule_id: row.id,
        started_at: started,
        finished_at: finished,
        status,
        message: message.map(str::to_string),
    };
    if let Err(e) = schedules::record_run(&state.db, &run).await {
        tracing::error!(schedule = row.id, "cannot record run: {e}");
    }
    if !matches!(status, RunStatus::Success | RunStatus::Failed) {
        return;
    }
    let Ok(server) = Uuid::parse_str(&row.server_id) else {
        return;
    };
    let name = match db::servers::find(&state.db, server).await {
        Ok(Some(rec)) => rec.name,
        _ => return,
    };
    let mut details = row.kind.as_str().to_string();
    if row.kind == ScheduleKind::Command {
        if let Some(command) = &row.command {
            details = format!("command: {command}");
        }
    }
    if status == RunStatus::Failed {
        details = format!("{details} failed: {}", message.unwrap_or("error"));
    }
    let entry = NewEntry::new(Action::ServerScheduleRun, None)
        .target_server(server, &name)
        .details(details);
    if let Err(e) = audit::record(&state.db, entry, finished).await {
        tracing::error!(schedule = row.id, "cannot write audit entry: {e}");
    }
}
