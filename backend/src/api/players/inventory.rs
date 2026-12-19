//! Online inventory only. Never write a player's live .dat file.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Serialize, Debug)]
pub struct Stack {
    pub(super) slot: u8,
    pub(super) item: String,
    pub(super) count: u8,
    pub(super) revision: String,
    pub(super) custom: bool,
}

#[derive(Deserialize)]
pub struct Edit {
    pub(super) slot: u8,
    pub(super) expected: Option<String>,
    pub(super) item: Option<String>,
    pub(super) count: u8,
}

// Split only top-level commas. Component strings can contain quotes, commas,
// brackets and even text that looks like another stack.
fn parts(value: &str) -> Option<Vec<&str>> {
    let mut stack = Vec::new();
    let mut quote = None;
    let mut escape = false;
    let mut start = 0;
    let mut fields = Vec::new();
    for (i, c) in value.char_indices() {
        if let Some(q) = quote {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            '}' | ']' => {
                if stack.pop() != Some(c) {
                    return None;
                }
            }
            ',' if stack.is_empty() => {
                fields.push(value[start..i].trim());
                start = i + 1;
            }
            _ => (),
        }
    }
    if !stack.is_empty() || quote.is_some() {
        return None;
    }
    if !value.trim().is_empty() {
        fields.push(value[start..].trim());
    }
    Some(fields)
}

pub(super) fn valid_item(id: &str) -> bool {
    let Some((ns, path)) = id.split_once(':') else {
        return false;
    };
    let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b);
    id.len() <= 160
        && !ns.is_empty()
        && !path.is_empty()
        && ns.bytes().all(allowed)
        && path.bytes().all(|b| allowed(b) || b == b'/')
}

pub(super) fn revision(bytes: &[u8]) -> String {
    base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        Sha256::digest(bytes),
    )
}

pub(super) fn valid_edit(edit: &Edit) -> bool {
    match edit.item.as_deref() {
        Some(item) => valid_item(item) && item != "minecraft:air" && (1..=64).contains(&edit.count),
        None => edit.count == 0,
    }
}

fn parse(output: &str) -> Option<Vec<Stack>> {
    let (_, list) = output.split_once('[')?;
    let mut result = Vec::new();
    for entry in parts(list.strip_suffix(']')?)? {
        let mut slot = None;
        let mut item = None;
        let mut count = 1;
        let mut custom = false;
        for field in parts(entry.strip_prefix('{')?.strip_suffix('}')?)? {
            let (key, value) = field.split_once(':')?;
            let value = value.trim();
            match key.trim().trim_matches(['"', '\'']) {
                "Slot" | "slot" => {
                    slot = Some(value.trim_end_matches(['b', 'B']).parse::<i16>().ok()?)
                }
                "id" => item = Some(value.trim_matches(['"', '\''])),
                "Count" | "count" => count = value.trim_end_matches(['b', 'B']).parse().ok()?,
                _ => custom = true,
            }
        }
        let slot = slot?;
        if !(0..36).contains(&slot) {
            continue;
        }
        let slot = slot as u8;
        let item = item?;
        if !valid_item(item) || result.iter().any(|s: &Stack| s.slot == slot) {
            return None;
        }
        result.push(Stack {
            slot,
            item: item.into(),
            count,
            revision: revision(entry.as_bytes()),
            custom,
        });
    }
    Some(result)
}

pub(super) fn conflict() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "inventory_changed",
        "inventory changed or command rejected",
    )
}
async fn load(
    state: &SharedState,
    id: Uuid,
    managed: &Managed,
    name: &str,
) -> Result<Vec<Stack>, ApiError> {
    let out = rcon_exec(
        state,
        id,
        managed,
        &format!("data get entity {name} Inventory"),
    )
    .await?;
    parse(&out).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "inventory_unavailable",
            "player offline or unsupported response",
        )
    })
}
async fn online(
    state: &SharedState,
    user: &User,
    id: Uuid,
    name: &str,
) -> Result<(ServerRecord, Managed), ApiError> {
    let (rec, status, managed) = context(state, user, id).await?;
    if !validate_name(name) {
        return Err(invalid_name());
    }
    match (status, managed) {
        (ServerStatus::Running, Some(m)) => Ok((rec, m)),
        _ => Err(ApiError::new(
            StatusCode::CONFLICT,
            "server_not_running",
            "server not running",
        )),
    }
}
pub async fn read(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath((id, name)): ApiPath<(Uuid, String)>,
) -> Result<Json<Vec<Stack>>, ApiError> {
    let (_, managed) = online(&state, &user, id, &name).await?;
    Ok(Json(load(&state, id, &managed, &name).await?))
}

