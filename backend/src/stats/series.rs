//! Turning stored rows into what the API returns: the resolution for a
//! range, a gap-free time grid and the uptime bar.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::db::stats::{Bucket, Res};

/// Time spans the API offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum StatsRange {
    #[serde(rename = "1h")]
    #[ts(rename = "1h")]
    H1,
    #[serde(rename = "24h")]
    #[ts(rename = "24h")]
    H24,
    #[serde(rename = "7d")]
    #[ts(rename = "7d")]
    D7,
    #[serde(rename = "30d")]
    #[ts(rename = "30d")]
    D30,
    #[serde(rename = "1y")]
    #[ts(rename = "1y")]
    Y1,
}

/// Where a range is read from and how it is grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub res: Res,
    /// Seconds per point.
    pub step: i64,
    /// Seconds covered.
    pub span: i64,
}

impl StatsRange {
    /// Picks the finest resolution that still holds the whole range, with
    /// a point count the charts handle easily (at most about 750).
    pub fn plan(self) -> Plan {
        let (res, step, span) = match self {
            Self::H1 => (Res::Raw, 30, 3600),
            Self::H24 => (Res::Raw, 300, 86_400),
            Self::D7 => (Res::Min5, 900, 7 * 86_400),
            Self::D30 => (Res::Min5, 3600, 30 * 86_400),
            Self::Y1 => (Res::Hour, 43_200, 365 * 86_400),
        };
        Plan { res, step, span }
    }

    pub fn span(self) -> i64 {
        self.plan().span
    }
}

impl Plan {
    /// Number of points.
    pub fn points(self) -> usize {
        usize::try_from(self.span / self.step).unwrap_or(0)
    }

    /// Start of the last bucket, the one `now` falls into.
    pub fn last_bucket(self, now: i64) -> i64 {
        now - now.rem_euclid(self.step)
    }

    /// Start of the first bucket.
    pub fn first_bucket(self, now: i64) -> i64 {
        self.last_bucket(now) - (self.span / self.step - 1) * self.step
    }
}

/// Puts buckets on the grid of `plan` ending at `now`; empty places are
/// `None`.
pub fn densify(buckets: Vec<Bucket>, plan: Plan, now: i64) -> Vec<Option<Bucket>> {
    let start = plan.first_bucket(now);
    let mut grid = vec![None; plan.points()];
    for b in buckets {
        let offset = b.ts - start;
        if offset < 0 || offset % plan.step != 0 {
            continue;
        }
        if let Some(slot) = usize::try_from(offset / plan.step)
            .ok()
            .and_then(|i| grid.get_mut(i))
        {
            *slot = Some(b);
        }
    }
    grid
}

/// What a server was doing during a stretch of time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum UptimeState {
    Running,
    Sleeping,
    Stopped,
    Crashed,
}

/// A stretch of time in one state. Times without data are not covered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct UptimeSegment {
    pub from: i64,
    pub to: i64,
    pub state: UptimeState,
}

