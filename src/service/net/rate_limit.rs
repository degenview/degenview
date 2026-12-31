use degenview_market_core::lock::lock;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Lets at most `most` calls to one rate-limited host through in any `span`: with one, a minimum
/// gap between calls. Callers reserve their slot before sleeping, so concurrent callers don't all
/// read the same free slot and fire together.
pub struct RateLimiter {
    /// When the calls of the last `span`, and for [`LATE`] before it, were or will be made, oldest
    /// first.
    slots: Mutex<VecDeque<Instant>>,
    /// A host whose budget depends on who asks (Twelve Data's plans) is told it, in time.
    most: AtomicUsize,
    span: Duration,
}

/// How long a call is remembered past its span: a host's word of what it has counted can be about
/// one that was made a little more than a span before the word arrives.
const LATE: Duration = Duration::from_secs(10);

impl RateLimiter {
    fn new(gap: Duration) -> Self {
        Self::budget(1, gap)
    }

    fn budget(most: usize, span: Duration) -> Self {
        Self {
            slots: Mutex::new(VecDeque::new()),
            most: AtomicUsize::new(most),
            span,
        }
    }

    /// Waits for room for a call that counts `weight` times (Binance charges a request by its
    /// weight).
    pub fn wait_for_slots(&self, weight: usize) {
        let now = Instant::now();
        let wait = self
            .reserve_weight(now, weight)
            .saturating_duration_since(now);
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }

    /// Waits for room for one call, or until `shutdown`.
    pub fn wait_unless(&self, shutdown: &AtomicBool) {
        let slot = self.reserve_weight(Instant::now(), 1);
        while !shutdown.load(Ordering::Acquire) {
            let left = slot.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(250)));
        }
    }

    /// Counts a call made now, `weight` times, without waiting for room: one that must not be held
    /// up still takes its share from those that wait.
    pub fn count(&self, weight: usize) {
        let now = Instant::now();
        let mut slots = lock(&self.slots);
        self.forget(&mut slots, now);
        for _ in 0..weight {
            insert(&mut slots, now);
        }
    }

    /// Takes the host's word that this address has spent `used` of its budget in the span under
    /// way. What is not accounted for here was spent by another program on the address, or is a
    /// call that weighed more than it was charged: it takes its share of the room too. A host that
    /// counts by the clock's minute starts again from nothing, so a lower number says nothing.
    pub fn spent(&self, now: Instant, used: usize) {
        let mut slots = lock(&self.slots);
        self.forget(&mut slots, now);
        // Those still waiting for their slot are not among what the host has counted.
        let made = slots.partition_point(|slot| *slot <= now);
        // Twice the budget is past any host's own limit: more would only fill the list.
        let unseen = used.min(self.most() * 2).saturating_sub(made);
        for _ in 0..unseen {
            insert(&mut slots, now);
        }
    }

    fn most(&self) -> usize {
        self.most.load(Ordering::Relaxed)
    }

    /// Changes how many calls a span holds, for the calls made from now on.
    fn set_most(&self, most: usize) {
        self.most.store(most.max(1), Ordering::Relaxed);
    }

    /// The slot of a call asked for at `now`, taken.
    #[cfg(test)]
    fn reserve(&self, now: Instant) -> Instant {
        self.reserve_weight(now, 1)
    }

    /// The slot of a call that counts `weight` times, asked for at `now`, taken: the time when all
    /// of its weight fits, every unit of which is counted from then.
    fn reserve_weight(&self, now: Instant, weight: usize) -> Instant {
        let most = self.most();
        let weight = weight.clamp(1, most);
        let mut slots = lock(&self.slots);
        self.forget(&mut slots, now);
        // Room for `weight` opens a span after the call `weight` places past the `most`th newest.
        let slot = (slots.len() + weight)
            .checked_sub(most + 1)
            .map_or(now, |index| (slots[index] + self.span).max(now));
        for _ in 0..weight {
            insert(&mut slots, slot);
        }
        slot
    }

    /// Drops the calls that neither take room at `now` nor can be in what a host says it counted.
    fn forget(&self, slots: &mut VecDeque<Instant>, now: Instant) {
        while slots
            .front()
            .is_some_and(|slot| *slot + self.span + LATE <= now)
        {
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
static TWELVE_DATA: OnceLock<RateLimiter> = OnceLock::new();
static BINANCE_SPOT: OnceLock<RateLimiter> = OnceLock::new();
static BINANCE_FUTURES: OnceLock<RateLimiter> = OnceLock::new();
static BINANCE_OPEN_INTEREST: OnceLock<RateLimiter> = OnceLock::new();
static BINANCE_SPOT_PAUSE: HostPause = HostPause::new();
static BINANCE_FUTURES_PAUSE: HostPause = HostPause::new();
static PIONEX: OnceLock<RateLimiter> = OnceLock::new();
static PIONEX_PAUSE: HostPause = HostPause::new();

/// A host that refused this address for asking too often and said how long to wait: no request is
/// sent to it until then.
pub struct HostPause {
    /// Until when, and the status the host refused with.
    until: Mutex<Option<(Instant, u16)>>,
}

impl HostPause {
    pub const fn new() -> Self {
        Self {
            until: Mutex::new(None),
        }
    }

    /// The host refused a request at `now` with `status`, asking to wait `wait`. A later end of a
    /// pause already kept stays.
    pub fn refused(&self, now: Instant, status: u16, wait: Duration) {
        let until = now + wait;
        let mut held = lock(&self.until);
        if held.is_none_or(|(end, _)| end < until) {
            *held = Some((until, status));
        }
    }

    /// How much of the pause is left at `now`, and the status it began with; `None` once it is
    /// over.
    pub fn left(&self, now: Instant) -> Option<(Duration, u16)> {
        let held = *lock(&self.until);
        held.and_then(|(until, status)| {
            let left = until.saturating_duration_since(now);
            (!left.is_zero()).then_some((left, status))
        })
    }
}

/// Binance's open interest history takes 1,000 requests in five minutes for an address; 900
/// leaves room for another program.
pub fn binance_open_interest() -> &'static RateLimiter {
    BINANCE_OPEN_INTEREST.get_or_init(|| RateLimiter::budget(900, Duration::from_secs(300)))
}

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

/// Twelve Data's credits a minute, which the key's plan sets (8 on the free one): the venue says how
/// many this app may spend of them with each request, and the schedule follows it.
pub fn twelvedata(per_minute: u16) -> &'static RateLimiter {
    let limiter = TWELVE_DATA
        .get_or_init(|| RateLimiter::budget(usize::from(per_minute), Duration::from_secs(60)));
    limiter.set_most(usize::from(per_minute));
    limiter
}

