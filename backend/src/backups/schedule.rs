//! When a schedule fires next.
//!
//! Daily and weekly schedules run at a "local" time, which is UTC shifted by
//! a fixed offset (what the browser reported when the schedule was saved).
//! A fixed offset does not follow daylight saving time: after the clocks
//! change, the schedule moves by an hour until it is saved again. That keeps
//! craftd free of a time zone database.

use crate::db::schedules::{Frequency, ScheduleRow};

const DAY: i64 = 86_400;
/// Latest real-world UTC offsets are UTC-12 and UTC+14.
pub const MAX_OFFSET_MIN: i64 = 14 * 60;
pub const MAX_INTERVAL_HOURS: i64 = 720;
pub const MAX_KEEP_LAST: i64 = 1000;

/// The timing part of a schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub frequency: Frequency,
    /// Minutes after local midnight (daily, weekly).
    pub minute_of_day: i64,
    /// 0 = Monday ... 6 = Sunday (weekly).
    pub weekday: i64,
    /// Interval in hours.
    pub interval_hours: i64,
    /// Minutes east of UTC.
    pub utc_offset_min: i64,
}

impl Spec {
    pub fn from_row(row: &ScheduleRow) -> Self {
        Self {
            frequency: row.frequency,
            minute_of_day: row.minute_of_day,
            weekday: row.weekday,
            interval_hours: row.interval_hours,
            utc_offset_min: row.utc_offset_min,
        }
    }

    /// Checks all ranges (they are also enforced by the database).
    pub fn is_valid(&self) -> bool {
        (0..1440).contains(&self.minute_of_day)
            && (0..7).contains(&self.weekday)
            && (1..=MAX_INTERVAL_HOURS).contains(&self.interval_hours)
            && (-MAX_OFFSET_MIN..=MAX_OFFSET_MIN).contains(&self.utc_offset_min)
    }
}

