//! [`DockerApi`] implementation on top of bollard.

use std::collections::HashMap;

use async_trait::async_trait;
use bollard::{
    errors::Error as BollardError,
    models::{
        ContainerCreateBody, ContainerStateStatusEnum, ContainerUpdateBody, HealthStatusEnum,
        HostConfig, HostConfigLogConfig, PortBinding, RestartPolicy, RestartPolicyNameEnum,
    },
    query_parameters::{
        CreateContainerOptions, CreateImageOptions, EventsOptionsBuilder, KillContainerOptions,
        LogsOptionsBuilder, RemoveContainerOptions, RenameContainerOptionsBuilder,
        RestartContainerOptions, StatsOptionsBuilder, StopContainerOptions,
    },
    Docker,
};
use futures_util::StreamExt;

use super::{
    parse_event, ContainerInfo, ContainerSpec, ContainerState, ContainerStats, DockerApi,
    DockerError, EventStream, Health, LogStream, Managed, LABEL_MANAGED, MINECRAFT_PORT,
    STOP_TIMEOUT_SECS,
};

/// Docker client. Connects lazily, using `DOCKER_HOST` or the local socket.
#[derive(Clone)]
pub struct BollardDocker {
    docker: Docker,
    /// Docker network new server containers join (`CRAFTD_DOCKER_NETWORK`).
    /// `None` uses Docker's default bridge network.
    network: Option<String>,
}

impl BollardDocker {
    pub fn connect(network: Option<String>) -> anyhow::Result<Self> {
        Ok(Self {
            docker: Docker::connect_with_defaults()?,
            network,
        })
    }

    /// Checks that the daemon is reachable.
    pub async fn ping(&self) -> Result<(), DockerError> {
        self.docker.ping().await.map(|_| ()).map_err(map_err)
    }
}

fn map_err(e: BollardError) -> DockerError {
    match e {
        BollardError::DockerResponseServerError {
            status_code: 404, ..
        } => DockerError::NotFound,
        BollardError::DockerResponseServerError {
            status_code: 409,
            message,
        } => DockerError::Conflict(message),
        other => DockerError::Other(other.to_string()),
    }
}

/// The container's address on `preferred`, or on any network.
fn container_ip(
    networks: &HashMap<String, bollard::models::EndpointSettings>,
    preferred: Option<&str>,
) -> Option<std::net::IpAddr> {
    let ip_of = |e: &bollard::models::EndpointSettings| {
        e.ip_address
            .as_deref()
            .and_then(|ip| ip.parse::<std::net::IpAddr>().ok())
    };
    if let Some(ip) = preferred.and_then(|n| networks.get(n)).and_then(ip_of) {
        return Some(ip);
    }
    // Deterministic choice if several networks are attached.
    let mut names: Vec<&String> = networks.keys().collect();
    names.sort();
    names.into_iter().find_map(|n| ip_of(&networks[n]))
}

fn image_parts(image: &str) -> (&str, &str) {
    // `repo[:tag]`; a `:` before the last `/` belongs to a registry port.
    match image.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => (repo, tag),
        _ => (image, "latest"),
    }
}

#[async_trait]
impl DockerApi for BollardDocker {
    async fn inspect(&self, container: &str) -> Result<Option<ContainerInfo>, DockerError> {
        let res = match self.docker.inspect_container(container, None).await {
            Ok(res) => res,
            Err(e) => {
                return match map_err(e) {
                    DockerError::NotFound => Ok(None),
                    e => Err(e),
                }
            }
        };
        let state = res.state.unwrap_or_default();
        let status = match state.status {
            Some(ContainerStateStatusEnum::CREATED) => ContainerState::Created,
            Some(ContainerStateStatusEnum::RUNNING) => ContainerState::Running,
            Some(ContainerStateStatusEnum::PAUSED) => ContainerState::Paused,
            Some(ContainerStateStatusEnum::RESTARTING) => ContainerState::Restarting,
            Some(ContainerStateStatusEnum::REMOVING) => ContainerState::Removing,
            Some(ContainerStateStatusEnum::EXITED) => ContainerState::Exited,
            Some(ContainerStateStatusEnum::DEAD) => ContainerState::Dead,
            _ => ContainerState::Unknown,
        };
        let health = match state.health.and_then(|h| h.status) {
            Some(HealthStatusEnum::STARTING) => Health::Starting,
            Some(HealthStatusEnum::HEALTHY) => Health::Healthy,
            Some(HealthStatusEnum::UNHEALTHY) => Health::Unhealthy,
            _ => Health::None,
        };
        let ip = res
            .network_settings
            .and_then(|n| n.networks)
            .and_then(|nets| container_ip(&nets, self.network.as_deref()));
        Ok(Some(ContainerInfo {
            id: res.id.unwrap_or_default(),
            labels: res.config.and_then(|c| c.labels).unwrap_or_default(),
            state: status,
            health,
            ip,
            auto_restart: res
                .host_config
                .and_then(|h| h.restart_policy)
                .and_then(|p| p.name)
                .is_some_and(|n| {
                    !matches!(n, RestartPolicyNameEnum::EMPTY | RestartPolicyNameEnum::NO)
                }),
        }))
    }

