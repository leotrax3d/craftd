//! Minecraft "server list ping" (status protocol), used for the player count.
//!
//! A ping is a short TCP connection that asks the server for its status. It
//! needs no credentials and no RCON. Note that a connection to a server that
//! autopause has suspended **wakes it up**, so callers must only ping
//! servers that are awake (see [`crate::docker::SLEEP_MARKER`]).

use std::{net::SocketAddr, time::Duration};

use serde::Deserialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

/// Upper bound for the whole exchange (connect, write, read).
pub const TIMEOUT: Duration = Duration::from_secs(2);
/// Status responses carry the favicon and mod lists; refuse anything huge.
const MAX_PACKET: usize = 256 * 1024;
/// Protocol version sent in the handshake (1.8). Servers answer status
/// requests regardless of the protocol version.
const PROTOCOL: i32 = 47;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Players {
    pub online: u32,
    pub max: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum PingError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("timed out")]
    Timeout,
    #[error("invalid response: {0}")]
    Protocol(&'static str),
}

#[derive(Deserialize)]
struct Status {
    players: StatusPlayers,
}

#[derive(Deserialize)]
struct StatusPlayers {
    online: u32,
    max: u32,
}

/// Pings the first of `addrs` that answers.
pub async fn ping_any(addrs: &[SocketAddr]) -> Option<Players> {
    for addr in addrs {
        match ping(*addr).await {
            Ok(players) => return Some(players),
            Err(e) => tracing::debug!(%addr, "server ping failed: {e}"),
        }
    }
    None
}

pub async fn ping(addr: SocketAddr) -> Result<Players, PingError> {
    tokio::time::timeout(TIMEOUT, ping_inner(addr))
        .await
        .map_err(|_| PingError::Timeout)?
}

async fn ping_inner(addr: SocketAddr) -> Result<Players, PingError> {
    let mut stream = TcpStream::connect(addr).await?;
    stream.set_nodelay(true)?;

    let mut handshake = Vec::new();
    write_varint(&mut handshake, 0); // packet id
    write_varint(&mut handshake, PROTOCOL);
    write_string(&mut handshake, "craftd");
    handshake.extend_from_slice(&addr.port().to_be_bytes());
    write_varint(&mut handshake, 1); // next state: status

    let mut request = Vec::new();
    stream.write_all(&frame(&handshake)).await?;
    write_varint(&mut request, 0); // status request, no payload
    stream.write_all(&frame(&request)).await?;

    let len = read_varint(&mut stream).await?;
    let len = usize::try_from(len).map_err(|_| PingError::Protocol("negative length"))?;
    if len == 0 || len > MAX_PACKET {
        return Err(PingError::Protocol("bad packet length"));
    }
    let mut packet = vec![0u8; len];
    stream.read_exact(&mut packet).await?;
    parse_status(&packet)
}

/// Parses a status response packet (without its length prefix).
fn parse_status(packet: &[u8]) -> Result<Players, PingError> {
    let mut cursor = packet;
    if take_varint(&mut cursor)? != 0 {
        return Err(PingError::Protocol("unexpected packet id"));
    }
    let json_len = usize::try_from(take_varint(&mut cursor)?)
        .map_err(|_| PingError::Protocol("negative string length"))?;
    let json = cursor
        .get(..json_len)
        .ok_or(PingError::Protocol("truncated string"))?;
    let status: Status =
        serde_json::from_slice(json).map_err(|_| PingError::Protocol("invalid status json"))?;
    Ok(Players {
        online: status.players.online,
        max: status.players.max,
    })
}

fn frame(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 5);
    // Frames are tiny, the cast cannot truncate.
    write_varint(&mut out, body.len() as i32);
    out.extend_from_slice(body);
    out
}

fn write_varint(out: &mut Vec<u8>, value: i32) {
    let mut v = value as u32;
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    write_varint(out, s.len() as i32);
    out.extend_from_slice(s.as_bytes());
}

async fn read_varint(stream: &mut TcpStream) -> Result<i32, PingError> {
    let mut value = 0u32;
    for i in 0..5 {
        let byte = stream.read_u8().await?;
        value |= u32::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return Ok(value as i32);
        }
    }
    Err(PingError::Protocol("varint too long"))
}

