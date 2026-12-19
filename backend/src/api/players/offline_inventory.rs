use std::{
    io::{Read, Write},
    path::Path,
};

use fastnbt::Value as Nbt;
use flate2::{write::GzEncoder, Compression};

use super::{
    super::{files::file_error, worlds, ApiQuery},
    inventory::{self, Edit, Stack},
    *,
};
use crate::{
    files::{fs, RelPath, Root},
    minecraft::nbt::{self, Compound},
};

const MAX_COMPRESSED: u64 = 8 * 1024 * 1024;
const COMPONENT_DATA_VERSION: i32 = 3837;

#[derive(Deserialize)]
pub struct InventoryQuery {
    #[serde(default)]
    ender: bool,
}

impl InventoryQuery {
    fn key(&self) -> &'static str {
        if self.ender {
            "EnderItems"
        } else {
            "Inventory"
        }
    }

    fn valid_slot(&self, slot: u8) -> bool {
        if self.ender {
            slot < 27
        } else {
            slot < 36 || (100..=103).contains(&slot) || slot == 150
        }
    }
}

fn unavailable() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "offline_inventory_unavailable",
        "player data is missing or unsupported",
    )
}

fn rel(path: &str) -> Result<RelPath, ApiError> {
    RelPath::parse(path).map_err(file_error)
}

fn cached_id(root: &Root, name: &str) -> Option<Uuid> {
    let (text, _) = fs::read_text(root, &RelPath::parse("usercache.json").ok()?).ok()?;
    let players = serde_json::from_str::<Vec<Value>>(&text).ok()?;
    players.iter().find_map(|value| {
        let found = value.get("name")?.as_str()?;
        if !found.eq_ignore_ascii_case(name) {
            return None;
        }
        Uuid::parse_str(value.get("uuid")?.as_str()?).ok()
    })
}

pub(super) async fn player_id(
    state: &SharedState,
    dir: &Path,
    name: &str,
) -> Result<Uuid, ApiError> {
    let root = Root::open(dir).map_err(file_error)?;
    if let Some(id) = cached_id(&root, name) {
        return Ok(id);
    }
    let properties = crate::properties::read(dir).map_err(|_| unavailable())?;
    if properties.as_ref().and_then(|doc| doc.get("online-mode")) == Some("false") {
        return Ok(crate::players::offline_uuid(name));
    }
    state
        .profiles
        .resolve(name)
        .await
        .map_err(profile_error)?
        .map(|p| p.uuid)
        .ok_or_else(unavailable)
}

fn stacks(list: &[Nbt], query: &InventoryQuery, bytes: &[u8]) -> Result<Vec<Stack>, ApiError> {
    let revision = inventory::revision(bytes);
    let mut result = Vec::new();
    for tag in list {
        let entry = nbt::compound(tag).ok_or_else(unavailable)?;
        let slot = match entry.get("Slot") {
            Some(Nbt::Byte(value)) => *value as u8,
            _ => return Err(unavailable()),
        };
        if !query.valid_slot(slot) {
            continue;
        }
        let Some(Nbt::String(item)) = entry.get("id") else {
            return Err(unavailable());
        };
        let count = entry
            .get("count")
            .or_else(|| entry.get("Count"))
            .and_then(nbt::integer)
            .and_then(|v| u8::try_from(v).ok())
            .filter(|v| *v > 0)
            .ok_or_else(unavailable)?;
        if !inventory::valid_item(item) || result.iter().any(|stack: &Stack| stack.slot == slot) {
            return Err(unavailable());
        }
        let custom = entry
            .keys()
            .any(|key| !matches!(key.as_str(), "Slot" | "id" | "Count" | "count"));
        result.push(Stack {
            slot,
            item: item.clone(),
            count,
            revision: revision.clone(),
            custom,
        });
    }
    Ok(result)
}

fn list(document: &Compound, key: &str) -> Result<Vec<Nbt>, ApiError> {
    match document.get(key) {
        None => Ok(Vec::new()),
        Some(Nbt::List(items)) => Ok(items.clone()),
        _ => Err(unavailable()),
    }
}

