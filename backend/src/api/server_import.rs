use std::{
    io::Error,
    path::{Path, PathBuf},
};

use axum::{body::Body, extract::State, http::StatusCode, Json};
use futures_util::StreamExt;
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use ts_rs::TS;

use super::{
    files::file_error,
    servers::{self, CreateServerRequest, Server},
    worlds, ApiQuery, ClientIp,
};
use crate::{
    auth::{self, extract::AdminUser},
    db::servers::ServerType,
    error::ApiError,
    files::{fs, unzip, FileError, RelPath, Root},
    properties,
    state::SharedState,
};

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct ServerImportSettings {
    name: String,
    #[serde(rename = "type")]
    server_type: ServerType,
    version: String,
    port: u16,
    memory_mb: u32,
    accept_eula: bool,
}

struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("cannot remove server import staging directory: {e}");
            }
        }
    }
}

fn invalid() -> ApiError {
    ApiError::bad_request(
        "server_import_invalid",
        "archive needs server.properties and a world with level.dat",
    )
}

fn rel(name: &str) -> Result<RelPath, ApiError> {
    RelPath::parse(name).map_err(file_error)
}

fn unpack(stage: &Path) -> Result<PathBuf, ApiError> {
    let source = Root::open(stage).map_err(file_error)?;
    let dest = rel("extracted")?;
    fs::mkdir(&source, &dest).map_err(file_error)?;
    unzip::extract(
        &source,
        &rel("upload.zip")?,
        &dest,
        unzip::Limits::default(),
    )
    .map_err(file_error)?;
    let extracted = stage.join("extracted");
    let base = if properties::read(&extracted)
        .map_err(|_| invalid())?
        .is_some()
    {
        extracted
    } else {
        let (entries, partial) = fs::list(&source, &dest).map_err(file_error)?;
        let mut content = entries
            .iter()
            .filter(|e| e.name != "__MACOSX" && e.name != ".DS_Store");
        match (content.next(), content.next(), partial) {
            (Some(folder), None, false) if folder.kind == fs::FileKind::Dir => {
                extracted.join(&folder.name)
            }
            _ => return Err(invalid()),
        }
    };
    if properties::read(&base).map_err(|_| invalid())?.is_none() {
        return Err(invalid());
    }
    let (level, _) = worlds::world(&base).map_err(|_| invalid())?;
    let root = Root::open(&base).map_err(file_error)?;
    fs::open_file(&root, &rel(&format!("{level}/level.dat"))?).map_err(|_| invalid())?;
    Ok(base)
}

fn io(e: Error) -> ApiError {
    ApiError::Internal(e.into())
}

pub async fn import(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    ApiQuery(settings): ApiQuery<ServerImportSettings>,
    body: Body,
) -> Result<(StatusCode, Json<Server>), ApiError> {
    servers::validate_name(&settings.name)?;
    let version = servers::validate_version(&settings.version)?;
    if matches!(version.as_str(), "LATEST" | "SNAPSHOT") {
        return Err(ApiError::bad_request(
            "invalid_version",
            "use the original Minecraft version",
        ));
    }
    servers::validate_port(settings.port)?;
    servers::validate_memory(settings.memory_mb)?;
    if !settings.accept_eula {
        return Err(ApiError::bad_request(
            "eula_not_accepted",
            "the Minecraft EULA must be accepted",
        ));
    }

    let servers_dir = state.paths.data_dir.join("servers");
    tokio::fs::create_dir_all(&servers_dir).await.map_err(io)?;
    let stage = servers_dir.join(format!(".import-{}", auth::random_hex(16)?));
    tokio::fs::DirBuilder::new()
        .mode(0o700)
        .create(&stage)
        .await
        .map_err(io)?;
    let stage = Staging(stage);
    let mut file = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(stage.0.join("upload.zip"))
        .await
        .map_err(io)?;
    let mut data = body.into_data_stream();
    let mut size = 0u64;
    while let Some(chunk) = data.next().await {
        let chunk =
            chunk.map_err(|_| ApiError::bad_request("invalid_upload", "incomplete upload"))?;
        size = size.saturating_add(chunk.len() as u64);
        if size > state.max_upload_bytes {
            return Err(file_error(FileError::TooLarge));
        }
        file.write_all(&chunk).await.map_err(io)?;
    }
    file.flush().await.map_err(io)?;
    drop(file);

    // Keep ownership of staging through extraction and provisioning if the client disconnects.
    let task = tokio::spawn(async move {
        let (stage, source) = tokio::task::spawn_blocking(move || {
            let source = unpack(&stage.0)?;
            Ok::<_, ApiError>((stage, source))
        })
        .await
        .map_err(anyhow::Error::from)??;
        let _stage = stage;
        let request = CreateServerRequest {
            name: settings.name,
            server_type: settings.server_type,
            version,
            port: settings.port,
            memory_mb: settings.memory_mb,
            accept_eula: settings.accept_eula,
            autopause: None,
            description: None,
            icon: None,
            world: None,
            gameplay: None,
            access: None,
            modpack: None,
            start_after_create: Some(false),
            autostart: Some(false),
        };
        servers::create_server(state, actor, ip, request, Some(source)).await
    });
    task.await.map_err(anyhow::Error::from)?
}
