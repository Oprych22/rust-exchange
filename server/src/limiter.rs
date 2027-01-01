//! Decides whether someone may do something again yet. It knows nothing about the web, only the time it is given.
//!
//! Known as a token bucket. C#: `TokenBucketRateLimiter`.

use std::time::{Duration, Instant};

/// Allows `most` at once, then one more every `every`.
pub struct Limiter {
    most: u32,
    every: Duration,
    /// How many may be used right now.
    left: u32,
    /// When the last one came back. The next comes back `every` after this.
    refilled: Instant,
}

impl Limiter {
    /// Starts full, with `most` saved up. One more is added every `every`, never past `most`.
    pub fn new(most: u32, every: Duration, now: Instant) -> Self {
        Self {
            most,
            every,
            left: most,
            refilled: now,
        }
    }

    /// Uses one up if there is one. `false` means not yet.
    pub fn allow(&mut self, now: Instant) -> bool {
        self.refill(now);
        if self.left == 0 {
            return false;
        }
        self.left -= 1;
        true
    }

    /// Whether nothing has been used that has not come back.
    pub fn is_full(&mut self, now: Instant) -> bool {
        self.refill(now);
        self.left == self.most
    }

    /// Works out what has come back since last time, so that nothing has to run in between.
    fn refill(&mut self, now: Instant) {
        // Nothing, if `now` is earlier: two pages can ask in a different order than they looked at the clock.
        let waited = now.saturating_duration_since(self.refilled);
        let back = waited.as_nanos() / self.every.as_nanos();
        let missing = self.most - self.left;
        if back >= u128::from(missing) {
            self.left = self.most;
            // While it is full no time is saved up: the first wait starts when one is used.
            self.refilled = self.refilled.max(now);
        } else {
            // Fewer than are missing, so it fits.
            let back = back as u32;
            self.left += back;
            // By whole steps and not to `now`, or asking early would start the wait again.
            self.refilled += self.every * back;
        }
    }
}
