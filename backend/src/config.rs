//! Runtime configuration from environment variables.

use std::{net::SocketAddr, path::PathBuf};

use anyhow::{bail, Context};

use crate::clientip::TrustedProxies;

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: SocketAddr,
    pub data_dir: PathBuf,
    /// `CRAFTD_HOST_DATA_DIR`: where `data_dir` is on the Docker host, if
    /// craftd itself runs in a container. Used as bind mount source.
    pub host_data_dir: Option<PathBuf>,
    pub public_url: Option<PublicUrl>,
    /// `CRAFTD_DOCKER_NETWORK`: Docker network server containers join. Set
    /// it to the network craftd itself runs in so craftd can reach the
    /// servers (player counts); the default is Docker's bridge network.
    pub docker_network: Option<String>,
    /// `CRAFTD_MAX_UPLOAD_MB`: largest file-manager upload in bytes.
    pub max_upload_bytes: u64,
    /// `CRAFTD_TRUSTED_PROXY`: reverse proxies whose `X-Forwarded-For` is trusted.
    pub trusted_proxies: TrustedProxies,
    /// `CRAFTD_BACKUP_DIR`: where backups go (default `<data_dir>/backups`).
    pub backup_dir: Option<PathBuf>,
}

/// Default for `CRAFTD_MAX_UPLOAD_MB`.
pub const DEFAULT_MAX_UPLOAD_MB: u64 = 100;
/// Upper bound for `CRAFTD_MAX_UPLOAD_MB` (10 GiB).
const MAX_UPLOAD_MB_LIMIT: u64 = 10 * 1024;

/// Where server data lives, as seen by craftd and by the Docker daemon.
#[derive(Debug, Clone)]
pub struct ServerPaths {
    /// `CRAFTD_DATA_DIR` as seen by craftd.
    pub data_dir: PathBuf,
    /// The same directory as seen by the Docker daemon (absolute).
    pub host_data_dir: PathBuf,
    /// Backup directory from `CRAFTD_BACKUP_DIR` or the default. An admin
    /// setting in the database overrides it, see `backups::target_dir`.
    pub backup_dir: PathBuf,
    /// Whether `backup_dir` was set through `CRAFTD_BACKUP_DIR`.
    pub backup_dir_from_env: bool,
}

impl ServerPaths {
    /// Resolves the host path: `CRAFTD_HOST_DATA_DIR` if set, otherwise
    /// the absolute `data_dir` (craftd runs directly on the host).
    pub fn resolve(config: &Config) -> anyhow::Result<Self> {
        let host_data_dir = match &config.host_data_dir {
            Some(dir) => dir.clone(),
            None => std::fs::canonicalize(&config.data_dir).with_context(|| {
                format!("failed to resolve data dir {}", config.data_dir.display())
            })?,
        };
        Ok(Self {
            data_dir: config.data_dir.clone(),
            host_data_dir,
            backup_dir: config
                .backup_dir
                .clone()
                .unwrap_or_else(|| config.data_dir.join("backups")),
            backup_dir_from_env: config.backup_dir.is_some(),
        })
    }

    /// Directory of one server, for craftd's own file access. Built from the
    /// UUID only, never from user input.
    pub fn server_dir(&self, id: uuid::Uuid) -> PathBuf {
        self.data_dir.join("servers").join(id.to_string())
    }

    /// The same directory on the Docker host (bind mount source).
    pub fn host_server_dir(&self, id: uuid::Uuid) -> PathBuf {
        self.host_data_dir.join("servers").join(id.to_string())
    }
}

