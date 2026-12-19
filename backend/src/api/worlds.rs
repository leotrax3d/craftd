//! World operations use directory-relative no-follow file access. Imports
//! activate a new directory only after successful extraction.
use super::{
    files::file_error,
    players::{context, rcon_exec},
    servers::find,
    ApiJson, ApiPath, ApiQuery,
};
use crate::{
    auth::{
        self,
        extract::{AdminUser, CurrentUser},
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
    },
    docker::{self, ServerStatus},
    error::ApiError,
    files::{fs, unzip, RelPath, Root},
    properties,
    state::SharedState,
};
use axum::{extract::State, response::IntoResponse, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{Read, Seek},
    path::Path,
};
use uuid::Uuid;

fn bad() -> ApiError {
    ApiError::bad_request("world_invalid", "invalid or incomplete Minecraft world")
}
fn path(v: &str) -> Result<RelPath, ApiError> {
    RelPath::parse(v).map_err(file_error)
}
pub(super) fn world(dir: &Path) -> Result<(String, String), ApiError> {
    let doc = properties::read(dir).map_err(|_| bad())?;
    let get = |key: &str, default: &str| {
        doc.as_ref()
            .and_then(|d| d.get(key))
            .unwrap_or(default)
            .to_owned()
    };
    let name = get("level-name", "world");
    properties::fields::validate_value(
        properties::fields::find("level-name").ok_or_else(bad)?,
        &name,
    )
    .map_err(|_| bad())?;
    Ok((name, get("level-seed", "")))
}
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(anyhow::Error::from)?
}
pub(super) async fn stopped(s: &SharedState, id: Uuid) -> Result<(), ApiError> {
    let rec = find(s, id).await?;
    let m = docker::guard(&*s.docker, rec.container_id.as_deref().ok_or_else(bad)?, id).await?;
    if m.status() != ServerStatus::Stopped || s.backups.job(id).is_some() {
        return Err(ApiError::bad_request(
            "stop_for_resources",
            "stop server and wait for backups",
        ));
    }
    Ok(())
}
pub async fn overview(
    State(s): State<SharedState>,
    AdminUser(_): AdminUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let rec = find(&s, id).await?;
    let dir = s.paths.server_dir(id);
    let (name, mut seed) = blocking(move || world(&dir)).await?;
    let (status, managed) = crate::live::resolve_status(&s, id, &rec).await;
    let mut live = false;
    if let (ServerStatus::Running, Some(m)) = (status, managed) {
        if let Ok(text) = rcon_exec(&s, id, &m, "seed").await {
            if let Some(value) = text
                .split_once('[')
                .and_then(|(_, v)| v.split_once(']'))
                .and_then(|(v, _)| v.parse::<i64>().ok())
            {
                seed = value.to_string();
                live = true
            }
        }
    }
    Ok(Json(json!({"name":name,"seed":seed,"live":live})))
}

