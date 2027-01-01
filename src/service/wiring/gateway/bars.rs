//! History and the newest bars.
//!
//! A chart's newest bars come from one `keepUpToDate` request per feed and bar size, kept while
//! the chart asks for them: the first ask sends it and waits for the bars, later asks (every few
//! seconds) are answered from what it has streamed since. Older pages are one request each, ending
//! where the chart's oldest bar begins.

use super::{TwsGateway, wire_error};
use degenview_market::ports::gateway::{Bar, BarsRequest, Error, Stamp, US_EQUITY_DELAY};
use degenview_market_core::Timeframe;
use degenview_market_core::lock::lock;
use degenview_market_core::market::option;
use degenview_market_core::market::session::SessionMode;
use ibapi::contracts::{Contract, SecurityType};
use ibapi::market_data::TradingHours;
use ibapi::market_data::historical::{
    BarSize, BarTimestamp, Duration as HistoryDuration, HistoricalDataFrame, ToDuration, WhatToShow,
};
use ibapi::subscriptions::SubscriptionItem;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use time::OffsetDateTime;

/// Budget for regular hours even on extended requests. Thin stocks can go the
/// entire pre- and post-market without a trade, and a short page ends history.
const SESSION_SECONDS: u64 = 23_400;
/// The longest the program lets a request be said in days.
const MOST_DAYS: u64 = 365;
/// Days since 1970 of the Julian day number 0 offset.
const JULIAN_DAY_OF_EPOCH: i64 = 2_440_588;
/// Everything of an OCC symbol after its root: `261218C00200000`.
const OCC_TAIL: usize = 15;
/// How many times further back an option is asked: a thin contract has bars missing, and a page
/// short of its count is taken for the start of the history.
const OPTION_REACH: usize = 3;
/// How long the first answer of a request may take.
const FIRST_ANSWER_WITHIN: Duration = Duration::from_secs(40);
/// How long a kept request stays when no chart asks for it.
const KEPT_IDLE: Duration = Duration::from_secs(150);
/// How long a kept request may say nothing while the market is open before it is asked again. The
/// program updates one every five seconds, traded or not; without real-time permission it sends
/// the first bars and then nothing, not even an error.
const QUIET: Duration = Duration::from_secs(60);
/// Six primary feeds and up to six companion EARLY feeds. Opening overnight
/// charts must not halve the number of charts that can stay subscribed.
const KEPT: usize = 6;

/// When a kept request that says nothing is given up on.
#[derive(Clone, Copy)]
pub(super) struct Patience {
    pub(super) quiet: Duration,
    pub(super) now_ms: fn() -> i64,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            quiet: QUIET,
            now_ms: super::lookup::now_ms,
        }
    }
}

impl Patience {
    fn lost(self, live: &Live, feed: Feed) -> bool {
        if lock(&live.heard).elapsed() < self.quiet {
            return false;
        }
        let now = (self.now_ms)();
        if feed.trading(now) {
            return true;
        }
        // A history subscription has no quote entitlement flag. A streaming
        // one has provided updates. A silent one may still be publishing
        // delayed bars even when no watchlist has asked about this symbol.
        !live.streamed.load(Ordering::Relaxed) && feed.awaiting_close(live.requested_ms, now)
    }
}

/// SMART serves 21:00–20:00 with useRTH off. EARLY supplies the first
/// hour of the next trading date. Share subscriptions by wire request.
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum Feed {
    Regular,
    Smart,
    Early,
}

impl Feed {
    fn trading(self, at: i64) -> bool {
        match self {
            Self::Regular => SessionMode::Regular.grid().is_trading(at),
            Self::Smart => SessionMode::Hours23.grid().is_trading(at),
            Self::Early => {
                SessionMode::Hours24.grid().is_trading(at)
                    && !SessionMode::Hours23.grid().is_trading(at)
            }
        }
    }