pub async fn ender(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath((id, name)): ApiPath<(Uuid, String)>,
) -> Result<Json<Vec<Stack>>, ApiError> {
    let (_, managed) = online(&state, &user, id, &name).await?;
    let text = rcon_exec(
        &state,
        id,
        &managed,
        &format!("data get entity {name} EnderItems"),
    )
    .await?;
    parse(&text)
        .map(Json)
        .ok_or_else(|| ApiError::bad_request("inventory_unavailable", "cannot read EnderItems"))
}

fn command(name: &str, req: &Edit) -> Result<String, ApiError> {
    let invalid = || ApiError::bad_request("invalid_stack", "invalid slot, item or count");
    let slot = match req.slot {
        0..=8 => format!("hotbar.{}", req.slot),
        9..=35 => format!("inventory.{}", req.slot - 9),
        _ => return Err(invalid()),
    };
    let replacement = match &req.item {
        Some(item)
            if valid_item(item) && item != "minecraft:air" && (1..=64).contains(&req.count) =>
        {
            format!("{item} {}", req.count)
        }
        None if req.count == 0 => "minecraft:air".into(),
        _ => return Err(invalid()),
    };
    Ok(format!(
        "item replace entity {name} {slot} with {replacement}"
    ))
}
pub async fn write(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath((id, name)): ApiPath<(Uuid, String)>,
    ApiJson(req): ApiJson<Edit>,
) -> Result<Json<Vec<Stack>>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Console).await?;
    let _operation = state.operation(id).await;
    let (rec, managed) = online(&state, &user, id, &name).await?;
    let cmd = command(&name, &req)?;
    let before = load(&state, id, &managed, &name).await?;
    if before
        .iter()
        .find(|s| s.slot == req.slot)
        .map(|s| &s.revision)
        != req.expected.as_ref()
    {
        return Err(conflict());
    }
    audit_change(
        &state,
        Action::ServerInventory,
        &user,
        ip,
        id,
        &rec.name,
        cmd.clone(),
    )
    .await?;
    rcon_exec(&state, id, &managed, &cmd).await?;
    let after = load(&state, id, &managed, &name).await?;
    let actual = after.iter().find(|s| s.slot == req.slot);
    if actual.map(|s| s.item.as_str()) != req.item.as_deref()
        || actual.map_or(0, |s| s.count) != req.count
    {
        return Err(conflict());
    }
    Ok(Json(after))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_old_and_new_stacks() {
        let stacks=parse(r#"Alex has the following entity data: [{Slot: 0b, Count: 3b, id: "minecraft:stone"}, {components: {"x": 'a, }]'}, id:"mod:tool",Slot:35b}, {Slot:-106b,id:"minecraft:torch"}]"#).unwrap();
        assert_eq!(stacks.len(), 2);
        assert_eq!(stacks[0].count, 3);
        assert!(stacks[1].custom);
        assert_eq!(stacks[1].count, 1);
        assert!(parse("Alex: []").unwrap().is_empty());
        assert!(parse("Alex: [{Slot:1b, id:").is_none());
        assert!(parse("No entity was found").is_none());
    }
    #[test]
    fn command_limits() {
        let mut edit = Edit {
            slot: 9,
            expected: None,
            item: Some("minecraft:stone".into()),
            count: 3,
        };
        assert_eq!(
            command("Alex", &edit).unwrap(),
            "item replace entity Alex inventory.0 with minecraft:stone 3"
        );
        edit.item = Some("minecraft:stone 1\nop Alex".into());
        assert!(command("Alex", &edit).is_err());
        edit.item = None;
        edit.count = 0;
        edit.slot = 36;
        assert!(command("Alex", &edit).is_err());
    }
}
