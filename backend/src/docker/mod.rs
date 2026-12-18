//! Docker integration: one `itzg/minecraft-server` container per server.
//!
//! # Safety model
//!
//! craftd has access to the Docker socket, which is effectively root on the
//! host. It therefore only ever touches containers labelled
//! `craftd.managed=true` and `craftd.server_id=<uuid>`:
//!
//! - Containers are only created through [`DockerApi::create`], which always
//!   sets both labels from [`ContainerSpec::server_id`].
//! - Every operation on an existing container takes a [`Managed`] handle.
//!   The only way to get one is [`guard`], which inspects the container and
//!   checks both labels against the server id first. Code outside this
//!   module cannot construct a [`Managed`] itself.
//! - The Docker API is never exposed to clients; handlers only call the
//!   small set of operations below.

mod client;
#[cfg(test)]
pub mod fake;
pub mod refresh;

use std::{collections::HashMap, net::IpAddr, path::PathBuf};

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use serde::Serialize;
use ts_rs::TS;
use uuid::Uuid;

pub use client::BollardDocker;

use crate::db::servers::ServerType;

/// Image every server runs. `latest` selects a current Java version.
pub const IMAGE: &str = "itzg/minecraft-server:latest";
pub const LABEL_MANAGED: &str = "craftd.managed";
pub const LABEL_SERVER_ID: &str = "craftd.server_id";
/// Label with the [`CONFIG_REVISION`] a container was created with.
pub const LABEL_CONFIG: &str = "craftd.config";
/// Version of the container settings craftd applies (restart policy,
/// capabilities, security options). Raise it when [`ContainerSpec`] changes
/// in a way existing containers must pick up; craftd then recreates such a
/// container the next time it starts it (see [`refresh`]). Containers
/// without the label (created before it existed) count as revision 1.
///
/// - 1: Docker restart policy `unless-stopped`.
/// - 2: restart policy `no`; autopause containers get `NET_RAW` and run
///   without `no-new-privileges`, see [`ContainerSpec::no_new_privileges`].
pub const CONFIG_REVISION: u32 = 2;
/// Minecraft port inside the container.
pub const MINECRAFT_PORT: u16 = 25565;
/// File the itzg image creates in `/data` while autopause has the server
/// suspended (it is also what the image's own health check looks at). Only
/// meaningful while the container is running.
pub const SLEEP_MARKER: &str = ".paused";
/// Seconds Docker waits for a graceful stop (world save) before killing.
pub const STOP_TIMEOUT_SECS: i64 = 60;

#[derive(Debug, thiserror::Error)]
pub enum DockerError {
    /// The container does not exist.
    #[error("container not found")]
    NotFound,
    /// The container exists but is not labelled as this craftd server.
    #[error("container is not managed by craftd for this server")]
    NotManaged,
    /// Docker refused the operation in the container's current state.
    #[error("docker conflict: {0}")]
    Conflict(String),
    /// Docker is unreachable or returned an unexpected error.
    #[error("docker error: {0}")]
    Other(String),
}

/// Container state as craftd sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum ServerStatus {
    /// Running and healthy (or without health information).
    Running,
    /// Running, but the server is still starting up.
    Starting,
    /// Running, but suspended by the itzg autopause because no player is
    /// online. See [`SLEEP_MARKER`].
    Sleeping,
    Stopped,
    /// Stopped after a crash that craftd could not recover from (it restarted
    /// the server too often). Stays until the server is started again.
    Crashed,
    Stopping,
    Restarting,
    /// Paused with `docker pause` (not the itzg autopause).
    Paused,
    /// The server was just created: the image is being pulled and the
    /// container is being set up in the background.
    Creating,
    /// Setting up the container failed (see the craftd log). The server can
    /// only be deleted.
    Failed,
    /// The container does not exist (removed outside craftd or never created).
    Missing,
    /// The state could not be determined (Docker unreachable, label mismatch).
    Unknown,
}

/// Raw container state from Docker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerState {
    Created,
    Running,
    Paused,
    Restarting,
    Removing,
    Exited,
    Dead,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    None,
    Starting,
    Healthy,
    Unhealthy,
}

