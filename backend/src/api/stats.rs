//! Per-server statistics for the charts.
//!
//! Both endpoints need [`Permission::View`]. They only read what the
//! sampler stored (see [`crate::stats`]); nothing here talks to the server.

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use super::{ApiPath, ApiQuery};
use crate::{
    auth::{
        extract::CurrentUser,
        permissions::{require_server_permission, Permission},
    },
    db::{self, stats as store},
    error::ApiError,
    state::SharedState,
    stats::series::{self, StatsRange, UptimeSegment},
};

/// Days the activity heatmap looks back.
const HEATMAP_DAYS: i64 = 28;
/// Players in the playtime list.
const TOP_PLAYERS: i64 = 20;
/// Offsets of real time zones lie within this many minutes of UTC.
const MAX_OFFSET_MIN: i64 = 14 * 60;

#[derive(Debug, Deserialize)]
pub struct SeriesQuery {
    range: Option<StatsRange>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SleepEvent {
    pub ts: i64,
    pub sleeping: bool,
}

/// Time series as parallel arrays; `ts[i]` is the start of point `i` and
/// every other array has the same length. `null` marks no data.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct StatsSeries {
    pub range: StatsRange,
    /// Seconds between points.
    pub step: i64,
    pub ts: Vec<i64>,
    pub players: Vec<Option<f64>>,
    pub players_max: Vec<Option<f64>>,
    /// Ticks per second.
    pub tps: Vec<Option<f64>>,
    pub tps_min: Vec<Option<f64>>,
    /// Milliseconds per tick.
    pub mspt: Vec<Option<f64>>,
    pub mspt_max: Vec<Option<f64>>,
    /// Percent of one core.
    pub cpu: Vec<Option<f64>>,
    pub cpu_max: Vec<Option<f64>>,
    /// Megabytes.
    pub mem: Vec<Option<f64>>,
    pub mem_max: Vec<Option<f64>>,
    pub mem_limit: Option<f64>,
    /// Bytes per second.
    pub rx: Vec<Option<f64>>,
    pub tx: Vec<Option<f64>>,
    /// Megabytes.
    pub disk: Vec<Option<f64>>,
    pub uptime: Vec<UptimeSegment>,
    /// Share of samples in which the container was up, 0 to 100.
    pub uptime_percent: Option<f64>,
    pub sleep_events: Vec<SleepEvent>,
}

fn round(v: Option<f64>) -> Option<f64> {
    v.filter(|v| v.is_finite())
        .map(|v| (v * 100.0).round() / 100.0)
}

/// `GET /api/v1/servers/{id}/stats?range=1h|24h|7d|30d|1y`
pub async fn get(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<SeriesQuery>,
) -> Result<Json<StatsSeries>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::View).await?;
    let range = query.range.unwrap_or(StatsRange::H24);
    Ok(Json(build(&state, id, range, db::now()).await?))
}

async fn build(
    state: &SharedState,
    id: Uuid,
    range: StatsRange,
    now: i64,
) -> sqlx::Result<StatsSeries> {
    let plan = range.plan();
    let start = plan.first_bucket(now);
    let end = plan.last_bucket(now) + plan.step;
    let rows = store::series(&state.db, id, plan.res, plan.step, start, end).await?;
    let grid = series::densify(rows, plan, now);
    let transitions = sqlx::query_as::<_, (i64, bool)>(
        "SELECT ts, sleeping FROM server_sleep_events
         WHERE server_id=? AND ts>=? AND ts<=? ORDER BY ts DESC LIMIT 100",
    )
    .bind(id.to_string())
    .bind(start)
    .bind(now)
    .fetch_all(&state.db)
    .await?;

    let column = |f: fn(&store::Bucket) -> Option<f64>| -> Vec<Option<f64>> {
        grid.iter()
            .map(|b| b.as_ref().and_then(f).and_then(|v| round(Some(v))))
            .collect()
    };
    let ts = (0..plan.points())
        .map(|i| start + i64::try_from(i).unwrap_or(0) * plan.step)
        .collect();
    Ok(StatsSeries {
        range,
        step: plan.step,
        ts,
        players: column(|b| b.players_avg),
        players_max: column(|b| b.players_max),
        tps: column(|b| b.tps_avg),
        tps_min: column(|b| b.tps_min),
        mspt: column(|b| b.mspt_avg),
        mspt_max: column(|b| b.mspt_max),
        cpu: column(|b| b.cpu_avg),
        cpu_max: column(|b| b.cpu_max),
        mem: column(|b| b.mem_avg),
        mem_max: column(|b| b.mem_max),
        mem_limit: round(
            grid.iter()
                .flatten()
                .filter_map(|b| b.mem_limit_mb)
                .next_back(),
        ),
        rx: column(|b| b.rx_bps),
        tx: column(|b| b.tx_bps),
        disk: column(|b| b.disk_mb),
        sleep_events: transitions
            .into_iter()
            .map(|(ts, sleeping)| SleepEvent { ts, sleeping })
            .collect(),
        uptime: series::uptime_segments(&grid, start, plan.step),
        uptime_percent: round(series::uptime_percent(&grid)),
    })
}

#[derive(Debug, Deserialize)]
pub struct PlayersQuery {
    /// Window of the playtime list (default 30 days).
    range: Option<StatsRange>,
    /// Minutes east of UTC, for the weekday and hour of the heatmap.
    tz_offset: Option<i64>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PlayerTime {
    pub name: String,
    pub seconds: i64,
    pub sessions: i64,
    /// Unix seconds; now while the player is online.
    pub last_seen: i64,
}

/// Average and peak number of players in one hour of the week.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct HeatmapCell {
    /// 0 = Monday ... 6 = Sunday.
    pub weekday: u8,
    pub hour: u8,
    pub avg: f64,
    pub peak: f64,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PlayerStats {
    pub range: StatsRange,
    /// Most time first.
    pub top: Vec<PlayerTime>,
    /// Only hours with data. Covers the last four weeks.
    pub heatmap: Vec<HeatmapCell>,
}

/// `GET /api/v1/servers/{id}/stats/players?range=...&tz_offset=...`
pub async fn players(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<PlayersQuery>,
) -> Result<Json<PlayerStats>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::View).await?;
    let range = query.range.unwrap_or(StatsRange::D30);
    let offset = query
        .tz_offset
        .unwrap_or(0)
        .clamp(-MAX_OFFSET_MIN, MAX_OFFSET_MIN);
    let now = db::now();
    let top = store::top_players(&state.db, id, now - range.span(), now, TOP_PLAYERS).await?;
    let cells = store::heatmap(&state.db, id, now - HEATMAP_DAYS * 86_400, offset).await?;
    Ok(Json(PlayerStats {
        range,
        top: top
            .into_iter()
            .map(|p| PlayerTime {
                name: p.name,
                seconds: p.seconds,
                sessions: p.sessions,
                last_seen: p.last_seen,
            })
            .collect(),
        heatmap: cells
            .into_iter()
            .filter_map(|c| {
                Some(HeatmapCell {
                    weekday: u8::try_from(c.weekday).ok()?,
                    hour: u8::try_from(c.hour).ok()?,
                    avg: round(Some(c.avg))?,
                    peak: round(Some(c.peak))?,
                })
            })
            .collect(),
    }))
}
