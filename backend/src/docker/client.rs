//! [`DockerApi`] implementation on top of bollard.

use std::collections::HashMap;

use async_trait::async_trait;
use bollard::{
    errors::Error as BollardError,
    models::{
        ContainerCreateBody, ContainerStateStatusEnum, HealthStatusEnum, HostConfig,
        HostConfigLogConfig, PortBinding, RestartPolicy, RestartPolicyNameEnum,
    },
    query_parameters::{
        CreateContainerOptions, CreateImageOptions, KillContainerOptions, RemoveContainerOptions,
        RestartContainerOptions, StopContainerOptions,
    },
    Docker,
};
use futures_util::StreamExt;

use super::{
    ContainerInfo, ContainerSpec, ContainerState, DockerApi, DockerError, Health, Managed,
    MINECRAFT_PORT, STOP_TIMEOUT_SECS,
};

/// Docker client. Connects lazily, using `DOCKER_HOST` or the local socket.
#[derive(Clone)]
pub struct BollardDocker {
    docker: Docker,
}

impl BollardDocker {
    pub fn connect() -> anyhow::Result<Self> {
        Ok(Self {
            docker: Docker::connect_with_defaults()?,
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
        Ok(Some(ContainerInfo {
            id: res.id.unwrap_or_default(),
            labels: res.config.and_then(|c| c.labels).unwrap_or_default(),
            state: status,
            health,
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
            restart_policy: Some(RestartPolicy {
                name: Some(RestartPolicyNameEnum::UNLESS_STOPPED),
                maximum_retry_count: None,
            }),
            // Autopause uses knockd to wake the server, which needs raw
            // sockets (not granted by every runtime by default).
            cap_add: spec.autopause.then(|| vec!["NET_RAW".to_string()]),
            security_opt: Some(vec!["no-new-privileges:true".to_string()]),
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

    async fn kill(&self, c: &Managed) -> Result<(), DockerError> {
        self.docker
            .kill_container(c.id(), None::<KillContainerOptions>)
            .await
            .map_err(map_err)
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
    use super::image_parts;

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
