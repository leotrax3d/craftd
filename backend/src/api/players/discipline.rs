use super::*;

#[derive(Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DisciplineAction {
    TempBan,
    Mute,
    Unmute,
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct DisciplineRequest {
    pub action: DisciplineAction,
    pub name: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub minutes: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
}

fn invalid_duration() -> ApiError {
    ApiError::bad_request(
        "discipline_duration",
        "duration must be from 1 to 525600 minutes",
    )
}

fn exists() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "discipline_already_banned",
        "the player already has an active ban",
    )
}

fn active_ban(entry: &Value, name: &str, now: i64) -> bool {
    entry
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|v| v.eq_ignore_ascii_case(name))
        && entry
            .get("expires")
            .and_then(Value::as_str)
            .and_then(|text| jiff::Timestamp::strptime("%Y-%m-%d %H:%M:%S %z", text).ok())
            .is_none_or(|time| time.as_second() > now)
}

pub async fn apply(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<DisciplineRequest>,
) -> Result<Json<ChangeResult>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Players).await?;
    if !validate_name(&req.name) {
        return Err(invalid_name());
    }
    let reason = req
        .reason
        .as_deref()
        .map(|r| validate_reason(r).ok_or_else(invalid_reason))
        .transpose()?
        .filter(|text| !text.is_empty());
    let action = match req.action {
        DisciplineAction::TempBan => "tempban",
        DisciplineAction::Mute => "mute",
        DisciplineAction::Unmute => "unmute",
    };
    let minutes = match req.action {
        DisciplineAction::Unmute => None,
        _ => Some(
            req.minutes
                .filter(|n| (1..=525_600).contains(n))
                .ok_or_else(invalid_duration)?,
        ),
    };

    let lock = state.operation(id).await;
    let (rec, status, managed) = context(&state, &user, id).await?;
    if state.backups.job(id).is_some() {
        return Err(busy());
    }
    let now = db::now();
    if matches!(req.action, DisciplineAction::TempBan)
        && read_file(&state, id, ListFile::Bans)
            .await?
            .iter()
            .any(|b| active_ban(b, &req.name, now))
    {
        return Err(exists());
    }
    if status == ServerStatus::Stopped && matches!(req.action, DisciplineAction::TempBan) {
        let dir = state.paths.server_dir(id);
        let uuid = offline_inventory::player_id(&state, &dir, &req.name).await?;
        audit_change(
            &state,
            Action::ServerDiscipline,
            &user,
            ip,
            id,
            &rec.name,
            format!(
                "{action} {} for {} minutes",
                req.name,
                minutes.unwrap_or_default()
            ),
        )
        .await?;
        let reason = reason.map(str::to_owned);
        let change = tokio::task::spawn_blocking(move || {
            let _lock = lock;
            files::add_with_expiry(
                &dir,
                PlayerList::Bans,
                &files::NewEntry {
                    uuid,
                    name: &req.name,
                    reason: reason.as_deref(),
                    now,
                },
                minutes.map(|value| now + i64::from(value) * 60),
            )
        })
        .await
        .map_err(anyhow::Error::from)?
        .map_err(files_error)?;
        if change == Change::Unchanged {
            return Err(exists());
        }
        return Ok(Json(ChangeResult {
            method: Method::Files,
            output: None,
        }));
    }
    let (ServerStatus::Running, Some(managed)) = (status, managed) else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "server_not_running",
            "the server must be running",
        ));
    };
    // EssentialsX takes a time token followed by reason text. A reason is
    // always passed for timed mutes so its toggle form is never invoked.
    let dir = state.paths.server_dir(id);
    let player = offline_inventory::player_id(&state, &dir, &req.name).await?;
    let mut command = format!("essentials:{action} {player}");
    if let Some(minutes) = minutes {
        command.push_str(&format!(" {minutes}m {}", reason.unwrap_or("craftd")));
    }
    audit_change(
        &state,
        Action::ServerDiscipline,
        &user,
        ip,
        id,
        &rec.name,
        format!("{action} {} {:?}", req.name, minutes),
    )
    .await?;
    let output = rcon_exec(&state, id, &managed, &command).await?;
    if matches!(req.action, DisciplineAction::TempBan) {
        // EssentialsX uses Bukkit's native ban list; verify the dated ban
        // there even when the plugin has no direct console output.
        let saved = read_file(&state, id, ListFile::Bans).await?;
        if !saved.iter().any(|b| {
            b.get("uuid")
                .and_then(Value::as_str)
                .and_then(|value| Uuid::parse_str(value).ok())
                == Some(player)
                && active_ban(b, &req.name, now)
                && b.get("expires")
                    .and_then(Value::as_str)
                    .is_some_and(|v| v != "forever")
        }) {
            return Err(ApiError::bad_request(
                "discipline_plugin",
                "EssentialsX did not apply a timed ban",
            ));
        }
    } else if output.is_empty() || output.to_lowercase().contains("unknown command") {
        return Err(ApiError::bad_request(
            "discipline_plugin",
            "EssentialsX mute did not respond",
        ));
    }
    Ok(Json(ChangeResult {
        method: Method::Rcon,
        output: Some(output),
    }))
}

#[test]
fn expired_bans_do_not_block_new_sanctions() {
    let entry = serde_json::json!({"name":"Alex","expires":"2024-05-01 12:30:00 +0000"});
    assert!(active_ban(&entry, "alex", 1_714_566_599));
    assert!(!active_ban(&entry, "alex", 1_714_566_600));
}
