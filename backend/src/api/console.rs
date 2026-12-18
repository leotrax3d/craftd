//! Live console: `GET /api/v1/ws/servers/{id}/console` (WebSocket).
//!
//! # Access
//!
//! - The session cookie authenticates the upgrade request, and its `Origin`
//!   header must match the panel's origin (browsers do not protect
//!   WebSockets against cross-site connections, so this is the CSRF check
//!   for them). A missing or foreign `Origin` is rejected with 403.
//! - [`Permission::View`] is needed to connect and read the log.
//!   [`Permission::Console`] additionally allows sending commands. Both are
//!   re-checked every heartbeat and before each command, so revoking access
//!   takes effect on open connections.
//!
//! # Protocol
//!
//! JSON text frames, see [`ConsoleServerMessage`] and [`ConsoleClientMessage`].
//! On connect the server sends `ready`, then the last [`LOG_TAIL`] log lines
//! and everything after them as `log` messages. When the container stops it
//! sends `end` and closes the socket.
//!
//! # Sleeping servers (autopause)
//!
//! - Opening the console never wakes a server: logs come from the Docker
//!   log API, not from the Minecraft process.
//! - Sending a command **does** wake a sleeping server: craftd connects to
//!   the Minecraft port (which resumes it, like a player joining), waits up
//!   to [`WAKE_TIMEOUT`] for it to resume, and then runs the command. The
//!   client gets a `notice: waking` first. It sleeps again after the usual
//!   autopause timeout.
//!
//! # Limits
//!
//! Incoming frames are capped, commands are validated (see
//! [`rcon::validate_command`]) and rate limited per connection
//! ([`CommandLimiter`]), one command runs at a time, log lines are
//! truncated, sends to a client that stopped reading time out, and idle
//! connections are closed after missed heartbeats.