fn pack(dir: &Path, mut file: std::fs::File) -> Result<std::fs::File, ApiError> {
    let root = Root::open(dir).map_err(file_error)?;
    let (base, _) = world(dir)?;
    fs::open_file(&root, &path(&format!("{base}/level.dat"))?).map_err(file_error)?;
    let mut zip = zip::ZipWriter::new(&mut file);
    let limits = unzip::Limits::default();
    let mut pending = vec![String::new()];
    let mut remaining = limits.max_total_bytes;
    let mut items = 0;
    while let Some(sub) = pending.pop() {
        let (entries, partial) =
            fs::list(&root, &path(&format!("{base}{sub}"))?).map_err(file_error)?;
        items += entries.len();
        if partial || items > limits.max_entries {
            return Err(bad());
        }
        for e in entries {
            let next = format!("{sub}/{}", e.name);
            match e.kind {
                fs::FileKind::Dir => pending.push(next),
                fs::FileKind::File if e.name != "session.lock" => {
                    let (f, meta) = fs::open_file(&root, &path(&format!("{base}{next}"))?)
                        .map_err(file_error)?;
                    remaining = remaining.checked_sub(meta.len()).ok_or_else(bad)?;
                    zip.start_file(
                        &next[1..],
                        zip::write::SimpleFileOptions::default()
                            .compression_method(zip::CompressionMethod::Stored),
                    )
                    .map_err(|_| bad())?;
                    if std::io::copy(&mut f.take(meta.len()), &mut zip).map_err(|_| bad())?
                        != meta.len()
                    {
                        return Err(bad());
                    }
                }
                fs::FileKind::File => (),
                _ => return Err(bad()),
            }
        }
    }
    zip.finish().map_err(|_| bad())?;
    file.rewind().map_err(|_| bad())?;
    Ok(file)
}
pub async fn export(
    State(s): State<SharedState>,
    AdminUser(_): AdminUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let _lock = s.operation(id).await;
    stopped(&s, id).await?;
    let dir = s.paths.server_dir(id);
    let temp = s.paths.data_dir.join(auth::random_hex(16)?);
    let file = blocking(move || {
        let file = std::fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&temp)
            .map_err(anyhow::Error::from)?;
        std::fs::remove_file(temp).map_err(anyhow::Error::from)?;
        pack(&dir, file)
    })
    .await?;
    Ok((
        [
            ("content-type", "application/zip"),
            ("content-disposition", "attachment; filename=world.zip"),
            ("cache-control", "no-store"),
        ],
        axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(
            tokio::fs::File::from_std(file),
        )),
    ))
}
#[derive(Deserialize)]
pub struct Import {
    archive: Option<String>,
    source: Option<Uuid>,
}
pub async fn import(
    State(s): State<SharedState>,
    AdminUser(user): AdminUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<Import>,
) -> Result<Json<String>, ApiError> {
    let other = req.source.unwrap_or(id);
    if req.source == Some(id) {
        return Err(bad());
    }
    let _first = s.operation(id.min(other)).await;
    let _second = if id != other {
        Some(s.operation(id.max(other)).await)
    } else {
        None
    };
    stopped(&s, id).await?;
    if other != id {
        stopped(&s, other).await?
    }
    let dir = s.paths.server_dir(id);
    let source = s.paths.server_dir(other);
    let name = format!("world-{}", auth::random_hex(6)?);
    let rec = find(&s, id).await?;
    let entry = NewEntry::new(Action::ServerPropertiesUpdate, None)
        .actor(&user)
        .target_server(id, &rec.name)
        .details(format!("world import: {name}"));
    audit::record(&s.db, entry, db::now()).await?;
    let task = tokio::spawn(async move {
        let _locks = (_first, _second);
        blocking(move || {
            let root = Root::open(&dir).map_err(file_error)?;
            let dest = path(&name)?;
            let archive = match req.source {
                Some(_) => {
                    let tmp = format!("{}.zip", auth::random_hex(12)?);
                    let file = fs::create_new(root.fd(), &tmp).map_err(file_error)?;
                    let result = pack(&source, file);
                    if let Err(e) = result {
                        fs::remove_file(root.fd(), &tmp);
                        return Err(e);
                    }
                    path(&tmp)?
                }
                None => {
                    let file = req.archive.ok_or_else(bad)?;
                    if !file.ends_with(".zip") || file.contains('/') {
                        return Err(bad());
                    }
                    path(&file)?
                }
            };
            fs::mkdir(&root, &dest).map_err(file_error)?;
            let result = unzip::extract(&root, &archive, &dest, unzip::Limits::default());
            if req.source.is_some() {
                let _ = fs::delete(&root, &archive);
            }
            if result.is_err()
                || fs::open_file(&root, &path(&format!("{name}/level.dat"))?).is_err()
            {
                let _ = fs::delete(&root, &dest);
                return Err(result.err().map(file_error).unwrap_or_else(bad));
            }
            properties::edit(&dir, |doc| {
                doc.set("level-name", &name);
                ((), true)
            })
            .map_err(|_| bad())?;
            Ok(Json(name))
        })
        .await
    });
    task.await.map_err(anyhow::Error::from)?
}

