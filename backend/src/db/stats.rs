//! Statistics tables: samples at three resolutions and player sessions.
//!
//! Every row of `server_stats` has the same columns, whatever its
//! resolution (`res`): raw samples have equal average and maximum.
//! Compaction ([`compact`]) derives the coarser rows, [`delete_expired`]
//! drops what is past its retention.

use sqlx::{SqliteConnection, SqlitePool};
use uuid::Uuid;

/// Seconds between raw samples.
pub const SAMPLE_SECS: i64 = 30;
/// Bucket sizes of the aggregated resolutions.
pub const M5_SECS: i64 = 300;
pub const H1_SECS: i64 = 3600;
/// How long each resolution is kept.
pub const RAW_KEEP_SECS: i64 = 48 * 3600;
pub const M5_KEEP_SECS: i64 = 30 * 86_400;
pub const H1_KEEP_SECS: i64 = 365 * 86_400;
/// Player sessions are kept as long as the hourly rows.
pub const SESSION_KEEP_SECS: i64 = H1_KEEP_SECS;

/// Resolution of a row in `server_stats`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Res {
    Raw = 0,
    Min5 = 1,
    Hour = 2,
}

/// What the container was doing at a sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpState {
    Run,
    Sleep,
    Stop,
    Crash,
}

/// One raw sample. Unknown values are `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub server_id: Uuid,
    pub ts: i64,
    pub state: UpState,
    pub players: Option<f64>,
    pub tps: Option<f64>,
    pub mspt: Option<f64>,
    pub cpu: Option<f64>,
    pub mem_mb: Option<f64>,
    pub mem_limit_mb: Option<f64>,
    pub rx_bps: Option<f64>,
    pub tx_bps: Option<f64>,
    pub disk_mb: Option<f64>,
}

impl Sample {
    pub fn new(server_id: Uuid, ts: i64, state: UpState) -> Self {
        Self {
            server_id,
            ts,
            state,
            players: None,
            tps: None,
            mspt: None,
            cpu: None,
            mem_mb: None,
            mem_limit_mb: None,
            rx_bps: None,
            tx_bps: None,
            disk_mb: None,
        }
    }
}