fn take_varint(cursor: &mut &[u8]) -> Result<i32, PingError> {
    let mut value = 0u32;
    for i in 0..5 {
        let (&byte, rest) = cursor
            .split_first()
            .ok_or(PingError::Protocol("truncated varint"))?;
        *cursor = rest;
        value |= u32::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return Ok(value as i32);
        }
    }
    Err(PingError::Protocol("varint too long"))
}

/// A fake Minecraft server for tests.
#[cfg(test)]
pub mod testing {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    use super::*;
    use tokio::net::TcpListener;

    pub fn status_packet(json: &str) -> Vec<u8> {
        let mut body = Vec::new();
        write_varint(&mut body, 0);
        write_string(&mut body, json);
        frame(&body)
    }

    /// A server on `listener` answering every status request with `json`;
    /// the counter holds the number of accepted connections.
    pub fn serve_status(listener: TcpListener, json: &str) -> Arc<AtomicUsize> {
        let connections = Arc::new(AtomicUsize::new(0));
        let counter = connections.clone();
        let response = status_packet(json);
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                counter.fetch_add(1, Ordering::SeqCst);
                let response = response.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 64];
                    let _ = stream.read(&mut buf).await;
                    let _ = stream.write_all(&response).await;
                    let _ = stream.flush().await;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                });
            }
        });
        connections
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    use super::testing::status_packet;

    /// A fake server that reads the request and writes `response`.
    async fn serve(response: Vec<u8>) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            // Handshake and status request.
            let mut buf = [0u8; 64];
            let _ = stream.read(&mut buf).await;
            let _ = stream.write_all(&response).await;
            let _ = stream.flush().await;
            // Keep the connection open so the client sees the data first.
            tokio::time::sleep(Duration::from_millis(200)).await;
        });
        addr
    }

    #[test]
    fn varints_roundtrip() {
        for v in [0, 1, 127, 128, 255, 25565, 2_097_151, i32::MAX, -1] {
            let mut buf = Vec::new();
            write_varint(&mut buf, v);
            let mut cursor = buf.as_slice();
            assert_eq!(take_varint(&mut cursor).expect("varint"), v);
            assert!(cursor.is_empty());
        }
        let mut too_long: &[u8] = &[0x80; 6];
        assert!(take_varint(&mut too_long).is_err());
    }

    #[tokio::test]
    async fn reads_player_counts() {
        let json = r#"{"version":{"name":"1.21.4","protocol":769},"players":{"max":20,"online":3,"sample":[]},"description":{"text":"hi"}}"#;
        let addr = serve(status_packet(json)).await;
        assert_eq!(
            ping(addr).await.expect("ping"),
            Players { online: 3, max: 20 }
        );
    }

    #[tokio::test]
    async fn rejects_garbage_and_oversized_responses() {
        // Not JSON.
        let addr = serve(status_packet("nope")).await;
        assert!(matches!(ping(addr).await, Err(PingError::Protocol(_))));
        // Wrong packet id.
        let mut body = Vec::new();
        write_varint(&mut body, 5);
        write_string(&mut body, "{}");
        let addr = serve(frame(&body)).await;
        assert!(matches!(ping(addr).await, Err(PingError::Protocol(_))));
        // Announces a packet bigger than allowed.
        let mut huge = Vec::new();
        write_varint(&mut huge, (MAX_PACKET + 1) as i32);
        let addr = serve(huge).await;
        assert!(matches!(ping(addr).await, Err(PingError::Protocol(_))));
        // Nothing listening: ping_any yields None.
        let closed = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let closed_addr = closed.local_addr().expect("addr");
        drop(closed);
        assert_eq!(ping_any(&[closed_addr]).await, None);
    }

    #[tokio::test]
    async fn ping_any_falls_back_to_next_address() {
        let closed = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let closed_addr = closed.local_addr().expect("addr");
        drop(closed);
        let json = r#"{"players":{"max":5,"online":0}}"#;
        let addr = serve(status_packet(json)).await;
        assert_eq!(
            ping_any(&[closed_addr, addr]).await,
            Some(Players { online: 0, max: 5 })
        );
    }
}
