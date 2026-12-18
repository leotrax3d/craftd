//! Known `server.properties` fields and the rules for every key.
//!
//! The table drives both validation and the typed form in the UI (the
//! frontend gets kind, range and default from here, so the rules exist
//! once). Labels and descriptions are translated in the frontend.

/// Keys craftd (or the itzg image on craftd's behalf) controls. They are
/// never returned by the API and never accepted from it: the RCON password
/// is a secret and the ports must match the container's port mapping.
pub const MANAGED: &[&str] = [
    "server-port",
    "rcon.port",
    "rcon.password",
    "enable-rcon",
    "query.port",
]
.as_slice();

pub fn is_managed(key: &str) -> bool {
    MANAGED.contains(&key)
}

pub const MAX_KEY_LEN: usize = 64;
pub const MAX_VALUE_LEN: usize = 1024;
pub const MAX_EXTRA: usize = 200;

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Bool,
    Int(i64, i64),
    Enum(&'static [&'static str]),
    Text {
        max_len: usize,
        multiline: bool,
    },
    /// Name of the world directory: a plain directory name.
    LevelName,
}

#[derive(Debug, Clone, Copy)]
pub struct Spec {
    pub key: &'static str,
    pub kind: Kind,
    pub default: &'static str,
}

const fn spec(key: &'static str, kind: Kind, default: &'static str) -> Spec {
    Spec { key, kind, default }
}

const INT_MAX: i64 = 2_147_483_647;
const WORLD_MAX: i64 = 29_999_984;

pub const SPECS: &[Spec] = &[
    spec(
        "motd",
        Kind::Text {
            max_len: 200,
            multiline: true,
        },
        "A Minecraft Server",
    ),
    spec(
        "difficulty",
        Kind::Enum(&["peaceful", "easy", "normal", "hard"]),
        "easy",
    ),
    spec(
        "gamemode",
        Kind::Enum(&["survival", "creative", "adventure", "spectator"]),
        "survival",
    ),
    spec("force-gamemode", Kind::Bool, "false"),
    spec("hardcore", Kind::Bool, "false"),
    spec("max-players", Kind::Int(0, 100_000), "20"),
    spec("pvp", Kind::Bool, "true"),
    spec("online-mode", Kind::Bool, "true"),
    spec("white-list", Kind::Bool, "false"),
    spec("enforce-whitelist", Kind::Bool, "false"),
    spec("view-distance", Kind::Int(3, 32), "10"),
    spec("simulation-distance", Kind::Int(3, 32), "10"),
    spec("spawn-protection", Kind::Int(0, WORLD_MAX), "16"),
    spec("allow-flight", Kind::Bool, "false"),
    spec("allow-nether", Kind::Bool, "true"),
    spec("enable-command-block", Kind::Bool, "false"),
    spec("spawn-monsters", Kind::Bool, "true"),
    spec("spawn-animals", Kind::Bool, "true"),
    spec("spawn-npcs", Kind::Bool, "true"),
    spec("generate-structures", Kind::Bool, "true"),
    spec("level-name", Kind::LevelName, "world"),
    spec(
        "level-seed",
        Kind::Text {
            max_len: 128,
            multiline: false,
        },
        "",
    ),
    spec("max-world-size", Kind::Int(1, WORLD_MAX), "29999984"),
    spec("player-idle-timeout", Kind::Int(0, INT_MAX), "0"),
];

pub fn find(key: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.key == key)
}

fn has_control(s: &str, allow_newline: bool) -> bool {
    s.chars()
        .any(|c| c.is_control() && !(allow_newline && c == '\n'))
}

/// Checks the value of a known field; the error says what is wrong.
pub fn validate_value(spec: &Spec, value: &str) -> Result<(), &'static str> {
    match spec.kind {
        Kind::Bool => (value == "true" || value == "false")
            .then_some(())
            .ok_or("must be true or false"),
        Kind::Int(min, max) => match value.parse::<i64>() {
            Ok(n) if (min..=max).contains(&n) && value == n.to_string() => Ok(()),
            Ok(_) => Err("number out of range"),
            Err(_) => Err("must be a whole number"),
        },
        Kind::Enum(options) => options
            .contains(&value)
            .then_some(())
            .ok_or("not one of the allowed values"),
        Kind::Text {
            max_len, multiline, ..
        } => {
            if value.chars().count() > max_len {
                Err("too long")
            } else if has_control(value, multiline) {
                Err("contains control characters")
            } else {
                Ok(())
            }
        }
        Kind::LevelName => {
            let ok = (1..=64).contains(&value.len())
                && !value.starts_with('.')
                && !value.starts_with(' ')
                && !value.ends_with(' ')
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" _.-".contains(&b));
            ok.then_some(()).ok_or(
                "1 to 64 characters: letters, digits, space, _ . - (not starting with a dot)",
            )
        }
    }
}

/// Keys of free-form entries: letters, digits, `.`, `_` and `-`.
pub fn validate_extra_key(key: &str) -> bool {
    (1..=MAX_KEY_LEN).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Values of free-form entries: one line, no control characters.
pub fn validate_extra_value(value: &str) -> bool {
    value.chars().count() <= MAX_VALUE_LEN && !has_control(value, false)
}
