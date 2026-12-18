//! Minimal client for the Source RCON protocol, as spoken by Minecraft.
//!
//! # Why our own client
//!
//! The protocol is a few dozen lines, and the available crates either pull in
//! another async runtime or expose no limits (response size, timeouts). This
//! module keeps both under craftd's control and is generic over the stream,
//! so it is tested against an in-memory server.
//!
//! # Protocol
//!
//! Every packet is `length: i32le | id: i32le | type: i32le | body | 0 | 0`,
//! where `length` counts everything after itself. Types: `3` login, `2` run
//! command (`2` is also the login reply), `0` command output.
//!
//! Minecraft answers a command with type-0 packets carrying the command's
//! id. Output longer than [`CHUNK`] (4096) bytes is split into several
//! packets; the last one is the only one shorter than [`CHUNK`] (the protocol
//! has no end marker). [`RconClient::exec`] therefore finishes after the
//! first reply packet that is shorter than [`CHUNK`], and after a full-size
//! one waits up to [`CONTINUATION`] for a follow-up. It deliberately sends
//! nothing but the command: a "sentinel" packet of an unknown type makes
//! recent Minecraft versions close the connection, which defeated the pool
//! (two connections per command in the server log).
//!
//! Callers do not connect themselves: they go through [`RconPool`], which
//! keeps one connection per server (see [`pool`]).
//!
//! # Safety
//!
//! Outgoing bodies, incoming packets and the collected output are all
//! bounded, and every exchange has a timeout. The password is never stored in
//! the client, logged, or included in an error.

use std::time::Duration;

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};

/// Port the itzg image runs RCON on inside the container.
pub const PORT: u16 = 25575;
/// Largest body Minecraft accepts from a client.
pub const MAX_BODY_OUT: usize = 1446;
/// Largest packet (everything after the length) accepted from the server.
/// Minecraft sends bodies of at most 4096 bytes.
pub const MAX_PACKET_IN: usize = 8192;
/// Output collected from one command; the rest is dropped.
pub const MAX_OUTPUT: usize = 64 * 1024;
/// Connect and login timeout.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Timeout for one command including its complete output.
pub const EXEC_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest command in bytes (below [`MAX_BODY_OUT`] with room to spare).
pub const MAX_COMMAND_BYTES: usize = 1000;

const TYPE_RESPONSE: i32 = 0;
const TYPE_COMMAND: i32 = 2;
const TYPE_LOGIN: i32 = 3;
/// Minecraft splits command output into packets of at most this many bytes.
const CHUNK: usize = 4096;
/// How long to wait for another packet after a full-size one.
const CONTINUATION: Duration = Duration::from_millis(150);
/// Smallest valid length field: id + type + two terminating zeros.
const MIN_PACKET: usize = 10;

#[derive(Debug, thiserror::Error)]
pub enum RconError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("timed out")]
    Timeout,
    /// The server rejected the password.
    #[error("authentication failed")]
    AuthFailed,
    #[error("protocol error: {0}")]
    Protocol(&'static str),
    #[error("command too long")]
    TooLong,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub id: i32,
    pub kind: i32,
    pub body: Vec<u8>,
}

impl Packet {
    /// Wire format. Fails if the body exceeds [`MAX_BODY_OUT`].
    pub fn encode(&self) -> Result<Vec<u8>, RconError> {
        if self.body.len() > MAX_BODY_OUT {
            return Err(RconError::TooLong);
        }
        Ok(self.to_bytes())
    }

    /// Wire format without the size limit (a server may send larger bodies).
    fn to_bytes(&self) -> Vec<u8> {
        // Callers bound the body, so this cannot overflow an i32.
        let length = (MIN_PACKET + self.body.len()) as i32;
        let mut out = Vec::with_capacity(4 + MIN_PACKET + self.body.len());
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&self.id.to_le_bytes());
        out.extend_from_slice(&self.kind.to_le_bytes());
        out.extend_from_slice(&self.body);
        out.extend_from_slice(&[0, 0]);
        out
    }

    /// Parses the part of a packet after the length field.
    pub fn decode(payload: &[u8]) -> Result<Self, RconError> {
        if payload.len() < MIN_PACKET {
            return Err(RconError::Protocol("packet too short"));
        }
        let (head, rest) = payload.split_at(8);
        let (body, end) = rest.split_at(rest.len() - 2);
        if end != [0, 0] {
            return Err(RconError::Protocol("missing terminator"));
        }
        let int = |b: &[u8]| i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        Ok(Self {
            id: int(&head[..4]),
            kind: int(&head[4..]),
            body: body.to_vec(),
        })
    }
}

/// Reads one packet. The length is validated before anything is allocated.
pub async fn read_packet<R: AsyncRead + Unpin>(r: &mut R) -> Result<Packet, RconError> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = usize::try_from(i32::from_le_bytes(len))
        .map_err(|_| RconError::Protocol("negative length"))?;
    if !(MIN_PACKET..=MAX_PACKET_IN).contains(&len) {
        return Err(RconError::Protocol("bad packet length"));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload).await?;
    Packet::decode(&payload)
}

