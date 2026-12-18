//! Server backups: `tar.zst` archives, restore, schedules and retention.
//!
//! # Model
//!
//! - An archive of a server directory lives in the **backup directory**
//!   (`<dir>/<server id>/<backup id>.tar.zst`), outside every server's data
//!   directory, so the file manager cannot reach it. The directory comes from
//!   the instance setting (admins, in the UI), else `CRAFTD_BACKUP_DIR`,
//!   else `CRAFTD_DATA_DIR/backups`. Each backup remembers its own path, so
//!   changing the directory leaves old backups usable where they are.
//! - Creating a backup is a background job ([`job`]). Per server only one job
//!   (backup or restore) runs at a time; globally at most [`GLOBAL_LIMIT`]
//!   run, the others wait (`queued`). Jobs run on a low-priority thread.
//! - Consistency: a server that is awake gets `save-off` + `save-all flush`
//!   over RCON first and `save-on` afterwards, always ([`quiesce`]). A
//!   sleeping (autopaused) server is archived directly without waking it: its
//!   world was saved when it paused. Servers that are starting, stopping or
//!   frozen are refused.
//! - Restore stops the server, extracts the archive into a fresh directory
//!   next to the live one, swaps the two atomically and keeps the previous
//!   data until the job is done ([`job::restore`]).
//! - **Retention** (`keep_last` of the schedule) removes the oldest
//!   *scheduled* backups after each successful scheduled backup. Manual
//!   backups are never removed automatically ([`retention`]).
//! - Schedules live in the generic `schedules` table (kind `backup`) and are
//!   driven by [`crate::scheduler`].

pub mod archive;
pub mod job;
pub mod quiesce;
pub mod retention;
pub mod schedule;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, AtomicU8, Ordering},
        Arc, Mutex, MutexGuard,
    },
};

use serde::Serialize;
use tokio::sync::Semaphore;
use ts_rs::TS;
use uuid::Uuid;

use crate::{docker::DockerError, rcon::RconError};

/// Backup and restore jobs running at the same time, across all servers.
pub const GLOBAL_LIMIT: usize = 2;
/// File name extension of archives.
pub const ARCHIVE_EXT: &str = ".tar.zst";

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    /// Another backup or restore of this server is running.
    #[error("another backup or restore of this server is running")]
    Busy,
    /// The server is starting, stopping or frozen.
    #[error("the server is not in a state that allows this")]
    ServerNotReady,
    #[error("the server directory is missing or not usable")]
    ServerDirInvalid,
    #[error("rcon: {0}")]
    Rcon(RconError),
    #[error("docker: {0}")]
    Docker(#[from] DockerError),
    #[error("archive refused: {0}")]
    ArchiveRefused(&'static str),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("{0}")]
    Internal(String),
}

impl BackupError {
    /// Stable code stored in the database and translated by the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Busy => "backup_busy",
            Self::ServerNotReady => "server_not_ready",
            Self::ServerDirInvalid => "server_dir_invalid",
            Self::Rcon(_) => "rcon_failed",
            Self::Docker(_) => "docker_error",
            Self::ArchiveRefused(_) => "archive_refused",
            Self::Io(e) if is_disk_full(e) => "disk_full",
            Self::Io(_) => "io_error",
            Self::Db(_) | Self::Internal(_) => "internal",
        }
    }
}

impl From<rustix::io::Errno> for BackupError {
    fn from(e: rustix::io::Errno) -> Self {
        Self::Io(e.into())
    }
}

fn is_disk_full(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::StorageFull || e.raw_os_error() == Some(libc::ENOSPC)
}

/// Warning codes of backups that completed (stored in `backups.error`).
pub mod warning {
    /// `save-on` could not be sent afterwards.
    pub const AUTOSAVE_NOT_RESTORED: &str = "autosave_not_restored";
    /// A sleeping server woke up while it was archived.
    pub const WOKE_DURING_BACKUP: &str = "woke_during_backup";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum JobKind {
    Backup,
    Restore,
}

/// What a running job is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Phase {
    /// Waiting for a free slot ([`GLOBAL_LIMIT`]).
    Queued = 0,
    /// Flushing the world to disk over RCON.
    Saving = 1,
    Archiving = 2,
    /// Restore: stopping the server.
    Stopping = 3,
    /// Restore: unpacking the archive.
    Extracting = 4,
    /// Restore: replacing the server directory.
    Swapping = 5,
    /// Restore: starting the server again.
    Starting = 6,
    /// Restore: deleting the previous data.
    Cleaning = 7,
}