/// Writes samples in one transaction.
pub async fn insert_raw(db: &SqlitePool, samples: &[Sample]) -> sqlx::Result<()> {
    if samples.is_empty() {
        return Ok(());
    }
    let mut tx = super::begin_write(db).await?;
    for s in samples {
        let id = s.server_id.to_string();
        let n = |state: UpState| i64::from(s.state == state);
        let (run, sleep, stop, crash) = (
            n(UpState::Run),
            n(UpState::Sleep),
            n(UpState::Stop),
            n(UpState::Crash),
        );
        sqlx::query!(
            "INSERT OR REPLACE INTO server_stats
                 (server_id, res, ts, players_avg, players_max, tps_avg, tps_min,
                  mspt_avg, mspt_max, cpu_avg, cpu_max, mem_avg, mem_max, mem_limit_mb,
                  rx_bps, tx_bps, disk_mb, n_run, n_sleep, n_stop, n_crash)
             VALUES (?1, 0, ?2, ?3, ?3, ?4, ?4, ?5, ?5, ?6, ?6, ?7, ?7, ?8, ?9, ?10, ?11,
                     ?12, ?13, ?14, ?15)",
            id,
            s.ts,
            s.players,
            s.tps,
            s.mspt,
            s.cpu,
            s.mem_mb,
            s.mem_limit_mb,
            s.rx_bps,
            s.tx_bps,
            s.disk_mb,
            run,
            sleep,
            stop,
            crash,
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// Rows of `src` in `[from, to)` become rows of `dst` with buckets of
/// `bucket` seconds. Safe to repeat: existing buckets are replaced.
async fn aggregate(
    db: &SqlitePool,
    src: Res,
    dst: Res,
    bucket: i64,
    from: i64,
    to: i64,
) -> sqlx::Result<()> {
    let (src, dst) = (src as i64, dst as i64);
    sqlx::query!(
        "INSERT OR REPLACE INTO server_stats
             (server_id, res, ts, players_avg, players_max, tps_avg, tps_min,
              mspt_avg, mspt_max, cpu_avg, cpu_max, mem_avg, mem_max, mem_limit_mb,
              rx_bps, tx_bps, disk_mb, n_run, n_sleep, n_stop, n_crash)
         SELECT server_id, ?1, (ts / ?2) * ?2,
                AVG(players_avg), MAX(players_max), AVG(tps_avg), MIN(tps_min),
                AVG(mspt_avg), MAX(mspt_max), AVG(cpu_avg), MAX(cpu_max),
                AVG(mem_avg), MAX(mem_max), MAX(mem_limit_mb),
                AVG(rx_bps), AVG(tx_bps), AVG(disk_mb),
                SUM(n_run), SUM(n_sleep), SUM(n_stop), SUM(n_crash)
         FROM server_stats
         WHERE res = ?3 AND ts >= ?4 AND ts < ?5
         GROUP BY server_id, ts / ?2",
        dst,
        bucket,
        src,
        from,
        to,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Latest bucket of a resolution, over all servers.
async fn watermark(db: &SqlitePool, res: Res) -> sqlx::Result<Option<i64>> {
    let res = res as i64;
    let row = sqlx::query!(
        r#"SELECT MAX(ts) AS "ts?: i64" FROM server_stats WHERE res = ?1"#,
        res
    )
    .fetch_one(db)
    .await?;
    Ok(row.ts)
}

/// Builds the 5-minute and hourly rows of every bucket that has ended by
/// `now`. Starts at the latest existing bucket (it is recomputed, in case
/// a late sample arrived), or at the start of the source's retention.
pub async fn compact(db: &SqlitePool, now: i64) -> sqlx::Result<()> {
    let end5 = now - now % M5_SECS;
    let start5 = watermark(db, Res::Min5)
        .await?
        .unwrap_or(0)
        .max(now - RAW_KEEP_SECS);
    aggregate(db, Res::Raw, Res::Min5, M5_SECS, start5, end5).await?;

    let end1 = now - now % H1_SECS;
    let start1 = watermark(db, Res::Hour)
        .await?
        .unwrap_or(0)
        .max(now - M5_KEEP_SECS);
    aggregate(db, Res::Min5, Res::Hour, H1_SECS, start1, end1).await
}

/// Deletes what is past its retention. Returns the number of rows removed.
pub async fn delete_expired(db: &SqlitePool, now: i64) -> sqlx::Result<u64> {
    let mut removed = 0;
    for (res, keep) in [
        (Res::Raw, RAW_KEEP_SECS),
        (Res::Min5, M5_KEEP_SECS),
        (Res::Hour, H1_KEEP_SECS),
    ] {
        let (res, cutoff) = (res as i64, now - keep);
        removed += sqlx::query!(
            "DELETE FROM server_stats WHERE res = ?1 AND ts < ?2",
            res,
            cutoff
        )
        .execute(db)
        .await?
        .rows_affected();
    }
    removed += sqlx::query("DELETE FROM server_sleep_events WHERE ts < ?")
        .bind(now - H1_KEEP_SECS)
        .execute(db)
        .await?
        .rows_affected();
    let cutoff = now - SESSION_KEEP_SECS;
    removed += sqlx::query!("DELETE FROM player_sessions WHERE left_at < ?1", cutoff)
        .execute(db)
        .await?
        .rows_affected();
    Ok(removed)
}

/// One bucket of a series, aggregated from the rows stored in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Bucket {
    pub ts: i64,
    pub players_avg: Option<f64>,
    pub players_max: Option<f64>,
    pub tps_avg: Option<f64>,
    pub tps_min: Option<f64>,
    pub mspt_avg: Option<f64>,
    pub mspt_max: Option<f64>,
    pub cpu_avg: Option<f64>,
    pub cpu_max: Option<f64>,
    pub mem_avg: Option<f64>,
    pub mem_max: Option<f64>,
    pub mem_limit_mb: Option<f64>,
    pub rx_bps: Option<f64>,
    pub tx_bps: Option<f64>,
    pub disk_mb: Option<f64>,
    pub n_run: i64,
    pub n_sleep: i64,
    pub n_stop: i64,
    pub n_crash: i64,
}

/// Rows of one resolution in `[from, to)`, regrouped into buckets of
/// `step` seconds (a multiple of the resolution's own bucket size).
pub async fn series(
    db: &SqlitePool,
    server: Uuid,
    res: Res,
    step: i64,
    from: i64,
    to: i64,
) -> sqlx::Result<Vec<Bucket>> {
    let (id, res) = (server.to_string(), res as i64);
    sqlx::query_as!(
        Bucket,
        r#"SELECT (ts / ?3) * ?3 AS "ts!: i64",
                  AVG(players_avg) AS "players_avg: f64", MAX(players_max) AS "players_max: f64",
                  AVG(tps_avg) AS "tps_avg: f64", MIN(tps_min) AS "tps_min: f64",
                  AVG(mspt_avg) AS "mspt_avg: f64", MAX(mspt_max) AS "mspt_max: f64",
                  AVG(cpu_avg) AS "cpu_avg: f64", MAX(cpu_max) AS "cpu_max: f64",
                  AVG(mem_avg) AS "mem_avg: f64", MAX(mem_max) AS "mem_max: f64",
                  MAX(mem_limit_mb) AS "mem_limit_mb: f64",
                  AVG(rx_bps) AS "rx_bps: f64", AVG(tx_bps) AS "tx_bps: f64",
                  AVG(disk_mb) AS "disk_mb: f64",
                  COALESCE(SUM(n_run), 0) AS "n_run!: i64",
                  COALESCE(SUM(n_sleep), 0) AS "n_sleep!: i64",
                  COALESCE(SUM(n_stop), 0) AS "n_stop!: i64",
                  COALESCE(SUM(n_crash), 0) AS "n_crash!: i64"
           FROM server_stats
           WHERE server_id = ?1 AND res = ?2 AND ts >= ?4 AND ts < ?5
           GROUP BY ts / ?3
           ORDER BY ts / ?3"#,
        id,
        res,
        step,
        from,
        to,
    )
    .fetch_all(db)
    .await
}

/// Average and peak players in one weekday/hour of the week.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatCell {
    /// 0 = Monday ... 6 = Sunday.
    pub weekday: i64,
    pub hour: i64,
    pub avg: f64,
    pub peak: f64,
}

/// Players per weekday and hour from the 5-minute rows since `since`, in
/// the time zone `offset_min` minutes east of UTC.
pub async fn heatmap(
    db: &SqlitePool,
    server: Uuid,
    since: i64,
    offset_min: i64,
) -> sqlx::Result<Vec<HeatCell>> {
    let id = server.to_string();
    let offset = offset_min * 60;
    let res = Res::Min5 as i64;
    let rows = sqlx::query!(
        r#"SELECT CAST(strftime('%w', ts + ?3, 'unixepoch') AS INTEGER) AS "dow!: i64",
                  CAST(strftime('%H', ts + ?3, 'unixepoch') AS INTEGER) AS "hour!: i64",
                  AVG(players_avg) AS "avg: f64", MAX(players_max) AS "peak: f64"
           FROM server_stats
           WHERE server_id = ?1 AND res = ?4 AND ts >= ?2 AND players_avg IS NOT NULL
           GROUP BY 1, 2"#,
        id,
        since,
        offset,
        res,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| HeatCell {
            // SQLite counts from Sunday.
            weekday: (r.dow + 6) % 7,
            hour: r.hour,
            avg: r.avg.unwrap_or_default(),
            peak: r.peak.unwrap_or_default(),
        })
        .collect())
}

/// Time a player spent on the server within a window.
#[derive(Debug, Clone, PartialEq)]
pub struct Playtime {
    pub name: String,
    pub seconds: i64,
    pub sessions: i64,
    pub last_seen: i64,
}

/// The players with the most time since `since`, longest first. Open
/// sessions count until `now`.
pub async fn top_players(
    db: &SqlitePool,
    server: Uuid,
    since: i64,
    now: i64,
    limit: i64,
) -> sqlx::Result<Vec<Playtime>> {
    let id = server.to_string();
    sqlx::query_as!(
        Playtime,
        r#"SELECT name AS "name!",
                  SUM(COALESCE(left_at, ?3) - MAX(joined_at, ?2)) AS "seconds!: i64",
                  COUNT(*) AS "sessions!: i64",
                  MAX(COALESCE(left_at, ?3)) AS "last_seen!: i64"
           FROM player_sessions
           WHERE server_id = ?1 AND COALESCE(left_at, ?3) > ?2
           GROUP BY name
           ORDER BY 2 DESC, name
           LIMIT ?4"#,
        id,
        since,
        now,
        limit,
    )
    .fetch_all(db)
    .await
}

/// Names of the players seen on the server most recently, newest first.
pub async fn recent_names(db: &SqlitePool, server: Uuid, limit: i64) -> sqlx::Result<Vec<String>> {
    let id = server.to_string();
    let rows = sqlx::query!(
        r#"SELECT name AS "name!", MAX(COALESCE(left_at, joined_at)) AS "seen!: i64"
           FROM player_sessions
           WHERE server_id = ?1
           GROUP BY name
           ORDER BY 2 DESC, name
           LIMIT ?2"#,
        id,
        limit,
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| r.name).collect())
}

/// Names of the players whose session is still open.
pub async fn open_sessions(db: &SqlitePool, server: Uuid) -> sqlx::Result<Vec<String>> {
    let id = server.to_string();
    let rows = sqlx::query!(
        "SELECT name FROM player_sessions WHERE server_id = ?1 AND left_at IS NULL",
        id
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| r.name).collect())
}