    fn awaiting_close(self, requested_ms: i64, now_ms: i64) -> bool {
        let lag = US_EQUITY_DELAY.as_millis() as i64;
        // Keep polling during delayed publication. Once that clock also
        // closes, reconcile once more if the last request could be partial.
        // A successful request past the cutoff satisfies neither condition.
        self.trading(now_ms - lag) || self.trading(requested_ms - lag) || self.trading(requested_ms)
    }

    fn hours(self) -> TradingHours {
        if self == Self::Regular {
            TradingHours::Regular
        } else {
            TradingHours::Extended
        }
    }

    fn includes(self, stamp: Stamp, session: SessionMode) -> bool {
        let Stamp::Instant(at) = stamp else {
            return self == Self::Regular;
        };
        match self {
            Self::Regular => true,
            Self::Smart if session == SessionMode::Extended => session.grid().is_trading(at),
            _ => self.trading(at),
        }
    }
}

pub(super) type LiveKey = (String, Timeframe, Feed);

/// The newest bars of one chart, current while a thread reads the program's updates into them.
pub(super) struct Live {
    bars: std::sync::Mutex<BTreeMap<i64, Bar>>,
    /// Counts are rounded to whole days or years on the wire.
    held: usize,
    span: HistoryDuration,
    touched: std::sync::Mutex<Instant>,
    /// Time the successful history request started, before any network wait.
    requested_ms: i64,
    streamed: AtomicBool,
    /// When the program last sent a bar or a failed refresh was throttled.
    heard: std::sync::Mutex<Instant>,
    stopped: AtomicBool,
}

impl Live {
    fn touch(&self) {
        *lock(&self.touched) = Instant::now();
    }

    fn usable_for(&self, count: usize, span: HistoryDuration) -> bool {
        !self.stopped.load(Ordering::Relaxed) && (self.held >= count || self.span == span)
    }

    fn newest(&self, request: &BarsRequest<'_>, feed: Feed) -> Vec<Bar> {
        // Filter before taking the tail: at 03:59 a whole short ETH
        // refresh can otherwise consist exclusively of overnight prints.
        let mut rows: Vec<_> = lock(&self.bars)
            .values()
            .rev()
            .filter(|bar| feed.includes(bar.stamp, request.session))
            .take(request.count)
            .copied()
            .collect();
        rows.reverse();
        rows
    }

    fn put(&self, bar: Bar) {
        lock(&self.bars).insert(key(bar.stamp), bar);
        *lock(&self.heard) = Instant::now();
    }
}

fn key(stamp: Stamp) -> i64 {
    match stamp {
        Stamp::Instant(ms) => ms,
        Stamp::Day(day) => day,
    }
}

pub(super) fn bars(gateway: &TwsGateway, request: &BarsRequest<'_>) -> Result<Vec<Bar>, Error> {
    let size = bar_size(request.length)?;
    let fetch = |feed: Feed| {
        let mut contract = contract(request.ticker);
        if feed == Feed::Early {
            contract.exchange = "EARLY".into();
        }
        match request.before_ms {
            None => newest(gateway, request, size, &contract, feed),
            Some(before_ms) => older(gateway, request, size, &contract, before_ms, feed),
        }
    };
    if request.session.is_regular() {
        return fetch(Feed::Regular);
    }
    let mut bars = fetch(Feed::Smart)?;
    if request.session == SessionMode::Hours24 {
        match fetch(Feed::Early) {
            Ok(early) => {
                bars.extend(early);
                bars.sort_unstable_by_key(|bar| key(bar.stamp));
            }
            // Earlier dates can predate EARLY. A refusal or a transport
            // failure must still reach the chart instead of making a gap.
            Err(error) if error.is_no_data() => {}
            Err(error) => return Err(error),
        }
    }
    Ok(bars)
}

