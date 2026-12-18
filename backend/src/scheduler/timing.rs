//! When a schedule fires next.
//!
//! Daily, weekly and cron schedules run at a wall-clock time in an IANA time
//! zone (`Europe/Berlin`), so they follow daylight saving time:
//!
//! - A time that does not exist (the clocks jump forward over it) runs at the
//!   same moment shifted by the length of the gap: `02:30` becomes `03:30`.
//! - A time that exists twice (the clocks go back) runs once, the first time.
//!
//! Interval schedules ("every 6 hours") count real elapsed time and ignore
//! the time zone. Cron expressions have five fields (no seconds) and are
//! evaluated by the `croner` crate, which handles daylight saving time too.

use croner::{
    parser::{CronParser, Seconds},
    Cron,
};
use jiff::{tz::TimeZone, Timestamp, ToSpan};

use crate::db::schedules::{Frequency, ScheduleKind, ScheduleRow};

pub const MAX_INTERVAL_HOURS: i64 = 720;
pub const MAX_KEEP_LAST: i64 = 1000;
pub const MAX_CRON_LEN: usize = 100;
pub const MAX_TIMEZONE_LEN: usize = 64;
/// Occurrences compared to find out how often a cron expression fires.
const SPACING_SAMPLES: usize = 6;

/// The timing part of a schedule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub frequency: Frequency,
    /// Minutes after local midnight (daily, weekly).
    pub minute_of_day: i64,
    /// 0 = Monday ... 6 = Sunday (weekly).
    pub weekday: i64,
    /// Interval in hours.
    pub interval_hours: i64,
    /// Five-field cron expression (cron).
    pub cron: Option<String>,
    /// IANA time zone name.
    pub timezone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpecError {
    /// A number is out of range.
    #[error("time of day, weekday or interval out of range")]
    Range,
    #[error("unknown time zone")]
    Timezone,
    #[error("invalid cron expression: {0}")]
    Cron(String),
    /// The cron expression never matches (e.g. 31 February).
    #[error("the cron expression never fires")]
    NeverFires,
    /// Two runs are closer together than the kind allows.
    #[error("runs are too close together")]
    TooFrequent,
}

impl Spec {
    pub fn from_row(row: &ScheduleRow) -> Self {
        Self {
            frequency: row.frequency,
            minute_of_day: row.minute_of_day,
            weekday: row.weekday,
            interval_hours: row.interval_hours,
            cron: row.cron_expr.clone(),
            timezone: row.timezone.clone(),
        }
    }

    /// Checks everything the database also enforces, plus the time zone and
    /// the cron expression.
    pub fn validate(&self) -> Result<(), SpecError> {
        if !(0..1440).contains(&self.minute_of_day)
            || !(0..7).contains(&self.weekday)
            || !(1..=MAX_INTERVAL_HOURS).contains(&self.interval_hours)
        {
            return Err(SpecError::Range);
        }
        timezone(&self.timezone)?;
        if self.frequency == Frequency::Cron {
            let expr = self.cron.as_deref().unwrap_or_default();
            parse_cron(expr)?;
        }
        Ok(())
    }
}

/// Characters of IANA zone names (`America/Port-au-Prince`, `Etc/GMT+5`).
fn is_zone_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_TIMEZONE_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'))
}

/// Looks up a time zone in the database built into craftd (never the host's).
fn timezone(name: &str) -> Result<TimeZone, SpecError> {
    if !is_zone_name(name) {
        return Err(SpecError::Timezone);
    }
    TimeZone::get(name).map_err(|_| SpecError::Timezone)
}

/// Parses a five-field cron expression. `@daily` style nicknames work,
/// a seconds field does not.
pub fn parse_cron(expr: &str) -> Result<Cron, SpecError> {
    if expr.len() > MAX_CRON_LEN || expr.chars().any(char::is_control) {
        return Err(SpecError::Cron(
            "invalid characters or too long".to_string(),
        ));
    }
    CronParser::builder()
        .seconds(Seconds::Disallowed)
        .build()
        .parse(expr)
        .map_err(|e| SpecError::Cron(e.to_string()))
}

fn to_zoned(ts: i64, tz: &TimeZone) -> Option<jiff::ZonedDateTime> {
    Some(
        Timestamp::from_second(ts)
            .ok()?
            .to_zoned_datetime(tz.clone()),
    )
}

