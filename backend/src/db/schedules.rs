//! Per-server schedules. Generic over `kind`; the scheduler
//! (`crate::scheduler`) decides what a due schedule does.

use serde::{Deserialize, Serialize};
use sqlx::{SqliteExecutor, SqlitePool};
use ts_rs::TS;
use uuid::Uuid;

/// Schedule kind of automatic backups.
pub const KIND_BACKUP: &str = "backup";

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
}

impl Frequency {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Interval => "interval",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScheduleRow {
    pub id: i64,
    pub server_id: String,
    pub kind: String,
    pub enabled: bool,
    pub frequency: Frequency,
    pub minute_of_day: i64,
    pub weekday: i64,
    pub interval_hours: i64,
    pub utc_offset_min: i64,
    pub keep_last: i64,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
}

/// Values written by [`upsert_backup`].
pub struct BackupScheduleValues {
    pub enabled: bool,
    pub frequency: Frequency,
    pub minute_of_day: i64,
    pub weekday: i64,
    pub interval_hours: i64,
    pub utc_offset_min: i64,
    pub keep_last: i64,
    pub next_run_at: Option<i64>,
}

pub async fn find_backup(db: &SqlitePool, server_id: Uuid) -> sqlx::Result<Option<ScheduleRow>> {
    let server_id = server_id.to_string();
    sqlx::query_as!(
        ScheduleRow,
        r#"SELECT id, server_id, kind, enabled AS "enabled: bool",
                  frequency AS "frequency: Frequency", minute_of_day, weekday, interval_hours,
                  utc_offset_min, keep_last, next_run_at, last_run_at
           FROM schedules WHERE server_id = ?1 AND kind = 'backup'"#,
        server_id,
    )
    .fetch_optional(db)
    .await
}

/// Creates or replaces the backup schedule of a server.
pub async fn upsert_backup(
    db: impl SqliteExecutor<'_>,
    server_id: Uuid,
    v: &BackupScheduleValues,
    now: i64,
) -> sqlx::Result<()> {
    let server_id = server_id.to_string();
    let frequency = v.frequency.as_str();
    sqlx::query!(
        r#"INSERT INTO schedules (server_id, kind, enabled, frequency, minute_of_day, weekday,
                                  interval_hours, utc_offset_min, keep_last, next_run_at,
                                  created_at, updated_at)
           VALUES (?1, 'backup', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)
           ON CONFLICT (server_id) WHERE kind = 'backup' DO UPDATE SET
               enabled = excluded.enabled, frequency = excluded.frequency,
               minute_of_day = excluded.minute_of_day, weekday = excluded.weekday,
               interval_hours = excluded.interval_hours,
               utc_offset_min = excluded.utc_offset_min, keep_last = excluded.keep_last,
               next_run_at = excluded.next_run_at, updated_at = excluded.updated_at"#,
        server_id,
        v.enabled,
        frequency,
        v.minute_of_day,
        v.weekday,
        v.interval_hours,
        v.utc_offset_min,
        v.keep_last,
        v.next_run_at,
        now,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Enabled schedules whose time has come, oldest first.
pub async fn due(db: &SqlitePool, now: i64) -> sqlx::Result<Vec<ScheduleRow>> {
    sqlx::query_as!(
        ScheduleRow,
        r#"SELECT id, server_id, kind, enabled AS "enabled: bool",
                  frequency AS "frequency: Frequency", minute_of_day, weekday, interval_hours,
                  utc_offset_min, keep_last, next_run_at, last_run_at
           FROM schedules WHERE enabled = 1 AND next_run_at <= ?1
           ORDER BY next_run_at, id"#,
        now,
    )
    .fetch_all(db)
    .await
}

/// Records that a schedule fired at `now` and when it fires next.
pub async fn advance(db: &SqlitePool, id: i64, now: i64, next_run_at: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE schedules SET last_run_at = ?2, next_run_at = ?3 WHERE id = ?1",
        id,
        now,
        next_run_at,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Moves the next run without recording a run (the schedule was skipped).
pub async fn set_next_run(db: &SqlitePool, id: i64, next_run_at: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE schedules SET next_run_at = ?2 WHERE id = ?1",
        id,
        next_run_at,
    )
    .execute(db)
    .await?;
    Ok(())
}
