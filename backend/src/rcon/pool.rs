//! One long-lived RCON connection per awake server.
//!
//! # Why
//!
//! Minecraft logs every RCON connection (`Thread RCON Client ... started` /
//! `shutting down`). A connection per statistics sample, per player list or
//! per console command therefore filled the server log with noise. All
//! callers share one connection per server instead.
//!
//! # Behaviour
//!
//! - **Lazy:** the connection is opened by the first command, never by
//!   craftd on its own, so nothing here can wake a sleeping server (callers
//!   only ask servers they know to be awake).
//! - **Serialized:** one command at a time per server (a mutex); a caller
//!   that cannot get its turn within its time limit gets
//!   [`RconError::Timeout`] and leaves the connection alone.
//! - **Self-healing:** a connection that died while idle (server restarted)
//!   is replaced once, transparently. After any other error the connection
//!   is dropped and the next command opens a new one. Failed attempts to
//!   connect back off ([`BACKOFF_STEPS`]) so a server that is booting is not
//!   hammered.
//! - **Closed** by [`RconPool::close`] when the server stops or falls
//!   asleep, and by [`RconPool::reap_idle`] after [`IDLE`] without use.

use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};

use async_trait::async_trait;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::Mutex,
    time::{timeout, Instant},
};
use uuid::Uuid;

use super::{is_stale, Output, RconClient, RconError, CONNECT_TIMEOUT, EXEC_TIMEOUT};

/// A connection unused for this long is closed by [`RconPool::reap_idle`].
pub const IDLE: Duration = Duration::from_secs(300);
/// Pause after the 1st, 2nd, ... failed attempt to connect; the last step
/// repeats. Short, because a person may be waiting for the console.
const BACKOFF_STEPS: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
];

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}
pub type BoxStream = Box<dyn Stream>;

/// Opens the transport; replaced in tests by an in-memory server.
#[async_trait]
pub trait Dial: Send + Sync {
    async fn dial(&self, addr: SocketAddr) -> io::Result<BoxStream>;
}

struct TcpDial;

#[async_trait]
impl Dial for TcpDial {
    async fn dial(&self, addr: SocketAddr) -> io::Result<BoxStream> {
        let stream = TcpStream::connect(addr).await?;
        stream.set_nodelay(true)?;
        Ok(Box::new(stream))
    }
}

struct Conn {
    client: RconClient<BoxStream>,
    addr: SocketAddr,
    last_used: Instant,
}

#[derive(Default)]
struct Slot {
    conn: Option<Conn>,
    /// Failed attempts to connect in a row.
    failures: u32,
    retry_at: Option<Instant>,
}

type Entry = Arc<Mutex<Slot>>;

/// Shared RCON connections, keyed by server id.
pub struct RconPool {
    dial: Arc<dyn Dial>,
    entries: StdMutex<HashMap<Uuid, Entry>>,
}

impl Default for RconPool {
    fn default() -> Self {
        Self::with_dial(Arc::new(TcpDial))
    }
}

