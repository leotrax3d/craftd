//! Per-server schedules and their run history. The scheduler
//! (`crate::scheduler`) decides what a due schedule does.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;
use uuid::Uuid;

use crate::auth::permissions::Permission;

/// Executions kept per schedule.
pub const RUNS_KEPT: i64 = 10;
/// Schedules per server.
pub const MAX_PER_SERVER: i64 = 20;

/// What a schedule does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, TS)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
#[ts(export)]
pub enum ScheduleKind {
    /// Back the server up (at most one schedule per server).
    Backup,
    /// Restart the server, announcing it in chat first.
    Restart,
    /// Run an RCON command.
    Command,
}

impl ScheduleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Backup => "backup",
            Self::Restart => "restart",
            Self::Command => "command",
        }
    }

    /// The permission needed to see and change schedules of this kind:
    /// backups need `Backups`, anything that restarts the server or runs
    /// commands needs `Settings`.
    pub fn permission(self) -> Permission {
        match self {
            Self::Backup => Permission::Backups,
            Self::Restart | Self::Command => Permission::Settings,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, TS)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
#[ts(export)]
pub enum Frequency {
    /// Every day at a time of day.
    Daily,
    /// Once a week at a day and time.
    Weekly,
    /// Every N hours.
    Interval,
    /// A cron expression (expert mode).
    Cron,
}

impl Frequency {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Interval => "interval",
            Self::Cron => "cron",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScheduleRow {
    pub id: i64,
    pub server_id: String,
    pub kind: ScheduleKind,
    pub enabled: bool,
    pub frequency: Frequency,
    pub minute_of_day: i64,
    pub weekday: i64,
    pub interval_hours: i64,
    pub cron_expr: Option<String>,
    pub timezone: String,
    pub keep_last: i64,
    pub command: Option<String>,
    pub announce: bool,
    pub msg_10m: Option<String>,
    pub msg_1m: Option<String>,
    pub msg_10s: Option<String>,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
}

/// Values written by [`insert`] and [`update`].
#[derive(Debug, Clone)]
pub struct ScheduleValues {
    pub kind: ScheduleKind,
    pub enabled: bool,
    pub frequency: Frequency,
    pub minute_of_day: i64,
    pub weekday: i64,
    pub interval_hours: i64,
    pub cron_expr: Option<String>,
    pub timezone: String,
    pub keep_last: i64,
    pub command: Option<String>,
    pub announce: bool,
    pub msg_10m: Option<String>,
    pub msg_1m: Option<String>,
    pub msg_10s: Option<String>,
    pub next_run_at: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// A server has at most one backup schedule.
    #[error("the server already has a schedule of this kind")]
    Duplicate,
    #[error("too many schedules")]
    TooMany,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub async fn list_for_server(db: &SqlitePool, server_id: Uuid) -> sqlx::Result<Vec<ScheduleRow>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        ScheduleRow,
        r#"SELECT id, server_id, kind AS "kind: ScheduleKind", enabled AS "enabled: bool",
                  frequency AS "frequency: Frequency", minute_of_day, weekday, interval_hours,
                  cron_expr, timezone, keep_last, command, announce AS "announce: bool",
                  msg_10m, msg_1m, msg_10s, next_run_at, last_run_at
           FROM schedules WHERE server_id = ?1 ORDER BY kind, id"#,
        server_id,
    )
    .fetch_all(db)
    .await
}

pub async fn find(db: &SqlitePool, server_id: Uuid, id: i64) -> sqlx::Result<Option<ScheduleRow>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        ScheduleRow,
        r#"SELECT id, server_id, kind AS "kind: ScheduleKind", enabled AS "enabled: bool",
                  frequency AS "frequency: Frequency", minute_of_day, weekday, interval_hours,
                  cron_expr, timezone, keep_last, command, announce AS "announce: bool",
                  msg_10m, msg_1m, msg_10s, next_run_at, last_run_at
           FROM schedules WHERE server_id = ?1 AND id = ?2"#,
        server_id,
        id,
    )
    .fetch_optional(db)
    .await
}

