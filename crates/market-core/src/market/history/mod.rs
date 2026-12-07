//! Older candles for a chart that is scrolled back toward the start of what it holds.
//!
//! A refresh brings the newest candles and adds them to what is held; scrolling back asks the
//! provider for the page before the oldest one held. The rules here are pure: when to ask, how long
//! to wait after a failure, and how pages and refreshes merge without a candle twice or out of
//! order. The workspace owns the request.
//!
//! Whatever joins held candles to a later answer asks [`rebased`] first.

use crate::{DataSource, Kline};
use std::time::{Duration, Instant};

/// Candles asked for at once.
pub const PAGE: usize = 1_000;
/// The most candles a chart keeps.
pub const MAX_CANDLES: usize = 100_000;
/// What a full series is cut back to, and where paging stops: a page asked for past it would be cut
/// again by the next refresh.
pub const FULL_CANDLES: usize = MAX_CANDLES - PAGE;
/// How many candles a chart with a script on it pages back to by itself, without the user scrolling
/// there: the 5,000 bars TradingView's Basic plan runs a script over (a Basic account's 5m chart
/// of OKX BTC-USDC held 6,063, 21 days). A script keeps state across
/// days (sessions, last week's high, the crossovers of the last five days), and over the 500 candles
/// a chart first loads it draws less than it does there.
pub const SCRIPT_DEPTH: usize = 5_000;
/// How long a failed request waits before the next one: scrolling must not hammer a provider.
pub const RETRY_AFTER: Duration = Duration::from_secs(15);
/// How far two prices may be from one factor and still share it: providers round.
const ROUNDING: f64 = 0.005;
/// The least a factor differs from one to be another price basis rather than a correction.
const LEAST_REBASE: f64 = 0.01;

/// What a chart knows about the history behind its oldest candle.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct OlderHistory {
    /// A page has been merged.
    loaded: bool,
    /// The provider has nothing older.
    exhausted: bool,
    in_flight: bool,
    retry_at: Option<Instant>,
}

impl OlderHistory {
    /// Whether the chart should ask for a page now: the view is near the oldest candle held and
    /// nothing else is in the way.
    pub fn should_request(
        &self,
        supported: bool,
        near_oldest: bool,
        held: usize,
        now: Instant,
    ) -> bool {
        supported
            && near_oldest
            && !self.exhausted
            && !self.in_flight
            && held < FULL_CANDLES
            && self.retry_at.is_none_or(|at| now >= at)
    }

    /// Whether nothing has been asked of the provider yet for the candles held: the first page is
    /// worth fetching ahead of the user, so scrolling back finds it already there.
    pub fn untouched(&self) -> bool {
        !self.loaded && !self.exhausted && !self.in_flight && self.retry_at.is_none()
    }

    pub fn started(&mut self) {
        self.in_flight = true;
    }

    /// Whether a request is out.
    #[cfg(test)]
    pub fn is_loading(&self) -> bool {
        self.in_flight
    }

    /// A page arrived. An empty one is the start of the provider's history.
    pub fn arrived(&mut self, added: usize) {
        self.in_flight = false;
        self.retry_at = None;
        if added == 0 {
            self.exhausted = true;
        } else {
            self.loaded = true;
        }
    }

    pub fn failed(&mut self, now: Instant) {
        self.in_flight = false;
        self.retry_at = Some(now + RETRY_AFTER);
    }

    /// The provider has said it has nothing older.
    pub fn is_exhausted(&self) -> bool {
        self.exhausted
    }

    /// A request was dropped (the market or timeframe changed under it).
    pub fn abandoned(&mut self) {
        self.in_flight = false;
    }
}

/// Whether a chart that runs scripts holds fewer candles than they are meant to run over.
pub fn short_for_scripts(runs_scripts: bool, held: usize) -> bool {
    runs_scripts && held < SCRIPT_DEPTH
}

/// The open time before which a page is wanted: the oldest candle held.
pub fn page_end(held: &[Kline]) -> Option<i64> {
    held.first().map(|candle| candle.open_time)
}

/// Puts `page` in front of `held`, dropping what `held` already has and anything out of order.
/// Returns how many candles were added.
pub fn prepend(held: &mut Vec<Kline>, mut page: Vec<Kline>) -> usize {
    let Some(oldest) = page_end(held) else {
        let added = page.len();
        *held = page;
        return added;
    };
    page.sort_by_key(|candle| candle.open_time);
    page.dedup_by_key(|candle| candle.open_time);
    page.retain(|candle| candle.open_time < oldest);
    let added = page.len();
    if added > 0 {
        page.append(held);
        *held = page;
    }
    added
}

