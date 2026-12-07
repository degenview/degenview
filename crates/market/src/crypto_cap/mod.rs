//! `TOTAL`, `TOTAL2`, `TOTAL3`, `BTC.D`, `ETH.D` and `USDT.D`: TradingView's `CRYPTOCAP` indices, read from
//! the global-metrics history behind CoinMarketCap's website (`api.coinmarketcap.com/data-api`).
//!
//! That API is unofficial and undocumented, so it can change or go away, and it takes no key: these
//! charts never read the Pro API key the gauges of [`crate::cmc`] use. Its readings are price
//! samples, folded into candles the way CoinGecko's are
//! ([`degenview_market_core::market::samples`]): five-minute readings serve candles of a whole
//! number of five minutes, hourly readings whole hours, daily readings whole days. There is no
//! older-history paging: a chart asks for as many candles as it shows.
//!
//! **One model for what a candle is made of.** A candle that has closed is built from the coarse
//! readings alone (a closed daily candle is CoinMarketCap's daily snapshot reading or readings in
//! that UTC day, so the open, high, low and close of a closed day come from few samples), and so it
//! never changes again. The candle still open, the one that holds now, is built from fine readings
//! from the start of its bucket to now (`with_open_bucket`: five-minute readings for a bucket of up
//! to a week, hourly up to eleven weeks, through the same kept windows as any reading), and the
//! coarse readings inside it are dropped so that it is not a mixture. When the fine readings cannot
//! be read, the open candle is built from the coarse ones. Tether's dominance also reads Tether's own cap
//! from the same website, hourly or daily, held across the readings between its points; its
//! history is asked for only when that index is.
//!
//! Its concerns are beside this file: `interval` (the spacings and the windows of a request),
//! `rest` and `parse` (one window's request and answer), `windows` (what is kept of each), `quotes`
//! (watchlist prices) and `search` (the fixed list of indices).

mod interval;
mod parse;
mod quotes;
mod rest;
mod search;
#[cfg(test)]
mod tests;
mod windows;

use super::ports::cache::CacheStore;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::{Http, Pace};
use super::venue::Venue;
use super::venue::candles::{Candles, NewestCandles};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::market::bucket::bucket_start_ms;
use degenview_market_core::market::crypto_cap::{self, CryptoCap as Index, Reading, with_tether};
use degenview_market_core::market::samples;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use interval::{HISTORY_START_MS, Interval, Window};
use std::sync::Arc;

pub struct CryptoCap {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    cache: Arc<dyn CacheStore>,
}

impl CryptoCap {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            cache: context.cache.clone(),
        }
    }
}

/// The schedule of `api.coinmarketcap.com/data-api`, which has no published limit. Twelve requests
/// in a row were all answered (2026-11-21); it does answer "the system is busy" under load. A
/// second a request keeps a chart's few windows from arriving as a burst.
const PACE: Pace = Pace::CryptoCap;

static INFO: VenueInfo = VenueInfo {
    id: DataSource::CryptoCap,
    // Each window of readings is kept on its own, so a series is cheap to build again.
    caching: Caching::Never,
    pace: Some(PACE),
};

impl Venue for CryptoCap {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Newest(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}

impl NewestCandles for CryptoCap {
    fn fetch_newest(
        &self,
        symbol: &VenueSymbol,
        timeframe: Timeframe,
        count: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let index = index_of(symbol)?;
        let interval = Interval::for_timeframe(timeframe)
            .ok_or_else(|| ProviderError::unsupported(DataSource::CryptoCap, timeframe))?;
        let now = self.clock.now_ms();
        let from = now - count as i64 * timeframe.nominal_ms();
        let windows = interval.windows(from, now);
        let readings =
            windows::readings(&*self.cache, interval, &windows, now, |interval, window| {
                rest::fetch_window(&*self.http, interval, window)
            })?;
        let readings =
            self.with_open_bucket(readings, interval, bucket_start_ms(timeframe, now), now);
        let readings = self.with_tether_of(index, interval, from, now, readings)?;
        candles(index, timeframe, count, &windows, &readings)
    }
}

impl CryptoCap {
    /// `readings` of the coarse `interval`, with the candle still open (the bucket that began at
    /// `open_ms` and holds `now_ms`) made of fine readings instead: those after `open_ms`, which
    /// replace the coarse ones there. A reading on `open_ms` closes the candle before it, which is
    /// the coarse readings' to say. Without fine readings (none finer than `interval`, a bucket
    /// that reaches back further than two windows hold, or a request that failed) the coarse
    /// readings stand, and a failure is no error: they are a series of their own.
    fn with_open_bucket(
        &self,
        mut readings: Vec<Reading>,
        interval: Interval,
        open_ms: i64,
        now_ms: i64,
    ) -> Vec<Reading> {
        let Some((fine, windows)) = interval.finer_over(open_ms, now_ms) else {
            return readings;
        };
        let Ok(fine_readings) =
            windows::readings(&*self.cache, fine, &windows, now_ms, |interval, window| {
                rest::fetch_window(&*self.http, interval, window)
            })
        else {
            return readings;
        };
        let open: Vec<Reading> = fine_readings
            .into_iter()
            .filter(|reading| reading.time_ms > open_ms)
            .collect();
        if open.is_empty() {
            return readings;
        }
        readings.retain(|reading| reading.time_ms <= open_ms);
        readings.extend(open);
        readings
    }

    /// `readings`, with the cap of Tether each is made at when `index` is Tether's dominance, which
    /// the global history has no figure of: its own history is asked for then, and for no other
    /// index. Tether's points are hourly or daily, so one is held across the readings after it;
    /// the history is read from a point before `from_ms`, so that the first reading has one to hold.
    fn with_tether_of(
        &self,
        index: &Index,
        interval: Interval,
        from_ms: i64,
        now_ms: i64,
        readings: Vec<Reading>,
    ) -> Result<Vec<Reading>, ProviderError> {
        if !index.needs_tether() {
            return Ok(readings);
        }
        let tether = interval.tether();
        let windows = tether.windows(from_ms - tether.spacing_ms(), now_ms);
        let caps = windows::tether_caps(
            &*self.cache,
            tether,
            &windows,
            now_ms,
            |interval, window| rest::fetch_tether_window(&*self.http, interval, window),
        )?;
        Ok(with_tether(&readings, &caps))
    }
}

/// The index a chart's symbol names.
pub(crate) fn index_of(symbol: &VenueSymbol) -> Result<&'static Index, ProviderError> {
    crypto_cap::find(symbol.as_str())
        .ok_or_else(|| ProviderError::new(DataSource::CryptoCap, ErrorKind::UnknownSymbol))
}

/// The newest `count` candles of `index` the readings of `windows` make. A candle opens where the
/// one before it closed, which the readings do not say of their first bucket when the windows do
/// not reach the start of the history: that one is cut by the first window, so it is left out
/// (unless it is all there is), and a candle is the same whichever window it was asked in.
fn candles(
    index: &Index,
    timeframe: Timeframe,
    count: usize,
    windows: &[Window],
    readings: &[Reading],
) -> Result<Vec<Kline>, ProviderError> {
    let candles = samples::fold_samples(&index.samples(readings), timeframe);
    if candles.is_empty() {
        return Err(ProviderError::new(DataSource::CryptoCap, ErrorKind::NoData));
    }
    let reaches_start = windows
        .first()
        .is_some_and(|window| window.start_ms <= HISTORY_START_MS);
    let unanchored = usize::from(!reaches_start && candles.len() > 1);
    let start = candles.len().saturating_sub(count).max(unanchored);
    Ok(candles[start..].to_vec())
}
