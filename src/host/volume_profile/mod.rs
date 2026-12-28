//! The lower-timeframe candles a chart's volume profile indicators read, fetched in the background.
//! A chart asks each frame it draws a profile; nothing is asked of a venue otherwise. Until they
//! arrive (and where the venue has none) the profile reads the chart's own candles.

#[cfg(test)]
mod tests;

use crate::service::notify::Notify;
use crate::service::work_queue::{self, Pending};
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long between two looks for the newest candles of a market that is trading.
const TAIL_EVERY: Duration = Duration::from_secs(15);
/// How long after a failed request before the next.
const RETRY_AFTER: Duration = Duration::from_secs(30);
/// The most base candles one request reads, for a length the venue has to fold.
const MAX_BASE_CANDLES: usize = 20_000;

/// Which candles a chart wants.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted<'a> {
    pub source: DataSource,
    pub symbol: &'a str,
    pub session: SessionMode,
    pub timeframe: Timeframe,
    pub from_ms: i64,
    pub to_ms: i64,
    /// The chart's newest candle (open time, volume bits): when it moves there is more to read.
    pub newest: (i64, u64),
}

#[derive(Default)]
struct Held {
    candles: Arc<Vec<Kline>>,
    /// The earliest time asked for and answered.
    from_ms: Option<i64>,
    newest: Option<(i64, u64)>,
    pending: Option<(i64, Pending<Option<Vec<Kline>>>)>,
    asked_at: Option<Instant>,
    failed_at: Option<Instant>,
}

/// The span to request next, `None` when what is held will do.
fn next_request(held: &Held, wanted: &Wanted, now: Instant) -> Option<(i64, i64)> {
    if held.pending.is_some()
        || held
            .failed_at
            .is_some_and(|at| now.duration_since(at) < RETRY_AFTER)
    {
        return None;
    }
    let Some(from) = held.from_ms else {
        return Some((wanted.from_ms, wanted.to_ms));
    };
    if wanted.from_ms < from {
        return Some((wanted.from_ms, wanted.to_ms));
    }
    let moved = held.newest != Some(wanted.newest);
    let rested = held
        .asked_at
        .is_none_or(|at| now.duration_since(at) >= TAIL_EVERY);
    let tail = held.candles.last().map(|bar| bar.open_time)?;
    (moved && rested && wanted.to_ms > tail).then_some((tail, wanted.to_ms))
}

/// `held` with `new` laid over it: a candle of the same open time is the newer read.
fn merge(held: &[Kline], new: Vec<Kline>) -> Vec<Kline> {
    let (Some(first), Some(last)) = (new.first(), new.last()) else {
        return held.to_vec();
    };
    let before = held.partition_point(|bar| bar.open_time < first.open_time);
    let after = held.partition_point(|bar| bar.open_time <= last.open_time);
    let mut merged = held[..before].to_vec();
    merged.extend(new);
    merged.extend_from_slice(&held[after..]);
    merged
}

fn fetch(symbol: &VenueSymbol, timeframe: Timeframe, start: i64, end: i64) -> Option<Vec<Kline>> {
    // A length the venue has no way to make is an answer of nothing, not a failure to retry.
    let Some(plan) = symbol.plan(timeframe) else {
        return Some(Vec::new());
    };
    let start = plan.grid().bucket_start_ms(timeframe, start);
    let count = (end - start).max(0) / plan.base().shortest_ms().max(1) + 2;
    let max = usize::try_from(count)
        .unwrap_or(MAX_BASE_CANDLES)
        .min(MAX_BASE_CANDLES);
    let request = CandleRequest::between(symbol, plan.base(), start, end, max);
    let candles = crate::service::fetch_candles(&request).ok()?;
    Some(plan.fold(candles, true))
}

/// What one chart holds, per intrabar length: zooming back and forth fetches nothing twice.
#[derive(Default)]
pub struct Intrabars {
    market: Option<(DataSource, String, SessionMode)>,
    held: HashMap<Timeframe, Held>,
}

impl Intrabars {
    /// The candles held for `wanted`, asking for more when they fall short. Empty until the first
    /// answer. Unit tests ask no venue.
    pub fn candles(&mut self, wanted: &Wanted, notify: Notify) -> Arc<Vec<Kline>> {
        let market = (wanted.source, wanted.symbol.to_owned(), wanted.session);
        if self.market.as_ref() != Some(&market) {
            self.market = Some(market);
            self.held.clear();
        }
        let held = self.held.entry(wanted.timeframe).or_default();
        let now = Instant::now();
        if let Some((from, pending)) = &mut held.pending
            && let Some(answer) = pending.poll_or(|| None)
        {
            let from = *from;
            held.pending = None;
            match answer {
                Some(candles) => {
                    held.candles = Arc::new(merge(&held.candles, candles));
                    held.from_ms = Some(held.from_ms.map_or(from, |held| held.min(from)));
                    held.failed_at = None;
                }
                None => held.failed_at = Some(now),
            }
        }
        let span = next_request(held, wanted, now).filter(|_| !cfg!(test));
        if let Some((start, end)) = span {
            let symbol = VenueSymbol::new(wanted.source, wanted.symbol)
                .in_session(wanted.session)
                .for_timeframe(wanted.timeframe);
            let (source, timeframe) = (wanted.source, wanted.timeframe);
            held.asked_at = Some(now);
            held.newest = Some(wanted.newest);
            held.pending = Some((
                start,
                work_queue::start_for_older(source, wanted.symbol, Some(notify), move || {
                    fetch(&symbol, timeframe, start, end)
                }),
            ));
        }
        Arc::clone(&held.candles)
    }
}