/// The parts of `docker inspect` craftd uses.
#[derive(Debug, Clone)]
pub struct ContainerInfo {
    /// Full container id.
    pub id: String,
    pub labels: HashMap<String, String>,
    pub state: ContainerState,
    pub health: Health,
    /// Address of the container on the Docker network craftd reaches it on.
    pub ip: Option<IpAddr>,
    /// Whether Docker itself restarts the container when it exits. craftd
    /// does that (crash handling), so it switches Docker's policy off.
    pub auto_restart: bool,
}

impl ContainerInfo {
    pub fn status(&self) -> ServerStatus {
        match self.state {
            ContainerState::Running if self.health == Health::Starting => ServerStatus::Starting,
            ContainerState::Running => ServerStatus::Running,
            ContainerState::Created | ContainerState::Exited | ContainerState::Dead => {
                ServerStatus::Stopped
            }
            ContainerState::Paused => ServerStatus::Paused,
            ContainerState::Restarting => ServerStatus::Restarting,
            ContainerState::Removing => ServerStatus::Stopping,
            ContainerState::Unknown => ServerStatus::Unknown,
        }
    }
}

/// Resource usage of a running container at one point in time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContainerStats {
    /// Cumulative CPU time used by the container in nanoseconds.
    pub cpu_total_ns: u64,
    /// Memory in use without reclaimable page cache.
    pub memory_used_bytes: u64,
    /// Memory limit (the host's memory if unlimited).
    pub memory_limit_bytes: u64,
    /// Bytes received and sent over all networks since the container
    /// started.
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
}

/// Combines the container state with the autopause marker: a running
/// container whose server is suspended by autopause is `Sleeping`.
pub fn apply_sleep(status: ServerStatus, marker_present: bool) -> ServerStatus {
    if status == ServerStatus::Running && marker_present {
        ServerStatus::Sleeping
    } else {
        status
    }
}

/// A container that [`guard`] verified to belong to a craftd server.
/// Cannot be constructed outside this module.
#[derive(Debug)]
pub struct Managed {
    id: String,
    info: ContainerInfo,
}

impl Managed {
    /// Full container id.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn status(&self) -> ServerStatus {
        self.info.status()
    }

    pub fn ip(&self) -> Option<IpAddr> {
        self.info.ip
    }

    pub fn auto_restart(&self) -> bool {
        self.info.auto_restart
    }

    /// Whether the container was created with older settings than craftd
    /// applies now (see [`CONFIG_REVISION`]): it has a Docker restart
    /// policy or an outdated config label.
    pub fn config_outdated(&self) -> bool {
        let revision = self
            .info
            .labels
            .get(LABEL_CONFIG)
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(1);
        revision != CONFIG_REVISION || self.info.auto_restart
    }

    pub fn is_running(&self) -> bool {
        matches!(
            self.info.state,
            ContainerState::Running | ContainerState::Restarting | ContainerState::Paused
        )
    }
}

/// Checks that `labels` mark a container managed by craftd for `server_id`.
pub fn check_labels(labels: &HashMap<String, String>, server_id: Uuid) -> Result<(), DockerError> {
    let managed = labels.get(LABEL_MANAGED).map(String::as_str) == Some("true");
    let id = server_id.to_string();
    let matches = labels.get(LABEL_SERVER_ID) == Some(&id);
    if managed && matches {
        Ok(())
    } else {
        Err(DockerError::NotManaged)
    }
}

/// The single entry point for operations on existing containers: inspects
/// `container` and returns a [`Managed`] handle only if it is labelled as
/// the craftd container of `server_id`.
pub async fn guard(
    docker: &dyn DockerApi,
    container: &str,
    server_id: Uuid,
) -> Result<Managed, DockerError> {
    let info = docker
        .inspect(container)
        .await?
        .ok_or(DockerError::NotFound)?;
    if let Err(e) = check_labels(&info.labels, server_id) {
        tracing::warn!(%server_id, "refusing to touch container without matching craftd labels");
        return Err(e);
    }
    Ok(Managed {
        id: info.id.clone(),
        info,
    })
}

/// Chunks of container output (usually one line each, possibly several or a
/// partial one). The stream ends when the container stops.
pub type LogStream = BoxStream<'static, Result<String, DockerError>>;

