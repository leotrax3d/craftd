//! What the onboarding wizard can set when a server is created: the MOTD,
//! icon, world, gameplay and access settings.
//!
//! Everything is checked in [`Initial::prepare`] *before* the server record
//! exists (allowlists and ranges, Mojang lookups). Only the files are
//! written afterwards by [`Initial::write`]: `server.properties` through
//! [`crate::properties`] (managed keys are never touched), `ops.json` and
//! `whitelist.json` through [`crate::players::files`] and the icon through
//! [`crate::icon`]. The server has never run at that point, so nothing is
//! overwritten; the first start reads the files as they are.

use std::path::Path;

use axum::http::StatusCode;
use futures_util::future::join_all;
use serde::Deserialize;
use ts_rs::TS;
use uuid::Uuid;

use super::players::profile_error;
use crate::{
    error::ApiError,
    icon::{self, IconError},
    players::{
        files::{self, NewEntry},
        offline_uuid, validate_name, PlayerList,
    },
    properties::{
        self,
        fields::{self, MANAGED},
    },
    state::SharedState,
};

/// Players per list. Keeps the Mojang lookups at creation short.
pub const MAX_PLAYERS_PER_LIST: usize = 20;

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum WorldType {
    Normal,
    Flat,
    LargeBiomes,
    Amplified,
}

impl WorldType {
    fn level_type(self) -> &'static str {
        match self {
            Self::Normal => "minecraft:normal",
            Self::Flat => "minecraft:flat",
            Self::LargeBiomes => "minecraft:large_biomes",
            Self::Amplified => "minecraft:amplified",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Gamemode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

impl Gamemode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Survival => "survival",
            Self::Creative => "creative",
            Self::Adventure => "adventure",
            Self::Spectator => "spectator",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Difficulty {
    Peaceful,
    Easy,
    Normal,
    Hard,
}

impl Difficulty {
    fn as_str(self) -> &'static str {
        match self {
            Self::Peaceful => "peaceful",
            Self::Easy => "easy",
            Self::Normal => "normal",
            Self::Hard => "hard",
        }
    }
}

#[derive(Debug, Default, Deserialize, TS)]
#[ts(export)]
pub struct WorldSettings {
    /// Folder name of the world, e.g. `world`.
    #[serde(default)]
    #[ts(optional)]
    pub level_name: Option<String>,
    /// Empty or missing: random.
    #[serde(default)]
    #[ts(optional)]
    pub seed: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub world_type: Option<WorldType>,
    #[serde(default)]
    #[ts(optional)]
    pub generate_structures: Option<bool>,
}

#[derive(Debug, Default, Deserialize, TS)]
#[ts(export)]
pub struct GameplaySettings {
    #[serde(default)]
    #[ts(optional)]
    pub gamemode: Option<Gamemode>,
    #[serde(default)]
    #[ts(optional)]
    pub difficulty: Option<Difficulty>,
    #[serde(default)]
    #[ts(optional)]
    pub hardcore: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub pvp: Option<bool>,
    /// 0 to 100000.
    #[serde(default)]
    #[ts(optional)]
    pub max_players: Option<u32>,
    /// 3 to 32 chunks.
    #[serde(default)]
    #[ts(optional)]
    pub view_distance: Option<u32>,
    /// 3 to 32 chunks.
    #[serde(default)]
    #[ts(optional)]
    pub simulation_distance: Option<u32>,
    #[serde(default)]
    #[ts(optional)]
    pub allow_flight: Option<bool>,
    /// Radius in blocks.
    #[serde(default)]
    #[ts(optional)]
    pub spawn_protection: Option<u32>,
    #[serde(default)]
    #[ts(optional)]
    pub command_blocks: Option<bool>,
}

#[derive(Debug, Default, Deserialize, TS)]
#[ts(export)]
pub struct AccessSettings {
    /// Verify players with Mojang. Default `true`.
    #[serde(default)]
    #[ts(optional)]
    pub online_mode: Option<bool>,
    /// Only whitelisted players may join. Ops are whitelisted as well.
    #[serde(default)]
    #[ts(optional)]
    pub whitelist: Option<bool>,
    /// Player names that become operators.
    #[serde(default)]
    pub ops: Vec<String>,
    /// Player names on the whitelist.
    #[serde(default)]
    pub whitelist_players: Vec<String>,
}

/// The optional part of the create request.
#[derive(Debug, Default)]
pub struct Initial {
    pub description: Option<String>,
    pub icon: Option<String>,
    pub world: Option<WorldSettings>,
    pub gameplay: Option<GameplaySettings>,
    pub access: Option<AccessSettings>,
}

/// A checked player entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub uuid: Uuid,
    pub name: String,
}

