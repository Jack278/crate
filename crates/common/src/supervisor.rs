//! Decides when to restart a crashed process and when to hand the session
//! back to Explorer. The caller supplies the time, so tests need no clock.

use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Start the process again after this many milliseconds.
    RestartAfter(u64),
    /// It keeps crashing. Stop and recover.
    GiveUp,
}

/// Allows a limited number of crashes inside a sliding window.
#[derive(Debug, Clone)]
pub struct RestartPolicy {
    max_crashes: usize,
    window_ms: u64,
    crashes: VecDeque<u64>,
}

impl RestartPolicy {
    pub fn new(max_crashes: usize, window_ms: u64) -> Self {
        Self {
            max_crashes,
            window_ms,
            crashes: VecDeque::new(),
        }
    }

    /// Record a crash. The first restart is immediate, later ones back off.
    pub fn on_crash(&mut self, now_ms: u64) -> Decision {
        while let Some(&oldest) = self.crashes.front() {
            if now_ms.saturating_sub(oldest) < self.window_ms {
                break;
            }
            self.crashes.pop_front();
        }
        self.crashes.push_back(now_ms);
        let recent = self.crashes.len();
        if recent > self.max_crashes {
            return Decision::GiveUp;
        }
        Decision::RestartAfter(match recent {
            1 => 0,
            n => 250u64 << (n - 2).min(4),
        })
    }
}

impl Default for RestartPolicy {
    /// Four crashes a minute are tolerated. The fifth triggers recovery.
    fn default() -> Self {
        Self::new(4, 60_000)
    }
}

/// How many sign-ins in a row may fail before Explorer is restored.
pub const MAX_FAILED_STARTS: u32 = 2;

/// True when the start about to happen should be a recovery instead.
/// `failed_starts` is the number of earlier starts that never became healthy.
pub fn should_recover(failed_starts: u32) -> bool {
    failed_starts >= MAX_FAILED_STARTS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_restart_is_immediate_then_backs_off() {
        let mut p = RestartPolicy::default();
        assert_eq!(p.on_crash(0), Decision::RestartAfter(0));
        assert_eq!(p.on_crash(10), Decision::RestartAfter(250));
        assert_eq!(p.on_crash(20), Decision::RestartAfter(500));
        assert_eq!(p.on_crash(30), Decision::RestartAfter(1000));
        assert_eq!(p.on_crash(40), Decision::GiveUp);
    }

    #[test]
    fn old_crashes_are_forgotten() {
        let mut p = RestartPolicy::new(1, 1_000);
        assert_eq!(p.on_crash(0), Decision::RestartAfter(0));
        assert_eq!(p.on_crash(1_000), Decision::RestartAfter(0));
        assert_eq!(p.on_crash(1_500), Decision::GiveUp);
    }

    #[test]
    fn backoff_is_capped() {
        let mut p = RestartPolicy::new(100, u64::MAX);
        let last = (0..50).map(|t| p.on_crash(t)).last();
        assert_eq!(last, Some(Decision::RestartAfter(4_000)));
    }

    #[test]
    fn third_failed_sign_in_recovers() {
        assert!(!should_recover(0));
        assert!(!should_recover(1));
        assert!(should_recover(2));
    }
}