/// What `ticker` names to the program: an option contract by its OCC symbol, which is the
/// program's local symbol with the root padded to six, else a share.
pub(super) fn contract(ticker: &str) -> Contract {
    if option::parse(ticker).is_some() {
        let (root, tail) = ticker.split_at(ticker.len() - OCC_TAIL);
        return Contract {
            security_type: Some(SecurityType::Option),
            local_symbol: format!("{root:<6}{tail}"),
            exchange: "SMART".into(),
            currency: "USD".into(),
            ..Contract::default()
        };
    }
    Contract::stock(ticker)
        .on_exchange("SMART")
        .in_currency("USD")
        .build()
}

fn bar_size(length: Timeframe) -> Result<BarSize, Error> {
    Ok(if length == Timeframe::MINUTE_1 {
        BarSize::Min
    } else if length == Timeframe::MINUTE_5 {
        BarSize::Min5
    } else if length == Timeframe::MINUTE_15 {
        BarSize::Min15
    } else if length == Timeframe::MINUTE_30 {
        BarSize::Min30
    } else if length == Timeframe::DAY_1 {
        BarSize::Day
    } else {
        return Err(Error::Malformed(format!(
            "no {} bars from Interactive Brokers",
            length.label()
        )));
    })
}

/// How far back the program is asked for `count` bars: whole days, with two to spare for the
/// holidays and half days that hold fewer.
fn duration(length: Timeframe, count: usize) -> HistoryDuration {
    if length == Timeframe::DAY_1 {
        // Calendar days: five of every seven are sessions.
        let days = count * 7 / 5 + 7;
        return if days > 360 {
            ((days / 250 + 1) as i32).years()
        } else {
            (days as i32).days()
        };
    }
    let seconds = count as u64 * (length.nominal_ms() as u64 / 1000);
    let days = seconds.div_ceil(SESSION_SECONDS) + 2;
    (days.min(MOST_DAYS) as i32).days()
}

/// How many bars' worth of time to ask for, for `count` bars of `ticker`.
fn reach(ticker: &str, count: usize) -> usize {
    if option::parse(ticker).is_some() {
        count.saturating_mul(OPTION_REACH)
    } else {
        count
    }
}

/// A latest EARLY request can legitimately have no history. Keep retries
/// separate from live slots and from dated pages. Only callers asking for
/// the same series wait on one another while a subscription is opening.
// Serialize opens per series, but only back off the duration that had no
// data. A longer window can include older trades in a thin market.
type EarlySlot = Arc<Mutex<HashMap<HistoryDuration, Miss>>>;

#[derive(Default)]
pub(super) struct EarlyRequests(Mutex<HashMap<(String, Timeframe), EarlySlot>>);

struct Miss {
    at: i64,
    wait_ms: i64,
}

impl Miss {
    fn blocks(&self, now: i64) -> bool {
        let elapsed = now - self.at;
        // A new EARLY session can now have data, but an identical request
        // must still be at least 15 seconds after the last one.
        let just_opened = Feed::Early.trading(now) && !Feed::Early.trading(self.at);
        elapsed < 15_000 || (elapsed < self.wait_ms && !just_opened)
    }
}

impl EarlyRequests {
    pub(super) fn clear(&self) {
        lock(&self.0).clear();
    }

    fn slot(&self, request: &BarsRequest<'_>, now: i64) -> EarlySlot {
        let mut slots = lock(&self.0);
        slots.retain(|_, slot| {
            // Only inspect idle slots. A caller may be reconnecting while
            // holding its own slot, and reconnecting clears the map.
            if Arc::strong_count(slot) > 1 {
                return true;
            }
            let mut misses = lock(slot);
            misses.retain(|_, miss| now - miss.at < 600_000);
            !misses.is_empty()
        });
        slots
            .entry((request.ticker.to_owned(), request.length))
            .or_default()
            .clone()
    }
}