/// Weekday (0 = Monday) of a day number counted from 1970-01-01, a Thursday.
fn weekday_of(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

/// The first run strictly after `now` (unix seconds).
pub fn next_run(spec: &Spec, now: i64) -> i64 {
    let offset = spec.utc_offset_min * 60;
    let local = now + offset;
    let day = local.div_euclid(DAY);
    let time = spec.minute_of_day * 60;
    let local_run = match spec.frequency {
        Frequency::Interval => return now + spec.interval_hours * 3600,
        Frequency::Daily => {
            let today = day * DAY + time;
            if today > local {
                today
            } else {
                today + DAY
            }
        }
        Frequency::Weekly => {
            let ahead = (spec.weekday - weekday_of(day)).rem_euclid(7);
            let run = (day + ahead) * DAY + time;
            if run > local {
                run
            } else {
                run + 7 * DAY
            }
        }
    };
    local_run - offset
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-18 (a Friday) 10:30:00 UTC.
    const FRI_1030: i64 = 1_797_589_800;

    fn spec(frequency: Frequency) -> Spec {
        Spec {
            frequency,
            minute_of_day: 3 * 60,
            weekday: 0,
            interval_hours: 6,
            utc_offset_min: 0,
        }
    }

    #[test]
    fn known_date() {
        // Sanity check of the constant: Friday is weekday 4.
        assert_eq!(weekday_of(FRI_1030.div_euclid(DAY)), 4);
        assert_eq!(FRI_1030 % DAY, 10 * 3600 + 30 * 60);
    }

    #[test]
    fn daily_runs_today_or_tomorrow() {
        let s = spec(Frequency::Daily); // 03:00 UTC
        let midnight = FRI_1030 - FRI_1030 % DAY;
        // 10:30 is past 03:00: tomorrow.
        assert_eq!(next_run(&s, FRI_1030), midnight + DAY + 3 * 3600);
        // Before 03:00: today.
        assert_eq!(next_run(&s, midnight + 3600), midnight + 3 * 3600);
        // Exactly at the time: strictly after, so tomorrow.
        assert_eq!(next_run(&s, midnight + 3 * 3600), midnight + DAY + 3 * 3600);
    }

    #[test]
    fn daily_respects_offset() {
        // 03:00 at UTC+2 is 01:00 UTC.
        let s = Spec {
            utc_offset_min: 120,
            ..spec(Frequency::Daily)
        };
        let midnight = FRI_1030 - FRI_1030 % DAY;
        assert_eq!(next_run(&s, FRI_1030), midnight + DAY + 3600);
        // 03:00 at UTC-5 is 08:00 UTC: still ahead at 07:00 UTC.
        let s = Spec {
            utc_offset_min: -300,
            ..spec(Frequency::Daily)
        };
        assert_eq!(next_run(&s, midnight + 7 * 3600), midnight + 8 * 3600);
        // The local day can differ from the UTC day: 23:30 UTC is already
        // 01:30 the next day at UTC+2, so 03:00 local is the same UTC night.
        let s = Spec {
            utc_offset_min: 120,
            ..spec(Frequency::Daily)
        };
        assert_eq!(
            next_run(&s, midnight + 23 * 3600 + 1800),
            midnight + DAY + 3600
        );
    }

    #[test]
    fn weekly_picks_the_next_matching_weekday() {
        let midnight = FRI_1030 - FRI_1030 % DAY;
        // Monday 03:00 after Friday: 3 days ahead.
        let monday = Spec {
            weekday: 0,
            ..spec(Frequency::Weekly)
        };
        assert_eq!(next_run(&monday, FRI_1030), midnight + 3 * DAY + 3 * 3600);
        // Friday 12:00 is later today.
        let friday = Spec {
            weekday: 4,
            minute_of_day: 12 * 60,
            ..spec(Frequency::Weekly)
        };
        assert_eq!(next_run(&friday, FRI_1030), midnight + 12 * 3600);
        // Friday 10:00 already passed: next week.
        let friday_early = Spec {
            weekday: 4,
            minute_of_day: 10 * 60,
            ..spec(Frequency::Weekly)
        };
        assert_eq!(
            next_run(&friday_early, FRI_1030),
            midnight + 7 * DAY + 10 * 3600
        );
        // Sunday.
        let sunday = Spec {
            weekday: 6,
            ..spec(Frequency::Weekly)
        };
        assert_eq!(next_run(&sunday, FRI_1030), midnight + 2 * DAY + 3 * 3600);
    }

    #[test]
    fn weekly_weekday_is_local() {
        // Friday 23:30 UTC is already Saturday 01:30 at UTC+2, so a Saturday
        // 03:00 schedule fires 1.5 hours later (01:00 UTC Saturday).
        let midnight = FRI_1030 - FRI_1030 % DAY;
        let s = Spec {
            weekday: 5,
            utc_offset_min: 120,
            ..spec(Frequency::Weekly)
        };
        assert_eq!(
            next_run(&s, midnight + 23 * 3600 + 1800),
            midnight + DAY + 3600
        );
    }

    #[test]
    fn interval_counts_from_now() {
        let s = spec(Frequency::Interval);
        assert_eq!(next_run(&s, FRI_1030), FRI_1030 + 6 * 3600);
    }

    #[test]
    fn always_in_the_future_and_within_a_week() {
        for frequency in [Frequency::Daily, Frequency::Weekly] {
            for offset in [-840, -300, 0, 330, 840] {
                for weekday in 0..7 {
                    for minute in [0, 59, 720, 1439] {
                        let s = Spec {
                            frequency,
                            minute_of_day: minute,
                            weekday,
                            interval_hours: 1,
                            utc_offset_min: offset,
                        };
                        for now in [0, 1, FRI_1030, FRI_1030 + 86_399, 4_102_444_800] {
                            let next = next_run(&s, now);
                            assert!(next > now, "{s:?} {now}");
                            assert!(next - now <= 7 * DAY, "{s:?} {now}");
                            // Lands on the requested local time.
                            assert_eq!((next + offset * 60).rem_euclid(DAY), minute * 60);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn validation() {
        let ok = spec(Frequency::Daily);
        assert!(ok.is_valid());
        for bad in [
            Spec {
                minute_of_day: 1440,
                ..ok
            },
            Spec {
                minute_of_day: -1,
                ..ok
            },
            Spec { weekday: 7, ..ok },
            Spec {
                interval_hours: 0,
                ..ok
            },
            Spec {
                interval_hours: 721,
                ..ok
            },
            Spec {
                utc_offset_min: 841,
                ..ok
            },
        ] {
            assert!(!bad.is_valid(), "{bad:?}");
        }
    }
}
