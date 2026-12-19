//! Backup and restore jobs: the orchestration around [`super::archive`].
//!
//! Both start in an API handler (or the scheduler), which checks everything
//! that can be refused immediately and claims the server, then continue in a
//! background task. Whatever happens, the claim is released when the task
//! ends ([`JobGuard`]) and the outcome is recorded.

use std::{
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
};

use uuid::Uuid;

use super::{
    archive::{self, ArchiveStats, ExtractLimits},
    quiesce::{self, NetRcon, Rcon},
    retention, warning, BackupError, JobKind, Phase, Progress, ARCHIVE_EXT,
};
use crate::{
    auth,
    db::{
        self,
        audit::{self, Action, NewEntry},
        backups::{BackupKind, BackupRow, BackupStatus, NewBackup},
        schedules::{self, ScheduleKind},
        servers::ServerRecord,
        users::User,
    },
    docker::{self, ServerStatus},
    live, rcon,
    scheduler::runner::{self, Outcome},
    state::{AppState, SharedState},
};

/// Warning: the server could not be started after the restore.
pub const WARNING_START_FAILED: &str = "start_failed";

/// How a backup treats the server's world.
pub enum Mode {
    /// Awake: flush and pause autosave over RCON.
    Awake(docker::Managed),
    /// Autopaused: the world was saved when it paused.
    Sleeping,
    /// Not running (or no container): nothing writes to the files.
    Stopped,
}

/// Decides how to back up a server in its current state.
pub async fn decide_mode(
    state: &AppState,
    id: Uuid,
    rec: &ServerRecord,
) -> Result<Mode, BackupError> {
    let (status, managed) = live::resolve_status(state, id, rec).await;
    match (status, managed) {
        (ServerStatus::Running, Some(m)) => Ok(Mode::Awake(m)),
        (ServerStatus::Sleeping, _) => Ok(Mode::Sleeping),
        (
            ServerStatus::Stopped
            | ServerStatus::Crashed
            | ServerStatus::Missing
            | ServerStatus::Failed,
            _,
        ) => Ok(Mode::Stopped),
        // Starting, stopping, frozen or unknown: the files may be mid-write.
        _ => Err(BackupError::ServerNotReady),
    }
}

/// Releases the server's job slot when dropped, recording the outcome.
pub struct JobGuard {
    state: SharedState,
    server: Uuid,
    outcome: Option<(bool, Option<String>)>,
}

impl JobGuard {
    fn new(state: &SharedState, server: Uuid) -> Self {
        Self {
            state: state.clone(),
            server,
            outcome: None,
        }
    }

    fn finish(mut self, ok: bool, code: Option<&str>) {
        self.outcome = Some((ok, code.map(str::to_string)));
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        let (ok, code) = self
            .outcome
            .take()
            .unwrap_or((false, Some("internal".to_string())));
        self.state
            .backups
            .end(self.server, ok, code.as_deref(), db::now());
    }
}

/// Who asked, for the audit log.
#[derive(Clone)]
pub struct Requester {
    pub user: Option<User>,
    pub ip: Option<IpAddr>,
}

async fn audit_event(
    state: &AppState,
    who: &Requester,
    action: Action,
    server: (Uuid, &str),
    details: String,
) {
    let mut entry = NewEntry::new(action, who.ip)
        .target_server(server.0, server.1)
        .details(details);
    if let Some(user) = &who.user {
        entry = entry.actor(user);
    }
    if let Err(e) = audit::record(&state.db, entry, db::now()).await {
        tracing::error!("cannot write audit log entry: {e}");
    }
}

pub fn archive_path(dir: &Path, server: Uuid, backup: Uuid) -> PathBuf {
    dir.join(server.to_string())
        .join(format!("{backup}{ARCHIVE_EXT}"))
}

// --- Backup ------------------------------------------------------------------