/// The minimal Docker interface craftd needs. Implemented by
/// [`BollardDocker`] and by a fake for tests.
#[async_trait]
pub trait DockerApi: Send + Sync {
    /// `None` if the container does not exist. Read-only; use [`guard`]
    /// instead of calling this directly.
    async fn inspect(&self, container: &str) -> Result<Option<ContainerInfo>, DockerError>;
    /// Pulls `image` unless it is already present.
    async fn ensure_image(&self, image: &str) -> Result<(), DockerError>;
    /// Creates (but does not start) the container and returns its id. The
    /// craftd labels are always set from `spec.server_id`.
    async fn create(&self, spec: &ContainerSpec) -> Result<String, DockerError>;
    async fn start(&self, c: &Managed) -> Result<(), DockerError>;
    /// Graceful stop, killed after [`STOP_TIMEOUT_SECS`].
    async fn stop(&self, c: &Managed) -> Result<(), DockerError>;
    async fn restart(&self, c: &Managed) -> Result<(), DockerError>;
    /// Renames the container (used to make room for its replacement).
    async fn rename(&self, c: &Managed, new_name: &str) -> Result<(), DockerError>;
    async fn kill(&self, c: &Managed) -> Result<(), DockerError>;
    /// One resource usage sample (a single request, no streaming).
    async fn stats(&self, c: &Managed) -> Result<ContainerStats, DockerError>;
    /// The last `tail` lines of output, then new output as it appears.
    /// Reading logs does not touch the Minecraft process, so it never wakes
    /// a server that autopause suspended.
    fn logs(&self, c: &Managed, tail: usize) -> LogStream;
    /// Removes the container (forcefully if it is still running). Bind
    /// mounted server data is not touched.
    async fn remove(&self, c: &Managed) -> Result<(), DockerError>;
    /// Turns off Docker's own restart policy (containers created before
    /// craftd handled crashes itself have one).
    async fn disable_auto_restart(&self, c: &Managed) -> Result<(), DockerError>;
    /// Lifecycle events of craftd-managed containers (they start and exit),
    /// starting now. The stream ends when the connection to Docker is lost.
    fn events(&self) -> EventStream;
}

/// What happened to a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// The container's main process exited.
    Die { exit_code: Option<i64> },
    /// The container started.
    Start,
}

/// A lifecycle event of a labelled container. Only a hint: handlers inspect
/// the container through [`guard`] before they act on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerEvent {
    pub container_id: String,
    /// From the `craftd.server_id` label of the event.
    pub server_id: Uuid,
    pub kind: EventKind,
}

pub type EventStream = BoxStream<'static, Result<ContainerEvent, DockerError>>;

/// Turns a Docker container event into a [`ContainerEvent`]; `None` for
/// other actions and for containers without the craftd labels.
pub fn parse_event(
    action: &str,
    container_id: &str,
    attributes: &HashMap<String, String>,
) -> Option<ContainerEvent> {
    let kind = match action {
        "die" => EventKind::Die {
            exit_code: attributes.get("exitCode").and_then(|c| c.parse().ok()),
        },
        "start" => EventKind::Start,
        _ => return None,
    };
    if attributes.get(LABEL_MANAGED).map(String::as_str) != Some("true") {
        return None;
    }
    let server_id = attributes.get(LABEL_SERVER_ID)?.parse().ok()?;
    Some(ContainerEvent {
        container_id: container_id.to_string(),
        server_id,
        kind,
    })
}

/// Everything needed to create a server container. No `Debug`: the
/// environment contains the RCON password.
pub struct ContainerSpec {
    pub server_id: Uuid,
    pub image: &'static str,
    /// `KEY=value` pairs.
    pub env: Vec<String>,
    pub host_port: u16,
    /// Container memory limit (heap plus JVM overhead).
    pub memory_bytes: i64,
    /// Host path bind mounted to `/data`.
    pub bind_source: PathBuf,
    pub autopause: bool,
}

impl ContainerSpec {
    pub fn container_name(&self) -> String {
        format!("craftd-{}", self.server_id)
    }