fn newest(
    gateway: &TwsGateway,
    request: &BarsRequest<'_>,
    size: BarSize,
    contract: &Contract,
    feed: Feed,
) -> Result<Vec<Bar>, Error> {
    let now = gateway.patience.now_ms;
    let slot = (feed == Feed::Early).then(|| gateway.early.slot(request, now()));
    let retry = slot.as_ref().map(|s| lock(s));
    let span = duration(request.length, reach(request.ticker, request.count.max(1)));
    let live_key = (request.ticker.to_owned(), request.length, feed);
    let held = lock(&gateway.live)
        .get(&live_key)
        .cloned()
        .filter(|live| live.usable_for(request.count, span));
    if let Some(live) = &held {
        live.touch();
        if !gateway.patience.lost(live, feed) {
            return Ok(live.newest(request, feed));
        }
    }
    let cached = || {
        held.as_ref()
            .map(|live| live.newest(request, feed))
            .unwrap_or_default()
    };
    if let Some(state) = &retry
        && state.get(&span).is_some_and(|miss| miss.blocks(now()))
    {
        return Ok(cached());
    }
    match ask(gateway, request, size, contract, live_key, span) {
        Ok(rows) => {
            if let Some(mut state) = retry {
                state.remove(&span);
            }
            Ok(rows)
        }
        Err(error) if error.is_no_data() && feed == Feed::Early => {
            if let Some(mut state) = retry {
                let wait_ms = state
                    .get(&span)
                    .map_or(60_000, |miss| (miss.wait_ms * 2).min(300_000));
                state.insert(span, Miss { at: now(), wait_ms });
            }
            Ok(cached())
        }
        Err(error @ (Error::Refused { .. } | Error::TimedOut)) => {
            let Some(live) = held else {
                return Err(error);
            };
            *lock(&live.heard) = Instant::now();
            Ok(live.newest(request, feed))
        }
        Err(error) => Err(error),
    }
}

/// Sends a new kept request and answers with its first bars. The request it replaces, if any,
/// stays until this one has answered.
fn ask(
    gateway: &TwsGateway,
    request: &BarsRequest<'_>,
    size: BarSize,
    contract: &Contract,
    live_key: LiveKey,
    span: HistoryDuration,
) -> Result<Vec<Bar>, Error> {
    gateway.wait_for_history_turn();
    let feed = live_key.2;
    let requested_ms = (gateway.patience.now_ms)();
    let subscription = gateway.call(|client| {
        client
            .historical_data(contract, size)
            .duration(span)
            .what_to_show(WhatToShow::Trades)
            .trading_hours(feed.hours())
            .subscribe_with_updates()
    })?;
    let address = gateway.address();
    let asked = Instant::now();
    let first = loop {
        // In slices, so that a program that quits meanwhile is noticed.
        match subscription.next_timeout(Duration::from_secs(2)) {
            Some(Ok(SubscriptionItem::Data(HistoricalDataFrame::Bars(bars)))) => break bars,
            Some(Ok(SubscriptionItem::Notice(notice))) if notice.is_error() => {
                return Err(Error::Refused {
                    code: notice.code,
                    message: notice.message,
                });
            }
            Some(Ok(_)) => {}
            Some(Err(error)) => return Err(wire_error(error, || address.clone())),
            None if !gateway.is_up() => return Err(Error::NotRunning(address)),
            None if asked.elapsed() >= FIRST_ANSWER_WITHIN => return Err(Error::TimedOut),
            None => {}
        }
    };
    let live = Arc::new(Live {
        bars: std::sync::Mutex::new(BTreeMap::new()),
        requested_ms,
        streamed: AtomicBool::new(false),
        held: request.count,
        span,
        touched: std::sync::Mutex::new(Instant::now()),
        heard: std::sync::Mutex::new(Instant::now()),
        stopped: AtomicBool::new(false),
    });
    for bar in first.iter().filter_map(bar) {
        live.put(bar);
    }
    let answer = live.newest(request, feed);
    keep(gateway, live_key, live, subscription);
    Ok(answer)
}

