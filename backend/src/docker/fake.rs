//! In-memory [`DockerApi`] for tests (no daemon needed).

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};

use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::Notify;
use uuid::Uuid;

use super::{
    ContainerInfo, ContainerSpec, ContainerState, ContainerStats, DockerApi, DockerError, Health,
    Managed, LABEL_MANAGED, LABEL_SERVER_ID,
};

#[derive(Default)]
pub struct FakeDocker {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    next_id: u32,
    containers: HashMap<String, ContainerInfo>,
    /// Environment of created containers, by id.
    envs: HashMap<String, Vec<String>>,
    /// Operations in order, e.g. `start <id>`.
    calls: Vec<String>,
    pulled: Vec<String>,
    stats: HashMap<String, ContainerStats>,
    /// Image pulls wait for a permit while this is set.
    pull_gate: Option<Arc<Notify>>,
    /// `ensure_image` fails while this is set.
    fail_pulls: bool,
}

impl FakeDocker {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn managed_labels(server_id: Uuid) -> HashMap<String, String> {
        HashMap::from([
            (LABEL_MANAGED.to_string(), "true".to_string()),
            (LABEL_SERVER_ID.to_string(), server_id.to_string()),
        ])
    }

    /// Adds a stopped container with `labels` and returns its id.
    pub fn insert_container(&self, labels: HashMap<String, String>) -> String {
        let mut inner = self.lock();
        inner.next_id += 1;
        let id = format!("{:064x}", inner.next_id);
        inner.containers.insert(
            id.clone(),
            ContainerInfo {
                id: id.clone(),
                labels,
                state: ContainerState::Created,
                health: Health::None,
                ip: None,
            },
        );
        id
    }

    /// Sets the raw state and health of a container.
    pub fn set_container_state(&self, id: &str, state: ContainerState, health: Health) {
        if let Some(info) = self.lock().containers.get_mut(id) {
            info.state = state;
            info.health = health;
        }
    }

    pub fn set_stats(&self, id: &str, stats: ContainerStats) {
        self.lock().stats.insert(id.to_string(), stats);
    }

    /// Makes image pulls block until the returned handle is notified.
    pub fn gate_pulls(&self) -> Arc<Notify> {
        let gate = Arc::new(Notify::new());
        self.lock().pull_gate = Some(gate.clone());
        gate
    }

    pub fn fail_pulls(&self) {
        self.lock().fail_pulls = true;
    }

    pub fn calls(&self) -> Vec<String> {
        self.lock().calls.clone()
    }

    pub fn env(&self, id: &str) -> Vec<String> {
        self.lock().envs.get(id).cloned().unwrap_or_default()
    }

    pub fn exists(&self, id: &str) -> bool {
        self.lock().containers.contains_key(id)
    }

    pub fn pulled(&self) -> Vec<String> {
        self.lock().pulled.clone()
    }

    fn set_state(&self, op: &str, c: &Managed, state: ContainerState) -> Result<(), DockerError> {
        let mut inner = self.lock();
        inner.calls.push(format!("{op} {}", c.id()));
        let info = inner
            .containers
            .get_mut(c.id())
            .ok_or(DockerError::NotFound)?;
        info.state = state;
        Ok(())
    }
}

#[async_trait]
impl DockerApi for FakeDocker {
    async fn inspect(&self, container: &str) -> Result<Option<ContainerInfo>, DockerError> {
        Ok(self.lock().containers.get(container).cloned())
    }

    async fn ensure_image(&self, image: &str) -> Result<(), DockerError> {
        let (gate, fail) = {
            let inner = self.lock();
            (inner.pull_gate.clone(), inner.fail_pulls)
        };
        if let Some(gate) = gate {
            gate.notified().await;
        }
        if fail {
            return Err(DockerError::Other("pull failed".to_string()));
        }
        self.lock().pulled.push(image.to_string());
        Ok(())
    }

    async fn create(&self, spec: &ContainerSpec) -> Result<String, DockerError> {
        let id = self.insert_container(spec.labels());
        let mut inner = self.lock();
        inner.envs.insert(id.clone(), spec.env.clone());
        inner.calls.push(format!("create {id}"));
        Ok(id)
    }

    async fn start(&self, c: &Managed) -> Result<(), DockerError> {
        self.set_state("start", c, ContainerState::Running)
    }

    async fn stop(&self, c: &Managed) -> Result<(), DockerError> {
        self.set_state("stop", c, ContainerState::Exited)
    }

    async fn restart(&self, c: &Managed) -> Result<(), DockerError> {
        self.set_state("restart", c, ContainerState::Running)
    }

    async fn kill(&self, c: &Managed) -> Result<(), DockerError> {
        self.set_state("kill", c, ContainerState::Exited)
    }

    async fn stats(&self, c: &Managed) -> Result<ContainerStats, DockerError> {
        self.lock()
            .stats
            .get(c.id())
            .copied()
            .ok_or_else(|| DockerError::Other("no stats".to_string()))
    }

    async fn remove(&self, c: &Managed) -> Result<(), DockerError> {
        let mut inner = self.lock();
        inner.calls.push(format!("remove {}", c.id()));
        inner.containers.remove(c.id());
        Ok(())
    }
}