    pub fn labels(&self) -> HashMap<String, String> {
        HashMap::from([
            (LABEL_MANAGED.to_string(), "true".to_string()),
            (LABEL_SERVER_ID.to_string(), self.server_id.to_string()),
            (LABEL_CONFIG.to_string(), CONFIG_REVISION.to_string()),
        ])
    }

    /// Capabilities added to the container's defaults.
    ///
    /// Autopause wakes the server with `knockd`, which sniffs for the next
    /// connection attempt on a raw packet socket and so needs `NET_RAW`.
    /// Docker grants it by default, but other runtimes (Podman, hardened
    /// daemons) do not, so it is requested explicitly. Nothing else is
    /// added and nothing is dropped.
    pub fn cap_add(&self) -> Vec<&'static str> {
        if self.autopause {
            vec!["NET_RAW"]
        } else {
            Vec::new()
        }
    }

    /// Whether the container runs with `no-new-privileges`.
    ///
    /// The itzg image does not run `knockd` as root: it gives the binary
    /// the file capability `cap_net_raw=ep` (`setcap`) and starts the
    /// server as an unprivileged user. With `no-new-privileges` the kernel
    /// ignores file capabilities on `execve` for such a process, so `knockd`
    /// fails with "could not open eth0: You don't have permission to
    /// perform this capture" and autopause never wakes the server. Servers
    /// without autopause do not run `knockd` and keep the hardening.
    pub fn no_new_privileges(&self) -> bool {
        !self.autopause
    }
}

/// Settings of a server that end up in its container.
pub struct ServerSettings<'a> {
    pub server_id: Uuid,
    pub server_type: ServerType,
    pub version: &'a str,
    pub port: u16,
    /// Java heap in MiB.
    pub memory_mb: u32,
    pub autopause: bool,
    /// The `EULA` variable is only set when the user accepted the EULA.
    pub eula_accepted: bool,
    pub rcon_password: &'a str,
    pub bind_source: PathBuf,
    /// Run a Modrinth modpack (`TYPE=MODRINTH`) instead of plain software.
    pub modpack: Option<ModpackSettings<'a>>,
}

/// A Modrinth modpack pinned to one version (itzg `MODRINTH_MODPACK` and
/// `MODRINTH_VERSION`). Both values were validated as Modrinth IDs.
pub struct ModpackSettings<'a> {
    pub project_id: &'a str,
    pub version_id: &'a str,
}

/// JVM overhead on top of the heap: 25 %, at least 512 MiB.
pub fn container_memory_mb(heap_mb: u32) -> u32 {
    heap_mb + (heap_mb / 4).max(512)
}

/// Builds the container spec for a server (see the itzg documentation for
/// the variables).
pub fn container_spec(s: &ServerSettings<'_>) -> ContainerSpec {
    let mut env = vec![
        format!(
            "TYPE={}",
            if s.modpack.is_some() {
                "MODRINTH"
            } else {
                s.server_type.as_str()
            }
        ),
        format!("VERSION={}", s.version),
        format!("MEMORY={}M", s.memory_mb),
        "ENABLE_RCON=true".to_string(),
        format!("RCON_PASSWORD={}", s.rcon_password),
    ];
    if let Some(pack) = &s.modpack {
        env.push(format!("MODRINTH_MODPACK={}", pack.project_id));
        env.push(format!("MODRINTH_VERSION={}", pack.version_id));
    }
    if s.eula_accepted {
        env.push("EULA=TRUE".to_string());
    }
    if s.autopause {
        // Autopause suspends the JVM when no player is online and wakes it
        // on the next connection attempt. The server watchdog must be off,
        // otherwise it kills the server after resuming.
        env.push("ENABLE_AUTOPAUSE=TRUE".to_string());
        env.push("MAX_TICK_LAG=-1".to_string());
    } else {
        env.push("ENABLE_AUTOPAUSE=FALSE".to_string());
    }
    ContainerSpec {
        server_id: s.server_id,
        image: IMAGE,
        env,
        host_port: s.port,
        memory_bytes: i64::from(container_memory_mb(s.memory_mb)) * 1024 * 1024,
        bind_source: s.bind_source.clone(),
        autopause: s.autopause,
    }
}

