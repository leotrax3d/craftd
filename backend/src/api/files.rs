//! File manager endpoints under `/api/v1/servers/{id}/files`.
//!
//! Every handler first calls [`require_server_permission`] with
//! [`Permission::Files`], before any path is looked at. All file access goes
//! through [`crate::files`], which anchors every path at the server root
//! and never follows symlinks. Paths arrive in the query string or JSON
//! body and are percent-decoded once, by axum. Mutating operations are
//! written to the audit log (paths only, never file contents).

use std::{net::IpAddr, sync::Arc};

use axum::{
    body::Body,
    extract::{multipart::MultipartError, Multipart, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use ts_rs::TS;
use uuid::Uuid;

use super::{servers::find, ApiJson, ApiPath, ApiQuery, ClientIp};
use crate::{
    auth::{
        extract::CurrentUser,
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        users::User,
    },
    error::ApiError,
    files::{
        fs::{self, FileEntry},
        unzip, FileError, RelPath, Root, MAX_EDIT_BYTES,
    },
    state::SharedState,
};

/// Body limit for the editor's save request (JSON escaping can grow the
/// text; the content itself is checked against [`MAX_EDIT_BYTES`]).
pub const WRITE_BODY_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct PathQuery {
    #[serde(default)]
    path: String,
}

#[derive(Debug, Deserialize)]
pub struct UploadQuery {
    /// Target folder.
    #[serde(default)]
    path: String,
    /// Replace an existing file of the same name.
    #[serde(default)]
    overwrite: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DirListing {
    pub path: String,
    /// Folders first, then by name.
    pub entries: Vec<FileEntry>,
    /// More entries exist than were returned.
    pub truncated: bool,
    pub max_upload_bytes: u64,
    pub max_edit_bytes: u64,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FileContent {
    pub path: String,
    pub content: String,
    /// Unix seconds.
    pub modified: i64,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct WriteFileRequest {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct RenameRequest {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MkdirRequest {
    pub path: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct UnzipRequest {
    /// The archive.
    pub path: String,
    /// Target folder; defaults to the archive's folder.
    #[serde(default)]
    #[ts(optional)]
    pub destination: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct UnzipResult {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct UploadResult {
    /// Paths of the stored files.
    pub uploaded: Vec<String>,
}

pub(super) fn file_error(e: FileError) -> ApiError {
    use StatusCode as S;
    let msg = e.to_string();
    match e {
        FileError::InvalidPath(_) => ApiError::bad_request("invalid_file_path", msg),
        FileError::InvalidName => ApiError::bad_request("invalid_file_name", msg),
        FileError::NotFound => ApiError::not_found("file_not_found", msg),
        FileError::Symlink => ApiError::new(S::CONFLICT, "symlink_refused", msg),
        FileError::NotADirectory => ApiError::bad_request("not_a_directory", msg),
        FileError::NotAFile => ApiError::bad_request("not_a_file", msg),
        FileError::Exists => ApiError::new(S::CONFLICT, "file_exists", msg),
        FileError::TooLarge => ApiError::new(S::PAYLOAD_TOO_LARGE, "file_too_large", msg),
        FileError::NotText => ApiError::new(S::UNSUPPORTED_MEDIA_TYPE, "file_not_text", msg),
        FileError::TooDeep => ApiError::bad_request("file_too_deep", msg),
        FileError::RootInvalid => ApiError::new(S::CONFLICT, "server_dir_invalid", msg),
        FileError::ArchiveRefused(_) => ApiError::bad_request("archive_refused", msg),
        FileError::ArchiveTooLarge => ApiError::new(S::PAYLOAD_TOO_LARGE, "archive_too_large", msg),
        FileError::Io(e) => ApiError::Internal(e.into()),
    }
}

fn parse(raw: &str) -> Result<RelPath, ApiError> {
    RelPath::parse(raw).map_err(file_error)
}

/// Runs a file operation on the server's root in the blocking pool.
async fn with_root<T: Send + 'static>(
    state: &SharedState,
    id: Uuid,
    f: impl FnOnce(&Root) -> Result<T, FileError> + Send + 'static,
) -> Result<T, ApiError> {
    let dir = state.paths.server_dir(id);
    tokio::task::spawn_blocking(move || f(&Root::open(&dir)?))
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .map_err(file_error)
}

/// The server an operation is on, for the audit log.
struct Target {
    id: Uuid,
    name: String,
}

/// Permission check first, then the server must exist.
async fn authorize(state: &SharedState, user: &User, id: Uuid) -> Result<Target, ApiError> {
    require_server_permission(&state.db, user, id, Permission::Files).await?;
    let rec = find(state, id).await?;
    Ok(Target { id, name: rec.name })
}

async fn record(
    state: &SharedState,
    user: &User,
    ip: Option<IpAddr>,
    rec: &Target,
    action: Action,
    details: String,
) -> Result<(), ApiError> {
    let details = if details.chars().count() > 500 {
        details.chars().take(497).collect::<String>() + "..."
    } else {
        details
    };
    let entry = NewEntry::new(action, ip)
        .actor(user)
        .target_server(rec.id, &rec.name)
        .details(details);
    audit::record(&state.db, entry, db::now()).await?;
    Ok(())
}

/// `GET /api/v1/servers/{id}/files?path=`
pub async fn list(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<PathQuery>,
) -> Result<Json<DirListing>, ApiError> {
    authorize(&state, &user, id).await?;
    let path = parse(&q.path)?;
    let display = path.display();
    let (entries, truncated) = with_root(&state, id, move |root| fs::list(root, &path)).await?;
    Ok(Json(DirListing {
        path: display,
        entries,
        truncated,
        max_upload_bytes: state.max_upload_bytes,
        max_edit_bytes: MAX_EDIT_BYTES,
    }))
}

/// `GET /api/v1/servers/{id}/files/content?path=`
pub async fn read(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<PathQuery>,
) -> Result<Json<FileContent>, ApiError> {
    authorize(&state, &user, id).await?;
    let path = parse(&q.path)?;
    let display = path.display();
    let (content, meta) = with_root(&state, id, move |root| fs::read_text(root, &path)).await?;
    use std::os::unix::fs::MetadataExt;
    Ok(Json(FileContent {
        path: display,
        content,
        modified: meta.mtime(),
    }))
}

/// `PUT /api/v1/servers/{id}/files/content`
pub async fn write(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<WriteFileRequest>,
) -> Result<StatusCode, ApiError> {
    let rec = authorize(&state, &user, id).await?;
    let path = parse(&req.path)?;
    if req.content.len() as u64 > MAX_EDIT_BYTES {
        return Err(file_error(FileError::TooLarge));
    }
    record(
        &state,
        &user,
        ip,
        &rec,
        Action::ServerFileWrite,
        path.display(),
    )
    .await?;
    with_root(&state, id, move |root| {
        fs::write_text(root, &path, req.content.as_bytes())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/servers/{id}/files/download?path=` (streamed)
pub async fn download(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<PathQuery>,
) -> Result<Response, ApiError> {
    authorize(&state, &user, id).await?;
    let path = parse(&q.path)?;
    let name = path
        .split_last()
        .map(|(_, n)| n.to_string())
        .unwrap_or_default();
    let (file, meta) = with_root(&state, id, move |root| fs::open_file(root, &path)).await?;
    let stream = tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file));
    let mut res = Body::from_stream(stream).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(meta.len()));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(v) = HeaderValue::from_str(&content_disposition(&name)) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(res)
}

/// `attachment` with an ASCII fallback name and the UTF-8 name (RFC 6266).
pub(super) fn content_disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') {
            encoded.push(char::from(b));
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

fn multipart_error(e: MultipartError) -> ApiError {
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
        file_error(FileError::TooLarge)
    } else {
        ApiError::bad_request("invalid_upload", e.body_text())
    }
}

/// `POST /api/v1/servers/{id}/files/upload?path=&overwrite=` (multipart).
/// Each file part is streamed into a temporary file next to its target and
/// moved into place when complete; nothing is buffered in memory.
pub async fn upload(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<UploadQuery>,
    multipart: Result<Multipart, axum::extract::multipart::MultipartRejection>,
) -> Result<Json<UploadResult>, ApiError> {
    let rec = authorize(&state, &user, id).await?;
    let mut multipart =
        multipart.map_err(|e| ApiError::bad_request("invalid_upload", e.body_text()))?;
    let dir = Arc::new(parse(&q.path)?);
    let overwrite = q.overwrite;
    let mut uploaded = Vec::new();
    let mut total: u64 = 0;

    while let Some(mut field) = multipart.next_field().await.map_err(multipart_error)? {
        let Some(name) = field.file_name().map(str::to_string) else {
            continue; // not a file part
        };
        let (tmp, file) = {
            let (dir, name) = (dir.clone(), name.clone());
            with_root(&state, id, move |root| {
                fs::prepare_upload(root, &dir, &name, overwrite)
            })
            .await?
        };
        let mut file = tokio::fs::File::from_std(file);
        while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
            total += chunk.len() as u64;
            if total > state.max_upload_bytes {
                // `tmp` is dropped here, which removes the partial file.
                return Err(file_error(FileError::TooLarge));
            }
            file.write_all(&chunk)
                .await
                .map_err(FileError::from)
                .map_err(file_error)?;
        }
        file.flush()
            .await
            .map_err(FileError::from)
            .map_err(file_error)?;
        file.sync_all()
            .await
            .map_err(FileError::from)
            .map_err(file_error)?;
        drop(file);
        tokio::task::spawn_blocking(move || tmp.commit(overwrite))
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .map_err(file_error)?;

        let path = if dir.is_root() {
            name
        } else {
            format!("{}/{name}", dir.display())
        };
        record(
            &state,
            &user,
            ip,
            &rec,
            Action::ServerFileUpload,
            path.clone(),
        )
        .await?;
        uploaded.push(path);
    }
    if uploaded.is_empty() {
        return Err(ApiError::bad_request("invalid_upload", "no file in upload"));
    }
    Ok(Json(UploadResult { uploaded }))
}

/// `POST /api/v1/servers/{id}/files/rename`
pub async fn rename(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<RenameRequest>,
) -> Result<StatusCode, ApiError> {
    let rec = authorize(&state, &user, id).await?;
    let (from, to) = (parse(&req.from)?, parse(&req.to)?);
    if from.is_root() || to.is_root() {
        return Err(file_error(FileError::InvalidPath(
            "the server folder itself cannot be renamed",
        )));
    }
    let details = format!("{} -> {}", from.display(), to.display());
    record(&state, &user, ip, &rec, Action::ServerFileRename, details).await?;
    with_root(&state, id, move |root| fs::rename(root, &from, &to)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/servers/{id}/files?path=` (folders recursively)
pub async fn remove(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<PathQuery>,
) -> Result<StatusCode, ApiError> {
    let rec = authorize(&state, &user, id).await?;
    let path = parse(&q.path)?;
    if path.is_root() {
        return Err(file_error(FileError::InvalidPath(
            "the server folder itself cannot be deleted",
        )));
    }
    record(
        &state,
        &user,
        ip,
        &rec,
        Action::ServerFileDelete,
        path.display(),
    )
    .await?;
    with_root(&state, id, move |root| fs::delete(root, &path)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/servers/{id}/files/mkdir`
pub async fn mkdir(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<MkdirRequest>,
) -> Result<StatusCode, ApiError> {
    let rec = authorize(&state, &user, id).await?;
    let path = parse(&req.path)?;
    record(
        &state,
        &user,
        ip,
        &rec,
        Action::ServerFileMkdir,
        path.display(),
    )
    .await?;
    with_root(&state, id, move |root| fs::mkdir(root, &path)).await?;
    Ok(StatusCode::CREATED)
}

/// `POST /api/v1/servers/{id}/files/unzip`
pub async fn unzip(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UnzipRequest>,
) -> Result<Json<UnzipResult>, ApiError> {
    let rec = authorize(&state, &user, id).await?;
    let archive = parse(&req.path)?;
    let dest = match &req.destination {
        Some(d) => parse(d)?,
        None => {
            let (parent, _) = archive
                .split_last()
                .ok_or_else(|| file_error(FileError::InvalidPath("not an archive")))?;
            parse(&parent.join("/"))?
        }
    };
    let details = format!("{} -> {}/", archive.display(), dest.display());
    record(&state, &user, ip, &rec, Action::ServerFileUnzip, details).await?;
    let stats = with_root(&state, id, move |root| {
        unzip::extract(root, &archive, &dest, unzip::Limits::default())
    })
    .await?;
    Ok(Json(UnzipResult {
        files: stats.files,
        dirs: stats.dirs,
        bytes: stats.bytes,
    }))
}

#[cfg(test)]
mod tests {
    use super::content_disposition;

    #[test]
    fn content_disposition_is_header_safe() {
        assert_eq!(
            content_disposition("server.properties"),
            "attachment; filename=\"server.properties\"; filename*=UTF-8''server.properties"
        );
        let v = content_disposition("a\"b;ü.txt");
        assert!(v.starts_with("attachment; filename=\"a_b__.txt\";"), "{v}");
        assert!(v.ends_with("UTF-8''a%22b%3B%C3%BC.txt"), "{v}");
    }
}