/// Whether `fresh` gives candles of `held` on another price basis. After a stock split a provider
/// answers every earlier candle scaled by one factor, so candles held from before it cannot be
/// joined to a later answer: the series is to be fetched again.
///
/// The oldest candles both have decide, as a split reaches back from its date and anything newer
/// may already be on the new basis. All four prices of a candle must differ by one factor, which a
/// provider's correction of a print does not do. Of the three oldest, the first that is scaled as a
/// whole says the factor, and another that is must agree with it; alone, it needs a high above its
/// low, as a flat candle is a single price. The newest candle held may still be forming and says
/// nothing. Both are in ascending order.
pub fn rebased(held: &[Kline], fresh: &[Kline]) -> bool {
    let Some((_, settled)) = held.split_last() else {
        return false;
    };
    let scaled: Vec<(&Kline, f64)> = settled
        .iter()
        .filter_map(|old| {
            let at = fresh
                .binary_search_by_key(&old.open_time, |new| new.open_time)
                .ok()?;
            Some((old, price_factor(old, &fresh[at])))
        })
        .take(3)
        .filter_map(|(old, factor)| Some((old, factor?)))
        .collect();
    scaled.split_first().is_some_and(|(&(old, factor), newer)| {
        let agreed = if newer.is_empty() {
            old.high > old.low
        } else {
            newer.iter().any(|&(_, other)| same_factor(other, factor))
        };
        (factor - 1.0).abs() > LEAST_REBASE && agreed
    })
}

/// The one factor by which every price of `new` is `old`'s, if there is one.
fn price_factor(old: &Kline, new: &Kline) -> Option<f64> {
    let factor = new.close / old.close;
    let shared = [
        (old.open, new.open),
        (old.high, new.high),
        (old.low, new.low),
    ]
    .into_iter()
    .all(|(old, new)| same_factor(new / old, factor));
    (factor.is_finite() && factor > 0.0 && shared).then_some(factor)
}

fn same_factor(one: f64, other: f64) -> bool {
    (one / other - 1.0).abs() <= ROUNDING
}

/// What a refresh leaves of a series.
#[derive(Debug, PartialEq)]
pub struct Refreshed {
    pub candles: Vec<Kline>,
    /// The candles held are gone, so what was learnt of the history behind them no longer holds.
    pub restarted: bool,
}

/// `held` brought up to date with `fresh`, a fetch of the newest candles of `source`.
///
/// The fetch says nothing about the candles before its first, so they stay: a series that dropped
/// one for each that opens would be another history on every new bar, and scripts would start over
/// on it. They stay only if the series has the candle the fetch begins with. Without it what lies
/// between is unknown (the computer slept, or a feed added a candle after an outage), so the series
/// starts again with the fetch, as it does when the fetch is on another price basis ([`rebased`]).
/// A fetch of nothing says nothing. A line chart is the window it was asked for, with points that
/// fall where the request put them: each answer replaces it.
pub fn refreshed(source: DataSource, held: &[Kline], mut fresh: Vec<Kline>) -> Refreshed {
    let kept = |candles| Refreshed {
        candles,
        restarted: false,
    };
    if source.is_line_chart() {
        return kept(fresh);
    }
    let Some(first) = fresh.first().map(|candle| candle.open_time) else {
        return kept(held.to_vec());
    };
    let older = held.partition_point(|candle| candle.open_time < first);
    if older == 0 {
        return kept(fresh);
    }
    if held
        .get(older)
        .is_none_or(|candle| candle.open_time != first)
        || rebased(&held[older..], &fresh)
    {
        return Refreshed {
            candles: fresh,
            restarted: true,
        };
    }
    let mut candles = Vec::with_capacity(older + fresh.len());
    candles.extend_from_slice(&held[..older]);
    candles.append(&mut fresh);
    // Cutting the front makes it another history, so a full series makes room for a page of new
    // candles at once rather than for each.
    if candles.len() > MAX_CANDLES {
        candles.drain(..candles.len() - FULL_CANDLES);
    }
    kept(candles)
}

#[cfg(test)]
mod tests;