    async fn ensure_image(&self, image: &str) -> Result<(), DockerError> {
        match self
            .docker
            .inspect_image(
                image,
                None::<bollard::query_parameters::InspectImageOptions>,
            )
            .await
        {
            Ok(_) => return Ok(()),
            Err(e) => match map_err(e) {
                DockerError::NotFound => {}
                e => return Err(e),
            },
        }
        tracing::info!(image, "pulling image");
        let (repo, tag) = image_parts(image);
        let options = CreateImageOptions {
            from_image: Some(repo.to_string()),
            tag: Some(tag.to_string()),
            ..Default::default()
        };
        let mut stream = self.docker.create_image(Some(options), None, None);
        while let Some(item) = stream.next().await {
            item.map_err(map_err)?;
        }
        tracing::info!(image, "image pulled");
        Ok(())
    }

    async fn create(&self, spec: &ContainerSpec) -> Result<String, DockerError> {
        let port_key = format!("{MINECRAFT_PORT}/tcp");
        let port_bindings = HashMap::from([(
            port_key.clone(),
            Some(vec![PortBinding {
                host_ip: None,
                host_port: Some(spec.host_port.to_string()),
            }]),
        )]);
        let bind = format!("{}:/data", spec.bind_source.display());
        let host_config = HostConfig {
            binds: Some(vec![bind]),
            port_bindings: Some(port_bindings),
            memory: Some(spec.memory_bytes),
            // No swap on top of the memory limit.
            memory_swap: Some(spec.memory_bytes),
            // craftd restarts crashed servers itself (with a limit); Docker's
            // own policy would restart them forever.
            restart_policy: Some(RestartPolicy {
                name: Some(RestartPolicyNameEnum::NO),
                maximum_retry_count: None,
            }),
            // See ContainerSpec::cap_add and ::no_new_privileges for why
            // autopause needs NET_RAW and cannot use no-new-privileges.
            cap_add: Some(spec.cap_add().into_iter().map(String::from).collect())
                .filter(|caps: &Vec<String>| !caps.is_empty()),
            network_mode: self.network.clone(),
            security_opt: spec
                .no_new_privileges()
                .then(|| vec!["no-new-privileges:true".to_string()]),
            // Keep container logs from filling the disk.
            log_config: Some(HostConfigLogConfig {
                typ: Some("json-file".to_string()),
                config: Some(HashMap::from([
                    ("max-size".to_string(), "10m".to_string()),
                    ("max-file".to_string(), "3".to_string()),
                ])),
            }),
            ..Default::default()
        };
        let body = ContainerCreateBody {
            image: Some(spec.image.to_string()),
            env: Some(spec.env.clone()),
            labels: Some(spec.labels()),
            exposed_ports: Some(vec![port_key]),
            stop_timeout: Some(STOP_TIMEOUT_SECS),
            // The console is attached later via RCON / attach.
            tty: Some(true),
            open_stdin: Some(true),
            host_config: Some(host_config),
            ..Default::default()
        };
        let options = CreateContainerOptions {
            name: Some(spec.container_name()),
            ..Default::default()
        };
        let res = self
            .docker
            .create_container(Some(options), body)
            .await
            .map_err(map_err)?;
        Ok(res.id)
    }

    async fn start(&self, c: &Managed) -> Result<(), DockerError> {
        self.docker
            .start_container(c.id(), None)
            .await
            .map(|_| ())
            .map_err(map_err)
    }

    async fn stop(&self, c: &Managed) -> Result<(), DockerError> {
        let options = StopContainerOptions {
            t: Some(STOP_TIMEOUT_SECS as i32),
            signal: None,
        };
        self.docker
            .stop_container(c.id(), Some(options))
            .await
            .map(|_| ())
            .map_err(map_err)
    }

    async fn restart(&self, c: &Managed) -> Result<(), DockerError> {
        let options = RestartContainerOptions {
            t: Some(STOP_TIMEOUT_SECS as i32),
            signal: None,
        };
        self.docker
            .restart_container(c.id(), Some(options))
            .await
            .map_err(map_err)
    }

    async fn rename(&self, c: &Managed, new_name: &str) -> Result<(), DockerError> {
        let options = RenameContainerOptionsBuilder::new().name(new_name).build();
        self.docker
            .rename_container(c.id(), options)
            .await
            .map_err(map_err)
    }

    async fn kill(&self, c: &Managed) -> Result<(), DockerError> {
        self.docker
            .kill_container(c.id(), None::<KillContainerOptions>)
            .await
            .map_err(map_err)
    }