/// The first run strictly after `now` (unix seconds).
pub fn next_run(spec: &Spec, now: i64) -> Result<i64, SpecError> {
    match spec.frequency {
        Frequency::Interval => Ok(now + spec.interval_hours * 3600),
        Frequency::Daily | Frequency::Weekly => {
            let tz = timezone(&spec.timezone)?;
            next_wall_clock(spec, &tz, now).ok_or(SpecError::Range)
        }
        Frequency::Cron => {
            let tz = timezone(&spec.timezone)?;
            let cron = parse_cron(spec.cron.as_deref().unwrap_or_default())?;
            let start = to_zoned(now, &tz).ok_or(SpecError::Range)?;
            let next = cron
                .find_next_occurrence(&start, false)
                .map_err(|_| SpecError::NeverFires)?;
            Ok(next.timestamp().as_second())
        }
    }
}

fn next_wall_clock(spec: &Spec, tz: &TimeZone, now: i64) -> Option<i64> {
    let local = to_zoned(now, tz)?.datetime();
    let today = local.date();
    let hour = i8::try_from(spec.minute_of_day / 60).ok()?;
    let minute = i8::try_from(spec.minute_of_day % 60).ok()?;
    // A weekly schedule has a matching day within a week; one more day
    // covers a run time that already passed today.
    for ahead in 0..=7i64 {
        let date = today.checked_add(ahead.days()).ok()?;
        if spec.frequency == Frequency::Weekly
            && i64::from(date.weekday().to_monday_zero_offset()) != spec.weekday
        {
            continue;
        }
        let at = date.at(hour, minute, 0, 0);
        // `compatible`: the earlier time of a repeated hour, the shifted
        // time after a gap.
        let ts = tz.to_ambiguous_timestamp(at).compatible().ok()?.as_second();
        if ts > now {
            return Some(ts);
        }
    }
    None
}

/// Shortest allowed time between two runs of a kind.
pub fn min_spacing_secs(kind: ScheduleKind) -> i64 {
    match kind {
        // A restart is announced ten minutes ahead, and runs must not overlap.
        ScheduleKind::Restart => 30 * 60,
        ScheduleKind::Backup => 10 * 60,
        ScheduleKind::Command => 60,
    }
}

