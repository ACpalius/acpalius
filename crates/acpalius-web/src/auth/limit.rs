//! A sliding window counter. In memory: a restart forgets it, which is fine.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Above this many tracked keys, expired ones are swept out.
const SWEEP_AT: usize = 1024;
/// And never more than this many.
const MAX_KEYS: usize = 8192;

/// What an address is counted as: an IPv6 one by its /64, which one machine
/// has all of.
pub fn address_key(address: &str) -> String {
    match address.parse() {
        Ok(std::net::IpAddr::V6(v6)) if v6.to_ipv4_mapped().is_none() => {
            let part = v6.segments();
            format!(
                "{:x}:{:x}:{:x}:{:x}::/64",
                part[0], part[1], part[2], part[3]
            )
        }
        _ => address.to_owned(),
    }
}

/// How long the second factor being set up waits for its first code.
const ENROLMENT_LIFE: Duration = Duration::from_secs(10 * 60);

/// Which sessions started setting up two-factor login, and when.
#[derive(Default)]
pub(crate) struct Enrolments(Mutex<HashMap<String, Instant>>);

impl Enrolments {
    pub fn start(&self, session: &str) {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|_, at| at.elapsed() < ENROLMENT_LIFE);
        open.insert(session.to_owned(), Instant::now());
    }

    pub fn is_open(&self, session: &str) -> bool {
        let open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        open.get(session)
            .is_some_and(|at| at.elapsed() < ENROLMENT_LIFE)
    }
}

pub struct RateLimiter {
    max: usize,
    window: Duration,
    hits: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn new(max: usize, window: Duration) -> Self {
        Self {
            max,
            window,
            hits: Mutex::new(HashMap::new()),
        }
    }

    fn hits(&self) -> MutexGuard<'_, HashMap<String, VecDeque<Instant>>> {
        self.hits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts an attempt, unless the limit is already reached. Checking and
    /// counting are one step, so parallel attempts cannot slip past.
    pub fn try_acquire(&self, key: &str) -> bool {
        self.try_acquire_at(key, Instant::now())
    }

    /// As [`try_acquire`](Self::try_acquire), for a key that many honest
    /// people share: `times` as many attempts fit.
    pub fn try_acquire_shared(&self, key: &str, times: usize) -> bool {
        self.count(key, Instant::now(), self.max.saturating_mul(times))
    }

    /// Takes back one attempt that turned out to be the owner's.
    pub fn release(&self, key: &str) {
        if let Some(times) = self.hits().get_mut(key) {
            times.pop_back();
        }
    }

    fn try_acquire_at(&self, key: &str, now: Instant) -> bool {
        self.count(key, now, self.max)
    }

    fn count(&self, key: &str, now: Instant, max: usize) -> bool {
        let mut hits = self.hits();
        if hits.len() >= SWEEP_AT {
            hits.retain(|_, times| {
                times
                    .back()
                    .is_some_and(|last| now.duration_since(*last) < self.window)
            });
        }
        // Nobody has to sign in to add a key, so their number is bounded.
        if hits.len() >= MAX_KEYS
            && !hits.contains_key(key)
            && let Some(oldest) = hits
                .iter()
                .min_by_key(|(_, times)| times.back().copied())
                .map(|(key, _)| key.clone())
        {
            hits.remove(&oldest);
        }
        let times = hits.entry(key.to_owned()).or_default();
        while times
            .front()
            .is_some_and(|first| now.duration_since(*first) >= self.window)
        {
            times.pop_front();
        }
        if times.len() >= max {
            return false;
        }
        times.push_back(now);
        true
    }

    pub fn is_blocked(&self, key: &str) -> bool {
        let now = Instant::now();
        self.hits().get(key).is_some_and(|times| {
            times
                .iter()
                .filter(|time| now.duration_since(**time) < self.window)
                .count()
                >= self.max
        })
    }

    pub fn clear(&self, key: &str) {
        self.hits().remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_slides() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert!(limiter.try_acquire_at("a", at(0)));
        assert!(limiter.try_acquire_at("a", at(30)));
        assert!(!limiter.try_acquire_at("a", at(59)));
        assert!(limiter.try_acquire_at("a", at(60)));
        assert!(limiter.try_acquire_at("b", at(59)));
    }

    #[test]
    fn a_whole_ipv6_network_is_one_address() {
        assert_eq!(
            address_key("2001:db8:1:2::1"),
            address_key("2001:db8:1:2:ffff::9")
        );
        assert_ne!(
            address_key("2001:db8:1:2::1"),
            address_key("2001:db8:1:3::1")
        );
        assert_eq!(address_key("203.0.113.7"), "203.0.113.7");
    }

    #[test]
    fn clearing_forgets_a_key() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        assert!(limiter.try_acquire("a"));
        assert!(limiter.is_blocked("a"));
        limiter.clear("a");
        assert!(!limiter.is_blocked("a"));
    }
}
