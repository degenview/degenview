//! Interactive Brokers' bars, minutes to the half hour and days: of the regular session for shares
//! and options, of the whole electronic session for futures (`futures`, which also cuts a front
//! month from its contracts).
//!
//! The program answers the bars that end at a moment, counted in trading time, and is asked for
//! more than are wanted so that a holiday cannot leave a page short of its count (`wire`): a page
//! that comes back short is the start of the share's history. A bar of minutes is stamped where it
//! opens; a day carries its trading date, which is put at the UTC midnight of that date, as the
//! other stock sources' days are.

use super::Ibkr;
use super::wire::{self, provider_error};
use crate::candles::{market_plan, normalize};
use crate::error::{ErrorKind, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::gateway::{Bar, BarsRequest, Stamp};
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::FoldPlan;
use degenview_market_core::market::cme::{self, Term};
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use std::time::Duration;

const DAY_MS: i64 = 86_400_000;
/// How long an answer of past bars is believed: a day's close becomes the settlement hours after
/// the session.
const HELD_FOR: i64 = 600_000;
/// The most answers of past futures bars held.
/// Enough for several charts of a monthly product, each two years of months.
const HELD_ANSWERS: usize = 256;

/// A request for futures bars before a moment: ticker, bar length and moment.
pub(super) type PastBars = (String, Timeframe, i64);

/// What the program answered to one, when, and for how many bars it was asked.
pub(super) struct Held {
    asked: i64,
    count: usize,
    candles: Vec<Kline>,
}

const PAGING: Paging = Paging {
    // A page of the shortest bars is five sessions: one request, a second or less on this computer.
    page: 2_000,
    // Some 130 sessions of minutes, or every day there is.
    max_candles: 50_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

impl KlineEndpoint for Ibkr {
    const SOURCE: DataSource = DataSource::Ibkr;
    const PAGING: Paging = PAGING;

    /// A future keeps its exchange's hours, not the New York session of a share.
    fn plan(&self, symbol: &VenueSymbol, timeframe: Timeframe) -> Result<FoldPlan, ProviderError> {
        market_plan(symbol, timeframe)
    }

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        match cme::parse(id) {
            Some((product, Term::Continuous)) => self.continuous_page(product, base, limit, before),
            Some((product, Term::Month(month))) => {
                self.month_page(product, month, base, limit, before)
            }
            None => self.bars_of(&wire::ticker(id), base, limit, before, false),
        }
    }
}

impl Ibkr {
    /// Up to `limit` bars of `ticker`, oldest first: those before `before`, or the newest.
    /// `over` says that nothing before `before` can change any more, however recent it is.
    pub(super) fn bars_of(
        &self,
        ticker: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
        over: bool,
    ) -> Result<Vec<Kline>, ProviderError> {
        // A front month is cut from months that are over, asked again on every refresh: the
        // program refuses the same request twice in a short while.
        // A held answer serves a shorter ask too: the program counts its duration in whole days,
        // so two counts can be one request to it. Only an answer whose bars have all closed is
        // held: a script's window can end after now, around a bar that is still forming.
        let now = self.clock.now_ms();
        let future = cme::parse(ticker).is_some();
        let past = before
            .filter(|before| future && (over || before.saturating_add(base.nominal_ms()) <= now))
            .map(|before| (ticker.to_owned(), base, before));
        if let Some(key) = &past
            && let Some(held) = lock(&self.past).get(key)
            && now - held.asked < HELD_FOR
            && held.count >= limit
        {
            let skip = held.candles.len().saturating_sub(limit);
            return Ok(held.candles[skip..].to_vec());
        }
        // A window that ends after now is the newest bars: those the program keeps current.
        let ends = before.filter(|before| !future || over || *before <= now);
        let request = BarsRequest {
            ticker,
            length: base,
            before_ms: ends,
            count: limit,
        };
        let bars = match self.gateway.bars(&request) {
            Ok(bars) => bars,
            // Nothing before what was held: the start of the history, not a failure.
            Err(error) if before.is_some() && is_no_data(&error) => Vec::new(),
            Err(error) => return Err(provider_error(error)),
        };
        let mut candles = normalize(
            bars.into_iter()
                .filter_map(|bar| kline(bar, base))
                .collect(),
        );
        if let Some(before) = before {
            candles.retain(|candle| candle.open_time < before);
        }
        candles.drain(..candles.len().saturating_sub(limit));
        if let Some(key) = past {
            let mut held = lock(&self.past);
            if held.len() >= HELD_ANSWERS && !held.contains_key(&key) {
                let oldest = held
                    .iter()
                    .min_by_key(|(_, answer)| answer.asked)
                    .map(|(key, _)| key.clone());
                if let Some(oldest) = oldest {
                    held.remove(&oldest);
                }
            }
            let answer = Held {
                asked: now,
                count: limit,
                candles: candles.clone(),
            };
            held.insert(key, answer);
        }
        Ok(candles)
    }
}

fn is_no_data(error: &crate::ports::gateway::Error) -> bool {
    provider_error(error.clone()).kind == ErrorKind::NoData
}

/// A bar as a candle of `length`, or `None` for one with a price that is no number.
fn kline(bar: Bar, length: Timeframe) -> Option<Kline> {
    let open_time = match bar.stamp {
        Stamp::Instant(ms) => ms,
        Stamp::Day(days) => days.checked_mul(DAY_MS)?,
    };
    [bar.open, bar.high, bar.low, bar.close]
        .iter()
        .all(|price| price.is_finite())
        .then_some(Kline {
            open_time,
            close_time: open_time.checked_add(length.nominal_ms() - 1)?,
            open: bar.open,
            high: bar.high,
            low: bar.low,
            close: bar.close,
            volume: bar.volume.filter(|volume| *volume >= 0.0).unwrap_or(0.0),
        })
}

impl CandleSource for Ibkr {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}