/// Starts a backup in the background and returns its (running) record.
pub async fn start_backup(
    state: &SharedState,
    server_id: Uuid,
    rec: &ServerRecord,
    schedule_id: Option<i64>,
    who: Requester,
) -> Result<(BackupRow, tokio::task::JoinHandle<Outcome>), BackupError> {
    let _operation = state.operation(server_id).await;
    let kind = if schedule_id.is_some() {
        BackupKind::Scheduled
    } else {
        BackupKind::Manual
    };
    // Refuse early; the task decides again once it has a slot.
    decide_mode(state, server_id, rec).await?;
    let backup_id = auth::random_uuid().map_err(|e| BackupError::Internal(e.to_string()))?;
    let now = db::now();
    let progress = state
        .backups
        .begin(server_id, JobKind::Backup, backup_id, now)?;
    let guard = JobGuard::new(state, server_id);

    let (dir, _) = super::target_dir(state).await?;
    let path = archive_path(&dir, server_id, backup_id);
    if let Some(parent) = path.parent() {
        tokio::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .await?;
    }
    let path_text = path.to_string_lossy().into_owned();
    let created_by = who.user.as_ref().map(|u| u.username.clone());
    db::backups::insert(
        &state.db,
        &NewBackup {
            id: backup_id,
            server_id,
            kind,
            schedule_id,
            path: &path_text,
            created_by: created_by.as_deref(),
            now,
        },
    )
    .await?;
    audit_event(
        state,
        &who,
        Action::ServerBackupCreate,
        (server_id, &rec.name),
        format!("{} {backup_id}", kind.as_str()),
    )
    .await;

    let row = db::backups::find(&state.db, backup_id)
        .await?
        .ok_or_else(|| BackupError::Internal("backup row vanished".to_string()))?;
    let task = tokio::spawn(run_backup(
        state.clone(),
        guard,
        progress,
        row.clone(),
        rec.name.clone(),
        who,
    ));
    Ok((row, task))
}

async fn run_backup(
    state: SharedState,
    guard: JobGuard,
    progress: Arc<Progress>,
    row: BackupRow,
    server_name: String,
    who: Requester,
) -> Outcome {
    let server_id = Uuid::parse_str(&row.server_id).unwrap_or_default();
    let backup_id = Uuid::parse_str(&row.id).unwrap_or_default();
    let path = PathBuf::from(&row.path);
    let _slot = state.backups.slot().await;

    let result = backup_inner(&state, server_id, &path, &progress, row.kind).await;
    match result {
        Ok((stats, size, warn, was_awake)) => {
            let raw = i64::try_from(stats.bytes).unwrap_or(i64::MAX);
            let size = i64::try_from(size).unwrap_or(i64::MAX);
            if let Err(e) =
                db::backups::mark_complete(&state.db, backup_id, size, raw, warn, db::now()).await
            {
                tracing::error!(backup = %backup_id, "cannot record finished backup: {e}");
                guard.finish(false, Some("internal"));
                return Outcome::Failed("internal");
            }
            tracing::info!(
                server = %server_id, backup = %backup_id, files = stats.files,
                skipped = stats.skipped, size, "backup finished"
            );
            let mut outcome = Outcome::Success(warn.unwrap_or("backup_saved"));
            if let Some(schedule_id) = row.schedule_id {
                let _operation = state.operation(server_id).await;
                // Re-read the association because deleting a schedule detaches its archives.
                let schedule = async {
                    if db::backups::find(&state.db, backup_id)
                        .await?
                        .and_then(|b| b.schedule_id)
                        != Some(schedule_id)
                    {
                        return Ok(None);
                    }
                    schedules::find(&state.db, server_id, schedule_id).await
                }
                .await;
                match schedule {
                    Ok(Some(schedule)) if schedule.kind == ScheduleKind::Backup => {
                        apply_retention(
                            &state,
                            server_id,
                            &server_name,
                            schedule_id,
                            schedule.keep_last,
                        )
                        .await;
                        if warn.is_none() && schedule.enabled && schedule.restart_after_backup {
                            outcome = if was_awake {
                                match db::servers::find(&state.db, server_id).await {
                                    Ok(Some(rec)) => {
                                        match runner::restart_awake(&state, server_id, &rec).await {
                                            Outcome::Success(_) => {
                                                Outcome::Success("backup_restarted")
                                            }
                                            Outcome::Skipped(_) => {
                                                Outcome::Success("backup_restart_skipped")
                                            }
                                            _ => Outcome::Failed("backup_restart_failed"),
                                        }
                                    }
                                    _ => Outcome::Failed("backup_restart_failed"),
                                }
                            } else {
                                Outcome::Success("backup_restart_skipped")
                            };
                        }
                    }
                    Err(e) => {
                        tracing::error!(server = %server_id, "cannot read backup schedule: {e}")
                    }
                    _ => {}
                }
                guard.finish(true, warn);
            } else {
                guard.finish(true, warn);
            }
            outcome
        }
        Err(e) => {
            tracing::warn!(server = %server_id, backup = %backup_id, "backup failed: {e}");
            remove_archive_files(&path).await;
            if let Err(e) =
                db::backups::mark_failed(&state.db, backup_id, e.code(), db::now()).await
            {
                tracing::error!(backup = %backup_id, "cannot record failed backup: {e}");
            }
            audit_event(
                &state,
                &who,
                Action::ServerBackupFailed,
                (server_id, &server_name),
                format!("backup {backup_id}: {}", e.code()),
            )
            .await;
            guard.finish(false, Some(e.code()));
            Outcome::Failed(e.code())
        }
    }
}