/// The backup schedule of a server (its retention setting).
pub async fn find_backup(db: &SqlitePool, server_id: Uuid) -> sqlx::Result<Option<ScheduleRow>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        ScheduleRow,
        r#"SELECT id, server_id, kind AS "kind: ScheduleKind", enabled AS "enabled: bool",
                  frequency AS "frequency: Frequency", minute_of_day, weekday, interval_hours,
                  cron_expr, timezone, keep_last, command, announce AS "announce: bool",
                  msg_10m, msg_1m, msg_10s, next_run_at, last_run_at
           FROM schedules WHERE server_id = ?1 AND kind = 'backup'"#,
        server_id,
    )
    .fetch_optional(db)
    .await
}

/// Enabled schedules that run at or before `horizon` (unix seconds), oldest
/// first. The scheduler asks for everything due now plus what is announced
/// soon.
pub async fn upcoming(db: &SqlitePool, horizon: i64) -> sqlx::Result<Vec<ScheduleRow>> {
    sqlx::query_as!(
        ScheduleRow,
        r#"SELECT id, server_id, kind AS "kind: ScheduleKind", enabled AS "enabled: bool",
                  frequency AS "frequency: Frequency", minute_of_day, weekday, interval_hours,
                  cron_expr, timezone, keep_last, command, announce AS "announce: bool",
                  msg_10m, msg_1m, msg_10s, next_run_at, last_run_at
           FROM schedules WHERE enabled = 1 AND next_run_at <= ?1
           ORDER BY next_run_at, id"#,
        horizon,
    )
    .fetch_all(db)
    .await
}

pub async fn insert(
    db: &SqlitePool,
    server_id: Uuid,
    v: &ScheduleValues,
    now: i64,
) -> Result<i64, WriteError> {
    let server_id_text = server_id.to_string();
    let count = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM schedules WHERE server_id = ?1"#,
        server_id_text,
    )
    .fetch_one(db)
    .await?;
    if count >= MAX_PER_SERVER {
        return Err(WriteError::TooMany);
    }
    let kind = v.kind.as_str();
    let frequency = v.frequency.as_str();
    let res = sqlx::query!(
        r#"INSERT INTO schedules (server_id, kind, enabled, frequency, minute_of_day, weekday,
                                  interval_hours, cron_expr, timezone, keep_last, command,
                                  announce, msg_10m, msg_1m, msg_10s, next_run_at,
                                  created_at, updated_at)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17)"#,
        server_id_text,
        kind,
        v.enabled,
        frequency,
        v.minute_of_day,
        v.weekday,
        v.interval_hours,
        v.cron_expr,
        v.timezone,
        v.keep_last,
        v.command,
        v.announce,
        v.msg_10m,
        v.msg_1m,
        v.msg_10s,
        v.next_run_at,
        now,
    )
    .execute(db)
    .await;
    match res {
        Ok(done) => Ok(done.last_insert_rowid()),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(WriteError::Duplicate),
        Err(e) => Err(e.into()),
    }
}

