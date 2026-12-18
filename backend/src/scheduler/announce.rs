//! In-game announcements before a scheduled restart.
//!
//! A restart is announced 10 minutes, 1 minute and 10 seconds ahead with a
//! `tellraw` to all players. The pure functions here decide *when*; the
//! scheduler sends them.
//!
//! An announcement is only sent close to its time: if craftd is late (it was
//! restarted, the host was suspended), it is dropped instead of saying
//! "restart in 10 minutes" when only 5 are left.

use crate::db::schedules::ScheduleRow;

/// Seconds before the restart, in the order they are sent.
pub const LEAD_SECS: [i64; 3] = [600, 60, 10];
/// An announcement later than this after its time is dropped.
pub const GRACE_SECS: i64 = 5;
/// Longest custom text, in characters.
pub const MAX_TEXT_CHARS: usize = 200;

/// Built-in texts, used when a schedule has none (the UI fills in the
/// translated defaults when a schedule is created).
pub const DEFAULT_TEXTS: [&str; 3] = [
    "Server restarts in 10 minutes",
    "Server restarts in 1 minute",
    "Server restarts in 10 seconds",
];

/// Which announcements were handled for one run (bit `i` is `LEAD_SECS[i]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// The run time these bits belong to.
    pub run_at: i64,
    pub handled: u8,
}

impl Progress {
    pub fn new(run_at: i64) -> Self {
        Self { run_at, handled: 0 }
    }
}

/// What to do at `now` for a restart at `progress.run_at`: the announcement
/// to send, if any, and the progress after handling everything whose time
/// has come (sent or too late).
pub fn due(progress: Progress, now: i64) -> (Option<usize>, Progress) {
    let mut send = None;
    let mut handled = progress.handled;
    for (i, lead) in LEAD_SECS.iter().enumerate() {
        let at = progress.run_at - lead;
        if handled & (1 << i) != 0 || now < at {
            continue;
        }
        handled |= 1 << i;
        // The latest one wins if several are due at once.
        if now <= at + GRACE_SECS && now < progress.run_at {
            send = Some(i);
        }
    }
    (
        send,
        Progress {
            handled,
            ..progress
        },
    )
}

/// The next moment the scheduler has to look at this run: the next
/// announcement not yet handled, or the run itself.
pub fn next_event(progress: Progress) -> i64 {
    LEAD_SECS
        .iter()
        .enumerate()
        .filter(|(i, _)| progress.handled & (1 << i) == 0)
        .map(|(_, lead)| progress.run_at - lead)
        .next()
        .unwrap_or(progress.run_at)
}

/// The chat command for announcement `index` of a schedule.
pub fn command(row: &ScheduleRow, index: usize) -> String {
    let custom = match index {
        0 => row.msg_10m.as_deref(),
        1 => row.msg_1m.as_deref(),
        _ => row.msg_10s.as_deref(),
    };
    tellraw(custom.unwrap_or(DEFAULT_TEXTS[index.min(2)]))
}

