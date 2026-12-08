//! Failed authorizations per connector: a few are free, then each new
//! attempt waits longer.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::AuthorizeOutcome;

/// Failures allowed in a row before attempts are spaced out.
const FREE_FAILURES: u32 = 3;
const FIRST_WAIT: Duration = Duration::from_secs(30);
const MAX_WAIT: Duration = Duration::from_secs(600);

#[derive(Debug, Default)]
pub struct Limiter {
    /// Connector id → (failures in a row, time of the last one).
    failures: HashMap<String, (u32, Instant)>,
}

impl Limiter {
    /// `Err(wait)` while connector `id` must not try again.
    pub fn check(&self, id: &str, now: Instant) -> Result<(), Duration> {
        let Some(&(count, last)) = self.failures.get(id) else {
            return Ok(());
        };
        if count < FREE_FAILURES {
            return Ok(());
        }
        let wait = backoff(count);
        let elapsed = now.saturating_duration_since(last);
        if elapsed >= wait {
            Ok(())
        } else {
            Err(wait - elapsed)
        }
    }

    /// Count the outcome of an attempt. Success clears the count; a cancel
    /// or a refused attempt does not count.
    pub fn record(&mut self, id: &str, outcome: &AuthorizeOutcome, now: Instant) {
        match outcome {
            AuthorizeOutcome::Authorized => {
                self.failures.remove(id);
            }
            AuthorizeOutcome::Cancelled | AuthorizeOutcome::Limited { .. } => {}
            AuthorizeOutcome::TimedOut
            | AuthorizeOutcome::Rejected
            | AuthorizeOutcome::Refused { .. }
            | AuthorizeOutcome::NoRegistration
            | AuthorizeOutcome::Failed => {
                let entry = self.failures.entry(id.to_owned()).or_insert((0, now));
                *entry = (entry.0.saturating_add(1), now);
            }
        }
    }
}

/// The wait after `count` failures in a row: 30 s after the third,
/// doubling, at most 10 minutes.
fn backoff(count: u32) -> Duration {
    let doublings = count.saturating_sub(FREE_FAILURES).min(5);
    (FIRST_WAIT * 2u32.pow(doublings)).min(MAX_WAIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_failures_are_free_then_attempts_wait() {
        let mut limiter = Limiter::default();
        let start = Instant::now();
        for _ in 0..3 {
            assert!(limiter.check("c1", start).is_ok());
            limiter.record("c1", &AuthorizeOutcome::Rejected, start);
        }
        assert_eq!(limiter.check("c1", start), Err(Duration::from_secs(30)));
        assert!(limiter.check("c2", start).is_ok());
        let later = start + Duration::from_secs(30);
        assert!(limiter.check("c1", later).is_ok());
        limiter.record("c1", &AuthorizeOutcome::TimedOut, later);
        assert_eq!(limiter.check("c1", later), Err(Duration::from_secs(60)));
    }

    #[test]
    fn the_wait_is_capped() {
        assert_eq!(backoff(3), Duration::from_secs(30));
        assert_eq!(backoff(6), Duration::from_secs(240));
        assert_eq!(backoff(40), MAX_WAIT);
    }

    #[test]
    fn success_clears_and_cancel_does_not_count() {
        let mut limiter = Limiter::default();
        let now = Instant::now();
        for _ in 0..5 {
            limiter.record("c1", &AuthorizeOutcome::Cancelled, now);
        }
        assert!(limiter.check("c1", now).is_ok());
        for _ in 0..3 {
            limiter.record("c1", &AuthorizeOutcome::Failed, now);
        }
        assert!(limiter.check("c1", now).is_err());
        limiter.record("c1", &AuthorizeOutcome::Authorized, now);
        assert!(limiter.check("c1", now).is_ok());
    }
}