/// Replaces the settings of a schedule (its kind never changes). Returns
/// `false` if the schedule does not exist on that server.
pub async fn update(
    db: &SqlitePool,
    server_id: Uuid,
    id: i64,
    v: &ScheduleValues,
    now: i64,
) -> sqlx::Result<bool> {
    let server_id = server_id.to_string();
    let frequency = v.frequency.as_str();
    let res = sqlx::query!(
        r#"UPDATE schedules SET enabled = ?3, frequency = ?4, minute_of_day = ?5, weekday = ?6,
                  interval_hours = ?7, cron_expr = ?8, timezone = ?9, keep_last = ?10,
                  command = ?11, announce = ?12, msg_10m = ?13, msg_1m = ?14, msg_10s = ?15,
                  next_run_at = ?16, updated_at = ?17
           WHERE server_id = ?1 AND id = ?2"#,
        server_id,
        id,
        v.enabled,
        frequency,
        v.minute_of_day,
        v.weekday,
        v.interval_hours,
        v.cron_expr,
        v.timezone,
        v.keep_last,
        v.command,
        v.announce,
        v.msg_10m,
        v.msg_1m,
        v.msg_10s,
        v.next_run_at,
        now,
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

/// Returns `false` if the schedule does not exist on that server.
pub async fn delete(db: &SqlitePool, server_id: Uuid, id: i64) -> sqlx::Result<bool> {
    let server_id = server_id.to_string();
    let res = sqlx::query!(
        "DELETE FROM schedules WHERE server_id = ?1 AND id = ?2",
        server_id,
        id,
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

/// Moves a schedule to `next_run_at`, but only if it is still due at
/// `expected` (it may have been edited since the scheduler read it). Returns
/// whether it was moved.
pub async fn advance(
    db: &SqlitePool,
    id: i64,
    expected: i64,
    next_run_at: i64,
) -> sqlx::Result<bool> {
    let res = sqlx::query!(
        "UPDATE schedules SET next_run_at = ?3 WHERE id = ?1 AND enabled = 1 AND next_run_at = ?2",
        id,
        expected,
        next_run_at,
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

pub async fn set_last_run(db: &SqlitePool, id: i64, at: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE schedules SET last_run_at = ?2 WHERE id = ?1",
        id,
        at
    )
    .execute(db)
    .await?;
    Ok(())
}

// --- Run history ----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type, TS)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
#[ts(export)]
pub enum RunStatus {
    Success,
    Failed,
    /// Did not apply: the server was asleep, stopped or busy.
    Skipped,
    /// craftd was not running when the schedule was due.
    Missed,
}

impl RunStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Missed => "missed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunRow {
    pub schedule_id: i64,
    pub started_at: i64,
    pub finished_at: i64,
    pub status: RunStatus,
    pub message: Option<String>,
}

/// Records an execution and keeps only the last [`RUNS_KEPT`] of the schedule.
pub async fn record_run(db: &SqlitePool, run: &RunRow) -> sqlx::Result<()> {
    let status = run.status.as_str();
    sqlx::query!(
        r#"INSERT INTO schedule_runs (schedule_id, started_at, finished_at, status, message)
           VALUES (?1, ?2, ?3, ?4, ?5)"#,
        run.schedule_id,
        run.started_at,
        run.finished_at,
        status,
        run.message,
    )
    .execute(db)
    .await?;
    sqlx::query!(
        r#"DELETE FROM schedule_runs
           WHERE schedule_id = ?1
             AND id NOT IN (SELECT id FROM schedule_runs WHERE schedule_id = ?1
                            ORDER BY id DESC LIMIT ?2)"#,
        run.schedule_id,
        RUNS_KEPT,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The recorded runs of all schedules of a server, newest first, by schedule id.
pub async fn runs_for_server(
    db: &SqlitePool,
    server_id: Uuid,
) -> sqlx::Result<HashMap<i64, Vec<RunRow>>> {
    let server_id = server_id.to_string();
    let rows = sqlx::query_as!(
        RunRow,
        r#"SELECT r.schedule_id, r.started_at, r.finished_at, r.status AS "status: RunStatus",
                  r.message
           FROM schedule_runs r JOIN schedules s ON s.id = r.schedule_id
           WHERE s.server_id = ?1
           ORDER BY r.id DESC"#,
        server_id,
    )
    .fetch_all(db)
    .await?;
    let mut by_schedule: HashMap<i64, Vec<RunRow>> = HashMap::new();
    for row in rows {
        by_schedule.entry(row.schedule_id).or_default().push(row);
    }
    Ok(by_schedule)
}

#[cfg(test)]
mod tests {
    use sqlx::{sqlite::SqlitePoolOptions, Row};

    const BEFORE: [&str; 5] = [
        include_str!("../../migrations/20261218000000_users_sessions.sql"),
        include_str!("../../migrations/20261218010000_roles_permissions_audit.sql"),
        include_str!("../../migrations/20261218020000_totp.sql"),
        include_str!("../../migrations/20261218030000_servers_docker.sql"),
        include_str!("../../migrations/20261218040000_backups.sql"),
    ];
    const SCHEDULER: &str = include_str!("../../migrations/20261218050000_scheduler.sql");

    /// Existing backup schedules keep their local time of day: whole-hour
    /// offsets become the matching `Etc/GMT` zone, others the same moment in
    /// UTC (moving the weekday if midnight is crossed).
    #[tokio::test]
    async fn migration_converts_fixed_offsets_to_time_zones() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("db");
        for sql in BEFORE {
            sqlx::raw_sql(sql).execute(&pool).await.expect("migrate");
        }
        // (offset, minute of day, weekday) before, (zone, minute, weekday) after.
        let cases = [
            ((120, 180, 0), ("Etc/GMT-2", 180, 0)),
            ((0, 180, 3), ("UTC", 180, 3)),
            ((-300, 1380, 6), ("Etc/GMT+5", 1380, 6)),
            ((840, 60, 2), ("Etc/GMT-14", 60, 2)),
            ((-720, 60, 2), ("Etc/GMT+12", 60, 2)),
            // +5:30 at 01:00 is 19:30 UTC the day before.
            ((330, 60, 0), ("UTC", 1170, 6)),
            // -3:30 at 23:00 Saturday is 02:30 UTC Sunday.
            ((-210, 1380, 5), ("UTC", 150, 6)),
            // UTC-13 does not exist as an Etc zone: 23:00 is 12:00 UTC the next day.
            ((-780, 1380, 6), ("UTC", 720, 0)),
        ];
        for (i, ((offset, minute, weekday), _)) in cases.iter().enumerate() {
            let id = format!("{i:036}");
            sqlx::query(
                "INSERT INTO servers (id, name, server_type, version, port, memory_mb,
                        eula_accepted_at, rcon_password, created_at, updated_at)
                 VALUES (?1, 'srv', 'PAPER', '1.21', ?2, 1024, 0, 'x', 0, 0)",
            )
            .bind(&id)
            .bind(2000 + i as i64)
            .execute(&pool)
            .await
            .expect("server");
            sqlx::query(
                "INSERT INTO schedules (server_id, kind, frequency, minute_of_day, weekday,
                        utc_offset_min, keep_last, next_run_at, created_at, updated_at)
                 VALUES (?1, 'backup', 'weekly', ?2, ?3, ?4, 5, 1234, 0, 0)",
            )
            .bind(&id)
            .bind(minute)
            .bind(weekday)
            .bind(offset)
            .execute(&pool)
            .await
            .expect("schedule");
        }
        sqlx::raw_sql(SCHEDULER)
            .execute(&pool)
            .await
            .expect("migrate scheduler");

        let rows = sqlx::query(
            "SELECT timezone, minute_of_day, weekday, kind, keep_last, next_run_at, announce
             FROM schedules ORDER BY server_id",
        )
        .fetch_all(&pool)
        .await
        .expect("rows");
        assert_eq!(rows.len(), cases.len());
        for (row, (before, (zone, minute, weekday))) in rows.iter().zip(cases) {
            let got: (String, i64, i64) = (
                row.get("timezone"),
                row.get("minute_of_day"),
                row.get("weekday"),
            );
            assert_eq!(got, (zone.to_string(), minute, weekday), "{before:?}");
            // Everything else carries over.
            assert_eq!(row.get::<String, _>("kind"), "backup");
            assert_eq!(row.get::<i64, _>("keep_last"), 5);
            assert_eq!(row.get::<i64, _>("next_run_at"), 1234);
        }
        // Every converted zone is one the scheduler can use.
        for (row, _) in rows.iter().zip(cases) {
            let zone: String = row.get("timezone");
            assert!(jiff::tz::TimeZone::get(&zone).is_ok(), "{zone}");
        }
    }
}