/// Output of one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// Formatting codes (`§a`) removed.
    pub text: String,
    /// More than [`MAX_OUTPUT`] bytes were produced; the rest was dropped.
    pub truncated: bool,
}

#[derive(Debug)]
pub struct RconClient<S> {
    stream: S,
    next_id: i32,
}

impl<S: AsyncRead + AsyncWrite + Unpin> RconClient<S> {
    /// Logs in on an established connection.
    pub async fn login(stream: S, password: &str) -> Result<Self, RconError> {
        let mut client = Self { stream, next_id: 1 };
        let id = client.take_id();
        client.send(id, TYPE_LOGIN, password.as_bytes()).await?;
        // Some servers send an empty output packet before the reply.
        loop {
            let reply = read_packet(&mut client.stream).await?;
            if reply.kind != TYPE_COMMAND {
                continue;
            }
            return if reply.id == id {
                Ok(client)
            } else if reply.id == -1 {
                Err(RconError::AuthFailed)
            } else {
                Err(RconError::Protocol("unexpected login reply"))
            };
        }
    }

    fn take_id(&mut self) -> i32 {
        let id = self.next_id;
        // Ids are only compared within one exchange; stay positive.
        self.next_id = if id >= i32::MAX - 2 { 1 } else { id + 1 };
        id
    }

    async fn send(&mut self, id: i32, kind: i32, body: &[u8]) -> Result<(), RconError> {
        let packet = Packet {
            id,
            kind,
            body: body.to_vec(),
        };
        self.stream.write_all(&packet.encode()?).await?;
        Ok(())
    }

    /// Runs `command` and collects its complete output within
    /// [`EXEC_TIMEOUT`]. The caller must validate the command (see
    /// [`validate_command`]). After an error the connection must not be
    /// reused.
    #[cfg(test)]
    pub async fn exec(&mut self, command: &str) -> Result<Output, RconError> {
        self.exec_within(command, EXEC_TIMEOUT).await
    }

    /// Like [`Self::exec`] with a custom timeout, for commands that
    /// legitimately take long (`save-all flush` on a big world).
    pub async fn exec_within(
        &mut self,
        command: &str,
        limit: Duration,
    ) -> Result<Output, RconError> {
        timeout(limit, self.exec_inner(command))
            .await
            .map_err(|_| RconError::Timeout)?
    }

    async fn exec_inner(&mut self, command: &str) -> Result<Output, RconError> {
        let id = self.take_id();
        self.send(id, TYPE_COMMAND, command.as_bytes()).await?;

        let mut raw: Vec<u8> = Vec::new();
        let mut truncated = false;
        let mut first = true;
        loop {
            let packet = if first {
                read_packet(&mut self.stream).await?
            } else {
                // More output may follow a full-size packet; if nothing
                // arrives shortly, the output was exactly that long.
                match timeout(CONTINUATION, read_packet(&mut self.stream)).await {
                    Ok(p) => p?,
                    Err(_) => break,
                }
            };
            if packet.id != id || packet.kind != TYPE_RESPONSE {
                continue;
            }
            first = false;
            let room = MAX_OUTPUT.saturating_sub(raw.len());
            if packet.body.len() > room {
                truncated = true;
            }
            raw.extend_from_slice(&packet.body[..packet.body.len().min(room)]);
            if packet.body.len() < CHUNK {
                break;
            }
        }
        Ok(Output {
            text: strip_formatting(&String::from_utf8_lossy(&raw)),
            truncated,
        })
    }
}

/// Removes Minecraft formatting codes (`§` plus one character).
pub fn strip_formatting(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("command is empty")]
    Empty,
    #[error("command is too long")]
    TooLong,
    #[error("command contains control characters")]
    ControlChars,
}

/// Checks a command typed by a user and returns it trimmed, without a
/// leading `/`. Rejects empty commands, anything over [`MAX_COMMAND_BYTES`]
/// and control characters (newlines would smuggle in a second command in
/// other contexts and escape sequences mangle logs).
pub fn validate_command(command: &str) -> Result<&str, CommandError> {
    if command.chars().any(char::is_control) {
        return Err(CommandError::ControlChars);
    }
    let command = command.trim();
    let command = command.strip_prefix('/').unwrap_or(command).trim_start();
    if command.is_empty() {
        return Err(CommandError::Empty);
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err(CommandError::TooLong);
    }
    Ok(command)
}

/// Whether an error means the connection died while idle (the server
/// restarted), as opposed to a failure of the command itself.
pub fn is_stale(e: &RconError) -> bool {
    use std::io::ErrorKind::*;
    matches!(
        e,
        RconError::Io(io) if matches!(io.kind(), UnexpectedEof | ConnectionReset | BrokenPipe | ConnectionAborted)
    )
}

pub mod pool;
pub use pool::{RconPool, Target};

#[cfg(test)]
mod tests;