    async fn stats(&self, c: &Managed) -> Result<ContainerStats, DockerError> {
        let options = StatsOptionsBuilder::new()
            .stream(false)
            .one_shot(true)
            .build();
        let mut stream = self.docker.stats(c.id(), Some(options));
        let sample = match stream.next().await {
            Some(Ok(sample)) => sample,
            Some(Err(e)) => return Err(map_err(e)),
            None => return Err(DockerError::Other("empty stats response".to_string())),
        };
        let networks: Vec<_> = sample.networks.iter().flat_map(|n| n.values()).collect();
        let memory = sample.memory_stats.unwrap_or_default();
        let usage = memory.usage.unwrap_or_default();
        // Like `docker stats`: page cache that can be reclaimed does not
        // count (`inactive_file` on cgroup v2, `total_inactive_file` on v1).
        let cache = memory
            .stats
            .as_ref()
            .and_then(|s| {
                s.get("inactive_file")
                    .or_else(|| s.get("total_inactive_file"))
            })
            .copied()
            .unwrap_or_default();
        Ok(ContainerStats {
            cpu_total_ns: sample
                .cpu_stats
                .and_then(|c| c.cpu_usage)
                .and_then(|u| u.total_usage)
                .unwrap_or_default(),
            memory_used_bytes: usage.saturating_sub(cache),
            memory_limit_bytes: memory.limit.unwrap_or_default(),
            net_rx_bytes: networks.iter().filter_map(|n| n.rx_bytes).sum(),
            net_tx_bytes: networks.iter().filter_map(|n| n.tx_bytes).sum(),
        })
    }

    fn logs(&self, c: &Managed, tail: usize) -> LogStream {
        let options = LogsOptionsBuilder::new()
            .follow(true)
            .stdout(true)
            .stderr(true)
            .tail(&tail.to_string())
            .build();
        self.docker
            .logs(c.id(), Some(options))
            .map(|chunk| {
                chunk
                    .map(|out| String::from_utf8_lossy(&out.into_bytes()).into_owned())
                    .map_err(map_err)
            })
            .boxed()
    }

    async fn disable_auto_restart(&self, c: &Managed) -> Result<(), DockerError> {
        let body = ContainerUpdateBody {
            restart_policy: Some(RestartPolicy {
                name: Some(RestartPolicyNameEnum::NO),
                maximum_retry_count: None,
            }),
            ..Default::default()
        };
        self.docker
            .update_container(c.id(), body)
            .await
            .map_err(map_err)
    }

    fn events(&self) -> EventStream {
        let filters = HashMap::from([
            ("type", vec!["container".to_string()]),
            ("event", vec!["die".to_string(), "start".to_string()]),
            ("label", vec![format!("{LABEL_MANAGED}=true")]),
        ]);
        let options = EventsOptionsBuilder::new().filters(&filters).build();
        self.docker
            .events(Some(options))
            .filter_map(|item| async move {
                match item {
                    Ok(msg) => {
                        let actor = msg.actor?;
                        parse_event(
                            msg.action.as_deref()?,
                            actor.id.as_deref()?,
                            &actor.attributes.unwrap_or_default(),
                        )
                        .map(Ok)
                    }
                    Err(e) => Some(Err(map_err(e))),
                }
            })
            .boxed()
    }

    async fn remove(&self, c: &Managed) -> Result<(), DockerError> {
        let options = RemoveContainerOptions {
            force: true,
            v: true,
            link: false,
        };
        self.docker
            .remove_container(c.id(), Some(options))
            .await
            .map_err(map_err)
    }
}

#[cfg(test)]
mod tests {
    use super::{container_ip, image_parts};
    use bollard::models::EndpointSettings;
    use std::collections::HashMap;

    #[test]
    fn picks_container_ip() {
        let net = |ip: &str| EndpointSettings {
            ip_address: Some(ip.to_string()),
            ..Default::default()
        };
        let nets = HashMap::from([
            ("bridge".to_string(), net("172.17.0.2")),
            ("craftd".to_string(), net("172.20.0.5")),
            ("none".to_string(), net("")),
        ]);
        assert_eq!(
            container_ip(&nets, Some("craftd")),
            Some("172.20.0.5".parse().expect("ip"))
        );
        // Unknown preferred network: fall back to the first by name.
        assert_eq!(
            container_ip(&nets, Some("other")),
            Some("172.17.0.2".parse().expect("ip"))
        );
        assert_eq!(container_ip(&HashMap::new(), None), None);
    }

    #[test]
    fn splits_image_reference() {
        assert_eq!(
            image_parts("itzg/minecraft-server:latest"),
            ("itzg/minecraft-server", "latest")
        );
        assert_eq!(
            image_parts("itzg/minecraft-server"),
            ("itzg/minecraft-server", "latest")
        );
        assert_eq!(
            image_parts("registry:5000/mc"),
            ("registry:5000/mc", "latest")
        );
        assert_eq!(image_parts("registry:5000/mc:1"), ("registry:5000/mc", "1"));
    }
}