use std::{
    future::Future,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    time::{Duration, Instant},
};

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::HeaderMap,
    response::Response,
};
use futures_util::{future::OptionFuture, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::{net::TcpStream, time::timeout};
use ts_rs::TS;
use uuid::Uuid;

use super::{ApiPath, ClientIp};
use crate::{
    auth::{
        extract::CurrentUser,
        middleware::origin_allowed,
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        servers::ServerRecord,
        users::User,
    },
    docker::{LogStream, Managed, ServerStatus},
    error::ApiError,
    live,
    minecraft::ping,
    rcon::{self, RconClient, RconError},
    state::SharedState,
};

/// Log lines sent when connecting.
const LOG_TAIL: usize = 300;
/// Longer log lines are cut (in characters).
const MAX_LINE_CHARS: usize = 4096;
/// Largest frame accepted from a client.
const MAX_CLIENT_MESSAGE: usize = 8 * 1024;
const HEARTBEAT: Duration = Duration::from_secs(20);
/// A client that sent nothing (not even a pong) for this long is gone.
const IDLE_TIMEOUT: Duration = Duration::from_secs(75);
/// A client that does not accept a message for this long is dropped.
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a command waits for a sleeping server to resume.
const WAKE_TIMEOUT: Duration = Duration::from_secs(60);
/// Commands allowed in a burst, and the time to earn one more.
const BURST: u32 = 5;
const REFILL: Duration = Duration::from_millis(500);

/// Messages from the server to the browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ConsoleServerMessage {
    /// Sent first. `can_send` tells whether commands are accepted.
    Ready {
        can_send: bool,
    },
    /// New log lines (history first, then live).
    Log {
        lines: Vec<String>,
    },
    /// Result of a command.
    Output {
        text: String,
        truncated: bool,
    },
    Notice {
        code: ConsoleNotice,
    },
    Error {
        code: ConsoleError,
    },
    /// The log stream ended and the socket is about to close.
    End {
        reason: ConsoleEnd,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ConsoleNotice {
    /// The server was asleep and is being resumed for the command.
    Waking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ConsoleError {
    /// The user may not send commands.
    Forbidden,
    InvalidMessage,
    /// Empty, too long or containing control characters.
    InvalidCommand,
    RateLimited,
    /// Another command is still running.
    Busy,
    /// The server is not running.
    NotRunning,
    /// The sleeping server did not resume in time.
    WakeFailed,
    /// RCON is unreachable (server still starting, RCON disabled, ...).
    RconUnavailable,
    RconAuthFailed,
    Timeout,
    /// craftd could not process the command (container missing, internal error).
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ConsoleEnd {
    /// The container stopped.
    Stopped,
    /// The container does not exist.
    Missing,
    /// The user lost access to the server.
    Revoked,
}

/// Messages from the browser to the server.
#[derive(Debug, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ConsoleClientMessage {
    Command { command: String },
}

/// Token bucket: [`BURST`] commands at once, then one per [`REFILL`].
pub struct CommandLimiter {
    tokens: f64,
    last: Instant,
}

impl CommandLimiter {
    pub fn new(now: Instant) -> Self {
        Self {
            tokens: f64::from(BURST),
            last: now,
        }
    }

    pub fn allow(&mut self, now: Instant) -> bool {
        let earned = now.saturating_duration_since(self.last).as_secs_f64() / REFILL.as_secs_f64();
        self.tokens = (self.tokens + earned).min(f64::from(BURST));
        self.last = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

pub async fn connect(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
    login: tower_sessions::Session,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    if !origin_allowed(&state, &headers) {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "origin_mismatch",
            "request origin not allowed",
        ));
    }
    let perms = require_server_permission(&state.db, &user, id, Permission::View).await?;
    let rec = db::servers::find(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("server_not_found", "server not found"))?;
    let session = Session {
        session_key: crate::auth::store::hashed(&login.id().ok_or_else(ApiError::unauthorized)?)
            .to_string(),
        state,
        user_id: user.id,
        ip,
        id,
        rec,
        can_send: perms.contains(Permission::Console),
        limiter: CommandLimiter::new(Instant::now()),
        rcon: None,
    };
    Ok(ws
        .max_message_size(MAX_CLIENT_MESSAGE)
        .max_frame_size(MAX_CLIENT_MESSAGE)
        .on_upgrade(move |socket| session.run(socket)))
}

/// Result of a command: the RCON connection to keep (if still usable) and
/// the message for the client.
type InFlight =
    Pin<Box<dyn Future<Output = (Option<RconClient<TcpStream>>, ConsoleServerMessage)> + Send>>;

struct Session {
    session_key: String,
    state: SharedState,
    user_id: i64,
    ip: Option<IpAddr>,
    id: Uuid,
    rec: ServerRecord,
    can_send: bool,
    limiter: CommandLimiter,
    /// Kept between commands so the server does not log a new RCON client
    /// for each one. Dropped on errors and when the server was asleep.
    rcon: Option<RconClient<TcpStream>>,
}

/// Sends one message; `false` if the client is gone or too slow.
async fn send(socket: &mut WebSocket, msg: &ConsoleServerMessage) -> bool {
    let Ok(text) = serde_json::to_string(msg) else {
        return false;
    };
    matches!(
        timeout(SEND_TIMEOUT, socket.send(Message::Text(text.into()))).await,
        Ok(Ok(()))
    )
}

/// Cuts `line` to [`MAX_LINE_CHARS`] characters.
fn clip(line: &str) -> String {
    match line.char_indices().nth(MAX_LINE_CHARS) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line.to_string(),
    }
}

/// Splits a chunk of container output into lines (also handles `\r\n`).
fn split_lines(chunk: &str) -> Vec<String> {
    let mut lines: Vec<&str> = chunk
        .split('\n')
        .map(|l| l.trim_end_matches('\r'))
        .collect();
    // A trailing newline ends the last line instead of starting another.
    if chunk.ends_with('\n') {
        lines.pop();
    }
    lines.into_iter().map(clip).collect()
}

impl Session {
    async fn run(mut self, mut socket: WebSocket) {
        if !send(
            &mut socket,
            &ConsoleServerMessage::Ready {
                can_send: self.can_send,
            },
        )
        .await
        {
            return;
        }
        let (mut logs, mut container_gone) = match self.open_logs().await {
            Ok(logs) => (Some(logs), None),
            Err(end) => (None, Some(end)),
        };
        if let Some(reason) = container_gone.take() {
            send(&mut socket, &ConsoleServerMessage::End { reason }).await;
            let _ = socket.send(Message::Close(None)).await;
            return;
        }

        let mut heartbeat = tokio::time::interval(HEARTBEAT);
        heartbeat.tick().await;
        let mut last_seen = Instant::now();
        // The command being run, if any (one at a time).
        let mut inflight: Option<InFlight> = None;
        loop {
            tokio::select! {
                chunk = async {
                    match logs.as_mut() {
                        Some(l) => l.next().await,
                        None => std::future::pending().await,
                    }
                }, if logs.is_some() => {
                    match chunk {
                        Some(Ok(text)) => {
                            let lines = split_lines(&text);
                            if !lines.is_empty()
                                && !send(&mut socket, &ConsoleServerMessage::Log { lines }).await
                            {
                                return;
                            }
                        }
                        Some(Err(e)) => {
                            tracing::debug!(server = %self.id, "log stream failed: {e}");
                            self.end(&mut socket, ConsoleEnd::Stopped).await;
                            return;
                        }
                        None => {
                            // Docker closes the stream when the container stops.
                            let reason = match live::resolve_status(&self.state, self.id, &self.rec).await.0 {
                                ServerStatus::Missing => ConsoleEnd::Missing,
                                _ => ConsoleEnd::Stopped,
                            };
                            self.end(&mut socket, reason).await;
                            return;
                        }
                    }
                }
                msg = socket.recv() => {
                    last_seen = Instant::now();
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            if !self.handle_text(&mut socket, &text, &mut inflight).await {
                                return;
                            }
                        }
                        Some(Ok(Message::Binary(_))) => {
                            if !send(&mut socket, &ConsoleServerMessage::Error { code: ConsoleError::InvalidMessage }).await {
                                return;
                            }
                        }
                        // Pings are answered by axum; pongs only count as activity.
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                    }
                }
                Some((client, msg)) = OptionFuture::from(inflight.as_mut()) => {
                    inflight = None;
                    self.rcon = client;
                    if !send(&mut socket, &msg).await {
                        return;
                    }
                }
                _ = heartbeat.tick() => {
                    if last_seen.elapsed() > IDLE_TIMEOUT {
                        let _ = socket.send(Message::Close(None)).await;
                        return;
                    }
                    match self.recheck().await {
                        Some((_, perms)) => self.can_send = perms.contains(Permission::Console),
                        None => {
                            self.end(&mut socket, ConsoleEnd::Revoked).await;
                            return;
                        }
                    }
                    if timeout(SEND_TIMEOUT, socket.send(Message::Ping(Vec::new().into()))).await.is_err() {
                        return;
                    }
                }
            }
        }
    }

    async fn end(&self, socket: &mut WebSocket, reason: ConsoleEnd) {
        send(socket, &ConsoleServerMessage::End { reason }).await;
        let _ = timeout(SEND_TIMEOUT, socket.send(Message::Close(None))).await;
    }

    /// Opens the log stream of the server's container, or says why not.
    async fn open_logs(&self) -> Result<LogStream, ConsoleEnd> {
        let (status, managed) = live::resolve_status(&self.state, self.id, &self.rec).await;
        match managed {
            Some(c) => Ok(self.state.docker.logs(&c, LOG_TAIL)),
            None => {
                tracing::debug!(server = %self.id, ?status, "console without container");
                Err(ConsoleEnd::Missing)
            }
        }
    }

    /// The current user and their permissions, or `None` if they lost
    /// access to the server (or their account).
    async fn recheck(&self) -> Option<(User, crate::auth::permissions::Permissions)> {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM session_index WHERE session_key=? AND user_id=? AND expires>?)"
        ).bind(&self.session_key).bind(self.user_id).bind(db::now()).fetch_one(&self.state.db).await.ok()?;
        if !valid {
            return None;
        }
        let user = db::users::find_by_id(&self.state.db, self.user_id)
            .await
            .ok()??
            .user;
        let perms = require_server_permission(&self.state.db, &user, self.id, Permission::View)
            .await
            .ok()?;
        Some((user, perms))
    }

    /// Returns `false` if the connection should be closed.
    async fn handle_text(
        &mut self,
        socket: &mut WebSocket,
        text: &str,
        inflight: &mut Option<InFlight>,
    ) -> bool {
        let Ok(ConsoleClientMessage::Command { command }) = serde_json::from_str(text) else {
            return send(
                socket,
                &ConsoleServerMessage::Error {
                    code: ConsoleError::InvalidMessage,
                },
            )
            .await;
        };
        match self
            .start_command(socket, &command, inflight.is_some())
            .await
        {
            Ok(job) => {
                if job.is_some() {
                    *inflight = job;
                }
                true
            }
            Err(code) => send(socket, &ConsoleServerMessage::Error { code }).await,
        }
    }

    /// Checks everything, audits the command and starts running it in the
    /// background of the connection loop.
    async fn start_command(
        &mut self,
        socket: &mut WebSocket,
        raw: &str,
        busy: bool,
    ) -> Result<Option<InFlight>, ConsoleError> {
        // Permissions may have changed since connecting, so ask the database.
        let Some((user, perms)) = self.recheck().await else {
            return Err(ConsoleError::Forbidden);
        };
        self.can_send = perms.contains(Permission::Console);
        if !self.can_send {
            return Err(ConsoleError::Forbidden);
        }
        let command = rcon::validate_command(raw)
            .map_err(|_| ConsoleError::InvalidCommand)?
            .to_string();
        if busy {
            return Err(ConsoleError::Busy);
        }
        if !self.limiter.allow(Instant::now()) {
            return Err(ConsoleError::RateLimited);
        }

        let (status, managed) = live::resolve_status(&self.state, self.id, &self.rec).await;
        let managed = match (status, managed) {
            (ServerStatus::Running | ServerStatus::Starting | ServerStatus::Sleeping, Some(c)) => c,
            (ServerStatus::Missing | ServerStatus::Unknown, _) => {
                return Err(ConsoleError::Unavailable)
            }
            _ => return Err(ConsoleError::NotRunning),
        };
        let password = db::servers::rcon_password(&self.state.db, self.id)
            .await
            .map_err(|e| {
                tracing::error!("cannot read rcon password: {e}");
                ConsoleError::Unavailable
            })?
            .ok_or(ConsoleError::Unavailable)?;

        // Audit first: no record, no command. The command text is stored, the
        // password never is.
        let entry = NewEntry::new(Action::ServerConsoleCommand, self.ip)
            .actor(&user)
            .target_server(self.id, &self.rec.name)
            .details(command.clone());
        audit::record(&self.state.db, entry, db::now())
            .await
            .map_err(|e| {
                tracing::error!("cannot write audit entry: {e}");
                ConsoleError::Unavailable
            })?;

        let wake = status == ServerStatus::Sleeping;
        if wake {
            // The old connection points at a suspended process.
            self.rcon = None;
            if !send(
                socket,
                &ConsoleServerMessage::Notice {
                    code: ConsoleNotice::Waking,
                },
            )
            .await
            {
                // Client gone; the loop notices on its next receive.
                return Ok(None);
            }
        }
        let job = Job {
            state: self.state.clone(),
            id: self.id,
            rec: self.rec.clone(),
            managed,
            password,
            command,
            wake,
            client: self.rcon.take(),
        };
        Ok(Some(Box::pin(job.run())))
    }
}

