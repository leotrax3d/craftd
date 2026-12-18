//! Login throttling: a rate limit per client IP (governor, GCRA) and a
//! temporary lockout per username after repeated failures.
//!
//! The lockout is tracked by username whether or not the account exists, so
//! a locked response does not reveal which usernames are real. State is kept
//! in memory (bounded in size) and resets when craftd restarts.

use std::{
    collections::HashMap,
    net::IpAddr,
    num::NonZeroU32,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use governor::{
    clock::{Clock, DefaultClock},
    DefaultKeyedRateLimiter, Quota, RateLimiter,
};

/// Burst of login attempts allowed per IP (or IPv6 /64) ...
pub const IP_MAX_ATTEMPTS: u32 = 10;
/// ... after which one more attempt is allowed per this interval.
pub const IP_REFILL: Duration = Duration::from_secs(30);
/// Consecutive failures after which a username is locked.
pub const ACCOUNT_MAX_FAILURES: u32 = 5;
pub const ACCOUNT_LOCK: Duration = Duration::from_secs(15 * 60);
/// Upper bound for tracked entries; stale ones are pruned beyond this.
const MAX_ENTRIES: usize = 10_000;

pub struct LoginLimiter {
    ips: DefaultKeyedRateLimiter<IpAddr>,
    accounts: Mutex<HashMap<String, Failures>>,
}

struct Failures {
    count: u32,
    last: Instant,
    locked_until: Option<Instant>,
}

impl Default for LoginLimiter {
    fn default() -> Self {
        let burst = NonZeroU32::new(IP_MAX_ATTEMPTS).unwrap_or(NonZeroU32::MIN);
        let quota = Quota::with_period(IP_REFILL)
            .unwrap_or_else(|| Quota::per_minute(NonZeroU32::MIN))
            .allow_burst(burst);
        Self {
            ips: RateLimiter::keyed(quota),
            accounts: Mutex::default(),
        }
    }
}

impl LoginLimiter {
    fn accounts(&self) -> MutexGuard<'_, HashMap<String, Failures>> {
        // A poisoned lock only means another thread panicked mid-update;
        // the counters are still usable.
        self.accounts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Counts a login attempt from `ip`. Returns the time to wait if the IP
    /// has exceeded its budget.
    pub fn hit_ip(&self, ip: IpAddr) -> Result<(), Duration> {
        if self.ips.len() >= MAX_ENTRIES {
            self.ips.retain_recent();
        }
        self.ips
            .check_key(&bucket(ip))
            .map_err(|not_until| not_until.wait_time_from(DefaultClock::default().now()))
    }

    /// Returns the remaining lock time if `username` is locked.
    pub fn check_account(&self, username: &str) -> Result<(), Duration> {
        let now = Instant::now();
        match self.accounts().get(username).and_then(|f| f.locked_until) {
            Some(until) if until > now => Err(until - now),
            _ => Ok(()),
        }
    }

    pub fn record_failure(&self, username: &str) {
        let now = Instant::now();
        let mut accounts = self.accounts();
        if accounts.len() >= MAX_ENTRIES {
            accounts.retain(|_, f| now.duration_since(f.last) < ACCOUNT_LOCK);
        }
        let f = accounts.entry(username.to_string()).or_insert(Failures {
            count: 0,
            last: now,
            locked_until: None,
        });
        // Failures older than the lock duration (or an expired lock) start over.
        if now.duration_since(f.last) >= ACCOUNT_LOCK || f.locked_until.is_some_and(|u| u <= now) {
            f.count = 0;
            f.locked_until = None;
        }
        f.count += 1;
        f.last = now;
        if f.count >= ACCOUNT_MAX_FAILURES {
            f.locked_until = Some(now + ACCOUNT_LOCK);
        }
    }

    pub fn record_success(&self, username: &str) {
        self.accounts().remove(username);
    }
}

/// IPv6 clients usually control a whole /64, so they share one bucket.
fn bucket(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let s = v6.segments();
                IpAddr::from([s[0], s[1], s[2], s[3], 0, 0, 0, 0])
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_limit() {
        let l = LoginLimiter::default();
        let ip: IpAddr = "10.0.0.1".parse().expect("ip");
        for _ in 0..IP_MAX_ATTEMPTS {
            assert!(l.hit_ip(ip).is_ok());
        }
        let wait = l.hit_ip(ip).expect_err("limited");
        assert!(wait > Duration::ZERO && wait <= IP_REFILL);
        assert!(l.hit_ip("10.0.0.2".parse().expect("ip")).is_ok());
    }

    #[test]
    fn ipv6_shares_slash_64() {
        let a: IpAddr = "2001:db8::1".parse().expect("ip");
        let b: IpAddr = "2001:db8::ffff:2".parse().expect("ip");
        assert_eq!(bucket(a), bucket(b));
    }

    #[test]
    fn account_lockout_and_reset() {
        let l = LoginLimiter::default();
        for _ in 0..ACCOUNT_MAX_FAILURES - 1 {
            l.record_failure("bob");
        }
        assert!(l.check_account("bob").is_ok());
        l.record_failure("bob");
        assert!(l.check_account("bob").is_err());
        assert!(l.check_account("alice").is_ok());
        l.record_success("bob");
        assert!(l.check_account("bob").is_ok());
    }
}