impl Phase {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Saving,
            2 => Self::Archiving,
            3 => Self::Stopping,
            4 => Self::Extracting,
            5 => Self::Swapping,
            6 => Self::Starting,
            7 => Self::Cleaning,
            _ => Self::Queued,
        }
    }
}

/// Live progress of one job, updated by the worker thread.
#[derive(Debug, Default)]
pub struct Progress {
    phase: AtomicU8,
    /// Bytes of file data processed.
    pub done: AtomicU64,
    /// Expected total; 0 while unknown.
    pub total: AtomicU64,
}

impl Progress {
    pub fn set_phase(&self, phase: Phase) {
        self.phase.store(phase as u8, Ordering::Relaxed);
    }

    pub fn phase(&self) -> Phase {
        Phase::from_u8(self.phase.load(Ordering::Relaxed))
    }
}

struct Running {
    kind: JobKind,
    backup_id: Uuid,
    started_at: i64,
    progress: Arc<Progress>,
}

/// A job that ended, kept until the next job of the same server so the UI
/// can show how a restore went.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct FinishedJob {
    pub kind: JobKind,
    pub backup_id: String,
    pub ok: bool,
    /// Error or warning code, see [`BackupError::code`].
    pub error: Option<String>,
    /// Unix seconds.
    pub finished_at: i64,
}

/// A running or queued job, as exposed by the API.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct JobView {
    pub server_id: String,
    pub kind: JobKind,
    pub backup_id: String,
    pub phase: Phase,
    pub bytes_done: u64,
    /// `None` while unknown.
    pub bytes_total: Option<u64>,
    /// Unix seconds.
    pub started_at: i64,
}

/// Registry of running jobs and the global concurrency limit.
pub struct BackupManager {
    slots: Arc<Semaphore>,
    running: Mutex<HashMap<Uuid, Running>>,
    finished: Mutex<HashMap<Uuid, FinishedJob>>,
}

impl Default for BackupManager {
    fn default() -> Self {
        Self::with_limit(GLOBAL_LIMIT)
    }
}

impl BackupManager {
    pub fn with_limit(limit: usize) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(limit)),
            running: Mutex::default(),
            finished: Mutex::default(),
        }
    }

    fn running(&self) -> MutexGuard<'_, HashMap<Uuid, Running>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn finished(&self) -> MutexGuard<'_, HashMap<Uuid, FinishedJob>> {
        self.finished.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Claims the server for a job. Fails if it already has one.
    pub fn begin(
        &self,
        server: Uuid,
        kind: JobKind,
        backup_id: Uuid,
        now: i64,
    ) -> Result<Arc<Progress>, BackupError> {
        let mut running = self.running();
        if running.contains_key(&server) {
            return Err(BackupError::Busy);
        }
        let progress = Arc::new(Progress::default());
        running.insert(
            server,
            Running {
                kind,
                backup_id,
                started_at: now,
                progress: progress.clone(),
            },
        );
        self.finished().remove(&server);
        Ok(progress)
    }

    /// Releases the server and remembers how the job ended.
    pub fn end(&self, server: Uuid, ok: bool, error: Option<&str>, now: i64) {
        if let Some(job) = self.running().remove(&server) {
            self.finished().insert(
                server,
                FinishedJob {
                    kind: job.kind,
                    backup_id: job.backup_id.to_string(),
                    ok,
                    error: error.map(str::to_string),
                    finished_at: now,
                },
            );
        }
    }

    /// Waits for one of the global slots. `None` only if the semaphore was
    /// closed, which never happens; the job then runs without a limit.
    pub async fn slot(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.slots.clone().acquire_owned().await.ok()
    }

    pub fn is_restoring(&self, server: Uuid) -> bool {
        self.running()
            .get(&server)
            .is_some_and(|j| j.kind == JobKind::Restore)
    }

    pub fn job(&self, server: Uuid) -> Option<JobView> {
        self.running().get(&server).map(|j| view(server, j))
    }

    pub fn jobs(&self) -> Vec<JobView> {
        self.running().iter().map(|(id, j)| view(*id, j)).collect()
    }

    pub fn last_finished(&self, server: Uuid) -> Option<FinishedJob> {
        self.finished().get(&server).cloned()
    }
}

