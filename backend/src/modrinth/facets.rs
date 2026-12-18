//! Which Modrinth projects fit a server: loader categories, project types
//! and the search facet document.

use serde_json::{json, Value};

use crate::db::servers::ServerType;

/// What a server can load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loader {
    Fabric,
    Forge,
    NeoForge,
    /// Paper runs Bukkit/Spigot/Paper plugins.
    Paper,
}

impl Loader {
    /// `None` for Vanilla: it has no mod or plugin support.
    pub fn for_server(t: ServerType) -> Option<Self> {
        match t {
            ServerType::Vanilla => None,
            ServerType::Paper => Some(Self::Paper),
            ServerType::Fabric => Some(Self::Fabric),
            ServerType::Forge => Some(Self::Forge),
            ServerType::Neoforge => Some(Self::NeoForge),
        }
    }

    /// Modrinth loader names whose files run on this server.
    pub fn loaders(self) -> &'static [&'static str] {
        match self {
            Self::Fabric => &["fabric"],
            Self::Forge => &["forge"],
            Self::NeoForge => &["neoforge"],
            Self::Paper => &["paper", "spigot", "bukkit"],
        }
    }

    /// Folder in the server directory the files go to.
    pub fn folder(self) -> &'static str {
        match self {
            Self::Paper => "plugins",
            _ => "mods",
        }
    }

    fn project_types(self) -> &'static [&'static str] {
        match self {
            // Older plugins are filed as "mod" with a plugin loader.
            Self::Paper => &["mod", "plugin"],
            _ => &["mod"],
        }
    }
}

fn any_of(key: &str, values: &[&str]) -> Value {
    Value::Array(values.iter().map(|v| json!(format!("{key}:{v}"))).collect())
}

/// Facets for searching mods or plugins: inner arrays are OR, outer AND.
/// Returns the JSON text for the `facets` query parameter.
pub fn mod_facets(loader: Loader, game_version: &str) -> String {
    json!([
        any_of("project_type", loader.project_types()),
        any_of("categories", loader.loaders()),
        any_of("versions", &[game_version]),
    ])
    .to_string()
}

/// Facets for searching modpacks that a craftd server can run: Fabric,
/// Forge or NeoForge packs (itzg installs the loader), optionally for one
/// Minecraft version. Client-only packs are left out.
pub fn modpack_facets(game_version: Option<&str>) -> String {
    let mut facets = vec![
        any_of("project_type", &["modpack"]),
        any_of("categories", &["fabric", "forge", "neoforge"]),
        json!(["server_side!=unsupported"]),
    ];
    if let Some(v) = game_version {
        facets.push(any_of("versions", &[v]));
    }
    Value::Array(facets).to_string()
}