#[cfg(test)]
mod tests {
    use super::{fake::FakeDocker, *};

    fn settings(eula: bool, autopause: bool) -> ServerSettings<'static> {
        ServerSettings {
            server_id: Uuid::from_u128(7),
            server_type: ServerType::Paper,
            version: "1.21.4",
            port: 25570,
            memory_mb: 2048,
            autopause,
            eula_accepted: eula,
            rcon_password: "secret",
            bind_source: PathBuf::from("/srv/craftd/servers/x"),
            modpack: None,
        }
    }

    #[test]
    fn spec_sets_labels_env_and_limits() {
        let spec = container_spec(&settings(true, true));
        assert_eq!(spec.labels()[LABEL_MANAGED], "true");
        assert_eq!(
            spec.labels()[LABEL_SERVER_ID],
            Uuid::from_u128(7).to_string()
        );
        assert_eq!(
            spec.container_name(),
            format!("craftd-{}", Uuid::from_u128(7))
        );
        for var in [
            "TYPE=PAPER",
            "VERSION=1.21.4",
            "MEMORY=2048M",
            "EULA=TRUE",
            "ENABLE_RCON=true",
            "RCON_PASSWORD=secret",
            "ENABLE_AUTOPAUSE=TRUE",
            "MAX_TICK_LAG=-1",
        ] {
            assert!(spec.env.iter().any(|e| e == var), "missing {var}");
        }
        assert_eq!(spec.memory_bytes, 2560 * 1024 * 1024);
        assert_eq!(spec.host_port, 25570);
    }

    #[test]
    fn modpack_uses_modrinth_type() {
        let mut s = settings(true, true);
        s.modpack = Some(ModpackSettings {
            project_id: "abcd1234",
            version_id: "Vers1on1",
        });
        let spec = container_spec(&s);
        for var in [
            "TYPE=MODRINTH",
            "VERSION=1.21.4",
            "MODRINTH_MODPACK=abcd1234",
            "MODRINTH_VERSION=Vers1on1",
        ] {
            assert!(spec.env.iter().any(|e| e == var), "missing {var}");
        }
        assert!(!spec.env.iter().any(|e| e == "TYPE=PAPER"));
    }

    #[test]
    fn eula_only_after_acceptance_and_autopause_optional() {
        let spec = container_spec(&settings(false, false));
        assert!(!spec.env.iter().any(|e| e.starts_with("EULA=")));
        assert!(spec.env.iter().any(|e| e == "ENABLE_AUTOPAUSE=FALSE"));
        assert!(!spec.env.iter().any(|e| e.starts_with("MAX_TICK_LAG")));
    }

    #[test]
    fn autopause_gets_net_raw_and_no_hardening_that_blocks_knockd() {
        let on = container_spec(&settings(true, true));
        assert_eq!(on.cap_add(), vec!["NET_RAW"]);
        // File capabilities of knockd do not work under no-new-privileges.
        assert!(!on.no_new_privileges());
        let off = container_spec(&settings(true, false));
        assert!(off.cap_add().is_empty());
        assert!(off.no_new_privileges());
        assert_eq!(on.labels()[LABEL_CONFIG], CONFIG_REVISION.to_string());
    }

    #[tokio::test]
    async fn containers_without_the_current_config_label_are_outdated() {
        let docker = FakeDocker::default();
        let server = Uuid::from_u128(5);
        let current = docker
            .create(&container_spec(&ServerSettings {
                server_id: server,
                ..settings(true, true)
            }))
            .await
            .expect("create");
        let managed = guard(&docker, &current, server).await.expect("guard");
        assert!(!managed.config_outdated());

        docker.make_outdated(&current);
        let managed = guard(&docker, &current, server).await.expect("guard");
        assert!(managed.config_outdated());

        // A Docker restart policy is outdated whatever the label says.
        let other = docker
            .create(&container_spec(&ServerSettings {
                server_id: server,
                ..settings(true, true)
            }))
            .await
            .expect("create");
        docker.set_auto_restart(&other);
        let managed = guard(&docker, &other, server).await.expect("guard");
        assert!(managed.config_outdated());
    }

    #[test]
    fn container_memory_adds_overhead() {
        assert_eq!(container_memory_mb(1024), 1536);
        assert_eq!(container_memory_mb(8192), 10240);
    }

    #[test]
    fn status_from_state() {
        let info = |state, health| ContainerInfo {
            id: "c".into(),
            labels: HashMap::new(),
            state,
            health,
            ip: None,
            auto_restart: false,
        };
        assert_eq!(
            info(ContainerState::Running, Health::Healthy).status(),
            ServerStatus::Running
        );
        assert_eq!(
            info(ContainerState::Running, Health::Starting).status(),
            ServerStatus::Starting
        );
        assert_eq!(
            info(ContainerState::Exited, Health::None).status(),
            ServerStatus::Stopped
        );
        assert_eq!(
            info(ContainerState::Created, Health::None).status(),
            ServerStatus::Stopped
        );
    }

    #[test]
    fn parses_container_events() {
        let id = Uuid::from_u128(5);
        let attrs = |code: Option<&str>| {
            let mut a = FakeDocker::managed_labels(id);
            if let Some(code) = code {
                a.insert("exitCode".into(), code.into());
            }
            a
        };
        let event = |kind| ContainerEvent {
            container_id: "abc".into(),
            server_id: id,
            kind,
        };
        assert_eq!(
            parse_event("die", "abc", &attrs(Some("137"))),
            Some(event(EventKind::Die {
                exit_code: Some(137)
            }))
        );
        assert_eq!(
            parse_event("die", "abc", &attrs(None)),
            Some(event(EventKind::Die { exit_code: None }))
        );
        assert_eq!(
            parse_event("start", "abc", &attrs(None)),
            Some(event(EventKind::Start))
        );
        // Other actions, foreign containers, bad labels.
        assert_eq!(parse_event("kill", "abc", &attrs(None)), None);
        assert_eq!(parse_event("die", "abc", &HashMap::new()), None);
        let mut bad = attrs(None);
        bad.insert(LABEL_SERVER_ID.into(), "not-a-uuid".into());
        assert_eq!(parse_event("start", "abc", &bad), None);
        let mut unmanaged = attrs(None);
        unmanaged.insert(LABEL_MANAGED.into(), "false".into());
        assert_eq!(parse_event("start", "abc", &unmanaged), None);
    }

    #[test]
    fn sleeping_needs_running_container_and_marker() {
        use ServerStatus::*;
        assert_eq!(apply_sleep(Running, true), Sleeping);
        assert_eq!(apply_sleep(Running, false), Running);
        // A stale marker never makes a stopped or starting server sleep.
        for status in [Stopped, Starting, Stopping, Restarting, Paused, Missing] {
            assert_eq!(apply_sleep(status, true), status);
        }
    }

    #[tokio::test]
    async fn guard_accepts_only_matching_managed_containers() {
        let docker = FakeDocker::default();
        let server = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);

        let ok = docker.insert_container(FakeDocker::managed_labels(server));
        let g = guard(&docker, &ok, server).await.expect("managed");
        assert_eq!(g.id(), ok);

        // Labelled for a different server.
        assert!(matches!(
            guard(&docker, &ok, other).await,
            Err(DockerError::NotManaged)
        ));
        // Not managed by craftd at all.
        let foreign = docker.insert_container(HashMap::new());
        assert!(matches!(
            guard(&docker, &foreign, server).await,
            Err(DockerError::NotManaged)
        ));
        // Right server id, but craftd.managed missing or not "true".
        let mut labels = FakeDocker::managed_labels(server);
        labels.insert(LABEL_MANAGED.into(), "false".into());
        let half = docker.insert_container(labels);
        assert!(matches!(
            guard(&docker, &half, server).await,
            Err(DockerError::NotManaged)
        ));
        let mut labels = FakeDocker::managed_labels(server);
        labels.remove(LABEL_MANAGED);
        let half = docker.insert_container(labels);
        assert!(matches!(
            guard(&docker, &half, server).await,
            Err(DockerError::NotManaged)
        ));
        // Missing container.
        assert!(matches!(
            guard(&docker, "nope", server).await,
            Err(DockerError::NotFound)
        ));
    }
}