/// Everything that is written to the server directory, already validated.
#[derive(Debug, Default, Clone)]
pub struct Prepared {
    /// `server.properties` entries in the order they are written.
    pub properties: Vec<(&'static str, String)>,
    /// A normalized 64x64 PNG.
    pub icon: Option<Vec<u8>>,
    pub ops: Vec<Player>,
    pub whitelist: Vec<Player>,
}

impl Prepared {
    /// Short, non-secret summary for the audit log.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.properties.is_empty() {
            let keys: Vec<&str> = self.properties.iter().map(|(k, _)| *k).collect();
            parts.push(format!("properties: {}", keys.join(", ")));
        }
        if self.icon.is_some() {
            parts.push("icon".to_string());
        }
        if !self.ops.is_empty() {
            parts.push(format!("ops: {}", names(&self.ops)));
        }
        if !self.whitelist.is_empty() {
            parts.push(format!("whitelist: {}", names(&self.whitelist)));
        }
        parts.join("; ")
    }
}

fn names(players: &[Player]) -> String {
    players
        .iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn invalid(key: &str, reason: &str) -> ApiError {
    ApiError::bad_request("invalid_property", format!("`{key}`: {reason}"))
}

/// `&a` style color codes become `§a`; Minecraft only knows the latter.
pub fn convert_color_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('&', Some(n)) if n.is_ascii_hexdigit() || "klmnorKLMNOR".contains(*n) => {
                out.push('§');
            }
            _ => out.push(c),
        }
    }
    out
}

/// Collects one property, checked against the rules of the editor.
fn set(
    out: &mut Vec<(&'static str, String)>,
    key: &'static str,
    value: String,
) -> Result<(), ApiError> {
    debug_assert!(!MANAGED.contains(&key), "{key} is managed by craftd");
    if fields::is_managed(key) {
        return Err(ApiError::bad_request(
            "managed_property",
            format!("`{key}` is managed by craftd and cannot be changed here"),
        ));
    }
    // `level-type` has no form in the editor; its value comes from an enum.
    if let Some(spec) = fields::find(key) {
        fields::validate_value(spec, &value).map_err(|reason| invalid(key, reason))?;
    }
    out.push((key, value));
    Ok(())
}

fn flag(b: bool) -> String {
    b.to_string()
}

/// The `server.properties` entries for the settings; unset ones are left
/// out so Minecraft's defaults apply.
pub fn properties(
    description: Option<&str>,
    world: Option<&WorldSettings>,
    gameplay: Option<&GameplaySettings>,
    access: Option<&AccessSettings>,
) -> Result<Vec<(&'static str, String)>, ApiError> {
    let mut out = Vec::new();
    if let Some(text) = description.map(str::trim).filter(|t| !t.is_empty()) {
        set(&mut out, "motd", convert_color_codes(text))?;
    }
    if let Some(w) = world {
        if let Some(name) = w.level_name.as_deref().map(str::trim) {
            set(&mut out, "level-name", name.to_string())?;
        }
        if let Some(seed) = w.seed.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            set(&mut out, "level-seed", seed.to_string())?;
        }
        if let Some(t) = w.world_type {
            set(&mut out, "level-type", t.level_type().to_string())?;
        }
        if let Some(b) = w.generate_structures {
            set(&mut out, "generate-structures", flag(b))?;
        }
    }
    if let Some(g) = gameplay {
        if let Some(v) = g.gamemode {
            set(&mut out, "gamemode", v.as_str().to_string())?;
        }
        if let Some(v) = g.difficulty {
            set(&mut out, "difficulty", v.as_str().to_string())?;
        }
        if let Some(v) = g.hardcore {
            set(&mut out, "hardcore", flag(v))?;
        }
        if let Some(v) = g.pvp {
            set(&mut out, "pvp", flag(v))?;
        }
        if let Some(v) = g.max_players {
            set(&mut out, "max-players", v.to_string())?;
        }
        if let Some(v) = g.view_distance {
            set(&mut out, "view-distance", v.to_string())?;
        }
        if let Some(v) = g.simulation_distance {
            set(&mut out, "simulation-distance", v.to_string())?;
        }
        if let Some(v) = g.allow_flight {
            set(&mut out, "allow-flight", flag(v))?;
        }
        if let Some(v) = g.spawn_protection {
            set(&mut out, "spawn-protection", v.to_string())?;
        }
        if let Some(v) = g.command_blocks {
            set(&mut out, "enable-command-block", flag(v))?;
        }
    }
    if let Some(a) = access {
        if let Some(v) = a.online_mode {
            set(&mut out, "online-mode", flag(v))?;
        }
        if a.whitelist == Some(true) {
            set(&mut out, "white-list", flag(true))?;
            set(&mut out, "enforce-whitelist", flag(true))?;
        }
    }
    Ok(out)
}

