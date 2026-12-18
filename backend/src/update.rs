//! One-click panel updates.
//!
//! craftd never replaces itself. An admin's request becomes a small file in
//! `<data dir>/update/`. A systemd path unit on the Docker host picks it up
//! and runs `install.py --apply-request`, which validates the file again and
//! then takes the normal verified path (Cosign check, snapshot, health
//! check, rollback). The installer reports back through `status.json`, and
//! announces itself through `host.json`.
//!
//! - `request.json`: written by craftd (0600, atomic, never through a link).
//! - `status.json`, `host.json`: written by the host; parsed strictly here,
//!   anything unexpected counts as absent.

use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use ts_rs::TS;

use crate::safefile;

const DIR: &str = "update";
const REQUEST: &str = "request.json";
const STATUS: &str = "status.json";
const MARKER: &str = "host.json";
/// The host files are tiny; refuse anything bigger.
const MAX_FILE_BYTES: usize = 16 * 1024;
/// A request the host did not pick up in this time is stale.
pub const REQUEST_TTL_SECS: i64 = 15 * 60;
/// A status without result that was not updated for this long is abandoned.
pub const RUNNING_TTL_SECS: i64 = 30 * 60;
const RELEASE_URL: &str = "https://api.github.com/repos/leotrax3d/craftd/releases/latest";
const MAX_RELEASE_BYTES: u64 = 1024 * 1024;
const ERROR_MAX_CHARS: usize = 500;

pub type Version = (u32, u32, u32);

