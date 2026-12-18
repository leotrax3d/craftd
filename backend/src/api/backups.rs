//! Backups: list, create, download, delete, restore, schedule and the
//! backup directory setting.
//!
//! Every per-server handler calls [`require_server_permission`] with
//! [`Permission::Backups`] first, and a backup is only reachable through the
//! server it belongs to (another server's backup id is `404`). The archive's
//! path never leaves the server. All actions are audit-logged.

use std::collections::HashSet;

use axum::{
    body::Body,
    extract::State,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use super::{
    files::content_disposition,
    servers::{find, visible_servers},
    ApiJson, ApiPath, ClientIp,
};
use crate::{
    auth::{
        extract::{AdminUser, CurrentUser},
        permissions::{require_server_permission, Permission},
    },
    backups::{
        job::{self, Requester},
        schedule::{self, Spec, MAX_INTERVAL_HOURS, MAX_KEEP_LAST, MAX_OFFSET_MIN},
        BackupError, DirError, DirSource, FinishedJob, JobView,
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        backups::{BackupKind, BackupRow, BackupStatus},
        schedules::{BackupScheduleValues, Frequency, ScheduleRow},
        users::User,
    },
    error::ApiError,
    state::SharedState,
};

/// Most backups returned by the global list.
const LIST_LIMIT: i64 = 5000;

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BackupItem {
    pub id: String,
    pub server_id: String,
    pub server_name: String,
    pub kind: BackupKind,
    pub status: BackupStatus,
    /// Size of the archive file.
    pub size_bytes: u64,
    /// Unix seconds.
    pub created_at: i64,
    pub finished_at: Option<i64>,
    /// Error code of a failed backup, or warning code of a finished one.
    pub error: Option<String>,
    /// Username of whoever started it; `None` for scheduled backups.
    pub created_by: Option<String>,
}

fn item(row: BackupRow, server_name: &str) -> BackupItem {
    BackupItem {
        id: row.id,
        server_id: row.server_id,
        server_name: server_name.to_string(),
        kind: row.kind,
        status: row.status,
        size_bytes: u64::try_from(row.size_bytes).unwrap_or(0),
        created_at: row.created_at,
        finished_at: row.finished_at,
        error: row.error,
        created_by: row.created_by,
    }
}

/// A running job with the name of its server.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct JobItem {
    #[serde(flatten)]
    #[ts(flatten)]
    pub job: JobView,
    pub server_name: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BackupList {
    /// Newest first.
    pub backups: Vec<BackupItem>,
    pub jobs: Vec<JobItem>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ServerBackups {
    /// Newest first.
    pub backups: Vec<BackupItem>,
    pub job: Option<JobView>,
    /// How the last job ended (shown after a restore).
    pub last_job: Option<FinishedJob>,
    pub schedule: ScheduleView,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ScheduleView {
    pub enabled: bool,
    pub frequency: Frequency,
    /// Minutes after local midnight (daily, weekly).
    pub minute_of_day: i64,
    /// 0 = Monday ... 6 = Sunday (weekly).
    pub weekday: i64,
    /// Interval in hours.
    pub interval_hours: i64,
    /// "Local" time zone of daily/weekly schedules, minutes east of UTC.
    pub utc_offset_min: i64,
    /// Scheduled backups to keep; older ones are deleted. Manual backups
    /// are never deleted automatically.
    pub keep_last: i64,
    /// Unix seconds.
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
}

impl ScheduleView {
    fn default_off() -> Self {
        Self {
            enabled: false,
            frequency: Frequency::Daily,
            minute_of_day: 3 * 60,
            weekday: 0,
            interval_hours: 24,
            utc_offset_min: 0,
            keep_last: 7,
            next_run_at: None,
            last_run_at: None,
        }
    }
}

impl From<ScheduleRow> for ScheduleView {
    fn from(r: ScheduleRow) -> Self {
        Self {
            enabled: r.enabled,
            frequency: r.frequency,
            minute_of_day: r.minute_of_day,
            weekday: r.weekday,
            interval_hours: r.interval_hours,
            utc_offset_min: r.utc_offset_min,
            keep_last: r.keep_last,
            next_run_at: r.next_run_at,
            last_run_at: r.last_run_at,
        }
    }
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ScheduleRequest {
    pub enabled: bool,
    pub frequency: Frequency,
    pub minute_of_day: i64,
    pub weekday: i64,
    pub interval_hours: i64,
    pub utc_offset_min: i64,
    pub keep_last: i64,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct RestoreRequest {
    /// Must be `true`: the server's current data is replaced.
    pub confirm: bool,
    /// Start the server again once it has been restored.
    pub start_after: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BackupSettings {
    /// The directory new backups go to.
    pub dir: String,
    pub source: DirSource,
    /// The directory used when the setting is cleared.
    pub fallback_dir: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct BackupSettingsRequest {
    /// Absolute path, or `null` to go back to `CRAFTD_BACKUP_DIR` / the default.
    pub backup_dir: Option<String>,
}

impl From<BackupError> for ApiError {
    fn from(e: BackupError) -> Self {
        let msg = e.to_string();
        match e {
            BackupError::Busy => ApiError::new(StatusCode::CONFLICT, "backup_busy", msg),
            BackupError::ServerNotReady => {
                ApiError::new(StatusCode::CONFLICT, "server_not_ready", msg)
            }
            BackupError::ServerDirInvalid => {
                ApiError::new(StatusCode::CONFLICT, "server_dir_invalid", msg)
            }
            BackupError::Docker(e) => e.into(),
            BackupError::Rcon(_) => ApiError::new(StatusCode::BAD_GATEWAY, "rcon_unavailable", msg),
            BackupError::ArchiveRefused(_) => {
                ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "archive_refused", msg)
            }
            BackupError::Io(e) => ApiError::Internal(e.into()),
            BackupError::Db(e) => e.into(),
            BackupError::Internal(m) => ApiError::Internal(anyhow::anyhow!(m)),
        }
    }
}

fn backup_not_found() -> ApiError {
    ApiError::not_found("backup_not_found", "backup not found")
}

fn requester(user: &User, ip: Option<std::net::IpAddr>) -> Requester {
    Requester {
        user: Some(user.clone()),
        ip,
    }
}

/// The backup `backup_id` of server `id`, or 404.
async fn find_backup(
    state: &SharedState,
    id: Uuid,
    backup_id: Uuid,
) -> Result<BackupRow, ApiError> {
    db::backups::find(&state.db, backup_id)
        .await?
        .filter(|b| b.server_id == id.to_string())
        .ok_or_else(backup_not_found)
}

async fn record(
    state: &SharedState,
    user: &User,
    ip: Option<std::net::IpAddr>,
    action: Action,
    server: (Uuid, &str),
    details: String,
) -> Result<(), ApiError> {
    let entry = NewEntry::new(action, ip)
        .actor(user)
        .target_server(server.0, server.1)
        .details(details);
    audit::record(&state.db, entry, db::now()).await?;
    Ok(())
}

// --- Lists --------------------------------------------------------------------

/// `GET /api/v1/backups`: backups of all servers the user may manage backups
/// of, plus the jobs running on them.
pub async fn list_all(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<BackupList>, ApiError> {
    let allowed: Vec<_> = visible_servers(&state, &user)
        .await?
        .into_iter()
        .filter(|v| v.perms.contains(Permission::Backups))
        .collect();
    let names: std::collections::HashMap<String, String> = allowed
        .iter()
        .map(|v| (v.id.to_string(), v.rec.name.clone()))
        .collect();
    let ids: HashSet<&String> = names.keys().collect();
    let backups = db::backups::list_all(&state.db, LIST_LIMIT)
        .await?
        .into_iter()
        .filter(|b| ids.contains(&b.server_id))
        .map(|b| {
            let name = names.get(&b.server_id).cloned().unwrap_or_default();
            item(b, &name)
        })
        .collect();
    let jobs = state
        .backups
        .jobs()
        .into_iter()
        .filter_map(|job| {
            let server_name = names.get(&job.server_id)?.clone();
            Some(JobItem { job, server_name })
        })
        .collect();
    Ok(Json(BackupList { backups, jobs }))
}

/// `GET /api/v1/servers/{id}/backups`
pub async fn list_server(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ServerBackups>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Backups).await?;
    let rec = find(&state, id).await?;
    let backups = db::backups::list_for_server(&state.db, id)
        .await?
        .into_iter()
        .map(|b| item(b, &rec.name))
        .collect();
    let schedule = db::schedules::find_backup(&state.db, id)
        .await?
        .map_or_else(ScheduleView::default_off, ScheduleView::from);
    Ok(Json(ServerBackups {
        backups,
        job: state.backups.job(id),
        last_job: state.backups.last_finished(id),
        schedule,
    }))
}

// --- Actions --------------------------------------------------------------------

/// `POST /api/v1/servers/{id}/backups`: starts a manual backup.
pub async fn create(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<(StatusCode, Json<BackupItem>), ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Backups).await?;
    let rec = find(&state, id).await?;
    let row = job::start_backup(&state, id, &rec, BackupKind::Manual, requester(&user, ip)).await?;
    Ok((StatusCode::ACCEPTED, Json(item(row, &rec.name))))
}

/// `GET /api/v1/servers/{id}/backups/{backup_id}/download` (streamed)
pub async fn download(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, backup_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Response, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Backups).await?;
    let rec = find(&state, id).await?;
    let row = find_backup(&state, id, backup_id).await?;
    if !job::is_complete(&row) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "backup_not_ready",
            "the backup is not finished",
        ));
    }
    let file = open_archive(&row.path).map_err(|_| {
        ApiError::not_found("backup_file_missing", "the backup file no longer exists")
    })?;
    let len = file
        .metadata()
        .map_err(|e| ApiError::Internal(e.into()))?
        .len();
    record(
        &state,
        &user,
        ip,
        Action::ServerBackupDownload,
        (id, &rec.name),
        backup_id.to_string(),
    )
    .await?;
    let stream = tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file));
    let mut res = Body::from_stream(stream).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zstd"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let name = format!(
        "{}-{}{}",
        rec.name.replace(' ', "_"),
        crate::backups::utc_stamp(row.created_at),
        crate::backups::ARCHIVE_EXT
    );
    if let Ok(v) = HeaderValue::from_str(&content_disposition(&name)) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(res)
}