/// Returns the archive's stats, its size on disk and a warning code.
async fn backup_inner(
    state: &SharedState,
    id: Uuid,
    dest: &Path,
    progress: &Arc<Progress>,
    kind: BackupKind,
) -> Result<(ArchiveStats, u64, Option<&'static str>, bool), BackupError> {
    let exclusions = if kind == BackupKind::Scheduled {
        db::backups::exclusions(&state.db, id).await?
    } else {
        Vec::new()
    };
    let rec = db::servers::find(&state.db, id)
        .await?
        .ok_or(BackupError::ServerDirInvalid)?;
    let mode = decide_mode(state, id, &rec).await?;
    let server_dir = state.paths.server_dir(id);
    let (dest, progress_c) = (dest.to_path_buf(), progress.clone());

    let (stats, size, autosave_ok) = match &mode {
        Mode::Awake(managed) => {
            progress.set_phase(Phase::Saving);
            let ip = managed.ip().ok_or(BackupError::Rcon(rcon::RconError::Io(
                std::io::ErrorKind::NotConnected.into(),
            )))?;
            let password = db::servers::rcon_password(&state.db, id)
                .await?
                .ok_or_else(|| BackupError::Internal("server without rcon password".to_string()))?;
            let mut client =
                NetRcon::new(state.clone(), id, SocketAddr::new(ip, rcon::PORT), password);
            archive_quiesced(Some(&mut client), server_dir, dest, progress_c, exclusions).await?
        }
        Mode::Sleeping | Mode::Stopped => {
            archive_quiesced(None, server_dir, dest, progress_c, exclusions).await?
        }
    };

    let mut warn = (!autosave_ok).then_some(warning::AUTOSAVE_NOT_RESTORED);
    if matches!(mode, Mode::Sleeping) {
        // A player connecting wakes the server; the world may have changed
        // while the archive was written.
        let (status, _) = live::resolve_status(state, id, &rec).await;
        if status != ServerStatus::Sleeping {
            warn = warn.or(Some(warning::WOKE_DURING_BACKUP));
        }
    }
    Ok((stats, size, warn, matches!(mode, Mode::Awake(_))))
}

