//! A sliding window counter. In memory: a restart forgets it, which is fine.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Above this many tracked keys, expired ones are swept out.
const SWEEP_AT: usize = 1024;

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

    fn try_acquire_at(&self, key: &str, now: Instant) -> bool {
        let mut hits = self.hits();
        if hits.len() >= SWEEP_AT {
            hits.retain(|_, times| {
                times
                    .back()
                    .is_some_and(|last| now.duration_since(*last) < self.window)
            });
        }
        let times = hits.entry(key.to_owned()).or_default();
        while times
            .front()
            .is_some_and(|first| now.duration_since(*first) >= self.window)
        {
            times.pop_front();
        }
        if times.len() >= self.max {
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
    fn clearing_forgets_a_key() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        assert!(limiter.try_acquire("a"));
        assert!(limiter.is_blocked("a"));
        limiter.clear("a");
        assert!(!limiter.is_blocked("a"));
    }
}