/// The state that describes a bucket: a crash if there was one, otherwise
/// the state of most of its samples (running wins ties).
fn dominant(b: &Bucket) -> Option<UptimeState> {
    if b.n_crash > 0 {
        return Some(UptimeState::Crashed);
    }
    [
        (b.n_run, UptimeState::Running),
        (b.n_sleep, UptimeState::Sleeping),
        (b.n_stop, UptimeState::Stopped),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .reduce(|best, c| if c.0 > best.0 { c } else { best })
    .map(|(_, state)| state)
}

/// Consecutive buckets in the same state become one segment.
pub fn uptime_segments(grid: &[Option<Bucket>], start: i64, step: i64) -> Vec<UptimeSegment> {
    let mut out: Vec<UptimeSegment> = Vec::new();
    for (i, slot) in grid.iter().enumerate() {
        let Some(state) = slot.as_ref().and_then(dominant) else {
            continue;
        };
        let from = start + i64::try_from(i).unwrap_or(0) * step;
        match out.last_mut() {
            Some(last) if last.state == state && last.to == from => last.to = from + step,
            _ => out.push(UptimeSegment {
                from,
                to: from + step,
                state,
            }),
        }
    }
    out
}

/// Percentage of samples in which the container was up (running or asleep
/// through autopause); `None` without samples.
pub fn uptime_percent(grid: &[Option<Bucket>]) -> Option<f64> {
    let (mut up, mut total) = (0i64, 0i64);
    for b in grid.iter().flatten() {
        up += b.n_run + b.n_sleep;
        total += b.n_run + b.n_sleep + b.n_stop + b.n_crash;
    }
    (total > 0).then(|| up as f64 / total as f64 * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn bucket(ts: i64, run: i64, sleep: i64, stop: i64, crash: i64) -> Bucket {
        Bucket {
            ts,
            players_avg: None,
            players_max: None,
            tps_avg: None,
            tps_min: None,
            mspt_avg: None,
            mspt_max: None,
            cpu_avg: None,
            cpu_max: None,
            mem_avg: None,
            mem_max: None,
            mem_limit_mb: None,
            rx_bps: None,
            tx_bps: None,
            disk_mb: None,
            n_run: run,
            n_sleep: sleep,
            n_stop: stop,
            n_crash: crash,
        }
    }

    #[test]
    fn plans_stay_small_and_cover_the_range() {
        for range in [
            StatsRange::H1,
            StatsRange::H24,
            StatsRange::D7,
            StatsRange::D30,
            StatsRange::Y1,
        ] {
            let plan = range.plan();
            assert_eq!(plan.span % plan.step, 0);
            assert!((60..=750).contains(&plan.points()), "{range:?}");
        }
        // The finest resolution that is still kept long enough.
        assert_eq!(StatsRange::H24.plan().res, Res::Raw);
        assert_eq!(StatsRange::D7.plan().res, Res::Min5);
        assert_eq!(StatsRange::Y1.plan().res, Res::Hour);
    }

    #[test]
    fn grid_ends_in_the_current_bucket() {
        let plan = StatsRange::H1.plan();
        let now = 10_000;
        assert_eq!(plan.last_bucket(now), 9990);
        assert_eq!(plan.first_bucket(now), 9990 - 119 * 30);
        assert_eq!(plan.points(), 120);
    }

    #[test]
    fn densify_fills_gaps_and_drops_strays() {
        let plan = StatsRange::H1.plan();
        let now = 10_000;
        let first = plan.first_bucket(now);
        let grid = densify(
            vec![
                bucket(first, 1, 0, 0, 0),
                bucket(first + 60, 1, 0, 0, 0),
                bucket(plan.last_bucket(now), 1, 0, 0, 0),
                // Outside the grid or between two points.
                bucket(first - 30, 1, 0, 0, 0),
                bucket(first + 45, 1, 0, 0, 0),
                bucket(plan.last_bucket(now) + 30, 1, 0, 0, 0),
            ],
            plan,
            now,
        );
        assert_eq!(grid.len(), 120);
        let present: Vec<usize> = grid
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.as_ref().map(|_| i))
            .collect();
        assert_eq!(present, vec![0, 2, 119]);
    }

    #[test]
    fn dominant_state() {
        assert_eq!(dominant(&bucket(0, 5, 1, 1, 0)), Some(UptimeState::Running));
        assert_eq!(
            dominant(&bucket(0, 1, 5, 1, 0)),
            Some(UptimeState::Sleeping)
        );
        assert_eq!(dominant(&bucket(0, 0, 0, 3, 0)), Some(UptimeState::Stopped));
        // A crash always shows.
        assert_eq!(dominant(&bucket(0, 9, 0, 0, 1)), Some(UptimeState::Crashed));
        // Ties go to running.
        assert_eq!(dominant(&bucket(0, 2, 2, 0, 0)), Some(UptimeState::Running));
        assert_eq!(dominant(&bucket(0, 0, 0, 0, 0)), None);
    }

    #[test]
    fn segments_merge_and_break_at_gaps() {
        let step = 100;
        let grid = vec![
            Some(bucket(0, 1, 0, 0, 0)),
            Some(bucket(100, 1, 0, 0, 0)),
            Some(bucket(200, 0, 1, 0, 0)),
            None,
            Some(bucket(400, 0, 1, 0, 0)),
            Some(bucket(500, 0, 0, 1, 0)),
        ];
        let seg = |from, to, state| UptimeSegment { from, to, state };
        assert_eq!(
            uptime_segments(&grid, 0, step),
            vec![
                seg(0, 200, UptimeState::Running),
                seg(200, 300, UptimeState::Sleeping),
                seg(400, 500, UptimeState::Sleeping),
                seg(500, 600, UptimeState::Stopped),
            ]
        );
        assert!(uptime_segments(&[], 0, step).is_empty());
    }

    #[test]
    fn uptime_counts_sleep_as_up() {
        let grid = vec![
            Some(bucket(0, 6, 2, 1, 1)),
            None,
            Some(bucket(200, 10, 0, 0, 0)),
        ];
        let pct = uptime_percent(&grid).expect("percent");
        assert!((pct - 18.0 / 20.0 * 100.0).abs() < 1e-9, "{pct}");
        assert_eq!(uptime_percent(&[None]), None);
    }
}