/// Opens sessions for `joined` and closes those of `left`, at `now`.
pub async fn apply_sessions(
    db: &SqlitePool,
    server: Uuid,
    now: i64,
    joined: &[String],
    left: &[String],
) -> sqlx::Result<()> {
    if joined.is_empty() && left.is_empty() {
        return Ok(());
    }
    let id = server.to_string();
    let mut tx = super::begin_write(db).await?;
    close(&mut tx, &id, now, left).await?;
    for name in joined {
        sqlx::query!(
            "INSERT INTO player_sessions (server_id, name, joined_at) VALUES (?1, ?2, ?3)",
            id,
            name,
            now
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

async fn close(
    conn: &mut SqliteConnection,
    server_id: &str,
    now: i64,
    names: &[String],
) -> sqlx::Result<()> {
    for name in names {
        sqlx::query!(
            "UPDATE player_sessions SET left_at = MAX(?3, joined_at)
             WHERE server_id = ?1 AND name = ?2 AND left_at IS NULL",
            server_id,
            name,
            now
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Ends every open session of a server (it stopped or fell asleep).
pub async fn close_all(db: &SqlitePool, server: Uuid, now: i64) -> sqlx::Result<()> {
    let id = server.to_string();
    sqlx::query!(
        "UPDATE player_sessions SET left_at = MAX(?2, joined_at)
         WHERE server_id = ?1 AND left_at IS NULL",
        id,
        now
    )
    .execute(db)
    .await?;
    Ok(())
}

/// At startup: sessions left open by a previous run end at the last sample
/// of their server, so the time craftd was down does not count as playtime.
pub async fn close_stale(db: &SqlitePool) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE player_sessions
         SET left_at = MAX(joined_at, COALESCE(
             (SELECT MAX(ts) FROM server_stats
              WHERE server_id = player_sessions.server_id AND res = 0), joined_at))
         WHERE left_at IS NULL"
    )
    .execute(db)
    .await?;
    Ok(())
}