/// Archives the server directory; with `rcon`, between `save-off` /
/// `save-all flush` and `save-on` (see [`quiesce`]). Returns the stats, the
/// archive size and whether autosave is on again.
pub async fn archive_quiesced(
    rcon: Option<&mut dyn Rcon>,
    server_dir: PathBuf,
    dest: PathBuf,
    progress: Arc<Progress>,
    exclusions: Vec<String>,
) -> Result<(ArchiveStats, u64, bool), BackupError> {
    let work = async move {
        progress.set_phase(Phase::Archiving);
        let p = progress.clone();
        archive::run_low_priority(move || archive::create(&server_dir, &dest, &p, &exclusions))
            .await
    };
    match rcon {
        Some(rcon) => {
            let q = quiesce::with_saving_paused(rcon, work).await;
            let (stats, size) = q.result?;
            Ok((stats, size, q.autosave_restored))
        }
        None => {
            let (stats, size) = work.await?;
            Ok((stats, size, true))
        }
    }
}

/// Removes an archive and its partial file; missing files are fine.
async fn remove_archive_files(path: &Path) {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    for p in [path.to_path_buf(), PathBuf::from(partial)] {
        remove_file_if_regular(&p).await;
    }
}

/// Deletes only regular archives. Missing files have already been cleaned up.
pub async fn remove_file_if_regular(path: &Path) -> bool {
    let result = match tokio::fs::symlink_metadata(path).await {
        Ok(meta) if meta.is_file() => tokio::fs::remove_file(path).await,
        Ok(_) => Err(std::io::Error::other("not a regular file")),
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
            tracing::warn!("cannot delete {}: {e}", path.display());
            false
        }
    }
}

