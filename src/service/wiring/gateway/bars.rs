//! History and the newest bars.
//!
//! A chart's newest bars come from one `keepUpToDate` request per chart and bar size, kept while
//! the chart asks for them: the first ask sends it and waits for the bars, later asks (every few
//! seconds) are answered from what it has streamed since. Older pages are one request each, ending
//! where the chart's oldest bar begins.

use super::TwsGateway;
use degenview_market::ports::gateway::{Bar, BarsRequest, Error, Stamp};
use degenview_market_core::Timeframe;
use degenview_market_core::lock::lock;
use degenview_market_core::market::cme;
use degenview_market_core::market::option;
use degenview_market_core::market::session;
use ibapi::contracts::{Contract, SecurityType};
use ibapi::market_data::TradingHours;
use ibapi::market_data::historical::{
    BarSize, BarTimestamp, HistoricalDataFrame, ToDuration, WhatToShow,
};
use ibapi::subscriptions::SubscriptionItem;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use time::OffsetDateTime;

/// Seconds of a regular US session: 09:30 to 16:00.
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
pub(super) const ANSWER_WITHIN: Duration = Duration::from_secs(40);
/// How long a kept request stays when no chart asks for it.
const KEPT_IDLE: Duration = Duration::from_secs(150);
/// How long a kept request may say nothing while the market is open before it is asked again. The
/// program updates one every five seconds, traded or not; without real-time permission it sends
/// the first bars and then nothing, not even an error.
const QUIET: Duration = Duration::from_secs(60);
/// The most requests kept at once: the program limits what a connection streams.
const KEPT: usize = 6;

/// When a kept request that says nothing is given up on.
#[derive(Clone, Copy)]
pub(super) struct Patience {
    pub(super) quiet: Duration,
    pub(super) now_ms: fn() -> i64,
    /// How long one question may go unanswered.
    pub(super) answer: Duration,
    /// How long a product's list of months is believed.
    pub(super) chain_kept: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            quiet: QUIET,
            now_ms: super::lookup::now_ms,
            answer: ANSWER_WITHIN,
            chain_kept: super::futures::KEPT,
        }
    }
}

impl Patience {
    fn lost(self, ticker: &str, heard: Instant) -> bool {
        heard.elapsed() >= self.quiet && is_open(ticker, (self.now_ms)())
    }
}

/// Whether the market `ticker` names trades at `now_ms`: a future by its exchange's session.
pub(super) fn is_open(ticker: &str, now_ms: i64) -> bool {
    match cme::parse(ticker) {
        Some((product, _)) => {
            !cme::month_is_over(ticker, now_ms) && product.contract.grid.trades_at(now_ms)
        }
        None => session::is_trading(now_ms),
    }
}

pub(super) type LiveKey = (String, Timeframe);

/// The newest bars of one chart, current while a thread reads the program's updates into them.
pub(super) struct Live {
    bars: std::sync::Mutex<BTreeMap<i64, Bar>>,
    /// How many bars the first answer held at most: a chart asking for more asks again.
    held: AtomicUsize,
    touched: std::sync::Mutex<Instant>,
    /// When the program last sent a bar.
    heard: std::sync::Mutex<Instant>,
    stopped: AtomicBool,
}

impl Live {
    fn touch(&self) {
        *lock(&self.touched) = Instant::now();
    }

    fn usable_for(&self, count: usize) -> bool {
        !self.stopped.load(Ordering::Relaxed) && self.held.load(Ordering::Relaxed) >= count
    }