/// The externally visible URL of the panel (`CRAFTD_PUBLIC_URL`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicUrl {
    /// `scheme://host[:port]`, lowercase, as browsers send it in `Origin`.
    pub origin: String,
    pub https: bool,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let bind = std::env::var("CRAFTD_BIND").unwrap_or_else(|_| "0.0.0.0:8080".to_string());
        let bind = bind.parse().context("invalid CRAFTD_BIND")?;
        let data_dir = std::env::var("CRAFTD_DATA_DIR").unwrap_or_else(|_| "/data".to_string());
        let host_data_dir = match std::env::var("CRAFTD_HOST_DATA_DIR") {
            Ok(v) if !v.trim().is_empty() => {
                let dir = PathBuf::from(v.trim());
                if !dir.is_absolute() {
                    bail!("CRAFTD_HOST_DATA_DIR must be an absolute path");
                }
                Some(dir)
            }
            _ => None,
        };
        let public_url = match std::env::var("CRAFTD_PUBLIC_URL") {
            Ok(v) if !v.trim().is_empty() => {
                Some(PublicUrl::parse(&v).context("invalid CRAFTD_PUBLIC_URL")?)
            }
            _ => None,
        };
        let docker_network = match std::env::var("CRAFTD_DOCKER_NETWORK") {
            Ok(v) if !v.trim().is_empty() => {
                let name = v.trim().to_string();
                if !is_network_name(&name) {
                    bail!("invalid CRAFTD_DOCKER_NETWORK");
                }
                Some(name)
            }
            _ => None,
        };
        let max_upload_mb = match std::env::var("CRAFTD_MAX_UPLOAD_MB") {
            Ok(v) if !v.trim().is_empty() => parse_upload_mb(&v)?,
            _ => DEFAULT_MAX_UPLOAD_MB,
        };
        let trusted_proxies = match std::env::var("CRAFTD_TRUSTED_PROXY") {
            Ok(v) => TrustedProxies::parse(&v).context("invalid CRAFTD_TRUSTED_PROXY")?,
            _ => TrustedProxies::default(),
        };
        let backup_dir = match std::env::var("CRAFTD_BACKUP_DIR") {
            Ok(v) if !v.trim().is_empty() => {
                let dir = PathBuf::from(v.trim());
                if !dir.is_absolute() {
                    bail!("CRAFTD_BACKUP_DIR must be an absolute path");
                }
                Some(dir)
            }
            _ => None,
        };
        Ok(Self {
            bind,
            data_dir: PathBuf::from(data_dir),
            host_data_dir,
            public_url,
            docker_network,
            max_upload_bytes: max_upload_mb * 1024 * 1024,
            trusted_proxies,
            backup_dir,
        })
    }
}

fn parse_upload_mb(raw: &str) -> anyhow::Result<u64> {
    match raw.trim().parse::<u64>() {
        Ok(mb) if (1..=MAX_UPLOAD_MB_LIMIT).contains(&mb) => Ok(mb),
        _ => bail!("CRAFTD_MAX_UPLOAD_MB must be a number from 1 to {MAX_UPLOAD_MB_LIMIT}"),
    }
}

/// Docker network names: letters, digits, `_`, `.`, `-`, starting with an
/// alphanumeric character. Also keeps `host`/`container:` modes out.
fn is_network_name(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        && !matches!(name, "host" | "none" | "bridge")
}

impl PublicUrl {
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        let raw = raw.trim().to_ascii_lowercase();
        let (https, rest) = if let Some(rest) = raw.strip_prefix("https://") {
            (true, rest)
        } else if let Some(rest) = raw.strip_prefix("http://") {
            (false, rest)
        } else {
            bail!("must start with http:// or https://");
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let valid = !authority.is_empty()
            && authority
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
        if !valid {
            bail!("invalid host");
        }
        let scheme = if https { "https" } else { "http" };
        Ok(Self {
            origin: format!("{scheme}://{authority}"),
            https,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{is_network_name, parse_upload_mb, PublicUrl};

    #[test]
    fn upload_limit() {
        assert_eq!(parse_upload_mb(" 250 ").expect("valid"), 250);
        for bad in ["0", "-1", "abc", "10241", "1.5"] {
            assert!(parse_upload_mb(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn network_names() {
        assert!(is_network_name("craftd"));
        assert!(is_network_name("my_stack-net.1"));
        for bad in ["", "host", "none", "container:abc", "-x", "a b", "a/b"] {
            assert!(!is_network_name(bad), "{bad}");
        }
    }

    #[test]
    fn parses_public_url() {
        let u = PublicUrl::parse("https://Panel.example.com/craftd/").expect("valid");
        assert_eq!(u.origin, "https://panel.example.com");
        assert!(u.https);
        let u = PublicUrl::parse("http://192.168.1.5:8080").expect("valid");
        assert_eq!(u.origin, "http://192.168.1.5:8080");
        assert!(!u.https);
        assert!(PublicUrl::parse("ftp://x").is_err());
        assert!(PublicUrl::parse("https://user@host").is_err());
        assert!(PublicUrl::parse("https://").is_err());
    }
}