/// `tellraw @a {"text":"...","color":"yellow"}`. The text goes through a JSON
/// serializer, so quotes and backslashes cannot break out of the string.
pub fn tellraw(text: &str) -> String {
    let json = serde_json::json!({ "text": text, "color": "yellow" });
    format!("tellraw @a {json}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    #[error("announcement text is too long")]
    TooLong,
    #[error("announcement text contains control characters")]
    ControlChars,
}

/// Checks a custom text. Empty means "use the default".
pub fn validate_text(text: Option<&str>) -> Result<Option<String>, TextError> {
    let Some(text) = text else { return Ok(None) };
    if text.chars().any(char::is_control) {
        return Err(TextError::ControlChars);
    }
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(TextError::TooLong);
    }
    Ok(Some(text.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: i64 = 100_000;

    fn at(now: i64, handled: u8) -> (Option<usize>, Progress) {
        due(
            Progress {
                run_at: RUN,
                handled,
            },
            now,
        )
    }

    #[test]
    fn announces_at_ten_minutes_one_minute_and_ten_seconds() {
        // Nothing before the first announcement.
        assert_eq!(
            at(RUN - 601, 0),
            (
                None,
                Progress {
                    run_at: RUN,
                    handled: 0
                }
            )
        );
        // 10 minutes, on the dot and a little later.
        assert_eq!(at(RUN - 600, 0).0, Some(0));
        assert_eq!(at(RUN - 596, 0).0, Some(0));
        // Once handled, it is not sent again.
        assert_eq!(at(RUN - 596, 0b001).0, None);
        // 1 minute and 10 seconds.
        assert_eq!(at(RUN - 60, 0b001).0, Some(1));
        assert_eq!(at(RUN - 10, 0b011).0, Some(2));
        // Nothing at or after the run itself.
        assert_eq!(at(RUN, 0b011).0, None);
        assert_eq!(at(RUN + 5, 0b011).0, None);
    }

    #[test]
    fn full_sequence_sends_each_once() {
        let mut progress = Progress::new(RUN);
        let mut sent = Vec::new();
        for now in (RUN - 700)..=(RUN + 5) {
            let (send, next) = due(progress, now);
            progress = next;
            if let Some(i) = send {
                sent.push((i, now));
            }
        }
        assert_eq!(sent, [(0, RUN - 600), (1, RUN - 60), (2, RUN - 10)]);
    }

    #[test]
    fn late_announcements_are_dropped() {
        // craftd came up 5 minutes before the restart: the 10-minute
        // announcement is stale and never sent; the others still are.
        let (send, progress) = at(RUN - 300, 0);
        assert_eq!(send, None);
        assert_eq!(progress.handled, 0b001);
        // Past the grace time after the 1-minute mark: dropped too.
        let (send, progress) = at(RUN - 60 + GRACE_SECS + 1, progress.handled);
        assert_eq!(send, None);
        assert_eq!(progress.handled, 0b011);
        // Waking up 4 seconds before the run drops everything.
        assert_eq!(
            at(RUN - 4, 0),
            (
                None,
                Progress {
                    run_at: RUN,
                    handled: 0b111
                }
            )
        );
    }

    #[test]
    fn only_the_latest_of_several_due_announcements_is_sent() {
        // Both the 1-minute and 10-second marks are within the grace window.
        // Cannot happen with the real offsets, but the rule must not send two.
        let (send, progress) = at(RUN - 10, 0b001);
        assert_eq!(send, Some(2));
        assert_eq!(progress.handled, 0b111);
    }

    #[test]
    fn next_event_is_the_next_unhandled_time() {
        assert_eq!(next_event(Progress::new(RUN)), RUN - 600);
        assert_eq!(
            next_event(Progress {
                run_at: RUN,
                handled: 0b001
            }),
            RUN - 60
        );
        assert_eq!(
            next_event(Progress {
                run_at: RUN,
                handled: 0b011
            }),
            RUN - 10
        );
        assert_eq!(
            next_event(Progress {
                run_at: RUN,
                handled: 0b111
            }),
            RUN
        );
    }

    #[test]
    fn tellraw_escapes_the_text() {
        assert_eq!(
            tellraw("Restart soon"),
            r#"tellraw @a {"color":"yellow","text":"Restart soon"}"#
        );
        let cmd = tellraw(r#"say "hi" \ {"x":1}"#);
        let json = cmd.strip_prefix("tellraw @a ").expect("prefix");
        let parsed: serde_json::Value = serde_json::from_str(json).expect("valid json");
        assert_eq!(parsed["text"], r#"say "hi" \ {"x":1}"#);
        assert!(!cmd.contains('\n'));
    }

    #[test]
    fn texts_are_validated() {
        assert_eq!(validate_text(None), Ok(None));
        assert_eq!(validate_text(Some("   ")), Ok(None));
        assert_eq!(
            validate_text(Some(" Neustart in 1 Minute ")),
            Ok(Some("Neustart in 1 Minute".to_string()))
        );
        assert_eq!(validate_text(Some("a\nb")), Err(TextError::ControlChars));
        assert_eq!(
            validate_text(Some("a\u{1b}[31m")),
            Err(TextError::ControlChars)
        );
        assert_eq!(
            validate_text(Some(&"x".repeat(201))),
            Err(TextError::TooLong)
        );
        assert!(validate_text(Some(&"ü".repeat(200))).is_ok());
    }
}