impl RconPool {
    pub fn with_dial(dial: Arc<dyn Dial>) -> Self {
        Self {
            dial,
            entries: StdMutex::default(),
        }
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn entry(&self, id: Uuid) -> Entry {
        self.entries().entry(id).or_default().clone()
    }

    /// Runs a command with the default time limit.
    pub async fn exec(
        &self,
        id: Uuid,
        addr: SocketAddr,
        password: &str,
        command: &str,
    ) -> Result<Output, RconError> {
        self.exec_within(id, addr, password, command, EXEC_TIMEOUT)
            .await
    }

    /// Runs a command on the server's shared connection. `limit` bounds the
    /// wait for the connection's turn and the command itself (connecting
    /// has [`CONNECT_TIMEOUT`] on top). Validate the command first.
    pub async fn exec_within(
        &self,
        id: Uuid,
        addr: SocketAddr,
        password: &str,
        command: &str,
        limit: Duration,
    ) -> Result<Output, RconError> {
        let entry = self.entry(id);
        let mut slot = timeout(limit, entry.lock())
            .await
            .map_err(|_| RconError::Timeout)?;
        // The connection is taken out of the slot while in use, so a
        // cancelled call drops it instead of leaving a half-read stream.
        let mut conn = slot.conn.take().filter(|c| c.addr == addr);
        let reused = conn.is_some();
        if conn.is_none() {
            conn = Some(self.open(&mut slot, addr, password).await?);
        }
        let mut conn = conn.ok_or(RconError::Timeout)?;
        let mut result = conn.client.exec_within(command, limit).await;
        if reused && result.as_ref().is_err_and(is_stale) {
            tracing::debug!(server = %id, "RCON connection was stale, reconnecting");
            conn = self.open(&mut slot, addr, password).await?;
            result = conn.client.exec_within(command, limit).await;
        }
        let out = result?;
        conn.last_used = Instant::now();
        slot.conn = Some(conn);
        Ok(out)
    }

    async fn open(
        &self,
        slot: &mut Slot,
        addr: SocketAddr,
        password: &str,
    ) -> Result<Conn, RconError> {
        if slot.retry_at.is_some_and(|at| Instant::now() < at) {
            return Err(RconError::Io(io::ErrorKind::ConnectionRefused.into()));
        }
        let attempt = timeout(CONNECT_TIMEOUT, async {
            let stream = self.dial.dial(addr).await?;
            RconClient::login(stream, password).await
        })
        .await
        .map_err(|_| RconError::Timeout)
        .and_then(|r| r);
        match attempt {
            Ok(client) => {
                slot.failures = 0;
                slot.retry_at = None;
                Ok(Conn {
                    client,
                    addr,
                    last_used: Instant::now(),
                })
            }
            Err(e) => {
                let step = (slot.failures as usize).min(BACKOFF_STEPS.len() - 1);
                slot.failures = slot.failures.saturating_add(1);
                slot.retry_at = Some(Instant::now() + BACKOFF_STEPS[step]);
                Err(e)
            }
        }
    }

    /// Closes the server's connection and forgets its backoff. Call when
    /// the server stops, sleeps or is deleted.
    pub fn close(&self, id: Uuid) {
        self.entries().remove(&id);
    }

    /// Closes connections unused for [`IDLE`] and forgets servers that are
    /// not in `keep`. Connections in use are left alone.
    pub fn reap_idle(&self, keep: impl Fn(&Uuid) -> bool) {
        let mut entries = self.entries();
        entries.retain(|id, entry| {
            if !keep(id) {
                return false;
            }
            let Ok(mut slot) = entry.try_lock() else {
                return true;
            };
            if slot
                .conn
                .as_ref()
                .is_some_and(|c| c.last_used.elapsed() >= IDLE)
            {
                slot.conn = None;
            }
            let waiting = slot.retry_at.is_some_and(|at| Instant::now() < at);
            slot.conn.is_some() || waiting
        });
    }

    /// Whether a connection is open for the server (tests, diagnostics).
    #[cfg(test)]
    pub fn is_open(&self, id: Uuid) -> bool {
        self.entries()
            .get(&id)
            .and_then(|e| e.try_lock().ok().map(|s| s.conn.is_some()))
            .unwrap_or(false)
    }
}

/// A server's address and password bundled with the pool, so code that sends
/// several commands passes one value.
pub struct Target<'a> {
    pub pool: &'a RconPool,
    pub id: Uuid,
    pub addr: SocketAddr,
    pub password: &'a str,
}

impl Target<'_> {
    pub async fn exec_within(&self, command: &str, limit: Duration) -> Result<Output, RconError> {
        self.pool
            .exec_within(self.id, self.addr, self.password, command, limit)
            .await
    }
}

#[cfg(test)]
mod tests;
