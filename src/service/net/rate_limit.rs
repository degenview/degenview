use degenview_market_core::lock::lock;
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Lets at most `most` calls to one rate-limited host through in any `span`: with one, a minimum
/// gap between calls. Callers reserve their slot before sleeping, so concurrent callers don't all
/// read the same free slot and fire together.
pub struct RateLimiter {
    /// When the calls of the last `span` were or will be made, oldest first.
    slots: Mutex<VecDeque<Instant>>,
    most: usize,
    span: Duration,
}

impl RateLimiter {
    fn new(gap: Duration) -> Self {
        Self::budget(1, gap)
    }

    fn budget(most: usize, span: Duration) -> Self {
        Self {
            slots: Mutex::new(VecDeque::new()),
            most,
            span,
        }
    }

    pub fn wait_for_slot(&self) {
        let now = Instant::now();
        let wait = self.reserve(now).saturating_duration_since(now);
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }

    /// Counts a call made now without waiting for room: one that must not be held up still takes
    /// its share from those that wait.
    pub fn count(&self) {
        let now = Instant::now();
        let mut slots = lock(&self.slots);
        self.forget(&mut slots, now);
        insert(&mut slots, now);
    }

    /// The slot of a call asked for at `now`, taken.
    fn reserve(&self, now: Instant) -> Instant {
        let mut slots = lock(&self.slots);
        self.forget(&mut slots, now);
        // Room opens a span after the `most`th newest call.
        let slot = slots
            .len()
            .checked_sub(self.most)
            .map_or(now, |index| (slots[index] + self.span).max(now));
        insert(&mut slots, slot);
        slot
    }

    /// Drops the calls a span or more before `now`.
    fn forget(&self, slots: &mut VecDeque<Instant>, now: Instant) {
        while slots.front().is_some_and(|slot| *slot + self.span <= now) {
            slots.pop_front();
        }
    }
}

fn insert(slots: &mut VecDeque<Instant>, slot: Instant) {
    slots.insert(slots.partition_point(|held| *held <= slot), slot);
}

static COINGECKO: OnceLock<RateLimiter> = OnceLock::new();
static GECKOTERMINAL: OnceLock<RateLimiter> = OnceLock::new();
static KRAKEN: OnceLock<RateLimiter> = OnceLock::new();
static TIINGO: OnceLock<RateLimiter> = OnceLock::new();
static CRYPTO_CAP: OnceLock<RateLimiter> = OnceLock::new();
static ALPACA: OnceLock<RateLimiter> = OnceLock::new();
static DERIV: OnceLock<RateLimiter> = OnceLock::new();
static DERIV_HISTORY: OnceLock<RateLimiter> = OnceLock::new();

/// Deriv answers 220 questions a minute for an address; 200 leaves room for another process.
pub fn deriv() -> &'static RateLimiter {
    DERIV.get_or_init(|| RateLimiter::budget(200, Duration::from_secs(60)))
}

/// Candles that reach more than 60 days back are `ticks_history_expensive` to Deriv, which
/// answers ten a minute (measured 2026-12-18; 58 days back is not counted, 62 is).
pub fn deriv_history() -> &'static RateLimiter {
    DERIV_HISTORY.get_or_init(|| RateLimiter::budget(9, Duration::from_secs(60)))
}

pub fn coingecko() -> &'static RateLimiter {
    COINGECKO.get_or_init(|| RateLimiter::new(Duration::from_secs(4)))
}

/// Kraken's public REST endpoints let a client through in a burst of about nine requests and then
/// answer `EGeneral:Too many requests` to anything faster than one every few seconds (measured: at
/// a request a second two of five got through, at one every three seconds every second one was
/// refused after the burst). Six seconds keeps a client inside it.
pub fn kraken() -> &'static RateLimiter {
    KRAKEN.get_or_init(|| RateLimiter::new(Duration::from_secs(6)))
}

pub fn geckoterminal() -> &'static RateLimiter {
    GECKOTERMINAL.get_or_init(|| RateLimiter::new(Duration::from_millis(2_200)))
}

/// Tiingo's free plan counts requests by the hour and the day, for the account: that budget is
/// kept in the candle archive, which every process shares (`degenview_market::tiingo`). Here only
/// a second between two requests, so a burst of downloads stays polite.
pub fn tiingo() -> &'static RateLimiter {
    TIINGO.get_or_init(|| RateLimiter::new(Duration::from_secs(1)))
}

/// CoinMarketCap's website data API (the global-metrics history behind `TOTAL` and `BTC.D`) has no
/// published limit. Twelve requests in a row were all answered (2026-11-21); it does answer "the
/// system is busy" under load. A second a request keeps a chart's few windows from arriving as a
/// burst.
pub fn crypto_cap() -> &'static RateLimiter {
    CRYPTO_CAP.get_or_init(|| RateLimiter::new(Duration::from_secs(1)))
}

/// Alpaca's free plan answers 200 requests a minute and refuses the rest. A request that waits
/// does so while 150 were made in the last minute, which leaves 50 to those that never wait (the
/// first page of a candle request) and to what is not counted here (quotes, another process).
pub fn alpaca() -> &'static RateLimiter {
    ALPACA.get_or_init(|| RateLimiter::budget(150, Duration::from_secs(60)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_gap_limiter_spaces_every_call() {
        let limiter = RateLimiter::new(6 * SECOND);
        let now = Instant::now();
        assert_eq!(limiter.reserve(now), now);
        assert_eq!(limiter.reserve(now), now + 6 * SECOND);
        assert_eq!(limiter.reserve(now + SECOND), now + 12 * SECOND);
        // Long idle: the next goes at once.
        assert_eq!(limiter.reserve(now + 60 * SECOND), now + 60 * SECOND);
    }

    #[test]
    fn a_budget_lets_calls_through_at_once_until_it_is_spent() {
        let limiter = RateLimiter::budget(3, 60 * SECOND);
        let now = Instant::now();
        for second in 0..3 {
            let at = now + second * SECOND;
            assert_eq!(limiter.reserve(at), at);
        }
        let at = now + 3 * SECOND;
        // Each further call waits until the call three before it is a span old.
        assert_eq!(limiter.reserve(at), now + 60 * SECOND);
        assert_eq!(limiter.reserve(at), now + 61 * SECOND);
        assert_eq!(limiter.reserve(at), now + 62 * SECOND);
        assert_eq!(limiter.reserve(at), now + 120 * SECOND);
    }

    #[test]
    fn a_counted_call_takes_room_from_those_that_wait() {
        let limiter = RateLimiter::budget(2, 60 * SECOND);
        limiter.count();
        limiter.count();
        let now = Instant::now();
        assert!(limiter.reserve(now) > now + 59 * SECOND);
    }
}