/// Strict `X.Y.Z`: three numbers of up to 8 digits, no sign, no leading
/// zeros, no pre-release or build suffix.
pub fn parse_version(text: &str) -> Option<Version> {
    let mut parts = text.split('.');
    let mut next = || {
        let part = parts.next()?;
        let valid = !part.is_empty()
            && part.len() <= 8
            && part.bytes().all(|b| b.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'));
        valid.then(|| part.parse::<u32>().ok()).flatten()
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// Release tag (`vX.Y.Z`) to version.
pub fn parse_tag(tag: &str) -> Option<Version> {
    parse_version(tag.strip_prefix('v')?)
}

fn show(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

/// A request waiting for the host.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UpdateRequest {
    pub version: String,
    pub requested_by: String,
    /// Unix seconds.
    pub requested_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UpdatePhase {
    Queued,
    Verifying,
    Snapshot,
    Deploying,
    Checking,
    Rollback,
    RolledBack,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UpdateResult {
    Ok,
    Failed,
    RolledBack,
}

/// Progress or outcome of the last update, as written by the host.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UpdateStatus {
    pub phase: UpdatePhase,
    pub version: Option<String>,
    /// `None` while the update is running.
    pub result: Option<UpdateResult>,
    /// Unix seconds.
    pub started_at: i64,
    /// Unix seconds.
    pub updated_at: i64,
    pub error: Option<String>,
}

#[derive(Deserialize)]
struct Marker {
    installed: Option<String>,
}

/// What the panel knows about updating itself.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct UpdateInfo {
    /// Whether the installer on the host applies requests.
    pub host_updater: bool,
    /// Version the host runs (from the installer).
    pub installed: Option<String>,
    /// A request the host has not picked up yet.
    pub pending: Option<UpdateRequest>,
    pub status: Option<UpdateStatus>,
    /// The host is working on an update.
    pub running: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum RequestError {
    #[error("not a stable X.Y.Z version")]
    InvalidVersion,
    #[error("no host updater was detected")]
    Unavailable,
    #[error("an update is already requested")]
    Pending,
    #[error("an update is running")]
    Running,
    #[error("the version is not newer than the installed one")]
    NotNewer,
    #[error("only the latest stable release can be installed")]
    NotLatest,
    #[error("the latest release could not be checked: {0}")]
    Release(String),
    #[error(transparent)]
    Io(#[from] anyhow::Error),
}

/// Where the latest stable release comes from (GitHub; a fake in tests).
#[async_trait]
pub trait ReleaseSource: Send + Sync {
    /// Tag of the latest published, non-draft, non-prerelease release.
    async fn latest_tag(&self) -> Result<String, String>;
}

pub struct GithubReleases {
    agent: ureq::Agent,
}

impl GithubReleases {
    pub fn new() -> Self {
        Self {
            agent: crate::minecraft::http_agent_with(
                concat!("craftd/", env!("CARGO_PKG_VERSION")),
                Duration::from_secs(10),
            ),
        }
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

#[async_trait]
impl ReleaseSource for GithubReleases {
    async fn latest_tag(&self) -> Result<String, String> {
        let agent = self.agent.clone();
        tokio::task::spawn_blocking(move || {
            let body = agent
                .get(RELEASE_URL)
                .header("Accept", "application/vnd.github+json")
                .call()
                .and_then(|mut res| {
                    res.body_mut()
                        .with_config()
                        .limit(MAX_RELEASE_BYTES)
                        .read_to_string()
                })
                .map_err(|e| e.to_string())?;
            let release: Release = serde_json::from_str(&body).map_err(|e| e.to_string())?;
            if release.draft || release.prerelease {
                return Err("latest release is not stable".to_string());
            }
            Ok(release.tag_name)
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

/// Request handling. The lock makes "check, then write" one step, so two
/// admins cannot queue two requests.
pub struct Updater {
    source: Arc<dyn ReleaseSource>,
    lock: Mutex<()>,
}

impl Updater {
    pub fn new(source: Arc<dyn ReleaseSource>) -> Self {
        Self {
            source,
            lock: Mutex::new(()),
        }
    }

    /// Current state from the files the host and craftd wrote.
    pub fn info(&self, data_dir: &Path, now: i64) -> UpdateInfo {
        let dir = data_dir.join(DIR);
        let marker: Option<Marker> = read_json(&dir, MARKER);
        let installed = marker
            .as_ref()
            .and_then(|m| m.installed.clone())
            .filter(|v| parse_version(v).is_some());
        let status = read_json::<UpdateStatus>(&dir, STATUS).map(sanitize);
        let running = status
            .as_ref()
            .is_some_and(|s| s.result.is_none() && now - s.updated_at < RUNNING_TTL_SECS);
        let pending = read_json::<UpdateRequest>(&dir, REQUEST)
            .filter(|r| parse_version(&r.version).is_some())
            .filter(|r| now - r.requested_at < REQUEST_TTL_SECS);
        UpdateInfo {
            host_updater: marker.is_some() && installed.is_some(),
            installed,
            pending,
            status,
            running,
        }
    }

    /// Validates `version` against the installed and the latest release and
    /// queues the request for the host. Returns the written request.
    pub async fn request(
        &self,
        data_dir: &Path,
        version: &str,
        actor: &str,
        now: i64,
    ) -> Result<UpdateRequest, RequestError> {
        let target = parse_version(version).ok_or(RequestError::InvalidVersion)?;
        let _guard = self.lock.lock().await;
        let info = self.info(data_dir, now);
        let installed = info
            .installed
            .as_deref()
            .and_then(parse_version)
            .filter(|_| info.host_updater)
            .ok_or(RequestError::Unavailable)?;
        if info.pending.is_some() {
            return Err(RequestError::Pending);
        }
        if info.running {
            return Err(RequestError::Running);
        }
        if target <= installed {
            return Err(RequestError::NotNewer);
        }
        // Never trust the client: only the current latest stable release.
        let tag = self
            .source
            .latest_tag()
            .await
            .map_err(RequestError::Release)?;
        let latest = parse_tag(&tag)
            .ok_or_else(|| RequestError::Release("unexpected release tag".to_string()))?;
        if target != latest {
            return Err(RequestError::NotLatest);
        }
        let request = UpdateRequest {
            version: show(target),
            requested_by: actor.to_string(),
            requested_at: now,
        };
        write_request(data_dir, &request)?;
        Ok(request)
    }
}

/// Keeps the host's text within bounds before it reaches the browser.
fn sanitize(mut status: UpdateStatus) -> UpdateStatus {
    status.version = status.version.filter(|v| parse_version(v).is_some());
    status.error = status
        .error
        .map(|e| e.chars().take(ERROR_MAX_CHARS).collect());
    status
}

fn update_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR)
}

fn read_json<T: serde::de::DeserializeOwned>(dir: &Path, name: &str) -> Option<T> {
    let path = safefile::check_target(dir, name).ok()?;
    let text = safefile::read_text(&path).ok()??;
    if text.len() > MAX_FILE_BYTES {
        return None;
    }
    serde_json::from_str(&text).ok()
}

fn write_request(data_dir: &Path, request: &UpdateRequest) -> anyhow::Result<()> {
    let dir = update_dir(data_dir);
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    let path = safefile::check_target(&dir, REQUEST)?;
    let data = serde_json::to_vec(request)?;
    safefile::write_atomic_with_mode(&dir, &path, &data, 0o600)?;
    Ok(())
}

/// Release source with a fixed answer, for tests.
#[cfg(test)]
pub struct FakeReleases {
    tag: std::sync::Mutex<Result<String, String>>,
}

#[cfg(test)]
impl FakeReleases {
    pub fn new(tag: &str) -> Self {
        Self {
            tag: std::sync::Mutex::new(Ok(tag.to_string())),
        }
    }

    pub fn set(&self, tag: Result<String, String>) {
        *self.tag.lock().expect("lock") = tag;
    }
}

#[cfg(test)]
#[async_trait]
impl ReleaseSource for FakeReleases {
    async fn latest_tag(&self) -> Result<String, String> {
        self.tag.lock().expect("lock").clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_strict() {
        assert_eq!(parse_version("1.10.2"), Some((1, 10, 2)));
        assert_eq!(parse_version("0.0.0"), Some((0, 0, 0)));
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "01.2.3",
            "1.2.3-rc1",
            "1.2.3+b",
            "1..3",
            "-1.2.3",
            "+1.2.3",
            "1.2.3 ",
            " 1.2.3",
            "1.2.3\n",
            "1.2.x",
            "123456789.0.0",
            "١.٢.٣",
            "1.2.3/..",
        ] {
            assert_eq!(parse_version(bad), None, "{bad:?}");
        }
        assert_eq!(parse_tag("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_tag("1.2.3"), None);
        assert_eq!(parse_tag("v1.2.3-beta"), None);
    }

    #[test]
    fn status_text_is_bounded_and_unknown_phases_are_dropped() {
        let long = "x".repeat(2000);
        let status: UpdateStatus = serde_json::from_str(&format!(
            r#"{{"phase":"failed","version":"1.2.3; rm","result":"failed","started_at":1,"updated_at":2,"error":"{long}"}}"#
        ))
        .expect("parse");
        let status = sanitize(status);
        assert_eq!(status.version, None);
        assert_eq!(
            status.error.expect("error").chars().count(),
            ERROR_MAX_CHARS
        );
        assert!(serde_json::from_str::<UpdateStatus>(
            r#"{"phase":"nonsense","version":null,"result":null,"started_at":1,"updated_at":2,"error":null}"#
        )
        .is_err());
    }
}
