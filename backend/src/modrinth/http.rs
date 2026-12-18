//! The blocking HTTP layer. [`Transport`] is a trait so tests can serve
//! canned responses; [`UreqTransport`] is the real thing.

use std::{
    io::{Read, Write},
    time::Duration,
};

use super::{ModrinthError, DEFAULT_BACKOFF, MAX_BACKOFF, USER_AGENT};

const API_TIMEOUT: Duration = Duration::from_secs(15);
/// Downloads can be large and the server slow (Raspberry Pi).
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);

/// GETs a URL and streams the body into `out`. Blocking: call it from
/// `spawn_blocking`. URL allowlists are enforced by the caller
/// ([`super::Client`]), before the transport sees the URL.
pub trait Transport: Send + Sync {
    /// Errors: [`ModrinthError::NotFound`] for 404, [`ModrinthError::RateLimited`]
    /// for 429, [`ModrinthError::Http`] for other statuses, and
    /// [`ModrinthError::TooLarge`] if `out` fails with
    /// [`std::io::ErrorKind::FileTooLarge`].
    fn get(&self, url: &str, max_bytes: u64, out: &mut dyn Write) -> Result<(), ModrinthError>;
}

pub struct UreqTransport {
    api: ureq::Agent,
    download: ureq::Agent,
}

impl UreqTransport {
    pub fn new() -> Self {
        Self {
            api: crate::minecraft::http_agent_with(USER_AGENT, API_TIMEOUT),
            download: crate::minecraft::http_agent_with(USER_AGENT, DOWNLOAD_TIMEOUT),
        }
    }
}

impl Transport for UreqTransport {
    fn get(&self, url: &str, max_bytes: u64, out: &mut dyn Write) -> Result<(), ModrinthError> {
        let agent = if url.starts_with(super::API_BASE) {
            &self.api
        } else {
            &self.download
        };
        let mut res = agent
            .get(url)
            .config()
            .http_status_as_error(false)
            .build()
            .call()
            .map_err(|e| ModrinthError::Network(e.to_string()))?;
        let status = res.status().as_u16();
        match status {
            200 => {}
            404 => return Err(ModrinthError::NotFound),
            429 => {
                let wait = res
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse::<u64>().ok())
                    .map_or(DEFAULT_BACKOFF, Duration::from_secs)
                    .min(MAX_BACKOFF);
                return Err(ModrinthError::RateLimited(wait.as_secs().max(1)));
            }
            other => return Err(ModrinthError::Http(other)),
        }
        // The writer enforces `max_bytes`; the reader limit is a backstop.
        let mut body = res
            .body_mut()
            .with_config()
            .limit(max_bytes.saturating_add(1024))
            .reader();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = body
                .read(&mut buf)
                .map_err(|e| ModrinthError::Network(e.to_string()))?;
            if n == 0 {
                return Ok(());
            }
            out.write_all(&buf[..n]).map_err(|e| {
                if e.kind() == std::io::ErrorKind::FileTooLarge {
                    ModrinthError::TooLarge
                } else {
                    ModrinthError::Io(e.to_string())
                }
            })?;
        }
    }
}
