//! Client IP resolution behind trusted reverse proxies (`CRAFTD_TRUSTED_PROXY`).

use std::net::IpAddr;

use anyhow::{bail, Context};
use ipnet::IpNet;

/// Reverse proxies whose `X-Forwarded-For` header is believed. Empty by
/// default: forwarded headers are then never trusted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedProxies(Vec<IpNet>);

impl TrustedProxies {
    /// Parses a comma-separated list of IPs and CIDRs (IPv4 and IPv6).
    /// A bare IP means a single host. Empty input gives an empty list.
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        let mut nets = Vec::new();
        for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let net = if item.contains('/') {
                item.parse::<IpNet>()
                    .with_context(|| format!("invalid CIDR {item:?}"))?
            } else {
                IpNet::from(
                    item.parse::<IpAddr>()
                        .with_context(|| format!("invalid IP address {item:?}"))?,
                )
            };
            nets.push(net);
        }
        if nets.len() > 64 {
            bail!("at most 64 entries allowed");
        }
        Ok(Self(nets))
    }

    fn contains(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        self.0.iter().any(|n| n.contains(&ip))
    }

    /// The client IP for a request from `peer` carrying the given
    /// `X-Forwarded-For` header values.
    ///
    /// An untrusted peer is the client; its headers are ignored. For a
    /// trusted peer the header is read right to left, skipping trusted
    /// proxies; the first other entry is the client. A malformed or empty
    /// header, or one with only trusted entries, falls back to the peer.
    pub fn resolve<'a>(&self, peer: IpAddr, xff: impl Iterator<Item = &'a str>) -> IpAddr {
        let peer = peer.to_canonical();
        if !self.contains(peer) {
            return peer;
        }
        let entries: Vec<&str> = xff.flat_map(|v| v.split(',')).map(str::trim).collect();
        for entry in entries.into_iter().rev() {
            let Ok(ip) = entry.parse::<IpAddr>() else {
                return peer;
            };
            if !self.contains(ip) {
                return ip.to_canonical();
            }
        }
        peer
    }
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use super::TrustedProxies;

    fn ip(s: &str) -> IpAddr {
        s.parse().expect("ip")
    }

    fn resolve(trusted: &str, peer: &str, xff: &[&str]) -> IpAddr {
        TrustedProxies::parse(trusted)
            .expect("config")
            .resolve(ip(peer), xff.iter().copied())
    }

    #[test]
    fn untrusted_peer_ignores_spoofed_header() {
        assert_eq!(
            resolve("10.0.0.1", "203.0.113.9", &["1.2.3.4"]),
            ip("203.0.113.9")
        );
        // Default: nothing is trusted.
        assert_eq!(resolve("", "10.0.0.1", &["1.2.3.4"]), ip("10.0.0.1"));
    }

    #[test]
    fn trusted_peer_uses_forwarded_client() {
        assert_eq!(
            resolve("10.0.0.0/8", "10.1.2.3", &["198.51.100.7"]),
            ip("198.51.100.7")
        );
    }

    #[test]
    fn chain_takes_rightmost_untrusted_entry() {
        // Client-supplied "6.6.6.6" is left of the real client and ignored.
        let xff = ["6.6.6.6, 198.51.100.7, 10.0.0.2"];
        assert_eq!(resolve("10.0.0.0/8", "10.0.0.1", &xff), ip("198.51.100.7"));
        // Several header lines count as one list.
        let xff = ["6.6.6.6", "198.51.100.7, 10.0.0.2"];
        assert_eq!(resolve("10.0.0.0/8", "10.0.0.1", &xff), ip("198.51.100.7"));
    }

    #[test]
    fn malformed_or_empty_header_falls_back_to_peer() {
        for xff in [
            &["garbage"][..],
            &[""],
            &[],
            &["1.2.3.4, nope"],
            &["10.0.0.2"],
        ] {
            assert_eq!(
                resolve("10.0.0.0/8", "10.0.0.1", xff),
                ip("10.0.0.1"),
                "{xff:?}"
            );
        }
    }

    #[test]
    fn ipv6() {
        assert_eq!(
            resolve("fd00::/8, 127.0.0.1", "fd00::1", &["2001:db8::5, fd00::2"]),
            ip("2001:db8::5")
        );
        assert_eq!(
            resolve("fd00::/8", "2001:db8::1", &["1.2.3.4"]),
            ip("2001:db8::1")
        );
        // IPv4-mapped peer address matches an IPv4 entry.
        assert_eq!(
            resolve("127.0.0.1", "::ffff:127.0.0.1", &["1.2.3.4"]),
            ip("1.2.3.4")
        );
    }

    #[test]
    fn invalid_config_is_rejected() {
        for bad in [
            "10.0.0.0/33",
            "abc",
            "10.0.0.1, x",
            "fd00::/129",
            "1.2.3.4/",
        ] {
            assert!(TrustedProxies::parse(bad).is_err(), "{bad}");
        }
        assert!(TrustedProxies::parse(" 10.0.0.1 , fd00::/8,").is_ok());
    }
}
