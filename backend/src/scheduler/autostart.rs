//! Starts servers again after craftd (or the host) restarted.
//!
//! # What "was running" means
//!
//! craftd keeps `desired_running` per server: set when the container
//! starts (any start, see [`super::crash`]), cleared when a user stops or
//! kills it, when it exits cleanly (`/stop`) and when craftd gave up
//! restarting a crashed server. A crash that is still being restarted
//! keeps the flag. Exits while craftd itself shuts down are ignored, so a
//! host shutdown does not clear it.
//!
//! # At startup
//!
//! 1. Servers that are running now are marked as desired (covers the first
//!    start after an upgrade and starts done while craftd was down).
//! 2. Every server with "Start automatically" on and `desired_running`
//!    that is stopped is started, one after the other, [`STAGGER`] apart so
//!    a Raspberry Pi is not hit by all JVMs at once. Each start is written
//!    to the audit log without an actor.
//!
//! Servers that are asleep, running, being restored or backed up, or
//! marked as crashed are left alone. If Docker is not reachable yet
//! (host boot), servers whose state is unknown are retried
//! [`RETRIES`] times.

use std::time::Duration;

use uuid::Uuid;

use crate::{
    db::{
        self,
        audit::{self, Action, NewEntry},
        servers::ServerRecord,
    },
    docker::{self, ServerStatus},
    live,
    state::SharedState,
};

/// Pause between two automatic starts.
pub const STAGGER: Duration = Duration::from_secs(8);
/// Wait before the first attempt, and between retries while Docker is down.
const SETTLE: Duration = Duration::from_secs(5);
const RETRY_PAUSE: Duration = Duration::from_secs(10);
const RETRIES: usize = 12;

/// Timing, overridable in tests.
#[derive(Clone, Copy)]
pub struct Pace {
    pub settle: Duration,
    pub stagger: Duration,
    pub retry_pause: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            settle: SETTLE,
            stagger: STAGGER,
            retry_pause: RETRY_PAUSE,
        }
    }
}

/// Runs once in the background after startup.
pub fn spawn(state: SharedState) {
    tokio::spawn(async move {
        if let Err(e) = run(&state, Pace::default()).await {
            tracing::error!("automatic start failed: {e}");
        }
    });
}

enum Outcome {
    Started,
    /// Nothing to do for this server.
    Skipped,
    /// Docker did not answer; try again later.
    Retry,
}

pub async fn run(state: &SharedState, pace: Pace) -> sqlx::Result<()> {
    tokio::time::sleep(pace.settle).await;
    let mut pending = db::servers::list_with_container(&state.db).await?;
    for _ in 0..RETRIES {
        let mut retry = Vec::new();
        for rec in pending {
            mark_running(state, &rec).await;
            match start_if_due(state, &rec).await {
                Outcome::Started => tokio::time::sleep(pace.stagger).await,
                Outcome::Skipped => {}
                Outcome::Retry => retry.push(rec),
            }
        }
        if retry.is_empty() {
            return Ok(());
        }
        pending = retry;
        tokio::time::sleep(pace.retry_pause).await;
    }
    Ok(())
}

/// Records servers that are up right now as supposed to be running.
async fn mark_running(state: &SharedState, rec: &ServerRecord) {
    let Ok(id) = Uuid::parse_str(&rec.id) else {
        return;
    };
    let (status, _) = live::resolve_status(state, id, rec).await;
    if matches!(
        status,
        ServerStatus::Running | ServerStatus::Starting | ServerStatus::Sleeping
    ) {
        if let Err(e) = db::autostart::set_desired_running(&state.db, id, true).await {
            tracing::warn!(server = %id, "cannot record running server: {e}");
        }
    }
}

async fn start_if_due(state: &SharedState, rec: &ServerRecord) -> Outcome {
    let Ok(id) = Uuid::parse_str(&rec.id) else {
        return Outcome::Skipped;
    };
    match db::autostart::is_due(&state.db, id).await {
        Ok(true) => {}
        Ok(false) => return Outcome::Skipped,
        Err(e) => {
            tracing::warn!(server = %id, "cannot read autostart flag: {e}");
            return Outcome::Skipped;
        }
    }
    let _operation = state.operation(id).await;
    // Re-read under the lock: it may have changed while waiting.
    let Ok(Some(rec)) = db::servers::find(&state.db, id).await else {
        return Outcome::Skipped;
    };
    let (status, managed) = live::resolve_status(state, id, &rec).await;
    if status == ServerStatus::Unknown {
        return Outcome::Retry;
    }
    let Some(managed) = managed.filter(|_| status == ServerStatus::Stopped) else {
        return Outcome::Skipped;
    };
    if state.backups.is_restoring(id) || state.backups.job(id).is_some() {
        return Outcome::Skipped;
    }
    let managed = docker::refresh::recreate_if_outdated(state, id, &rec, &managed, false)
        .await
        .unwrap_or(managed);
    match state.docker.start(&managed).await {
        Ok(()) => {
            tracing::info!(server = %id, "started automatically");
            let entry = NewEntry::new(Action::ServerAutostart, None)
                .target_server(id, &rec.name)
                .details("system".to_string());
            if let Err(e) = audit::record(&state.db, entry, db::now()).await {
                tracing::warn!(server = %id, "cannot write audit entry: {e}");
            }
            Outcome::Started
        }
        Err(docker::DockerError::NotFound) => Outcome::Skipped,
        Err(e) => {
            tracing::error!(server = %id, "automatic start failed: {e}");
            Outcome::Skipped
        }
    }
}
