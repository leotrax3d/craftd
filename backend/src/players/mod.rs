//! Player management: whitelist, ops and bans.
//!
//! - [`validate_name`] is the single gate for player names. Nothing reaches
//!   RCON or an HTTP request without passing it.
//! - [`files`] edits `whitelist.json`, `ops.json` and `banned-players.json`
//!   of a server that is not running.
//! - [`mojang`] resolves names to UUIDs (needed for file edits).
//!
//! # How a change is applied ([`choose_method`])
//!
//! - **Running:** RCON (`whitelist add`, `op`, `ban`, `kick`, ...). The
//!   server applies the change immediately.
//! - **Stopped, sleeping, failed, ...:** the JSON file is edited directly.
//!   craftd never wakes a sleeping server for this. A stopped server reads
//!   the files when it starts. A *sleeping* server (autopause) still has
//!   its old lists in memory: the change takes effect after `whitelist
//!   reload` or the next restart, and a later in-game change on that server
//!   may overwrite the file edit.
//! - **Starting, stopping, restarting, paused:** refused, because neither
//!   path is reliable.

pub mod files;
pub mod mojang;

use crate::docker::ServerStatus;

pub const NAME_MIN: usize = 3;
pub const NAME_MAX: usize = 16;
/// Longest ban or kick reason, in characters.
pub const REASON_MAX: usize = 100;

/// Strict Mojang account name check: 3 to 16 characters of `[A-Za-z0-9_]`.
pub fn validate_name(name: &str) -> bool {
    (NAME_MIN..=NAME_MAX).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// UUID a server in offline mode (`online-mode=false`) gives a player: the
/// version 3 UUID of `OfflinePlayer:<name>`. Mojang's UUIDs do not match
/// there, so lists written ahead of time must use this one.
pub fn offline_uuid(name: &str) -> uuid::Uuid {
    use md5::{Digest, Md5};
    let digest = Md5::digest(format!("OfflinePlayer:{name}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest);
    uuid::Builder::from_md5_bytes(bytes).into_uuid()
}

/// Reasons end up in an RCON command line and in a JSON file: no control
/// characters, limited length. Surrounding whitespace is trimmed.
pub fn validate_reason(reason: &str) -> Option<&str> {
    let reason = reason.trim();
    (reason.chars().count() <= REASON_MAX && !reason.chars().any(char::is_control))
        .then_some(reason)
}

/// The three editable lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PlayerList {
    Whitelist,
    Ops,
    Bans,
}

impl PlayerList {
    /// RCON commands to add and remove a player.
    pub fn rcon_add(self, name: &str, reason: Option<&str>) -> String {
        match (self, reason) {
            (Self::Whitelist, _) => format!("whitelist add {name}"),
            (Self::Ops, _) => format!("op {name}"),
            (Self::Bans, Some(r)) if !r.is_empty() => format!("ban {name} {r}"),
            (Self::Bans, _) => format!("ban {name}"),
        }
    }

    pub fn rcon_remove(self, name: &str) -> String {
        match self {
            Self::Whitelist => format!("whitelist remove {name}"),
            Self::Ops => format!("deop {name}"),
            Self::Bans => format!("pardon {name}"),
        }
    }

    pub fn audit_name(self) -> &'static str {
        match self {
            Self::Whitelist => "whitelist",
            Self::Ops => "ops",
            Self::Bans => "bans",
        }
    }
}

/// How a change is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Method {
    /// Through RCON, applied immediately.
    Rcon,
    /// By editing the JSON file.
    Files,
}

/// Picks the way to change the lists, or `None` if the server is in a
/// transitional state. See the module docs.
pub fn choose_method(status: ServerStatus) -> Option<Method> {
    use ServerStatus::*;
    match status {
        Running => Some(Method::Rcon),
        Sleeping | Stopped | Crashed | Failed | Missing | Creating | Unknown => Some(Method::Files),
        Starting | Stopping | Restarting | Paused => None,
    }
}

/// Where the online list of the players view came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum OnlineSource {
    /// RCON `list`: names and count.
    Rcon,
    /// Server list ping: the count only.
    Ping,
    /// The server is not up, so nobody was asked.
    NotRunning,
    /// The server is up but neither RCON nor the ping answered.
    Unavailable,
}

/// The players online, as far as they could be found out.
#[derive(Debug, PartialEq, Eq)]
pub struct Online {
    pub source: OnlineSource,
    pub names: Option<Vec<String>>,
    pub count: Option<u32>,
}

/// Combines the answers of RCON `list` and of the server list ping. `asked`
/// is false when the server is not up (nothing was asked at all). RCON wins;
/// the ping is the fallback and knows the count only.
pub fn summarize_online(asked: bool, rcon_reply: Option<&str>, ping_online: Option<u32>) -> Online {
    if !asked {
        return Online {
            source: OnlineSource::NotRunning,
            names: None,
            count: None,
        };
    }
    if let Some(text) = rcon_reply {
        let names = parse_online(text);
        return Online {
            source: OnlineSource::Rcon,
            count: u32::try_from(names.len()).ok(),
            names: Some(names),
        };
    }
    match ping_online {
        Some(count) => Online {
            source: OnlineSource::Ping,
            names: None,
            count: Some(count),
        },
        None => Online {
            source: OnlineSource::Unavailable,
            names: None,
            count: None,
        },
    }
}

