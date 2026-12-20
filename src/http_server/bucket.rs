//! Rate limiting by token bucket. The current time is an argument, so tests drive buckets with
//! made-up instants and never sleep.

use std::time::{Duration, Instant};

/// A token bucket: starts full, spends one token per call, refills continuously up to its
/// capacity.
#[derive(Clone, Debug)]
pub struct TokenBucket {
    capacity: f64,
    per_sec: f64,
    tokens: f64,
    last: Option<Instant>,
}

impl TokenBucket {
    pub fn new(capacity: u32, per_sec: f64) -> Self {
        Self {
            capacity: f64::from(capacity.max(1)),
            per_sec: per_sec.max(f64::MIN_POSITIVE),
            tokens: f64::from(capacity.max(1)),
            last: None,
        }
    }

    /// Spends one token, or says how long until one is available.
    pub fn take(&mut self, now: Instant) -> Result<(), Duration> {
        if let Some(last) = self.last {
            let elapsed = now.saturating_duration_since(last).as_secs_f64();
            self.tokens = (self.tokens + elapsed * self.per_sec).min(self.capacity);
        }
        self.last = Some(now);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            Ok(())
        } else {
            let wait = (1.0 - self.tokens) / self.per_sec;
            Err(Duration::from_secs_f64(wait.min(3600.0)))
        }
    }

    /// Whether the bucket has refilled completely, so forgetting it changes nothing.
    pub fn is_full(&self, now: Instant) -> bool {
        let elapsed = self.last.map_or(f64::INFINITY, |last| {
            now.saturating_duration_since(last).as_secs_f64()
        });
        self.tokens + elapsed * self.per_sec >= self.capacity
    }
}

/// `Retry-After` for a refusal: whole seconds, rounded up, at least one.
pub fn retry_after_secs(wait: Duration) -> u64 {
    wait.as_secs_f64().ceil().max(1.0) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn a_bucket_lets_its_burst_through_then_refuses() {
        let start = t0();
        let mut bucket = TokenBucket::new(3, 1.0);
        for _ in 0..3 {
            assert!(bucket.take(start).is_ok());
        }
        let wait = bucket.take(start).unwrap_err();
        assert!(wait > Duration::from_millis(900) && wait <= Duration::from_secs(1));
    }

    #[test]
    fn a_bucket_refills_with_time_and_never_past_its_capacity() {
        let start = t0();
        let mut bucket = TokenBucket::new(2, 2.0);
        assert!(bucket.take(start).is_ok());
        assert!(bucket.take(start).is_ok());
        assert!(bucket.take(start).is_err());
        // Half a second at 2/s is one token.
        let later = start + Duration::from_millis(500);
        assert!(bucket.take(later).is_ok());
        assert!(bucket.take(later).is_err());
        // A long idle spell refills to the capacity and no further.
        let much_later = start + Duration::from_secs(3600);
        assert!(bucket.take(much_later).is_ok());
        assert!(bucket.take(much_later).is_ok());
        assert!(bucket.take(much_later).is_err());
    }

    #[test]
    fn a_clock_that_goes_backwards_does_not_refill_or_panic() {
        let start = t0();
        let mut bucket = TokenBucket::new(1, 1.0);
        assert!(bucket.take(start + Duration::from_secs(10)).is_ok());
        assert!(bucket.take(start).is_err());
    }

    #[test]
    fn retry_after_rounds_up_to_whole_seconds_and_is_never_zero() {
        assert_eq!(retry_after_secs(Duration::from_millis(1)), 1);
        assert_eq!(retry_after_secs(Duration::ZERO), 1);
        assert_eq!(retry_after_secs(Duration::from_millis(1001)), 2);
        assert_eq!(retry_after_secs(Duration::from_secs(3)), 3);
    }
}