/// Binance's spot API lets an address spend 6,000 of request weight a minute (a klines request of
/// any length weighs 2); this leaves a fifth to the requests that are counted and not held. What other
/// programs on the address spend is in what Binance says of each answer ([`RateLimiter::spent`]).
pub fn binance(futures: bool) -> &'static RateLimiter {
    if futures {
        // USDⓈ-M futures: 2,400 a minute (a klines request of 1,000 candles weighs 5).
        BINANCE_FUTURES.get_or_init(|| RateLimiter::budget(1_800, Duration::from_secs(60)))
    } else {
        BINANCE_SPOT.get_or_init(|| RateLimiter::budget(4_800, Duration::from_secs(60)))
    }
}

/// Pionex lets an address spend 10 of request weight a second (a list of its markets weighs 5, a
/// page of candles 1). Half of it is left to trading there, whose adapter keeps to the other half.
pub fn pionex() -> &'static RateLimiter {
    PIONEX.get_or_init(|| RateLimiter::budget(5, Duration::from_secs(1)))
}

/// The schedule a host keeps for new WebSocket connections, whichever feed opens them. Pionex takes
/// a burst of five and about two a second after it, and refuses every one for about a minute once
/// that is passed (HTTP 429; measured by another client on 2026-10-09). Each candle length is a
/// connection of its own, so a workspace that opens can ask for more at once.
pub fn handshakes(host: &str) -> Option<&'static RateLimiter> {
    static PIONEX: OnceLock<RateLimiter> = OnceLock::new();
    (host == "ws.pionex.com")
        .then(|| PIONEX.get_or_init(|| RateLimiter::budget(2, Duration::from_secs(2))))
}

/// The pause of Pionex's API after it refused this address.
pub fn pionex_pause() -> &'static HostPause {
    &PIONEX_PAUSE
}

