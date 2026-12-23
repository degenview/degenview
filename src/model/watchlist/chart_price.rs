//! The price a chart shows as the present one, and when it still is. A watchlist row of a charted
//! market shows it in place of its own quote's: the quote is another request, sampled at another
//! moment, and on a fast market the two read dollars apart.
//!
//! A chart publishes what it holds ([`ChartObservation`]) and the row that reads it judges it
//! then, by the clock: whether it is still the market's present price is a question of the time
//! of the reading, not of the time of the publishing. These are the only rules for that.

use super::quote::{Freshness, evaluate_freshness, is_shut, maximum_age_secs};
use degenview_market_core::DataSource;
use degenview_market_core::market::session::SessionMode;

/// A chart's newest close of its own market, with what judges whether it is still current.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartObservation {
    pub price: f64,
    /// When the provider gave the candles (not when they were handed over again from what is
    /// held, nor when a tab that is not drawn collected them).
    pub provided_ms: i64,
    /// The close of the newest bar.
    pub bar_close_ms: i64,
    /// How long the chart waits before it asks again.
    pub poll_ms: i64,
    /// The session the chart draws, which says how late its market's bars are.
    pub session: SessionMode,
}

/// When candles given at `provided_ms` count as last confirmed: the provider's answer, allowing
/// for the poll that replaces it, so a series held as long as its price may be old does not lapse
/// between the two (and a row flicker between the chart's price and its own quote's).
fn confirmed_ms(provided_ms: i64, poll_ms: i64, now_ms: i64) -> i64 {
    (provided_ms + poll_ms).min(now_ms)
}

/// Whether the provider gave candles too long ago to price anything, however recently they were
/// handed over again from what is held.
pub fn aged_out(market: (&str, DataSource), provided_ms: i64, poll_ms: i64, now_ms: i64) -> bool {
    evaluate_freshness(market, confirmed_ms(provided_ms, poll_ms, now_ms), now_ms)
        == Freshness::Stale
}

impl ChartObservation {
    /// Whether this is the market's price at `now_ms`: not while its newest bar is over, the
    /// provider stopped giving it, or the market is shut (the row keeps the official close).
    pub fn is_present(&self, (symbol, source): (&str, DataSource), now_ms: i64) -> bool {
        // A market published late has bars that are over by the clock while they still fill.
        let reached_ms = source.market_time_ms(symbol, self.session, now_ms);
        let over = reached_ms - self.bar_close_ms > maximum_age_secs(source) * 1_000;
        // An answer of before the open may end in a longer bar that is still running, with the
        // last session's close.
        !over
            && !is_shut((symbol, source), self.provided_ms)
            && evaluate_freshness(
                (symbol, source),
                confirmed_ms(self.provided_ms, self.poll_ms, now_ms),
                now_ms,
            ) == Freshness::Live
    }
}
