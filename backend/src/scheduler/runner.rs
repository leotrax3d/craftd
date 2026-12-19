//! What a due schedule does, per kind.
//!
//! Restarts and commands only apply to a server that is awake: a sleeping
//! (autopaused) server is left alone, because waking it for a restart or a
//! command would defeat autopause. A stopped, starting or busy server is
//! skipped too. Skips are recorded as such in the run history.

use std::net::SocketAddr;

use uuid::Uuid;

use crate::{
    backups::{
        job::{self, Requester},
        BackupError,
    },
    db::{
        self,
        schedules::{RunStatus, ScheduleKind, ScheduleRow},
        servers::ServerRecord,
    },
    docker::{Managed, ServerStatus},
    live,
    rcon::{self, RconError},
    state::SharedState,
};

/// How a run ended. The codes are stored and translated by the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success(&'static str),
    /// Did not apply to the server's current state.
    Skipped(&'static str),
    Failed(&'static str),
    /// A backup could not start because the server is busy: try again soon,
    /// and do not count it as a run.
    Retry,
}

impl Outcome {
    pub fn status(self) -> (RunStatus, Option<&'static str>) {
        match self {
            Self::Success(code) => (RunStatus::Success, Some(code)),
            Self::Skipped(code) => (RunStatus::Skipped, Some(code)),
            Self::Failed(code) => (RunStatus::Failed, Some(code)),
            Self::Retry => (RunStatus::Skipped, Some("server_busy")),
        }
    }
}

/// Runs the action of a schedule.
pub async fn execute(state: &SharedState, row: &ScheduleRow) -> Outcome {
    let Ok(id) = Uuid::parse_str(&row.server_id) else {
        return Outcome::Failed("internal");
    };
    let rec = match db::servers::find(&state.db, id).await {
        Ok(Some(rec)) => rec,
        Ok(None) => return Outcome::Failed("server_missing"),
        Err(e) => {
            tracing::error!(schedule = row.id, "cannot read server: {e}");
            return Outcome::Failed("internal");
        }
    };
    match row.kind {
        ScheduleKind::Backup => Outcome::Failed("internal"),
        ScheduleKind::Restart => restart(state, id, &rec).await,
        ScheduleKind::Command => match row.command.as_deref() {
            Some(command) => command_run(state, id, &rec, command).await,
            None => Outcome::Failed("invalid_command"),
        },
    }
}

pub async fn start_backup(
    state: &SharedState,
    row: &ScheduleRow,
) -> Result<tokio::task::JoinHandle<Outcome>, Outcome> {
    let id = Uuid::parse_str(&row.server_id).map_err(|_| Outcome::Failed("internal"))?;
    let rec = db::servers::find(&state.db, id)
        .await
        .map_err(|_| Outcome::Failed("internal"))?
        .ok_or(Outcome::Failed("server_missing"))?;
    let who = Requester {
        user: None,
        ip: None,
    };
    match job::start_backup(state, id, &rec, Some(row.id), who).await {
        Ok((_, task)) => Ok(task),
        Err(BackupError::Busy | BackupError::ServerNotReady) => Err(Outcome::Retry),
        Err(e) => {
            tracing::error!(server = %id, "scheduled backup failed to start: {e}");
            Err(Outcome::Failed(e.code()))
        }
    }
}

/// The server must be awake and idle for a restart or command; otherwise
/// the reason it is skipped.
async fn awake(
    state: &SharedState,
    id: Uuid,
    rec: &ServerRecord,
    allow_backup: bool,
) -> Result<(ServerStatus, Managed), Outcome> {
    let (status, managed) = live::resolve_status(state, id, rec).await;
    let skip = match status {
        ServerStatus::Running => None,
        ServerStatus::Sleeping => Some("server_sleeping"),
        ServerStatus::Stopped | ServerStatus::Crashed | ServerStatus::Missing => {
            Some("server_not_running")
        }
        _ => Some("server_busy"),
    };
    if let Some(code) = skip {
        return Err(Outcome::Skipped(code));
    }
    if !allow_backup && state.backups.job(id).is_some() {
        return Err(Outcome::Skipped("server_busy"));
    }
    match managed {
        Some(managed) => Ok((status, managed)),
        None => Err(Outcome::Failed("server_missing")),
    }
}

async fn restart(state: &SharedState, id: Uuid, rec: &ServerRecord) -> Outcome {
    let _operation = state.operation(id).await;
    if state.backups.job(id).is_some() {
        return Outcome::Skipped("server_busy");
    }
    restart_awake(state, id, rec).await
}

/// Caller holds the operation lock and has checked for conflicting jobs.
pub async fn restart_awake(state: &SharedState, id: Uuid, rec: &ServerRecord) -> Outcome {
    let (_, managed) = match awake(state, id, rec, true).await {
        Ok(awake) => awake,
        Err(outcome) => return outcome,
    };
    let renewed =
        crate::docker::refresh::recreate_if_outdated(state, id, rec, &managed, true).await;
    state.crash.expect_stop(id, db::now());
    let result = match &renewed {
        Some(new) => state.docker.start(new).await,
        None => state.docker.restart(&managed).await,
    };
    match result {
        Ok(()) => Outcome::Success("restarted"),
        Err(e) => {
            tracing::error!(server = %id, "scheduled restart failed: {e}");
            Outcome::Failed("docker_error")
        }
    }
}

async fn command_run(state: &SharedState, id: Uuid, rec: &ServerRecord, command: &str) -> Outcome {
    let (_, managed) = match awake(state, id, rec, false).await {
        Ok(awake) => awake,
        Err(outcome) => return outcome,
    };
    match send_command(state, id, &managed, command).await {
        Ok(()) => Outcome::Success("command_sent"),
        Err(code) => Outcome::Failed(code),
    }
}

/// Runs one RCON command on an awake server; the error is a stable code.
pub async fn send_command(
    state: &SharedState,
    id: Uuid,
    managed: &Managed,
    command: &str,
) -> Result<(), &'static str> {
    // Validated again here: whatever is stored, only valid commands are sent.
    let command = rcon::validate_command(command).map_err(|_| "invalid_command")?;
    let password = db::servers::rcon_password(&state.db, id)
        .await
        .map_err(|e| {
            tracing::error!(server = %id, "cannot read rcon password: {e}");
            "internal"
        })?
        .ok_or("server_missing")?;
    let ip = managed.ip().ok_or("rcon_unavailable")?;
    state
        .rcon
        .exec(id, SocketAddr::new(ip, rcon::PORT), &password, command)
        .await
        .map_err(rcon_code)?;
    Ok(())
}

fn rcon_code(e: RconError) -> &'static str {
    match e {
        RconError::AuthFailed => "rcon_auth_failed",
        RconError::Timeout => "rcon_timeout",
        RconError::TooLong => "invalid_command",
        RconError::Io(_) | RconError::Protocol(_) => "rcon_unavailable",
    }
}

/// Sends an announcement if the server is awake; sleeping, stopped or busy
/// servers are skipped silently.
pub async fn announce(state: &SharedState, row: &ScheduleRow, index: usize) {
    let Ok(id) = Uuid::parse_str(&row.server_id) else {
        return;
    };
    let Ok(Some(rec)) = db::servers::find(&state.db, id).await else {
        return;
    };
    let Ok((_, managed)) = awake(state, id, &rec, false).await else {
        return;
    };
    let command = super::announce::command(row, index);
    if let Err(code) = send_command(state, id, &managed, &command).await {
        tracing::warn!(server = %id, schedule = row.id, "announcement failed: {code}");
    }
}