    fn newest(&self, count: usize) -> Vec<Bar> {
        let bars = lock(&self.bars);
        let skip = bars.len().saturating_sub(count);
        bars.values().skip(skip).cloned().collect()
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
    let contract = super::futures::contract(gateway, request.ticker)?;
    let scale = super::futures::scale(gateway, request.ticker)?;
    let mut bars = match request.before_ms {
        None => newest(gateway, request, size, &contract),
        Some(before_ms) => older(gateway, request, size, &contract, before_ms),
    }?;
    if scale != 1.0 {
        for bar in &mut bars {
            for price in [&mut bar.open, &mut bar.high, &mut bar.low, &mut bar.close] {
                *price *= scale;
            }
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

/// A future's bars are of its whole session, electronic hours included; a share's of the regular one.
fn hours(ticker: &str) -> TradingHours {
    if cme::parse(ticker).is_some() {
        TradingHours::Extended
    } else {
        TradingHours::Regular
    }
}

/// Seconds `ticker` trades in a day.
fn session_seconds(ticker: &str) -> u64 {
    cme::parse(ticker).map_or(SESSION_SECONDS, |(product, _)| {
        product.contract.grid.open_week_ms() as u64 / 5 / 1000
    })
}

/// How far back the program is asked for `count` bars: whole days, with two to spare for the
/// holidays and half days that hold fewer.
fn duration(
    ticker: &str,
    length: Timeframe,
    count: usize,
) -> ibapi::market_data::historical::Duration {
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
    let days = seconds.div_ceil(session_seconds(ticker)) + 2;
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

fn newest(
    gateway: &TwsGateway,
    request: &BarsRequest<'_>,
    size: BarSize,
    contract: &Contract,
) -> Result<Vec<Bar>, Error> {
    let live_key = (request.ticker.to_owned(), request.length);
    let held = lock(&gateway.live)
        .get(&live_key)
        .cloned()
        .filter(|live| live.usable_for(request.count));
    let Some(live) = held else {
        return ask(gateway, request, size, contract, live_key);
    };
    live.touch();
    if !gateway.patience.lost(request.ticker, *lock(&live.heard)) {
        return Ok(live.newest(request.count));
    }
    match ask(gateway, request, size, contract, live_key) {
        // A program that will not answer just now leaves the chart the bars it has, and is asked
        // again after as long a silence.
        Err(Error::Refused { .. } | Error::TimedOut) => {
            *lock(&live.heard) = Instant::now();
            Ok(live.newest(request.count))
        }
        answer => answer,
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
) -> Result<Vec<Bar>, Error> {
    gateway.wait_for_history_turn();
    let wanted = request.count.max(1);
    let subscription = gateway.call(|client| {
        client
            .historical_data(contract, size)
            .duration(duration(
                request.ticker,
                request.length,
                reach(request.ticker, wanted),
            ))
            .what_to_show(WhatToShow::Trades)
            .trading_hours(hours(request.ticker))
            .subscribe_with_updates()
    })?;
    let mut first = None;
    gateway.answer(
        |wait| subscription.next_timeout(wait),
        || subscription.is_terminated(),
        |frame| {
            if let HistoricalDataFrame::Bars(bars) = frame {
                first = Some(bars);
            }
            first.is_some()
        },
    )?;
    let first = first.ok_or(Error::TimedOut)?;
    let live = Arc::new(Live {
        bars: std::sync::Mutex::new(BTreeMap::new()),
        held: AtomicUsize::new(wanted),
        touched: std::sync::Mutex::new(Instant::now()),
        heard: std::sync::Mutex::new(Instant::now()),
        stopped: AtomicBool::new(false),
    });
    for bar in first.iter().filter_map(bar) {
        live.put(bar);
    }
    let answer = live.newest(request.count);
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
        while kept.len() >= KEPT {
            let Some(oldest) = kept
                .iter()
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
) -> Result<Vec<Bar>, Error> {
    let end = OffsetDateTime::from_unix_timestamp_nanos(i128::from(before_ms) * 1_000_000)
        .map_err(|error| Error::Malformed(error.to_string()))?;
    gateway.wait_for_history_turn();
    let subscription = gateway.call(|client| {
        client
            .historical_data(contract, size)
            .duration(duration(
                request.ticker,
                request.length,
                reach(request.ticker, request.count.max(1)),
            ))
            .ending(end)
            .what_to_show(WhatToShow::Trades)
            .trading_hours(hours(request.ticker))
            .subscribe()
    })?;
    let mut bars = None;
    gateway.answer(
        |wait| subscription.next_timeout(wait),
        || subscription.is_terminated(),
        |frame| {
            if let HistoricalDataFrame::Bars(sent) = frame {
                bars = Some(sent);
            }
            bars.is_some()
        },
    )?;
    Ok(bars.unwrap_or_default().iter().filter_map(bar).collect())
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
    fn minute_bars_are_never_asked_more_than_a_year_of_days() {
        // A full page of an option's half hours reaches past a year of sessions.
        assert_eq!(
            duration("AAPL", Timeframe::MINUTE_30, 6_000).to_string(),
            "365 D"
        );
    }
}