pub async fn profile(
    State(s): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath((id, name)): ApiPath<(Uuid, String)>,
) -> Result<Json<Value>, ApiError> {
    require_server_permission(&s.db, &user, id, Permission::Players).await?;
    if !crate::players::validate_name(&name) {
        return Err(bad());
    }
    let dir = s.paths.server_dir(id);
    blocking(move || {
        let root = Root::open(&dir).map_err(file_error)?;
        let read = |p: &str| -> Option<Value> {
            let (text, _) = fs::read_text(&root, &RelPath::parse(p).ok()?).ok()?;
            serde_json::from_str(&text).ok()
        };
        let cache = read("usercache.json").unwrap_or(Value::Null);
        let uuid = cache
            .as_array()
            .and_then(|a| {
                a.iter().find(|row| {
                    row["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                })
            })
            .and_then(|r| r["uuid"].as_str())
            .and_then(|u| Uuid::parse_str(u).ok())
            .unwrap_or_else(|| crate::players::offline_uuid(&name));
        let (base, _) = world(&dir)?;
        let data = read(&format!("{base}/stats/{uuid}.json"));
        let custom = data
            .as_ref()
            .and_then(|d| d["stats"]["minecraft:custom"].as_object());
        let play = custom
            .and_then(|v| {
                v.get("minecraft:play_time")
                    .and_then(Value::as_u64)
                    .or_else(|| v.get("minecraft:play_one_minute").and_then(Value::as_u64))
            })
            .map(|t| t / 20);
        let counter =
            |key: &str| custom.map(|stats| stats.get(key).and_then(Value::as_u64).unwrap_or(0));
        Ok(Json(json!({
            "seconds": play,
            "deaths": counter("minecraft:deaths"),
            "mobKills": counter("minecraft:mob_kills"),
            "playerKills": counter("minecraft:player_kills"),
            "walkedMeters": counter("minecraft:walk_one_cm").map(|value| value / 100),
            "jumps": counter("minecraft:jump"),
        })))
    })
    .await
}
#[derive(Deserialize)]
pub struct Center {
    x: i32,
    z: i32,
}
fn pos(text: &str) -> Option<[f64; 3]> {
    let body = text.split_once('[')?.1.strip_suffix(']')?;
    let coords = body
        .split(',')
        .map(|v| {
            v.trim()
                .trim_end_matches(['d', 'D'])
                .parse::<f64>()
                .ok()
                .filter(|n| n.abs() <= 30_000_000.)
        })
        .collect::<Option<Vec<_>>>()?;
    coords.try_into().ok()
}
pub async fn map(
    State(s): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(c): ApiQuery<Center>,
) -> Result<Json<Value>, ApiError> {
    let (_, status, managed) = context(&s, &user, id).await?;
    let dir = s.paths.server_dir(id);
    let chunks = blocking(move || {
        let (base, _) = world(&dir)?;
        let root = Root::open(&dir).map_err(file_error)?;
        let mut tiles = Vec::new();
        let (rx, rz) = (
            c.x.clamp(-30000000, 30000000).div_euclid(512),
            c.z.clamp(-30000000, 30000000).div_euclid(512),
        );
        for x in rx - 1..=rx + 1 {
            for z in rz - 1..=rz + 1 {
                let Ok((mut f, _)) =
                    fs::open_file(&root, &path(&format!("{base}/region/r.{x}.{z}.mca"))?)
                else {
                    continue;
                };
                let mut buf = [0; 4096];
                if f.read_exact(&mut buf).is_err() {
                    continue;
                }
                for (i, b) in buf.as_chunks::<4>().0.iter().enumerate() {
                    if b[3] != 0 {
                        tiles.push([
                            x * 512 + (i as i32 % 32) * 16,
                            z * 512 + (i as i32 / 32) * 16,
                        ]);
                    }
                }
            }
        }
        Ok(tiles)
    })
    .await?;
    let mut points = vec![];
    if let (ServerStatus::Running, Some(m)) = (status, managed) {
        let list = rcon_exec(&s, id, &m, "list").await?;
        for name in crate::players::parse_online(&list)
            .into_iter()
            .filter(|n| crate::players::validate_name(n))
            .take(32)
        {
            let cmd=format!("execute in minecraft:overworld as @a[name={name},distance=0..,limit=1] run data get entity @s Pos");
            if let Ok(raw) = rcon_exec(&s, id, &m, &cmd).await {
                if let Some(coords) = pos(&raw) {
                    points.push(json!({"name":name,"pos":coords}))
                }
            }
        }
    }
    Ok(Json(json!({"chunks":chunks,"players":points})))
}
#[test]
fn positions() {
    assert_eq!(pos("Alex: [-2.5d, 70.0d, 4d]"), Some([-2.5, 70., 4.]));
    assert!(pos("no entity").is_none());
}

#[derive(Deserialize)]
pub struct TerrainQuery {
    x: i32,
    z: i32,
    span: i32,
}

pub async fn terrain(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<TerrainQuery>,
) -> Result<impl IntoResponse, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Players).await?;
    if ![128, 256, 512, 1024].contains(&query.span) {
        return Err(bad());
    }
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let permit = SLOTS.try_acquire().map_err(|_| {
        ApiError::new(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "terrain_busy",
            "terrain renderer is busy",
        )
    })?;
    let dir = state.paths.server_dir(id);
    let data = blocking(move || {
        let _permit = permit;
        let (world, _) = world(&dir)?;
        let root = Root::open(&dir).map_err(file_error)?;
        crate::minecraft::terrain::render(
            &root,
            &world,
            query.x.clamp(-30_000_000, 30_000_000),
            query.z.clamp(-30_000_000, 30_000_000),
            query.span,
        )
        .map_err(|e| ApiError::Internal(e.into()))
    })
    .await?;
    Ok((
        [
            ("content-type", "image/png"),
            ("cache-control", "private, max-age=60"),
        ],
        data,
    ))
}
