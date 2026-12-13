//! Brute-force throttle for `POST /api/login`.
//!
//! Failed logins are counted in a sliding window, per username and globally.
//! Once either budget is spent, further attempts are refused with 429 *before*
//! any argon2 work, so a flood costs the server almost nothing and can't be
//! used to guess passwords at speed. Existing sessions are unaffected — only
//! new sign-ins wait out the window.
//!
//! Deliberately not keyed by client IP: behind a reverse proxy every request
//! shares the proxy's address, and forwarded-for headers are client-forgeable
//! unless the proxy is known to overwrite them. Username + global needs no
//! such trust. In-memory on purpose: a restart resets it, which is fine.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Sliding window the budgets apply over.
pub const WINDOW: Duration = Duration::from_secs(15 * 60);
/// Failures allowed per username per window.
pub const PER_USER: usize = 10;
/// Failures allowed across all usernames per window (covers spraying many
/// usernames).
pub const GLOBAL: usize = 50;

#[derive(Default)]
pub struct LoginThrottle {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    per_user: HashMap<String, VecDeque<Instant>>,
    global: VecDeque<Instant>,
}

fn prune(q: &mut VecDeque<Instant>, now: Instant) {
    while q.front().is_some_and(|t| now.duration_since(*t) >= WINDOW) {
        q.pop_front();
    }
}

fn key(username: &str) -> String {
    username.trim().to_lowercase()
}

impl LoginThrottle {
    /// `Some(retry_after)` if this attempt must be refused without checking
    /// the password.
    pub fn check(&self, username: &str, now: Instant) -> Option<Duration> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        prune(&mut inner.global, now);
        let k = key(username);
        let user_q = inner.per_user.entry(k.clone()).or_default();
        prune(user_q, now);
        let user_full = user_q.len() >= PER_USER;
        let user_oldest = user_q.front().copied();
        if user_q.is_empty() {
            inner.per_user.remove(&k);
        }
        let retry = |oldest: Option<Instant>| {
            oldest.map_or(WINDOW, |t| WINDOW.saturating_sub(now.duration_since(t)))
        };
        if inner.global.len() >= GLOBAL {
            return Some(retry(inner.global.front().copied()));
        }
        user_full.then(|| retry(user_oldest))
    }

    pub fn record_failure(&self, username: &str, now: Instant) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.global.push_back(now);
        inner.per_user.entry(key(username)).or_default().push_back(now);
        // Bound memory against a spray of distinct usernames: drop expired
        // entries whenever the map grows large.
        if inner.per_user.len() > 1024 {
            inner.per_user.retain(|_, q| {
                prune(q, now);
                !q.is_empty()
            });
        }
    }

    /// A correct password clears that username's failures (not the global
    /// count — a spray elsewhere keeps counting).
    pub fn record_success(&self, username: &str) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.per_user.remove(&key(username));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_a_username_after_its_budget_then_releases() {
        let t = LoginThrottle::default();
        let t0 = Instant::now();
        for _ in 0..PER_USER {
            assert!(t.check("Alice", t0).is_none());
            t.record_failure("alice ", t0);
        }
        let wait = t.check("ALICE", t0).expect("locked");
        assert!(wait <= WINDOW);
        // Other users are unaffected.
        assert!(t.check("bob", t0).is_none());
        // The window slides off.
        assert!(t.check("alice", t0 + WINDOW).is_none());
    }

    #[test]
    fn success_clears_the_username_budget() {
        let t = LoginThrottle::default();
        let t0 = Instant::now();
        for _ in 0..PER_USER - 1 {
            t.record_failure("alice", t0);
        }
        t.record_success("alice");
        t.record_failure("alice", t0);
        assert!(t.check("alice", t0).is_none());
    }

    #[test]
    fn global_budget_stops_username_spraying() {
        let t = LoginThrottle::default();
        let t0 = Instant::now();
        for i in 0..GLOBAL {
            t.record_failure(&format!("user{i}"), t0);
        }
        assert!(t.check("someone-new", t0).is_some());
        assert!(t.check("someone-new", t0 + WINDOW).is_none());
    }
}
