//! Runtime configuration from environment variables.

use std::{net::SocketAddr, path::PathBuf};

use anyhow::{bail, Context};

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: SocketAddr,
    pub data_dir: PathBuf,
    pub public_url: Option<PublicUrl>,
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
        let public_url = match std::env::var("CRAFTD_PUBLIC_URL") {
            Ok(v) if !v.trim().is_empty() => {
                Some(PublicUrl::parse(&v).context("invalid CRAFTD_PUBLIC_URL")?)
            }
            _ => None,
        };
        Ok(Self {
            bind,
            data_dir: PathBuf::from(data_dir),
            public_url,
        })
    }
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
    use super::PublicUrl;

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
