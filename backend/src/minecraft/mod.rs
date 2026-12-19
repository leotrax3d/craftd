//! Minecraft-specific helpers: the server list ping and Mojang's version
//! manifest.

pub mod ping;
pub mod versions;

use std::{sync::Arc, time::Duration};

const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// HTTPS-only client for Mojang's public APIs (no redirects, short timeout).
pub fn http_agent() -> ureq::Agent {
    http_agent_with(concat!("craftd/", env!("CARGO_PKG_VERSION")), FETCH_TIMEOUT)
}

/// Like [`http_agent`], with its own `User-Agent` and total timeout.
pub fn http_agent_with(user_agent: &str, timeout: Duration) -> ureq::Agent {
    // The deprecation is about missing post-quantum key exchange, which
    // does not matter for downloading a public manifest.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(provider)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(timeout))
        .user_agent(user_agent)
        .build()
        .into()
}

pub mod nbt;
pub mod terrain;