fn icon_error(e: IconError) -> ApiError {
    let (status, code) = match e {
        IconError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "icon_too_large"),
        IconError::Unsupported => (StatusCode::UNSUPPORTED_MEDIA_TYPE, "icon_unsupported"),
        IconError::Dimensions => (StatusCode::BAD_REQUEST, "icon_dimensions"),
        IconError::Decode => (StatusCode::BAD_REQUEST, "icon_invalid"),
    };
    ApiError::new(status, code, e.to_string())
}

/// Decodes and normalizes an icon on a blocking thread.
pub async fn normalize_icon(bytes: Vec<u8>) -> Result<Vec<u8>, ApiError> {
    tokio::task::spawn_blocking(move || icon::normalize(&bytes))
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .map_err(icon_error)
}

async fn normalize_icon_base64(data: String) -> Result<Vec<u8>, ApiError> {
    tokio::task::spawn_blocking(move || icon::normalize_base64(&data))
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .map_err(icon_error)
}

/// Unique, valid names (case-insensitive); the first spelling wins.
fn clean_names(list: &[String]) -> Result<Vec<String>, ApiError> {
    if list.len() > MAX_PLAYERS_PER_LIST {
        return Err(ApiError::bad_request(
            "too_many_players",
            format!("at most {MAX_PLAYERS_PER_LIST} players per list"),
        ));
    }
    let mut out: Vec<String> = Vec::new();
    for raw in list {
        let name = raw.trim();
        if !validate_name(name) {
            return Err(ApiError::bad_request(
                "invalid_player_name",
                "player names have 3 to 16 characters: letters, digits and underscore",
            ));
        }
        if !out.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            out.push(name.to_string());
        }
    }
    Ok(out)
}

/// Looks the names up: at Mojang for online servers, a local calculation
/// for offline ones.
async fn resolve(
    state: &SharedState,
    online: bool,
    names: Vec<String>,
) -> Result<Vec<Player>, ApiError> {
    if !online {
        return Ok(names
            .into_iter()
            .map(|name| Player {
                uuid: offline_uuid(&name),
                name,
            })
            .collect());
    }
    let lookups = names.iter().map(|n| state.profiles.resolve(n));
    let mut out = Vec::with_capacity(names.len());
    for (name, found) in names.iter().zip(join_all(lookups).await) {
        let profile = found.map_err(profile_error)?.ok_or_else(|| {
            ApiError::not_found(
                "player_not_found",
                format!("no such Minecraft account: {name}"),
            )
        })?;
        out.push(Player {
            uuid: profile.uuid,
            name: profile.name,
        });
    }
    Ok(out)
}

impl Initial {
    pub async fn prepare(self, state: &SharedState) -> Result<Prepared, ApiError> {
        let properties = properties(
            self.description.as_deref(),
            self.world.as_ref(),
            self.gameplay.as_ref(),
            self.access.as_ref(),
        )?;
        let icon = match self.icon.filter(|i| !i.trim().is_empty()) {
            Some(data) => Some(normalize_icon_base64(data).await?),
            None => None,
        };
        let access = self.access.unwrap_or_default();
        let online = access.online_mode.unwrap_or(true);
        let op_names = clean_names(&access.ops)?;
        let mut whitelist_names = clean_names(&access.whitelist_players)?;
        if access.whitelist == Some(true) {
            // Operators must be able to join.
            for n in &op_names {
                if !whitelist_names.iter().any(|w| w.eq_ignore_ascii_case(n)) {
                    whitelist_names.push(n.clone());
                }
            }
        }
        let ops = resolve(state, online, op_names).await?;
        let whitelist = resolve(state, online, whitelist_names).await?;
        Ok(Prepared {
            properties,
            icon,
            ops,
            whitelist,
        })
    }
}

impl Prepared {
    /// Writes the files into the (new) server directory. Blocking.
    pub fn write(&self, dir: &Path, now: i64) -> anyhow::Result<()> {
        if let Some(png) = &self.icon {
            icon::write(dir, png)?;
        }
        if !self.properties.is_empty() {
            properties::edit(dir, |doc| {
                for (key, value) in &self.properties {
                    doc.set(key, value);
                }
                ((), true)
            })?;
        }
        for (list, players) in [
            (PlayerList::Ops, &self.ops),
            (PlayerList::Whitelist, &self.whitelist),
        ] {
            for p in players {
                files::add(
                    dir,
                    list,
                    &NewEntry {
                        uuid: p.uuid,
                        name: &p.name,
                        reason: None,
                        now,
                    },
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