/// Validates a schedule and returns its first run after `now`. For cron
/// expressions the next few runs are compared too, so that `*/2 * * * *`
/// cannot restart a server every two minutes.
pub fn first_run(spec: &Spec, kind: ScheduleKind, now: i64) -> Result<i64, SpecError> {
    spec.validate()?;
    let first = next_run(spec, now)?;
    if spec.frequency == Frequency::Cron {
        let mut prev = first;
        for _ in 0..SPACING_SAMPLES {
            let next = next_run(spec, prev)?;
            if next - prev < min_spacing_secs(kind) {
                return Err(SpecError::TooFrequent);
            }
            prev = next;
        }
    }
    Ok(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unix seconds of a UTC date and time.
    fn utc(y: i16, mo: i8, d: i8, h: i8, mi: i8) -> i64 {
        jiff::civil::date(y, mo, d)
            .at(h, mi, 0, 0)
            .in_tz("UTC")
            .expect("utc")
            .timestamp()
            .as_second()
    }

    /// Unix seconds of a wall-clock time in `zone`.
    fn local(zone: &str, y: i16, mo: i8, d: i8, h: i8, mi: i8) -> i64 {
        jiff::civil::date(y, mo, d)
            .at(h, mi, 0, 0)
            .in_tz(zone)
            .expect("zone")
            .timestamp()
            .as_second()
    }

    fn spec(frequency: Frequency, zone: &str) -> Spec {
        Spec {
            frequency,
            minute_of_day: 3 * 60,
            weekday: 0,
            interval_hours: 6,
            cron: None,
            timezone: zone.to_string(),
        }
    }

    fn cron(expr: &str, zone: &str) -> Spec {
        Spec {
            cron: Some(expr.to_string()),
            ..spec(Frequency::Cron, zone)
        }
    }

    #[test]
    fn daily_runs_today_or_tomorrow() {
        let s = spec(Frequency::Daily, "UTC"); // 03:00
                                               // Friday 2026-12-18.
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 10, 30)),
            Ok(utc(2026, 12, 19, 3, 0))
        );
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 1, 0)),
            Ok(utc(2026, 12, 18, 3, 0))
        );
        // Exactly at the time: strictly after, so tomorrow.
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 3, 0)),
            Ok(utc(2026, 12, 19, 3, 0))
        );
    }

    #[test]
    fn daily_respects_the_zone() {
        // 03:00 in Berlin is 02:00 UTC in winter and 01:00 UTC in summer.
        let s = spec(Frequency::Daily, "Europe/Berlin");
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 10, 30)),
            Ok(utc(2026, 12, 19, 2, 0))
        );
        assert_eq!(
            next_run(&s, utc(2026, 7, 18, 10, 30)),
            Ok(utc(2026, 7, 19, 1, 0))
        );
        // 03:00 in New York is 08:00 UTC in winter.
        let s = spec(Frequency::Daily, "America/New_York");
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 7, 0)),
            Ok(utc(2026, 12, 18, 8, 0))
        );
        // The local day can differ from the UTC day: 23:30 UTC is 01:30 the
        // next day in Berlin, so 03:00 local is the same UTC night.
        let s = spec(Frequency::Daily, "Europe/Berlin");
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 23, 30)),
            Ok(utc(2026, 12, 19, 2, 0))
        );
    }

    #[test]
    fn weekly_picks_the_next_matching_weekday() {
        // Friday 2026-12-18 10:30 UTC.
        let now = utc(2026, 12, 18, 10, 30);
        let weekly = |weekday, minute_of_day| Spec {
            weekday,
            minute_of_day,
            ..spec(Frequency::Weekly, "UTC")
        };
        // Monday 03:00: three days ahead.
        assert_eq!(next_run(&weekly(0, 180), now), Ok(utc(2026, 12, 21, 3, 0)));
        // Friday 12:00 is later today, Friday 10:00 is next week.
        assert_eq!(next_run(&weekly(4, 720), now), Ok(utc(2026, 12, 18, 12, 0)));
        assert_eq!(next_run(&weekly(4, 600), now), Ok(utc(2026, 12, 25, 10, 0)));
        // Sunday.
        assert_eq!(next_run(&weekly(6, 180), now), Ok(utc(2026, 12, 20, 3, 0)));
    }

    #[test]
    fn weekly_weekday_is_local() {
        // Friday 23:30 UTC is Saturday 00:30 in Berlin, so Saturday 03:00
        // local fires 2.5 hours later (02:00 UTC).
        let s = Spec {
            weekday: 5,
            ..spec(Frequency::Weekly, "Europe/Berlin")
        };
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 23, 30)),
            Ok(utc(2026, 12, 19, 2, 0))
        );
    }

    #[test]
    fn interval_counts_from_now() {
        let s = spec(Frequency::Interval, "Europe/Berlin");
        let now = utc(2026, 12, 18, 10, 30);
        assert_eq!(next_run(&s, now), Ok(now + 6 * 3600));
    }

    #[test]
    fn dst_spring_forward_gap() {
        // Berlin 2026-03-29: 02:00 jumps to 03:00. A 02:30 schedule does not
        // exist that day and runs at 03:30 (01:30 UTC).
        let s = Spec {
            minute_of_day: 2 * 60 + 30,
            ..spec(Frequency::Daily, "Europe/Berlin")
        };
        let before = local("Europe/Berlin", 2026, 3, 28, 12, 0);
        assert_eq!(next_run(&s, before), Ok(utc(2026, 3, 29, 1, 30)));
        assert_eq!(
            utc(2026, 3, 29, 1, 30),
            local("Europe/Berlin", 2026, 3, 29, 3, 30)
        );
        // The day after, 02:30 exists again (00:30 UTC, summer time).
        assert_eq!(
            next_run(&s, utc(2026, 3, 29, 1, 30)),
            Ok(utc(2026, 3, 30, 0, 30))
        );
    }

    #[test]
    fn dst_fall_back_runs_once() {
        // Berlin 2026-10-25: 03:00 goes back to 02:00, so 02:30 happens twice
        // (00:30 UTC and 01:30 UTC). A 02:30 schedule runs only at the first.
        let s = Spec {
            minute_of_day: 2 * 60 + 30,
            ..spec(Frequency::Daily, "Europe/Berlin")
        };
        let first = utc(2026, 10, 25, 0, 30);
        assert_eq!(next_run(&s, utc(2026, 10, 24, 12, 0)), Ok(first));
        // After the first run, the next one is the following day, not the
        // repeated 02:30 (01:30 UTC).
        assert_eq!(next_run(&s, first), Ok(utc(2026, 10, 26, 1, 30)));
        assert_eq!(
            next_run(&s, utc(2026, 10, 25, 1, 0)),
            Ok(utc(2026, 10, 26, 1, 30))
        );
    }

    #[test]
    fn local_time_is_stable_across_dst() {
        // 03:00 in Berlin stays 03:00 local on every day around both changes.
        let s = spec(Frequency::Daily, "Europe/Berlin");
        let tz = timezone("Europe/Berlin").expect("zone");
        for start in [utc(2026, 3, 25, 12, 0), utc(2026, 10, 22, 12, 0)] {
            let mut now = start;
            for _ in 0..10 {
                let next = next_run(&s, now).expect("next");
                let wall = to_zoned(next, &tz).expect("zoned");
                assert_eq!((wall.hour(), wall.minute()), (3, 0), "{next}");
                assert!(next > now && next - now <= 25 * 3600);
                now = next;
            }
        }
    }

    #[test]
    fn weekly_survives_dst() {
        // Sunday 12:00 Berlin: the week that ends with the October change
        // is an hour longer in UTC, and the local time stays 12:00.
        let s = Spec {
            weekday: 6,
            minute_of_day: 12 * 60,
            ..spec(Frequency::Weekly, "Europe/Berlin")
        };
        let summer = local("Europe/Berlin", 2026, 10, 18, 12, 0);
        let change_day = next_run(&s, summer).expect("next");
        assert_eq!(change_day, local("Europe/Berlin", 2026, 10, 25, 12, 0));
        assert_eq!(change_day - summer, 7 * 86_400 + 3600);
        let week_later = next_run(&s, change_day).expect("next");
        assert_eq!(week_later, local("Europe/Berlin", 2026, 11, 1, 12, 0));
        assert_eq!(week_later - change_day, 7 * 86_400);
    }

    #[test]
    fn cron_runs_in_the_zone() {
        // Every day at 04:15 Berlin.
        let s = cron("15 4 * * *", "Europe/Berlin");
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 10, 0)),
            Ok(utc(2026, 12, 19, 3, 15))
        );
        assert_eq!(
            next_run(&s, utc(2026, 7, 18, 10, 0)),
            Ok(utc(2026, 7, 19, 2, 15))
        );
        // Mondays and Thursdays at 06:00 UTC; 2026-12-18 is a Friday.
        let s = cron("0 6 * * 1,4", "UTC");
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 10, 0)),
            Ok(utc(2026, 12, 21, 6, 0))
        );
        // Every 15 minutes.
        let s = cron("*/15 * * * *", "UTC");
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 10, 7)),
            Ok(utc(2026, 12, 18, 10, 15))
        );
        assert_eq!(
            next_run(&s, utc(2026, 12, 18, 10, 15)),
            Ok(utc(2026, 12, 18, 10, 30))
        );
    }

    #[test]
    fn cron_across_dst() {
        // 02:30 daily in Berlin on the spring-forward day (does not exist).
        let s = cron("30 2 * * *", "Europe/Berlin");
        let next = next_run(&s, local("Europe/Berlin", 2026, 3, 28, 12, 0)).expect("next");
        // Runs once that day (at 03:00 or later), never skipped.
        assert!(next > utc(2026, 3, 28, 12, 0));
        assert!(next <= utc(2026, 3, 29, 2, 0), "{next}");
        // Fall back: 02:30 runs once.
        let first = next_run(&s, local("Europe/Berlin", 2026, 10, 24, 12, 0)).expect("next");
        let second = next_run(&s, first).expect("next");
        assert!(second - first > 20 * 3600, "{first} {second}");
    }

    #[test]
    fn cron_validation() {
        for good in ["* * * * *", "0 3 * * 0", "*/5 0-6 1,15 * mon-fri", "@daily"] {
            assert!(parse_cron(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "   ",
            "* * * *",
            "61 * * * *",
            "* * * * * *",
            "0 0 0 * * *",
            "a b c d e",
            "@reboot",
            "0 3 * * *\n0 4 * * *",
            &"*".repeat(200),
        ] {
            assert!(parse_cron(bad).is_err(), "{bad:?}");
        }
        // Never fires.
        let s = cron("0 0 31 2 *", "UTC");
        assert_eq!(
            first_run(&s, ScheduleKind::Command, 1_800_000_000),
            Err(SpecError::NeverFires)
        );
    }

    #[test]
    fn spacing_depends_on_the_kind() {
        let now = utc(2026, 12, 18, 10, 0);
        let every_5 = cron("*/5 * * * *", "UTC");
        assert!(first_run(&every_5, ScheduleKind::Command, now).is_ok());
        assert!(first_run(&every_5, ScheduleKind::Backup, now).is_err());
        assert!(first_run(&every_5, ScheduleKind::Restart, now).is_err());
        let every_10 = cron("*/10 * * * *", "UTC");
        assert!(first_run(&every_10, ScheduleKind::Backup, now).is_ok());
        assert!(first_run(&every_10, ScheduleKind::Restart, now).is_err());
        // Uneven gaps count too: 0 and 5 past the hour.
        let uneven = cron("0,5 * * * *", "UTC");
        assert_eq!(
            first_run(&uneven, ScheduleKind::Restart, now),
            Err(SpecError::TooFrequent)
        );
        let daily = cron("0 4 * * *", "UTC");
        assert!(first_run(&daily, ScheduleKind::Restart, now).is_ok());
    }

    #[test]
    fn validation() {
        let ok = spec(Frequency::Daily, "Europe/Berlin");
        assert_eq!(ok.validate(), Ok(()));
        let bad = |s: Spec| s.validate();
        assert_eq!(
            bad(Spec {
                minute_of_day: 1440,
                ..ok.clone()
            }),
            Err(SpecError::Range)
        );
        assert_eq!(
            bad(Spec {
                minute_of_day: -1,
                ..ok.clone()
            }),
            Err(SpecError::Range)
        );
        assert_eq!(
            bad(Spec {
                weekday: 7,
                ..ok.clone()
            }),
            Err(SpecError::Range)
        );
        assert_eq!(
            bad(Spec {
                interval_hours: 0,
                ..ok.clone()
            }),
            Err(SpecError::Range)
        );
        assert_eq!(
            bad(Spec {
                interval_hours: 721,
                ..ok.clone()
            }),
            Err(SpecError::Range)
        );
        for zone in [
            "",
            "Mars/Base",
            "../etc/passwd",
            "/etc/localtime",
            "Europe/Berlin\n",
            "UTC+2h",
        ] {
            let s = Spec {
                timezone: zone.to_string(),
                ..ok.clone()
            };
            assert_eq!(s.validate(), Err(SpecError::Timezone), "{zone:?}");
        }
        for zone in [
            "UTC",
            "Etc/GMT-2",
            "America/Argentina/Buenos_Aires",
            "Asia/Kolkata",
        ] {
            let s = Spec {
                timezone: zone.to_string(),
                ..ok.clone()
            };
            assert_eq!(s.validate(), Ok(()), "{zone}");
        }
        // Cron needs an expression.
        let s = Spec {
            frequency: Frequency::Cron,
            ..ok
        };
        assert!(matches!(s.validate(), Err(SpecError::Cron(_))));
    }

    #[test]
    fn always_in_the_future_and_within_a_week() {
        for frequency in [Frequency::Daily, Frequency::Weekly] {
            for zone in [
                "UTC",
                "Europe/Berlin",
                "America/New_York",
                "Asia/Kolkata",
                "Pacific/Auckland",
            ] {
                for weekday in 0..7 {
                    for minute in [0, 59, 150, 720, 1439] {
                        let s = Spec {
                            minute_of_day: minute,
                            weekday,
                            ..spec(frequency, zone)
                        };
                        for now in [
                            0,
                            1,
                            utc(2026, 3, 28, 23, 59),
                            utc(2026, 10, 25, 0, 30),
                            4_102_444_800,
                        ] {
                            let next = next_run(&s, now).expect("next");
                            assert!(next > now, "{s:?} {now}");
                            assert!(next - now <= 8 * 86_400, "{s:?} {now}");
                        }
                    }
                }
            }
        }
    }
}