fn read_write(
    dir: &Path,
    player: Uuid,
    query: InventoryQuery,
    edit: Option<Edit>,
) -> Result<Vec<Stack>, ApiError> {
    let (world, _) = worlds::world(dir)?;
    let root = Root::open(dir).map_err(file_error)?;
    let path = rel(&format!("{world}/playerdata/{player}.dat"))?;
    let (file, metadata) = fs::open_file(&root, &path).map_err(file_error)?;
    if metadata.len() > MAX_COMPRESSED {
        return Err(unavailable());
    }
    let (bytes, mut document) =
        nbt::decode(file.take(MAX_COMPRESSED), nbt::Compression::Gzip).ok_or_else(unavailable)?;
    let key = query.key();
    let mut items = list(&document, key)?;
    let before = stacks(&items, &query, &bytes)?;
    let Some(edit) = edit else {
        return Ok(before);
    };
    if before
        .iter()
        .find(|item| item.slot == edit.slot)
        .map(|item| &item.revision)
        != edit.expected.as_ref()
    {
        return Err(inventory::conflict());
    }
    let modern = document
        .get("DataVersion")
        .and_then(nbt::integer)
        .is_some_and(|version| version >= COMPONENT_DATA_VERSION)
        || items
            .iter()
            .any(|entry| nbt::compound(entry).is_some_and(|entry| entry.contains_key("count")));
    let position = items.iter().position(|entry| {
        nbt::compound(entry).and_then(|entry| entry.get("Slot"))
            == Some(&Nbt::Byte(edit.slot as i8))
    });
    if let Some(item) = edit.item {
        let mut stack = position
            .and_then(|i| nbt::compound(&items[i]))
            .filter(|old| old.get("id") == Some(&Nbt::String(item.clone())))
            .cloned()
            .unwrap_or_default();
        stack.insert("Slot".into(), Nbt::Byte(edit.slot as i8));
        stack.insert("id".into(), Nbt::String(item));
        let (key, value, old) = if modern {
            ("count", Nbt::Int(i32::from(edit.count)), "Count")
        } else {
            ("Count", Nbt::Byte(edit.count as i8), "count")
        };
        stack.remove(old);
        stack.insert(key.into(), value);
        if let Some(i) = position {
            items[i] = Nbt::Compound(stack);
        } else {
            items.push(Nbt::Compound(stack));
        }
    } else if let Some(i) = position {
        items.remove(i);
    }
    document.insert(key.into(), Nbt::List(items.clone()));
    let output = fastnbt::to_bytes(&document).map_err(|_| unavailable())?;
    let result = stacks(&items, &query, &output)?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&output).map_err(anyhow::Error::from)?;
    let output = encoder.finish().map_err(anyhow::Error::from)?;
    fs::write_text(&root, &path, &output).map_err(file_error)?;
    Ok(result)
}

pub async fn read(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath((id, name)): ApiPath<(Uuid, String)>,
    ApiQuery(query): ApiQuery<InventoryQuery>,
) -> Result<Json<Vec<Stack>>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Players).await?;
    if !validate_name(&name) {
        return Err(invalid_name());
    }
    let _operation = state.operation(id).await;
    worlds::stopped(&state, id).await?;
    let dir = state.paths.server_dir(id);
    let player = player_id(&state, &dir, &name).await?;
    Ok(Json(
        tokio::task::spawn_blocking(move || read_write(&dir, player, query, None))
            .await
            .map_err(anyhow::Error::from)??,
    ))
}

pub async fn write(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, name)): ApiPath<(Uuid, String)>,
    ApiQuery(query): ApiQuery<InventoryQuery>,
    ApiJson(edit): ApiJson<Edit>,
) -> Result<Json<Vec<Stack>>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Console).await?;
    require_server_permission(&state.db, &user, id, Permission::Players).await?;
    if !validate_name(&name) {
        return Err(invalid_name());
    }
    if !query.valid_slot(edit.slot) || !inventory::valid_edit(&edit) {
        return Err(ApiError::bad_request(
            "invalid_stack",
            "invalid slot, item or count",
        ));
    }
    let lock = state.operation(id).await;
    worlds::stopped(&state, id).await?;
    let rec = find(&state, id).await?;
    let dir = state.paths.server_dir(id);
    let player = player_id(&state, &dir, &name).await?;
    audit_change(
        &state,
        Action::ServerInventory,
        &user,
        ip,
        id,
        &rec.name,
        format!("offline {} {player} slot {}", query.key(), edit.slot),
    )
    .await?;
    Ok(Json(
        tokio::task::spawn_blocking(move || {
            let _lock = lock;
            read_write(&dir, player, query, Some(edit))
        })
        .await
        .map_err(anyhow::Error::from)??,
    ))
}