/// Reads the program's updates into `live` until nobody asks for it.
fn keep(
    gateway: &TwsGateway,
    live_key: LiveKey,
    live: Arc<Live>,
    subscription: ibapi::client::blocking::Subscription<HistoricalDataFrame>,
) {
    {
        let mut kept = lock(&gateway.live);
        if let Some(old) = kept.remove(&live_key) {
            old.stopped.store(true, Ordering::Relaxed);
        }
        let companion = live_key.2 == Feed::Early;
        let same_pool = |key: &LiveKey| (key.2 == Feed::Early) == companion;
        while kept.keys().filter(|key| same_pool(key)).count() >= KEPT {
            let Some(oldest) = kept
                .iter()
                .filter(|(key, _)| same_pool(key))
                .min_by_key(|(_, held)| *lock(&held.touched))
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(held) = kept.remove(&oldest) {
                held.stopped.store(true, Ordering::Relaxed);
            }
        }
        kept.insert(live_key, live.clone());
    }
    let _ = std::thread::Builder::new()
        .name("ibkr-live-bars".to_owned())
        .spawn(move || {
            while !live.stopped.load(Ordering::Relaxed)
                && lock(&live.touched).elapsed() < KEPT_IDLE
                && !subscription.is_terminated()
            {
                match subscription.next_timeout(Duration::from_secs(2)) {
                    Some(Ok(SubscriptionItem::Data(HistoricalDataFrame::Update(update)))) => {
                        if let Some(update) = bar(&update) {
                            live.streamed.store(true, Ordering::Relaxed);
                            live.put(update);
                        }
                    }
                    Some(Ok(SubscriptionItem::Data(_) | SubscriptionItem::Notice(_))) => {}
                    // A gap in the stream or an error: the bars may have missed some, so the
                    // next ask starts it again.
                    Some(Ok(SubscriptionItem::Gap(_)) | Err(_)) => break,
                    None => {}
                }
            }
            live.stopped.store(true, Ordering::Relaxed);
            // Dropping the subscription cancels the request at the program.
        });
}

fn older(
    gateway: &TwsGateway,
    request: &BarsRequest<'_>,
    size: BarSize,
    contract: &Contract,
    before_ms: i64,
    feed: Feed,
) -> Result<Vec<Bar>, Error> {
    let end = OffsetDateTime::from_unix_timestamp_nanos(i128::from(before_ms) * 1_000_000)
        .map_err(|error| Error::Malformed(error.to_string()))?;
    gateway.wait_for_history_turn();
    let data = gateway.call(|client| {
        client
            .historical_data(contract, size)
            .duration(duration(
                request.length,
                reach(request.ticker, request.count.max(1)),
            ))
            .ending(end)
            .what_to_show(WhatToShow::Trades)
            .trading_hours(feed.hours())
            .fetch()
    })?;
    Ok(data
        .bars
        .iter()
        .filter_map(bar)
        .filter(|bar| feed.includes(bar.stamp, request.session))
        .collect())
}

/// A bar of the program as the port has it.
fn bar(bar: &ibapi::market_data::historical::Bar) -> Option<Bar> {
    let stamp = match bar.date {
        BarTimestamp::DateTime(at) => Stamp::Instant(at.unix_timestamp() * 1000),
        BarTimestamp::Date(date) => {
            Stamp::Day(i64::from(date.to_julian_day()) - JULIAN_DAY_OF_EPOCH)
        }
    };
    Some(Bar {
        stamp,
        open: bar.open,
        high: bar.high,
        low: bar.low,
        close: bar.close,
        volume: bar.volume,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_early_open_ends_backoff_but_still_respects_identical_request_pacing() {
        let open = SessionMode::Hours24.grid().day_open_ms(20_803);
        let miss = Miss {
            at: open - 5000,
            wait_ms: 300_000,
        };
        assert!(miss.blocks(open));
        assert!(!miss.blocks(open + 10_000));
    }

    #[test]
    fn minute_bars_are_never_asked_more_than_a_year_of_days() {
        // A full page of an option's half hours reaches past a year of sessions.
        assert_eq!(duration(Timeframe::MINUTE_30, 6_000).to_string(), "365 D");
    }
}
