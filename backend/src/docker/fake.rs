//! In-memory [`DockerApi`] for tests (no daemon needed).

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};

use std::sync::Arc;

use async_trait::async_trait;
use futures_util::{stream, StreamExt};
use tokio::sync::{broadcast, Notify};
use uuid::Uuid;

use super::{
    ContainerEvent, ContainerInfo, ContainerSpec, ContainerState, ContainerStats, DockerApi,
    DockerError, EventStream, Health, LogStream, Managed, LABEL_MANAGED, LABEL_SERVER_ID,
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
    /// Log lines per container, and the senders feeding followers.
    log_lines: HashMap<String, Vec<String>>,
    log_senders: HashMap<String, broadcast::Sender<String>>,
    events: Option<broadcast::Sender<ContainerEvent>>,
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
                auto_restart: false,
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

    pub fn set_ip(&self, id: &str, ip: std::net::IpAddr) {
        if let Some(info) = self.lock().containers.get_mut(id) {
            info.ip = Some(ip);
        }
    }

    /// Gives the container a Docker restart policy (like an old craftd did).
    pub fn set_auto_restart(&self, id: &str) {
        if let Some(info) = self.lock().containers.get_mut(id) {
            info.auto_restart = true;
        }
    }

    /// Makes the container look like one created by an older craftd: no
    /// config label.
    pub fn make_outdated(&self, id: &str) {
        if let Some(info) = self.lock().containers.get_mut(id) {
            info.labels.remove(super::LABEL_CONFIG);
        }
    }

    /// Delivers `event` to everyone listening to [`DockerApi::events`].
    pub fn emit(&self, event: ContainerEvent) {
        if let Some(tx) = &self.lock().events {
            let _ = tx.send(event);
        }
    }

    /// Ends all event streams, like a Docker daemon restart does.
    pub fn close_events(&self) {
        self.lock().events = None;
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

    /// Appends a log line, delivered to everyone following the logs.
    pub fn append_log(&self, id: &str, line: &str) {
        let mut inner = self.lock();
        inner
            .log_lines
            .entry(id.to_string())
            .or_default()
            .push(line.to_string());
        if let Some(tx) = inner.log_senders.get(id) {
            let _ = tx.send(line.to_string());
        }
    }

    /// Ends all log streams of the container, like a container stop does.
    pub fn close_logs(&self, id: &str) {
        self.lock().log_senders.remove(id);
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

    async fn rename(&self, c: &Managed, new_name: &str) -> Result<(), DockerError> {
        self.lock()
            .calls
            .push(format!("rename {} {new_name}", c.id()));
        Ok(())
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

    fn logs(&self, c: &Managed, tail: usize) -> LogStream {
        let mut inner = self.lock();
        inner.calls.push(format!("logs {}", c.id()));
        let lines = inner.log_lines.get(c.id()).cloned().unwrap_or_default();
        let history: Vec<_> = lines[lines.len().saturating_sub(tail)..]
            .iter()
            .cloned()
            .map(Ok)
            .collect();
        let running = inner
            .containers
            .get(c.id())
            .is_some_and(|i| i.state == ContainerState::Running);
        let rx = running.then(|| {
            inner
                .log_senders
                .entry(c.id().to_string())
                .or_insert_with(|| broadcast::channel(256).0)
                .subscribe()
        });
        let live = stream::unfold(rx, |rx| async move {
            let mut rx = rx?;
            loop {
                match rx.recv().await {
                    Ok(line) => return Some((Ok(line), Some(rx))),
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        });
        stream::iter(history).chain(live).boxed()
    }

    async fn disable_auto_restart(&self, c: &Managed) -> Result<(), DockerError> {
        let mut inner = self.lock();
        inner.calls.push(format!("disable_auto_restart {}", c.id()));
        if let Some(info) = inner.containers.get_mut(c.id()) {
            info.auto_restart = false;
        }
        Ok(())
    }

    fn events(&self) -> EventStream {
        let rx = self
            .lock()
            .events
            .get_or_insert_with(|| broadcast::channel(64).0)
            .subscribe();
        stream::unfold(rx, |mut rx| async move {
            loop {
                match rx.recv().await {
                    Ok(event) => return Some((Ok(event), rx)),
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        })
        .boxed()
    }

    async fn remove(&self, c: &Managed) -> Result<(), DockerError> {
        let mut inner = self.lock();
        inner.calls.push(format!("remove {}", c.id()));
        inner.containers.remove(c.id());
        Ok(())
    }
}