/// The pause of Binance's spot API or of its futures API after it refused this address.
pub fn binance_pause(futures: bool) -> &'static HostPause {
    if futures {
        &BINANCE_FUTURES_PAUSE
    } else {
        &BINANCE_SPOT_PAUSE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_wait_for_a_connection_ends_when_its_feed_is_stopped() {
        let limiter = RateLimiter::budget(1, 600 * SECOND);
        limiter.wait_unless(&AtomicBool::new(false));
        let started = Instant::now();
        limiter.wait_unless(&AtomicBool::new(true));
        assert!(started.elapsed() < 60 * SECOND);
        assert!(handshakes("ws.pionex.com").is_some());
        assert!(handshakes("stream.binance.com").is_none());
    }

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
    fn a_weighty_call_waits_until_all_of_its_weight_fits() {
        let limiter = RateLimiter::budget(10, 60 * SECOND);
        let now = Instant::now();
        assert_eq!(limiter.reserve_weight(now, 5), now);
        assert_eq!(limiter.reserve_weight(now + SECOND, 5), now + SECOND);
        // Spent: the next waits for the first five to be a span old.
        assert_eq!(
            limiter.reserve_weight(now + 2 * SECOND, 5),
            now + 60 * SECOND
        );
        // And a light one after it for the second five.
        assert_eq!(
            limiter.reserve_weight(now + 2 * SECOND, 1),
            now + 61 * SECOND
        );
        // A weight past the whole budget is charged the whole budget, never waiting forever.
        let small = RateLimiter::budget(2, 60 * SECOND);
        assert_eq!(small.reserve_weight(now, 5), now);
        assert_eq!(small.reserve_weight(now, 1), now + 60 * SECOND);
    }

    #[test]
    fn a_pause_holds_until_its_end_and_a_shorter_one_does_not_cut_it() {
        let pause = HostPause::new();
        let now = Instant::now();
        assert_eq!(pause.left(now), None);
        pause.refused(now, 429, 60 * SECOND);
        assert_eq!(pause.left(now + 10 * SECOND), Some((50 * SECOND, 429)));
        pause.refused(now + 10 * SECOND, 418, 120 * SECOND);
        assert_eq!(pause.left(now + 10 * SECOND), Some((120 * SECOND, 418)));
        pause.refused(now + 20 * SECOND, 429, SECOND);
        assert_eq!(pause.left(now + 20 * SECOND), Some((110 * SECOND, 418)));
        assert_eq!(pause.left(now + 130 * SECOND), None);
    }

    #[test]
    fn what_a_host_counted_beyond_the_calls_made_here_takes_room_too() {
        let limiter = RateLimiter::budget(10, 60 * SECOND);
        let now = Instant::now();
        let later = now + SECOND;
        assert_eq!(limiter.reserve_weight(now, 4), now);
        // All of it known here, or less (a new minute of the host's): nothing to add.
        limiter.spent(later, 4);
        limiter.spent(later, 1);
        assert_eq!(limiter.reserve_weight(later, 4), later);
        // Two more than the eight made here: the budget is spent until the first four are a span
        // old.
        limiter.spent(later, 10);
        assert_eq!(limiter.reserve_weight(later, 4), now + 60 * SECOND);
        // That call is still waiting, so the host's ten are the ten known already, and the next
        // one waits for those of a second later.
        limiter.spent(later, 10);
        assert_eq!(limiter.reserve_weight(later, 6), later + 60 * SECOND);
    }

    #[test]
    fn a_call_a_host_tells_of_late_is_not_taken_for_another_programs() {
        let limiter = RateLimiter::budget(10, 60 * SECOND);
        let now = Instant::now();
        assert_eq!(limiter.reserve_weight(now, 10), now);
        let late = now + 62 * SECOND;
        limiter.spent(late, 10);
        assert_eq!(limiter.reserve_weight(late, 10), late, "its room is free");
    }

    #[test]
    fn a_hosts_count_past_belief_does_not_shut_it_for_longer_than_a_span() {
        let limiter = RateLimiter::budget(10, 60 * SECOND);
        let now = Instant::now();
        limiter.spent(now, usize::MAX);
        assert_eq!(limiter.reserve_weight(now, 10), now + 60 * SECOND);
    }

    #[test]
    fn a_counted_call_takes_room_from_those_that_wait() {
        let limiter = RateLimiter::budget(2, 60 * SECOND);
        limiter.count(2);
        let now = Instant::now();
        assert!(limiter.reserve(now) > now + 59 * SECOND);
    }
}
