//! What one watched thing is going through, and when somebody is told.
//! Healthy → Restarting (at most three tries) → Critical → Recovered.

/// The same problem of the same service is announced once in this many
/// seconds.
pub const COOLDOWN_SECS: u64 = 15 * 60;
pub const MAX_ATTEMPTS: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Healthy,
    Restarting(u8),
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Down,
    Critical,
    Recovered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Step {
    pub restart: bool,
    /// What changed, to be written down.
    pub change: Option<Change>,
    /// Whether the change should also reach a person.
    pub announce: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Tracker {
    phase: Phase,
    down_at: Option<u64>,
    critical_at: Option<u64>,
    /// Somebody was told of the current trouble, so they are told it ended.
    told: bool,
}

/// Whether the cooldown has passed; if so, starts it again.
fn due(last: &mut Option<u64>, now: u64) -> bool {
    if last.is_some_and(|at| now.saturating_sub(at) < COOLDOWN_SECS) {
        return false;
    }
    *last = Some(now);
    true
}

impl Tracker {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// One observation. `can_restart` is false for what is only reported.
    pub fn observe(&mut self, healthy: bool, can_restart: bool, now: u64) -> Step {
        if healthy {
            if self.phase == Phase::Healthy {
                return Step::default();
            }
            self.phase = Phase::Healthy;
            let announce = std::mem::take(&mut self.told);
            return Step {
                restart: false,
                change: Some(Change::Recovered),
                announce,
            };
        }
        let (next, change) = match self.phase {
            Phase::Healthy if can_restart => (Phase::Restarting(1), Some(Change::Down)),
            Phase::Restarting(tries) if can_restart && tries < MAX_ATTEMPTS => {
                (Phase::Restarting(tries + 1), None)
            }
            Phase::Healthy | Phase::Restarting(_) => (Phase::Critical, Some(Change::Critical)),
            Phase::Critical => (Phase::Critical, None),
        };
        self.phase = next;
        let announce = match change {
            Some(Change::Down) => due(&mut self.down_at, now),
            Some(Change::Critical) => due(&mut self.critical_at, now),
            _ => false,
        };
        self.told |= announce;
        Step {
            restart: matches!(next, Phase::Restarting(_)),
            change,
            announce,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fail(tracker: &mut Tracker, now: u64) -> Step {
        tracker.observe(false, true, now)
    }

    #[test]
    fn three_restarts_then_it_is_left_to_a_person() {
        let mut tracker = Tracker::default();
        assert_eq!(tracker.observe(true, true, 0), Step::default());
        let first = fail(&mut tracker, 0);
        assert!(first.restart && first.announce);
        assert_eq!(first.change, Some(Change::Down));
        for now in [15, 30] {
            let again = fail(&mut tracker, now);
            assert!(again.restart, "{now}");
            assert_eq!(again.change, None);
        }
        assert_eq!(tracker.phase(), Phase::Restarting(3));
        let given_up = fail(&mut tracker, 45);
        assert!(!given_up.restart && given_up.announce);
        assert_eq!(given_up.change, Some(Change::Critical));
        // Nothing more, however long it stays down.
        for now in [60, 10_000] {
            assert_eq!(fail(&mut tracker, now), Step::default());
        }
        let back = tracker.observe(true, true, 10_015);
        assert_eq!(back.change, Some(Change::Recovered));
        assert!(back.announce);
        assert_eq!(tracker.observe(true, true, 10_030), Step::default());
    }

    #[test]
    fn a_flapping_service_is_announced_once_per_cooldown() {
        let mut tracker = Tracker::default();
        assert!(fail(&mut tracker, 0).announce);
        assert!(tracker.observe(true, true, 15).announce);
        // Down again soon: written down, restarted, but nobody is woken.
        let again = fail(&mut tracker, 30);
        assert!(again.restart && !again.announce);
        assert_eq!(again.change, Some(Change::Down));
        // And so its return is not announced either.
        assert!(!tracker.observe(true, true, 45).announce);
        assert!(fail(&mut tracker, COOLDOWN_SECS).announce);
    }

    #[test]
    fn what_cannot_be_restarted_goes_straight_to_critical() {
        let mut tracker = Tracker::default();
        let step = tracker.observe(false, false, 0);
        assert!(!step.restart && step.announce);
        assert_eq!(step.change, Some(Change::Critical));
        assert_eq!(tracker.observe(false, false, 60), Step::default());
    }
}
