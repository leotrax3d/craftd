//! Runs schedules when they are due.
//!
//! A single task wakes up every [`TICK`] and starts what is due in the
//! `schedules` table. Schedules are stored, so they survive restarts: after
//! downtime, a schedule whose time passed runs once on the next tick.
//!
//! Phase 4a only knows backups ([`KIND_BACKUP`]). To add a kind (restarts,
//! RCON commands, announcements), store rows with a new `kind` and add an
//! arm to [`dispatch`]; the loop, the "next run" bookkeeping and the retry
//! rule stay as they are.

use std::time::Duration;

use uuid::Uuid;

use crate::{
    backups::{
        job::{self, Requester},
        schedule::{self, Spec},
        BackupError,
    },
    db::{
        self,
        backups::BackupKind,
        schedules::{self, ScheduleRow, KIND_BACKUP},
    },
    state::SharedState,
};

/// How often the table is checked.
pub const TICK: Duration = Duration::from_secs(30);
/// A schedule that could not start (server busy or starting) tries again
/// after this many seconds.
pub const RETRY_SECS: i64 = 300;

/// Starts the loop. Returns immediately.
pub fn spawn(state: SharedState) {
    tokio::spawn(async move {
        // Let the server settle (Docker, first requests) before the first run.
        tokio::time::sleep(Duration::from_secs(10)).await;
        let mut interval = tokio::time::interval(TICK);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            if let Err(e) = tick(&state, db::now()).await {
                tracing::error!("scheduler tick failed: {e}");
            }
        }
    });
}

/// Handles every schedule that is due at `now`; returns how many.
pub async fn tick(state: &SharedState, now: i64) -> sqlx::Result<usize> {
    let due = schedules::due(&state.db, now).await?;
    let count = due.len();
    for schedule in due {
        dispatch(state, schedule, now).await;
    }
    Ok(count)
}

async fn dispatch(state: &SharedState, row: ScheduleRow, now: i64) {
    let result = match row.kind.as_str() {
        KIND_BACKUP => run_backup(state, &row).await,
        other => {
            tracing::warn!(schedule = row.id, "unknown schedule kind {other:?}");
            Ok(())
        }
    };
    let bookkeeping = match result {
        // Could not start now: look again soon, and do not count it as a run.
        Err(BackupError::Busy | BackupError::ServerNotReady) => {
            tracing::info!(schedule = row.id, "scheduled backup skipped, server busy");
            schedules::set_next_run(&state.db, row.id, now + RETRY_SECS).await
        }
        other => {
            if let Err(e) = other {
                tracing::error!(schedule = row.id, "scheduled backup failed to start: {e}");
            }
            let next = schedule::next_run(&Spec::from_row(&row), now);
            schedules::advance(&state.db, row.id, now, next).await
        }
    };
    if let Err(e) = bookkeeping {
        tracing::error!(schedule = row.id, "cannot update schedule: {e}");
    }
}

async fn run_backup(state: &SharedState, row: &ScheduleRow) -> Result<(), BackupError> {
    let id = Uuid::parse_str(&row.server_id)
        .map_err(|_| BackupError::Internal("invalid server id in schedule".to_string()))?;
    let rec = db::servers::find(&state.db, id)
        .await?
        .ok_or(BackupError::ServerDirInvalid)?;
    let who = Requester {
        user: None,
        ip: None,
    };
    job::start_backup(state, id, &rec, BackupKind::Scheduled, who).await?;
    Ok(())
}
