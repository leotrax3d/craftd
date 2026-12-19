//! Schedules (backups, restarts, RCON commands) and crash handling settings
//! of a server.
//!
//! # Permissions
//!
//! Every handler first calls [`require_server_permission`]. What a user may
//! see and change depends on the kind of schedule:
//!
//! | Kind    | Permission |
//! |---------|------------|
//! | backup  | `Backups`  |
//! | restart | `Settings` |
//! | command | `Settings` |
//!
//! The list only contains the kinds the user may manage. The crash handling
//! settings need `Settings` to change. Creating, changing and deleting are
//! audit-logged; executions are logged by the scheduler.

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use super::{servers::find, ApiJson, ApiPath, ClientIp};
use crate::{
    auth::{
        extract::CurrentUser,
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        schedules::{
            Frequency, RunRow, RunStatus, ScheduleKind, ScheduleRow, ScheduleValues, WriteError,
        },
        users::User,
    },
    error::ApiError,
    rcon,
    scheduler::{
        announce::{self, TextError},
        timing::{self, Spec, SpecError, MAX_INTERVAL_HOURS, MAX_KEEP_LAST},
    },
    state::SharedState,
};

pub const MAX_CRASH_ATTEMPTS: i64 = 20;
pub const MAX_CRASH_WINDOW_MIN: i64 = 1440;

/// Texts of the three restart announcements. `None` uses the default text.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AnnounceTexts {
    /// 10 minutes before.
    pub ten_min: Option<String>,
    /// 1 minute before.
    pub one_min: Option<String>,
    /// 10 seconds before.
    pub ten_sec: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct RunView {
    /// Unix seconds.
    pub started_at: i64,
    pub finished_at: i64,
    pub status: RunStatus,
    /// Stable code such as `restarted` or `server_sleeping`; translated by
    /// the UI.
    pub message: Option<String>,
}