/// Deletes backups beyond the schedule's `keep_last`.
async fn apply_retention(
    state: &SharedState,
    server_id: Uuid,
    server_name: &str,
    schedule_id: i64,
    keep_last: i64,
) {
    let result: sqlx::Result<()> = async {
        let keep = usize::try_from(keep_last).unwrap_or(usize::MAX);
        let rows = db::backups::list_for_server(&state.db, server_id).await?;
        for id in retention::select_for_deletion(&rows, schedule_id, keep) {
            let Some(row) = rows.iter().find(|r| r.id == id) else {
                continue;
            };
            let path = Path::new(&row.path);
            if !super::is_archive_path(path) || !remove_file_if_regular(path).await {
                continue;
            }
            if let Ok(uuid) = Uuid::parse_str(&id) {
                db::backups::delete(&state.db, uuid).await?;
            }
            let who = Requester {
                user: None,
                ip: None,
            };
            audit_event(
                state,
                &who,
                Action::ServerBackupDelete,
                (server_id, server_name),
                format!("retention {id}"),
            )
            .await;
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        tracing::error!(server = %server_id, "retention failed: {e}");
    }
}

// --- Restore -------------------------------------------------------------------

/// Starts restoring `backup` in the background. The server is stopped, its
/// data replaced and, with `start_after`, started again.
pub async fn start_restore(
    state: &SharedState,
    server_id: Uuid,
    rec: &ServerRecord,
    backup: BackupRow,
    start_after: bool,
    who: Requester,
) -> Result<(), BackupError> {
    let backup_id = Uuid::parse_str(&backup.id)
        .map_err(|_| BackupError::Internal("invalid backup id".to_string()))?;
    let _operation = state.operation(server_id).await;
    check_restorable_state(state, server_id, rec).await?;
    let progress = state
        .backups
        .begin(server_id, JobKind::Restore, backup_id, db::now())?;
    let guard = JobGuard::new(state, server_id);
    audit_event(
        state,
        &who,
        Action::ServerBackupRestore,
        (server_id, &rec.name),
        format!("{backup_id} start={start_after}"),
    )
    .await;
    tokio::spawn(run_restore(
        state.clone(),
        guard,
        progress,
        backup,
        rec.name.clone(),
        start_after,
        who,
    ));
    Ok(())
}

/// Servers whose container is being created or whose state is unknown
/// cannot be restored: craftd cannot be sure nothing writes the files.
async fn check_restorable_state(
    state: &AppState,
    id: Uuid,
    rec: &ServerRecord,
) -> Result<ServerStatus, BackupError> {
    let (status, _) = live::resolve_status(state, id, rec).await;
    match status {
        ServerStatus::Creating | ServerStatus::Unknown | ServerStatus::Stopping => {
            Err(BackupError::ServerNotReady)
        }
        status => Ok(status),
    }
}

async fn run_restore(
    state: SharedState,
    guard: JobGuard,
    progress: Arc<Progress>,
    backup: BackupRow,
    server_name: String,
    start_after: bool,
    who: Requester,
) {
    let server_id = Uuid::parse_str(&backup.server_id).unwrap_or_default();
    let _slot = state.backups.slot().await;
    match restore_inner(&state, server_id, &backup, start_after, &progress).await {
        Ok(warn) => {
            tracing::info!(server = %server_id, backup = %backup.id, "restore finished");
            guard.finish(true, warn);
        }
        Err(e) => {
            tracing::warn!(server = %server_id, backup = %backup.id, "restore failed: {e}");
            audit_event(
                &state,
                &who,
                Action::ServerBackupFailed,
                (server_id, &server_name),
                format!("restore {}: {}", backup.id, e.code()),
            )
            .await;
            guard.finish(false, Some(e.code()));
        }
    }
}

async fn restore_inner(
    state: &SharedState,
    id: Uuid,
    backup: &BackupRow,
    start_after: bool,
    progress: &Arc<Progress>,
) -> Result<Option<&'static str>, BackupError> {
    let rec = db::servers::find(&state.db, id)
        .await?
        .ok_or(BackupError::ServerDirInvalid)?;
    let archive_file = PathBuf::from(&backup.path);
    if !super::is_archive_path(&archive_file) {
        return Err(BackupError::ArchiveRefused("invalid archive path"));
    }

    // 1. The server must not run while its files are replaced.
    progress.set_phase(Phase::Stopping);
    stop_if_running(state, id, &rec).await?;

    // 2. Unpack next to the live directory (same filesystem for the swap).
    progress.set_phase(Phase::Extracting);
    progress.done.store(0, std::sync::atomic::Ordering::Relaxed);
    progress.total.store(
        u64::try_from(backup.raw_bytes).unwrap_or(0),
        std::sync::atomic::Ordering::Relaxed,
    );
    let live_dir = state.paths.server_dir(id);
    let servers_dir = state.paths.data_dir.join("servers");
    let tag = auth::random_hex(6).map_err(|e| BackupError::Internal(e.to_string()))?;
    let fresh = servers_dir.join(format!(".restore-{id}-{tag}"));
    let extracted = {
        let (fresh, live_dir, p) = (fresh.clone(), live_dir.clone(), progress.clone());
        archive::run_low_priority(move || {
            archive::extract(
                &archive_file,
                &fresh,
                &live_dir,
                &p,
                ExtractLimits::default(),
            )
        })
        .await
    };
    if let Err(e) = extracted {
        remove_dir(&fresh).await;
        return Err(e);
    }

    // 3. Swap. Check once more that nobody started the server meanwhile.
    progress.set_phase(Phase::Swapping);
    let (status, _) = live::resolve_status(state, id, &rec).await;
    if !matches!(
        status,
        ServerStatus::Stopped
            | ServerStatus::Crashed
            | ServerStatus::Missing
            | ServerStatus::Failed
    ) {
        remove_dir(&fresh).await;
        return Err(BackupError::ServerNotReady);
    }
    let previous = servers_dir.join(format!(".prev-{id}-{tag}"));
    let swapped = {
        let (live_dir, fresh, previous) = (live_dir.clone(), fresh.clone(), previous.clone());
        tokio::task::spawn_blocking(move || archive::swap(&live_dir, &fresh, &previous))
            .await
            .map_err(|e| BackupError::Internal(e.to_string()))?
    };
    let old_data = match swapped {
        Ok(old) => old,
        Err(e) => {
            remove_dir(&fresh).await;
            return Err(e.into());
        }
    };

    // 4. Start again (the restore itself has worked by now).
    let mut warn = None;
    if start_after {
        progress.set_phase(Phase::Starting);
        if start_server(state, id, &rec).await.is_err() {
            warn = Some(WARNING_START_FAILED);
        }
    }

    // 5. The previous data is the safety copy: now it can go.
    progress.set_phase(Phase::Cleaning);
    if let Some(old) = old_data {
        remove_dir(&old).await;
    }
    Ok(warn)
}