fn view(server: Uuid, j: &Running) -> JobView {
    let total = j.progress.total.load(Ordering::Relaxed);
    JobView {
        server_id: server.to_string(),
        kind: j.kind,
        backup_id: j.backup_id.to_string(),
        phase: j.progress.phase(),
        bytes_done: j.progress.done.load(Ordering::Relaxed),
        bytes_total: (total > 0).then_some(total),
        started_at: j.started_at,
    }
}

// --- Backup directory -------------------------------------------------------

/// Where the effective backup directory comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum DirSource {
    /// Set by an admin in the UI.
    Setting,
    /// `CRAFTD_BACKUP_DIR`.
    Env,
    /// `CRAFTD_DATA_DIR/backups`.
    Default,
}

#[derive(Debug, thiserror::Error)]
pub enum DirError {
    #[error("the path must be absolute and free of `..` and control characters")]
    NotAbsolute,
    #[error("the path must not be inside the servers' data directory")]
    InsideServers,
    #[error("the directory cannot be created or written to: {0}")]
    NotWritable(std::io::Error),
}

/// Checks and prepares a backup directory: absolute, creatable, writable and
/// **outside** the servers' data (where the file manager could reach it).
/// Returns the canonical path. Blocks.
pub fn validate_dir(dir: &Path, servers_dir: &Path) -> Result<PathBuf, DirError> {
    use std::os::unix::fs::DirBuilderExt;
    let text = dir.to_string_lossy();
    // Looked at as text: `Path::components` would hide an inner `.`.
    if !dir.is_absolute()
        || text.len() > 4096
        || text.chars().any(char::is_control)
        || text.split('/').any(|part| part == "." || part == "..")
    {
        return Err(DirError::NotAbsolute);
    }
    let create = |p: &Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(p)
    };
    create(servers_dir).map_err(DirError::NotWritable)?;
    let servers = std::fs::canonicalize(servers_dir).map_err(DirError::NotWritable)?;
    // Decide before creating anything: resolve symlinks of the part that
    // exists and append the rest (free of `.` and `..`, see above).
    let mut existing = dir;
    let mut rest = Vec::new();
    while std::fs::symlink_metadata(existing).is_err() {
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent;
            }
            _ => break,
        }
    }
    let mut resolved = std::fs::canonicalize(existing).map_err(DirError::NotWritable)?;
    resolved.extend(rest.iter().rev());
    if resolved.starts_with(&servers) {
        return Err(DirError::InsideServers);
    }
    create(dir).map_err(DirError::NotWritable)?;
    let canonical = std::fs::canonicalize(dir).map_err(DirError::NotWritable)?;
    if canonical.starts_with(&servers) {
        return Err(DirError::InsideServers);
    }
    let probe = canonical.join(".craftd-write-test");
    std::fs::write(&probe, b"").map_err(DirError::NotWritable)?;
    let _ = std::fs::remove_file(&probe);
    Ok(canonical)
}

/// The directory new backups go to: the admin's setting, else the
/// environment, else the default.
pub async fn target_dir(state: &crate::state::AppState) -> sqlx::Result<(PathBuf, DirSource)> {
    if let Some(dir) = crate::db::settings::get(&state.db, crate::db::settings::BACKUP_DIR).await? {
        return Ok((PathBuf::from(dir), DirSource::Setting));
    }
    let source = if state.paths.backup_dir_from_env {
        DirSource::Env
    } else {
        DirSource::Default
    };
    Ok((state.paths.backup_dir.clone(), source))
}

/// `true` for paths craftd may delete as a backup archive: absolute, a
/// `.tar.zst` file name. A guard against a damaged database row.
pub fn is_archive_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(ARCHIVE_EXT) && !n.starts_with('.'))
}

/// `YYYYMMDD-HHMMSS` in UTC, for file names.
pub fn utc_stamp(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (H. Hinnant), proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}