/// One command, owning everything it needs so it can run next to the log
/// stream.
struct Job {
    state: SharedState,
    id: Uuid,
    rec: ServerRecord,
    managed: Managed,
    password: String,
    command: String,
    wake: bool,
    client: Option<RconClient<TcpStream>>,
}

fn rcon_error(e: &RconError) -> ConsoleError {
    match e {
        RconError::AuthFailed => ConsoleError::RconAuthFailed,
        RconError::Timeout => ConsoleError::Timeout,
        RconError::TooLong => ConsoleError::InvalidCommand,
        RconError::Io(_) | RconError::Protocol(_) => ConsoleError::RconUnavailable,
    }
}

/// The error kinds of a connection that died while idle (server restarted).
fn is_stale(e: &RconError) -> bool {
    use std::io::ErrorKind::*;
    matches!(
        e,
        RconError::Io(io) if matches!(io.kind(), UnexpectedEof | ConnectionReset | BrokenPipe | ConnectionAborted)
    )
}

impl Job {
    async fn run(mut self) -> (Option<RconClient<TcpStream>>, ConsoleServerMessage) {
        let fail = |code| (None, ConsoleServerMessage::Error { code });
        let mut client = self.client.take();
        if self.wake && !self.wake_server().await {
            return fail(ConsoleError::WakeFailed);
        }
        let Some(ip) = self.managed.ip() else {
            return fail(ConsoleError::RconUnavailable);
        };
        let addr = SocketAddr::new(ip, rcon::PORT);

        let reused = client.is_some();
        let mut result = match client.as_mut() {
            Some(c) => c.exec(&self.command).await,
            None => Err(RconError::Io(std::io::ErrorKind::NotConnected.into())),
        };
        // A kept connection can have died while idle (the server restarted):
        // connect again once instead of failing the command.
        if client.is_none() || (reused && result.as_ref().is_err_and(is_stale)) {
            match RconClient::connect(addr, &self.password).await {
                Ok(mut c) => {
                    result = c.exec(&self.command).await;
                    client = Some(c);
                }
                Err(e) => return fail(rcon_error(&e)),
            }
        }
        match result {
            Ok(out) => (
                client,
                ConsoleServerMessage::Output {
                    text: out.text,
                    truncated: out.truncated,
                },
            ),
            Err(e) => fail(rcon_error(&e)),
        }
    }