async fn stop_if_running(
    state: &AppState,
    id: Uuid,
    rec: &ServerRecord,
) -> Result<(), BackupError> {
    let (status, managed) = live::resolve_status(state, id, rec).await;
    match status {
        ServerStatus::Stopped
        | ServerStatus::Crashed
        | ServerStatus::Missing
        | ServerStatus::Failed => return Ok(()),
        ServerStatus::Creating | ServerStatus::Unknown | ServerStatus::Stopping => {
            return Err(BackupError::ServerNotReady)
        }
        _ => {}
    }
    // Label-checked handle: only craftd's own container is touched.
    let managed = managed.ok_or(BackupError::ServerNotReady)?;
    state.crash.expect_stop(id, db::now());
    state.docker.stop(&managed).await?;
    let (status, _) = live::resolve_status(state, id, rec).await;
    if matches!(status, ServerStatus::Stopped | ServerStatus::Crashed) {
        Ok(())
    } else {
        Err(BackupError::ServerNotReady)
    }
}

async fn start_server(state: &AppState, id: Uuid, rec: &ServerRecord) -> Result<(), BackupError> {
    let container = rec
        .container_id
        .as_deref()
        .ok_or(docker::DockerError::NotFound)?;
    let managed = docker::guard(&*state.docker, container, id).await?;
    // Same as every other start: refresh containers of older versions.
    let managed = docker::refresh::recreate_if_outdated(state, id, rec, &managed, false)
        .await
        .unwrap_or(managed);
    state.docker.start(&managed).await?;
    Ok(())
}

async fn remove_dir(path: &Path) {
    let path = path.to_path_buf();
    // `remove_dir_all` does not follow symlinks.
    let result = tokio::task::spawn_blocking(move || match std::fs::remove_dir_all(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err((path, e)),
        _ => Ok(()),
    })
    .await;
    if let Ok(Err((path, e))) = result {
        tracing::warn!("cannot delete {}: {e}", path.display());
    }
}

// --- Housekeeping -----------------------------------------------------------------

/// At startup: backups that were running when craftd stopped have failed,
/// and half-extracted restores are removed. Previous data of an interrupted
/// restore (`.prev-*`) is kept for the admin and only reported.
pub async fn recover(state: &SharedState) -> Result<(), BackupError> {
    for path in db::backups::fail_interrupted(&state.db, db::now()).await? {
        if super::is_archive_path(Path::new(&path)) {
            remove_archive_files(Path::new(&path)).await;
        }
    }
    let servers_dir = state.paths.data_dir.join("servers");
    let Ok(mut entries) = tokio::fs::read_dir(&servers_dir).await else {
        return Ok(());
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".restore-") {
            remove_dir(&entry.path()).await;
        } else if name.starts_with(".prev-") {
            tracing::warn!(
                "{} holds server data from an interrupted restore; delete it when no longer needed",
                entry.path().display()
            );
        }
    }
    Ok(())
}

/// Deletes all archives of a server (when the server and its data are
/// deleted). Best effort.
pub async fn purge_server(state: &AppState, id: Uuid) {
    let Ok(paths) = db::backups::paths_for_server(&state.db, id).await else {
        return;
    };
    for path in paths {
        if super::is_archive_path(Path::new(&path)) {
            remove_archive_files(Path::new(&path)).await;
        }
    }
    // The per-server folder, if it is empty now.
    if let Ok((dir, _)) = super::target_dir(state).await {
        let _ = tokio::fs::remove_dir(dir.join(id.to_string())).await;
    }
}

/// Whether the archive of a backup can be read (a regular file).
pub async fn archive_exists(row: &BackupRow) -> bool {
    tokio::fs::symlink_metadata(&row.path)
        .await
        .is_ok_and(|m| m.is_file())
}

/// A backup that finished successfully.
pub fn is_complete(row: &BackupRow) -> bool {
    row.status == BackupStatus::Complete
}