/// Opens an archive for reading without following a symlink.
fn open_archive(path: &str) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(std::io::ErrorKind::NotFound.into())
    }
}

/// `DELETE /api/v1/servers/{id}/backups/{backup_id}`
pub async fn remove(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, backup_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Backups).await?;
    let rec = find(&state, id).await?;
    let row = find_backup(&state, id, backup_id).await?;
    // Still being written, or being restored right now.
    let in_use = state
        .backups
        .job(id)
        .is_some_and(|j| j.backup_id == backup_id.to_string());
    if row.status == BackupStatus::Running || in_use {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "backup_busy",
            "the backup is in use",
        ));
    }
    record(
        &state,
        &user,
        ip,
        Action::ServerBackupDelete,
        (id, &rec.name),
        backup_id.to_string(),
    )
    .await?;
    if crate::backups::is_archive_path(std::path::Path::new(&row.path)) {
        job::remove_file_if_regular(std::path::Path::new(&row.path)).await;
    }
    db::backups::delete(&state.db, backup_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/servers/{id}/backups/{backup_id}/restore`
pub async fn restore(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, backup_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(req): ApiJson<RestoreRequest>,
) -> Result<StatusCode, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Backups).await?;
    let rec = find(&state, id).await?;
    let row = find_backup(&state, id, backup_id).await?;
    if !req.confirm {
        return Err(ApiError::bad_request(
            "confirmation_required",
            "restoring a backup replaces the server's data and must be confirmed",
        ));
    }
    if !job::is_complete(&row) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "backup_not_ready",
            "the backup is not finished",
        ));
    }
    if !job::archive_exists(&row).await {
        return Err(ApiError::not_found(
            "backup_file_missing",
            "the backup file no longer exists",
        ));
    }
    job::start_restore(&state, id, &rec, row, req.start_after, requester(&user, ip)).await?;
    Ok(StatusCode::ACCEPTED)
}

// --- Schedule -----------------------------------------------------------------------

/// `GET /api/v1/servers/{id}/backups/schedule`
pub async fn get_schedule(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ScheduleView>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Backups).await?;
    find(&state, id).await?;
    let schedule = db::schedules::find_backup(&state.db, id)
        .await?
        .map_or_else(ScheduleView::default_off, ScheduleView::from);
    Ok(Json(schedule))
}

/// `PUT /api/v1/servers/{id}/backups/schedule`
pub async fn put_schedule(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ScheduleRequest>,
) -> Result<Json<ScheduleView>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Backups).await?;
    let rec = find(&state, id).await?;
    let spec = Spec {
        frequency: req.frequency,
        minute_of_day: req.minute_of_day,
        weekday: req.weekday,
        interval_hours: req.interval_hours,
        utc_offset_min: req.utc_offset_min,
    };
    if !spec.is_valid() || !(1..=MAX_KEEP_LAST).contains(&req.keep_last) {
        return Err(ApiError::bad_request(
            "invalid_schedule",
            format!(
                "time of day 0-1439 minutes, weekday 0-6, interval 1-{MAX_INTERVAL_HOURS} hours, \
                 offset within +-{MAX_OFFSET_MIN} minutes, keep 1-{MAX_KEEP_LAST}"
            ),
        ));
    }
    let now = db::now();
    let values = BackupScheduleValues {
        enabled: req.enabled,
        frequency: req.frequency,
        minute_of_day: req.minute_of_day,
        weekday: req.weekday,
        interval_hours: req.interval_hours,
        utc_offset_min: req.utc_offset_min,
        keep_last: req.keep_last,
        next_run_at: req.enabled.then(|| schedule::next_run(&spec, now)),
    };
    db::schedules::upsert_backup(&state.db, id, &values, now).await?;
    let details = if req.enabled {
        format!(
            "{} {:02}:{:02} utc{:+} weekday {} every {}h keep {}",
            req.frequency.as_str(),
            req.minute_of_day / 60,
            req.minute_of_day % 60,
            req.utc_offset_min / 60,
            req.weekday,
            req.interval_hours,
            req.keep_last
        )
    } else {
        "off".to_string()
    };
    record(
        &state,
        &user,
        ip,
        Action::ServerBackupSchedule,
        (id, &rec.name),
        details,
    )
    .await?;
    let row = db::schedules::find_backup(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("schedule vanished")))?;
    Ok(Json(row.into()))
}

// --- Backup directory -------------------------------------------------------------

async fn current_settings(state: &SharedState) -> Result<BackupSettings, ApiError> {
    let (dir, source) = crate::backups::target_dir(state).await?;
    Ok(BackupSettings {
        dir: dir.to_string_lossy().into_owned(),
        source,
        fallback_dir: state.paths.backup_dir.to_string_lossy().into_owned(),
    })
}

/// `GET /api/v1/backups/settings` (admin)
pub async fn get_settings(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
) -> Result<Json<BackupSettings>, ApiError> {
    Ok(Json(current_settings(&state).await?))
}

/// `PUT /api/v1/backups/settings` (admin)
pub async fn put_settings(
    State(state): State<SharedState>,
    AdminUser(user): AdminUser,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<BackupSettingsRequest>,
) -> Result<Json<BackupSettings>, ApiError> {
    let details = match req.backup_dir.as_deref().map(str::trim) {
        None | Some("") => {
            db::settings::set(&state.db, db::settings::BACKUP_DIR, None).await?;
            "reset".to_string()
        }
        Some(dir) => {
            let dir = std::path::PathBuf::from(dir);
            let servers_dir = state.paths.data_dir.join("servers");
            let checked = tokio::task::spawn_blocking(move || {
                crate::backups::validate_dir(&dir, &servers_dir)
            })
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .map_err(dir_error)?;
            let text = checked.to_string_lossy().into_owned();
            db::settings::set(&state.db, db::settings::BACKUP_DIR, Some(&text)).await?;
            text
        }
    };
    let entry = NewEntry::new(Action::BackupSettingsUpdate, ip)
        .actor(&user)
        .details(details);
    audit::record(&state.db, entry, db::now()).await?;
    Ok(Json(current_settings(&state).await?))
}

fn dir_error(e: DirError) -> ApiError {
    let code = match e {
        DirError::NotAbsolute => "invalid_backup_dir",
        DirError::InsideServers => "backup_dir_inside_servers",
        DirError::NotWritable(_) => "backup_dir_not_writable",
    };
    ApiError::bad_request(code, e.to_string())
}