/// Parses the reply to `list`: `There are 2 of a max of 20 players online: a, b`.
pub fn parse_online(text: &str) -> Vec<String> {
    let Some((_, names)) = text.split_once(':') else {
        return Vec::new();
    };
    names
        .split(',')
        .map(str::trim)
        .filter(|n| validate_name(n))
        .map(str::to_string)
        .collect()
}

/// `2024-05-01 12:30:00 +0000`, the date format of the ban file.
pub fn format_ban_date(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} +0000",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_validated_strictly() {
        for ok in [
            "Notch",
            "abc",
            "a_b_c_d_e_f_g_h_",
            "Steve_123",
            "ABCDEFGHIJKLMNOP",
        ] {
            assert!(validate_name(ok), "{ok}");
        }
        for bad in [
            "",
            "ab",
            "abcdefghijklmnopq",
            "a b c",
            "name;op",
            "na\nme",
            "Ünï",
            "a-b-c",
            "../etc",
            "x\u{0}yz",
            " abc",
            "abc ",
        ] {
            assert!(!validate_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn offline_uuids_match_minecraft() {
        // Known values of `UUID.nameUUIDFromBytes("OfflinePlayer:<name>")`.
        assert_eq!(
            offline_uuid("Notch").to_string(),
            "b50ad385-829d-3141-a216-7e7d7539ba7f"
        );
        assert_eq!(offline_uuid("Notch"), offline_uuid("Notch"));
        assert_ne!(offline_uuid("Notch"), offline_uuid("notch"));
    }

    #[test]
    fn reasons_reject_control_characters() {
        assert_eq!(validate_reason("  griefing "), Some("griefing"));
        assert_eq!(validate_reason("a\nb"), None);
        assert_eq!(validate_reason(&"x".repeat(101)), None);
        assert_eq!(validate_reason(""), Some(""));
    }

    #[test]
    fn rcon_commands() {
        assert_eq!(
            PlayerList::Whitelist.rcon_add("Bob", None),
            "whitelist add Bob"
        );
        assert_eq!(PlayerList::Ops.rcon_remove("Bob"), "deop Bob");
        assert_eq!(PlayerList::Bans.rcon_add("Bob", Some("x y")), "ban Bob x y");
        assert_eq!(PlayerList::Bans.rcon_add("Bob", Some("")), "ban Bob");
        assert_eq!(PlayerList::Bans.rcon_remove("Bob"), "pardon Bob");
    }

    #[test]
    fn method_depends_on_status() {
        assert_eq!(choose_method(ServerStatus::Running), Some(Method::Rcon));
        for s in [
            ServerStatus::Stopped,
            ServerStatus::Crashed,
            ServerStatus::Sleeping,
        ] {
            assert_eq!(choose_method(s), Some(Method::Files));
        }
        for s in [
            ServerStatus::Starting,
            ServerStatus::Stopping,
            ServerStatus::Paused,
        ] {
            assert_eq!(choose_method(s), None);
        }
    }

    #[test]
    fn parses_list_reply() {
        assert_eq!(
            parse_online("There are 2 of a max of 20 players online: Alice, Bob_1"),
            vec!["Alice", "Bob_1"]
        );
        assert!(parse_online("There are 0 of a max of 20 players online: ").is_empty());
    }

    #[test]
    fn online_list_falls_back_from_rcon_to_ping() {
        let reply = "There are 2 of a max of 20 players online: Alice, Bob_1";
        let rcon = summarize_online(true, Some(reply), Some(5));
        assert_eq!(rcon.source, OnlineSource::Rcon);
        assert_eq!(rcon.names, Some(vec!["Alice".into(), "Bob_1".into()]));
        assert_eq!(rcon.count, Some(2));

        let ping = summarize_online(true, None, Some(3));
        assert_eq!(
            (ping.source, ping.names, ping.count),
            (OnlineSource::Ping, None, Some(3))
        );

        // Up, but nobody answers: a failure, not "not running".
        let none = summarize_online(true, None, None);
        assert_eq!(none.source, OnlineSource::Unavailable);

        let down = summarize_online(false, Some(reply), Some(1));
        assert_eq!(down.source, OnlineSource::NotRunning);
        assert_eq!(down.names, None);
    }

    #[test]
    fn formats_ban_dates() {
        assert_eq!(format_ban_date(0), "1970-01-01 00:00:00 +0000");
        assert_eq!(format_ban_date(1_714_566_600), "2024-05-01 12:30:00 +0000");
        assert_eq!(format_ban_date(951_782_400), "2000-02-29 00:00:00 +0000");
    }
}