    /// Resumes the autopaused server by connecting to its Minecraft port,
    /// then waits until it is awake.
    async fn wake_server(&self) -> bool {
        let deadline = Instant::now() + WAKE_TIMEOUT;
        while Instant::now() < deadline {
            let _ = ping::ping_any(&live::ping_addrs(&self.managed, self.rec.port)).await;
            let (status, _) = live::resolve_status(&self.state, self.id, &self.rec).await;
            match status {
                ServerStatus::Sleeping => tokio::time::sleep(Duration::from_secs(1)).await,
                ServerStatus::Running | ServerStatus::Starting => return true,
                _ => return false,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_allows_burst_then_refills() {
        let t0 = Instant::now();
        let mut l = CommandLimiter::new(t0);
        for _ in 0..BURST {
            assert!(l.allow(t0));
        }
        assert!(!l.allow(t0));
        assert!(!l.allow(t0 + REFILL / 2));
        // One token per REFILL.
        assert!(l.allow(t0 + REFILL));
        assert!(!l.allow(t0 + REFILL));
        // The bucket never holds more than the burst.
        let later = t0 + Duration::from_secs(3600);
        for _ in 0..BURST {
            assert!(l.allow(later));
        }
        assert!(!l.allow(later));
    }

    #[test]
    fn splits_and_clips_log_chunks() {
        assert_eq!(split_lines("a\r\nb\n"), ["a", "b"]);
        assert_eq!(split_lines("one"), ["one"]);
        assert_eq!(split_lines("a\n\nb"), ["a", "", "b"]);
        assert_eq!(split_lines("\n"), [""]);
        assert!(split_lines("").len() == 1);
        let long = "é".repeat(MAX_LINE_CHARS + 10);
        let clipped = clip(&long);
        assert_eq!(clipped.chars().count(), MAX_LINE_CHARS + 3);
        assert!(clipped.ends_with("..."));
        assert_eq!(clip("short"), "short");
    }

    #[test]
    fn messages_serialize_as_tagged_json() {
        let json = |m: &ConsoleServerMessage| serde_json::to_value(m).expect("json");
        assert_eq!(
            json(&ConsoleServerMessage::Ready { can_send: false }),
            serde_json::json!({"type": "ready", "can_send": false})
        );
        assert_eq!(
            json(&ConsoleServerMessage::Error {
                code: ConsoleError::RateLimited
            }),
            serde_json::json!({"type": "error", "code": "rate_limited"})
        );
        assert!(serde_json::from_str::<ConsoleClientMessage>(
            r#"{"type":"command","command":"list"}"#
        )
        .is_ok());
        assert!(serde_json::from_str::<ConsoleClientMessage>(r#"{"type":"other"}"#).is_err());
    }
}