impl From<RunRow> for RunView {
    fn from(r: RunRow) -> Self {
        Self {
            started_at: r.started_at,
            finished_at: r.finished_at,
            status: r.status,
            message: r.message,
        }
    }
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ScheduleView {
    pub id: i64,
    pub kind: ScheduleKind,
    pub enabled: bool,
    pub frequency: Frequency,
    /// Minutes after local midnight (daily, weekly).
    pub minute_of_day: i64,
    /// 0 = Monday ... 6 = Sunday (weekly).
    pub weekday: i64,
    /// Interval in hours.
    pub interval_hours: i64,
    /// Five-field cron expression (cron).
    pub cron: Option<String>,
    /// IANA time zone the times above are in.
    pub timezone: String,
    /// Backups: scheduled backups to keep.
    pub keep_last: i64,
    /// Commands: the RCON command.
    pub command: Option<String>,
    /// Restarts: announce the restart in chat.
    pub announce: bool,
    pub messages: AnnounceTexts,
    /// Unix seconds.
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
    /// The last few executions, newest first.
    pub runs: Vec<RunView>,
    pub restart_after_backup: bool,
}

fn view(row: ScheduleRow, runs: Vec<RunRow>) -> ScheduleView {
    ScheduleView {
        id: row.id,
        kind: row.kind,
        enabled: row.enabled,
        frequency: row.frequency,
        minute_of_day: row.minute_of_day,
        weekday: row.weekday,
        interval_hours: row.interval_hours,
        cron: row.cron_expr,
        timezone: row.timezone,
        keep_last: row.keep_last,
        restart_after_backup: row.restart_after_backup,
        command: row.command,
        announce: row.announce,
        messages: AnnounceTexts {
            ten_min: row.msg_10m,
            one_min: row.msg_1m,
            ten_sec: row.msg_10s,
        },
        next_run_at: row.next_run_at,
        last_run_at: row.last_run_at,
        runs: runs.into_iter().map(RunView::from).collect(),
    }
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CrashSettings {
    /// Restart the server when it crashes.
    pub enabled: bool,
    /// Restarts allowed within `window_min` before craftd gives up.
    pub max_attempts: i64,
    pub window_min: i64,
    /// The server crashed and is not restarted any more.
    pub crashed: bool,
    /// Whether the current user may change these settings.
    pub can_edit: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ServerSchedules {
    pub schedules: Vec<ScheduleView>,
    /// The kinds the current user may create and change.
    pub manageable: Vec<ScheduleKind>,
    pub crash: CrashSettings,
    /// Start the server again after craftd or the host restarted.
    pub autostart: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ScheduleRequest {
    pub kind: ScheduleKind,
    pub enabled: bool,
    pub frequency: Frequency,
    pub minute_of_day: i64,
    pub weekday: i64,
    pub interval_hours: i64,
    /// Required for `cron`.
    #[serde(default)]
    #[ts(optional)]
    pub cron: Option<String>,
    /// IANA time zone name, e.g. `Europe/Berlin`.
    pub timezone: String,
    pub keep_last: i64,
    /// Required for the `command` kind; validated like console commands.
    #[serde(default)]
    #[ts(optional)]
    pub command: Option<String>,
    pub announce: bool,
    #[serde(default)]
    #[ts(optional)]
    pub messages: Option<AnnounceTexts>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub restart_after_backup: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize, TS)]
#[ts(export)]
pub struct AutostartRequest {
    pub enabled: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CrashRequest {
    pub enabled: bool,
    pub max_attempts: i64,
    pub window_min: i64,
}

fn schedule_not_found() -> ApiError {
    ApiError::not_found("schedule_not_found", "schedule not found")
}

fn spec_error(e: &SpecError) -> ApiError {
    match e {
        SpecError::Range => ApiError::bad_request(
            "invalid_schedule",
            format!(
                "time of day 0-1439 minutes, weekday 0-6, interval 1-{MAX_INTERVAL_HOURS} hours"
            ),
        ),
        SpecError::Timezone => ApiError::bad_request("invalid_timezone", "unknown time zone"),
        SpecError::Cron(msg) => ApiError::bad_request("invalid_cron", msg.clone()),
        SpecError::NeverFires => {
            ApiError::bad_request("invalid_cron", "the cron expression never fires")
        }
        SpecError::TooFrequent => ApiError::bad_request(
            "schedule_too_frequent",
            "runs are too close together for this kind of schedule",
        ),
    }
}

fn text_error(e: TextError) -> ApiError {
    ApiError::bad_request("invalid_message", e.to_string())
}

/// Checks a request and turns it into the values to store.
fn validate(req: &ScheduleRequest, now: i64) -> Result<ScheduleValues, ApiError> {
    if !(1..=MAX_KEEP_LAST).contains(&req.keep_last) {
        return Err(ApiError::bad_request(
            "invalid_schedule",
            format!("keep must be 1-{MAX_KEEP_LAST}"),
        ));
    }
    let cron = match req.frequency {
        Frequency::Cron => Some(req.cron.as_deref().unwrap_or_default().trim().to_string()),
        _ => None,
    };
    let spec = Spec {
        frequency: req.frequency,
        minute_of_day: req.minute_of_day,
        weekday: req.weekday,
        interval_hours: req.interval_hours,
        cron: cron.clone(),
        timezone: req.timezone.clone(),
    };
    let first = timing::first_run(&spec, req.kind, now).map_err(|e| spec_error(&e))?;

    let command = match req.kind {
        ScheduleKind::Command => {
            let raw = req.command.as_deref().unwrap_or_default();
            let command = rcon::validate_command(raw)
                .map_err(|e| ApiError::bad_request("invalid_command", e.to_string()))?;
            Some(command.to_string())
        }
        _ => None,
    };
    let texts = match (req.kind, &req.messages) {
        (ScheduleKind::Restart, Some(m)) => (
            announce::validate_text(m.ten_min.as_deref()).map_err(text_error)?,
            announce::validate_text(m.one_min.as_deref()).map_err(text_error)?,
            announce::validate_text(m.ten_sec.as_deref()).map_err(text_error)?,
        ),
        _ => (None, None, None),
    };
    Ok(ScheduleValues {
        kind: req.kind,
        enabled: req.enabled,
        frequency: req.frequency,
        minute_of_day: req.minute_of_day,
        weekday: req.weekday,
        interval_hours: req.interval_hours,
        cron_expr: cron,
        timezone: req.timezone.clone(),
        keep_last: req.keep_last,
        restart_after_backup: req.kind == ScheduleKind::Backup
            && req.restart_after_backup.unwrap_or(false),
        command,
        announce: req.kind == ScheduleKind::Restart && req.announce,
        msg_10m: texts.0,
        msg_1m: texts.1,
        msg_10s: texts.2,
        next_run_at: req.enabled.then_some(first),
    })
}

/// A short, secret-free description for the audit log.
fn describe(v: &ScheduleValues) -> String {
    let when = match v.frequency {
        Frequency::Daily => format!(
            "daily {:02}:{:02} {}",
            v.minute_of_day / 60,
            v.minute_of_day % 60,
            v.timezone
        ),
        Frequency::Weekly => format!(
            "weekly day {} {:02}:{:02} {}",
            v.weekday,
            v.minute_of_day / 60,
            v.minute_of_day % 60,
            v.timezone
        ),
        Frequency::Interval => format!("every {}h", v.interval_hours),
        Frequency::Cron => format!(
            "cron '{}' {}",
            v.cron_expr.as_deref().unwrap_or_default(),
            v.timezone
        ),
    };
    let what = match (&v.kind, &v.command) {
        (ScheduleKind::Command, Some(command)) => format!("command: {command}"),
        (ScheduleKind::Backup, _) => format!(
            "backup keep {}, restart={}",
            v.keep_last, v.restart_after_backup
        ),
        (kind, _) => kind.as_str().to_string(),
    };
    let state = if v.enabled { "" } else { " (off)" };
    format!("{what}, {when}{state}")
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

fn write_error(e: WriteError) -> ApiError {
    match e {
        WriteError::TooMany => ApiError::new(
            StatusCode::CONFLICT,
            "too_many_schedules",
            "the server has too many schedules",
        ),
        WriteError::Db(e) => e.into(),
    }
}

/// `GET /api/v1/servers/{id}/schedules`
pub async fn list(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ServerSchedules>, ApiError> {
    let perms = require_server_permission(&state.db, &user, id, Permission::View).await?;
    let rec = find(&state, id).await?;
    let mut runs = db::schedules::runs_for_server(&state.db, id).await?;
    let schedules = db::schedules::list_for_server(&state.db, id)
        .await?
        .into_iter()
        .filter(|row| perms.contains(row.kind.permission()))
        .map(|row| {
            let runs = runs.remove(&row.id).unwrap_or_default();
            view(row, runs)
        })
        .collect();
    let manageable = [
        ScheduleKind::Backup,
        ScheduleKind::Restart,
        ScheduleKind::Command,
    ]
    .into_iter()
    .filter(|k| perms.contains(k.permission()))
    .collect();
    Ok(Json(ServerSchedules {
        schedules,
        manageable,
        crash: CrashSettings {
            enabled: rec.crash_restart,
            max_attempts: rec.crash_max_attempts,
            window_min: rec.crash_window_min,
            crashed: rec.crashed_at.is_some(),
            can_edit: perms.contains(Permission::Settings),
        },
        autostart: db::autostart::autostart(&state.db, id).await?,
    }))
}

/// `POST /api/v1/servers/{id}/schedules`
pub async fn create(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ScheduleRequest>,
) -> Result<(StatusCode, Json<ScheduleView>), ApiError> {
    require_server_permission(&state.db, &user, id, req.kind.permission()).await?;
    let rec = find(&state, id).await?;
    let now = db::now();
    let values = validate(&req, now)?;
    if values.restart_after_backup {
        require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    }
    let new_id = db::schedules::insert(&state.db, id, &values, now)
        .await
        .map_err(write_error)?;
    record(
        &state,
        &user,
        ip,
        Action::ServerScheduleCreate,
        (id, &rec.name),
        describe(&values),
    )
    .await?;
    state.scheduler.wake();
    let row = db::schedules::find(&state.db, id, new_id)
        .await?
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("schedule vanished")))?;
    Ok((StatusCode::CREATED, Json(view(row, Vec::new()))))
}

/// The schedule `schedule_id` of server `id`, if the user may manage its
/// kind. A schedule of a kind the user may not see is a 404 like a missing one.
async fn managed(
    state: &SharedState,
    user: &User,
    id: Uuid,
    schedule_id: i64,
) -> Result<ScheduleRow, ApiError> {
    let perms = require_server_permission(&state.db, user, id, Permission::View).await?;
    let row = db::schedules::find(&state.db, id, schedule_id)
        .await?
        .ok_or_else(schedule_not_found)?;
    if perms.contains(row.kind.permission()) {
        Ok(row)
    } else {
        Err(schedule_not_found())
    }
}

/// `PUT /api/v1/servers/{id}/schedules/{schedule_id}`: replaces the settings
/// of a schedule. Its kind cannot change.
pub async fn update(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, schedule_id)): ApiPath<(Uuid, i64)>,
    ApiJson(req): ApiJson<ScheduleRequest>,
) -> Result<Json<ScheduleView>, ApiError> {
    let _operation = state.operation(id).await;
    let existing = managed(&state, &user, id, schedule_id).await?;
    // Checked again with the permission of the kind (a 403, not a 404, now
    // that the user knows the schedule).
    require_server_permission(&state.db, &user, id, existing.kind.permission()).await?;
    if req.kind != existing.kind {
        return Err(ApiError::bad_request(
            "schedule_kind_immutable",
            "the kind of a schedule cannot be changed",
        ));
    }
    let rec = find(&state, id).await?;
    let now = db::now();
    let values = validate(&req, now)?;
    if values.restart_after_backup || existing.restart_after_backup {
        require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    }
    if !db::schedules::update(&state.db, id, schedule_id, &values, now).await? {
        return Err(schedule_not_found());
    }
    record(
        &state,
        &user,
        ip,
        Action::ServerScheduleUpdate,
        (id, &rec.name),
        describe(&values),
    )
    .await?;
    state.scheduler.wake();
    let row = db::schedules::find(&state.db, id, schedule_id)
        .await?
        .ok_or_else(schedule_not_found)?;
    let runs = db::schedules::runs_for_server(&state.db, id)
        .await?
        .remove(&schedule_id)
        .unwrap_or_default();
    Ok(Json(view(row, runs)))
}

/// `DELETE /api/v1/servers/{id}/schedules/{schedule_id}`
pub async fn remove(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, schedule_id)): ApiPath<(Uuid, i64)>,
) -> Result<StatusCode, ApiError> {
    let _operation = state.operation(id).await;
    let existing = managed(&state, &user, id, schedule_id).await?;
    require_server_permission(&state.db, &user, id, existing.kind.permission()).await?;
    let rec = find(&state, id).await?;
    if !db::schedules::delete(&state.db, id, schedule_id).await? {
        return Err(schedule_not_found());
    }
    record(
        &state,
        &user,
        ip,
        Action::ServerScheduleDelete,
        (id, &rec.name),
        existing.kind.as_str().to_string(),
    )
    .await?;
    state.scheduler.wake();
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /api/v1/servers/{id}/crash-policy` (Settings)
pub async fn put_crash_policy(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CrashRequest>,
) -> Result<Json<CrashSettings>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let rec = find(&state, id).await?;
    if !(1..=MAX_CRASH_ATTEMPTS).contains(&req.max_attempts)
        || !(1..=MAX_CRASH_WINDOW_MIN).contains(&req.window_min)
    {
        return Err(ApiError::bad_request(
            "invalid_crash_policy",
            format!(
                "attempts must be 1-{MAX_CRASH_ATTEMPTS}, the window 1-{MAX_CRASH_WINDOW_MIN} minutes"
            ),
        ));
    }
    let now = db::now();
    db::servers::set_crash_policy(
        &state.db,
        id,
        req.enabled,
        req.max_attempts,
        req.window_min,
        now,
    )
    .await?;
    let details = if req.enabled {
        format!(
            "restart up to {}x in {} min",
            req.max_attempts, req.window_min
        )
    } else {
        "off".to_string()
    };
    record(
        &state,
        &user,
        ip,
        Action::ServerCrashPolicy,
        (id, &rec.name),
        details,
    )
    .await?;
    Ok(Json(CrashSettings {
        enabled: req.enabled,
        max_attempts: req.max_attempts,
        window_min: req.window_min,
        crashed: rec.crashed_at.is_some(),
        can_edit: true,
    }))
}

/// `PUT /api/v1/servers/{id}/autostart` (Settings)
pub async fn put_autostart(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<AutostartRequest>,
) -> Result<Json<AutostartRequest>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let rec = find(&state, id).await?;
    db::autostart::set_autostart(&state.db, id, req.enabled, db::now()).await?;
    record(
        &state,
        &user,
        ip,
        Action::ServerAutostartSet,
        (id, &rec.name),
        if req.enabled { "on" } else { "off" }.to_string(),
    )
    .await?;
    Ok(Json(req))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(kind: ScheduleKind) -> ScheduleRequest {
        ScheduleRequest {
            kind,
            enabled: true,
            frequency: Frequency::Daily,
            minute_of_day: 4 * 60,
            weekday: 0,
            interval_hours: 24,
            cron: None,
            timezone: "Europe/Berlin".to_string(),
            keep_last: 7,
            restart_after_backup: None,
            command: None,
            announce: true,
            messages: None,
        }
    }

    const NOW: i64 = 1_797_589_800;

    fn code(e: ApiError) -> &'static str {
        match e {
            ApiError::Client { code, .. } => code,
            _ => "internal",
        }
    }

    #[test]
    fn validates_kind_specific_fields() {
        // Restart and backup need nothing extra.
        assert!(validate(&request(ScheduleKind::Restart), NOW).is_ok());
        assert!(validate(&request(ScheduleKind::Backup), NOW).is_ok());
        // A command is required and validated like console commands.
        let mut cmd = request(ScheduleKind::Command);
        assert_eq!(code(validate(&cmd, NOW).unwrap_err()), "invalid_command");
        cmd.command = Some("  /say hello ".to_string());
        assert_eq!(
            validate(&cmd, NOW).expect("valid").command.as_deref(),
            Some("say hello")
        );
        for bad in ["", "   ", "say a\nstop", "x".repeat(1001).as_str()] {
            cmd.command = Some(bad.to_string());
            assert_eq!(
                code(validate(&cmd, NOW).unwrap_err()),
                "invalid_command",
                "{bad:?}"
            );
        }
        // A command is dropped from other kinds.
        let mut restart = request(ScheduleKind::Restart);
        restart.command = Some("stop".to_string());
        assert_eq!(validate(&restart, NOW).expect("valid").command, None);
    }

    #[test]
    fn validates_timing() {
        let mut r = request(ScheduleKind::Restart);
        r.timezone = "Mars/Base".to_string();
        assert_eq!(code(validate(&r, NOW).unwrap_err()), "invalid_timezone");
        let mut r = request(ScheduleKind::Restart);
        r.minute_of_day = 1440;
        assert_eq!(code(validate(&r, NOW).unwrap_err()), "invalid_schedule");
        let mut r = request(ScheduleKind::Backup);
        r.keep_last = 0;
        assert_eq!(code(validate(&r, NOW).unwrap_err()), "invalid_schedule");
        // Cron.
        let mut r = request(ScheduleKind::Restart);
        r.frequency = Frequency::Cron;
        assert_eq!(code(validate(&r, NOW).unwrap_err()), "invalid_cron");
        r.cron = Some("0 4 * * *".to_string());
        let ok = validate(&r, NOW).expect("valid");
        assert_eq!(ok.cron_expr.as_deref(), Some("0 4 * * *"));
        assert!(ok.next_run_at.is_some_and(|t| t > NOW));
        r.cron = Some("*/5 * * * *".to_string());
        assert_eq!(
            code(validate(&r, NOW).unwrap_err()),
            "schedule_too_frequent"
        );
        // The cron field is dropped for other frequencies.
        let mut r = request(ScheduleKind::Restart);
        r.cron = Some("not checked".to_string());
        assert_eq!(validate(&r, NOW).expect("valid").cron_expr, None);
    }

    #[test]
    fn disabled_schedules_have_no_next_run() {
        let mut r = request(ScheduleKind::Backup);
        r.enabled = false;
        assert_eq!(validate(&r, NOW).expect("valid").next_run_at, None);
        // But they are still validated.
        r.timezone = "nope".to_string();
        assert!(validate(&r, NOW).is_err());
    }

    #[test]
    fn announcement_texts_are_validated_and_only_kept_for_restarts() {
        let mut r = request(ScheduleKind::Restart);
        r.messages = Some(AnnounceTexts {
            ten_min: Some("Neustart in 10 Minuten".to_string()),
            one_min: Some("  ".to_string()),
            ten_sec: None,
        });
        let v = validate(&r, NOW).expect("valid");
        assert_eq!(v.msg_10m.as_deref(), Some("Neustart in 10 Minuten"));
        assert_eq!((v.msg_1m, v.msg_10s), (None, None));
        r.messages = Some(AnnounceTexts {
            ten_min: Some("bad\ntext".to_string()),
            ..AnnounceTexts::default()
        });
        assert_eq!(code(validate(&r, NOW).unwrap_err()), "invalid_message");
        let mut backup = request(ScheduleKind::Backup);
        backup.messages = Some(AnnounceTexts {
            ten_min: Some("x".to_string()),
            ..AnnounceTexts::default()
        });
        let v = validate(&backup, NOW).expect("valid");
        assert_eq!(v.msg_10m, None);
        assert!(!v.announce);
    }

    #[test]
    fn kinds_map_to_permissions() {
        assert_eq!(ScheduleKind::Backup.permission(), Permission::Backups);
        assert_eq!(ScheduleKind::Restart.permission(), Permission::Settings);
        assert_eq!(ScheduleKind::Command.permission(), Permission::Settings);
    }
}
