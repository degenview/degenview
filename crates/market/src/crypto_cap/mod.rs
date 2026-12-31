//! `TOTAL`, `TOTAL2`, `TOTAL3`, `BTC.D`, `ETH.D`, `USDT.D`, `OTHERS` and `OTHERS.D`: TradingView's `CRYPTOCAP` indices, read from
//! the global-metrics history behind CoinMarketCap's website (`api.coinmarketcap.com/data-api`) and
//! made TradingView's: it counts the top 125 coins, not the whole market (`composition`).
//!
//! That API is unofficial and undocumented, so it can change or go away, and it takes no key: these
//! charts never read the Pro API key the gauges of [`crate::cmc`] use. Its readings are price
//! samples, folded into candles the way CoinGecko's are
//! ([`degenview_market_core::market::samples`]): five-minute readings serve candles of a whole
//! number of five minutes, hourly readings whole hours, daily readings whole days. A chart asks
//! for the newest candles and pages back from them to the start of the history; a page is built by
//! the same rule as the newest candles, only up to where it ends.
//!
//! **One model for what a candle is made of** (`plan`): the finest readings that cover it, never
//! two spacings in one candle, open or closed. The series is cut at fixed candle starts into a
//! stretch of five-minute readings (the newest), one of hourly readings and, for a chart of days,
//! the daily readings before them. A cut is the first candle start inside the two newest windows
//! of its spacing's grid, so it moves only when a window begins, and a candle keeps the spacing it
//! was made of for at least a window (a week at five minutes, eleven weeks at one hour), through
//! its close and a restart of the app. A closed day is therefore not CoinMarketCap's daily
//! snapshot alone until it is old: its high and low are those of the five-minute readings that
//! made it while it was open. A stretch that cannot be read is left to the next coarser spacing,
//! whole. Tether's dominance also reads Tether's own cap from the same website, one pairing rule
//! for every reading (`with_tether`: the newest hourly point at or before it, else the daily one),
//! so a chart and a watchlist price say the same of one reading; its history is asked for only
//! when that index is. `OTHERS` and `OTHERS.D` read the history of every coin that was among the
//! ten biggest on the chart's days the same way (`with_others`).
//!
//! Its concerns are beside this file: `composition` (what TradingView counts: the listing of coins,
//! the share they are of the whole market, the newest figures), `interval` (the spacings and the
//! windows of a request),
//! `plan` (which spacing makes which candle), `rest` and `parse` (one window's request and answer),
//! `windows` (what is kept of each), `quotes`
//! (watchlist prices) and `search` (the fixed list of indices).

mod composition;
mod interval;
mod parse;
mod plan;
mod quotes;
mod rest;
mod search;
#[cfg(test)]
mod tests;
mod windows;

use super::ports::cache::CacheStore;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Pace;
use super::venue::Venue;
use super::venue::candles::{CandleRequest, CandleSource, Candles, Span as CandleSpan};
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::market::crypto_cap::{
    self, BITCOIN_ID, Coin, CoinCap, Coins, Composition, CryptoCap as Index, ETHER_ID, HELD_FOR_MS,
    History, Needs, PAST_SHARES, PastShares, Reading, TETHER_ID, TRADINGVIEW, altcoin_shares,
    lacks_ether, leaders, with_ether, with_others, with_tether,
};
use degenview_market_core::market::samples;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use interval::{HISTORY_START_MS, Interval};
use plan::Span;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Clone)]
pub struct CryptoCap {
    site: rest::Site,
    clock: Arc<dyn Clock>,
    cache: Arc<dyn CacheStore>,
    /// What the past is scaled by ([`TRADINGVIEW`]).
    history: History<'static>,
    /// The excluded coins' share of the days that need no request ([`PAST_SHARES`]).
    past: PastShares,
    /// Whether a round of prices has been asked for since the start.
    priced: Arc<AtomicBool>,
    /// Whether coin histories are being read behind a round of prices.
    refreshing: Arc<AtomicBool>,
}

impl CryptoCap {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            site: rest::Site::new(context.http.clone(), context.clock.clone()),
            clock: context.clock.clone(),
            cache: context.cache.clone(),
            history: TRADINGVIEW,
            past: PAST_SHARES,
            priced: Arc::default(),
            refreshing: Arc::default(),
        }
    }
}

impl CryptoCap {
    /// This venue asking the website nothing, so that every answer comes from what is kept.
    fn kept_only(&self) -> Self {
        Self {
            site: self.site.closed(),
            ..self.clone()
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
    // Built again from the kept windows, which also follows the factors and spacings as they move.
    older_pages: OlderPages::Refetch,
    pace: Some(PACE),
};

impl Venue for CryptoCap {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}

impl CandleSource for CryptoCap {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let index = index_of(request.symbol)?;
        let timeframe = request.timeframe;
        let coarse = Interval::for_timeframe(timeframe)
            .ok_or_else(|| ProviderError::unsupported(DataSource::CryptoCap, timeframe))?;
        let now = self.clock.now_ms();
        let nominal = timeframe.nominal_ms();
        // The candles that open in `[start_ms, end_ms)` are wanted, made of the readings of
        // `[from, to]`.
        let (start_ms, end_ms, from, to) = match request.span {
            CandleSpan::Latest(count) => {
                let from = now - count as i64 * nominal;
                (i64::MIN, i64::MAX, from, now)
            }
            CandleSpan::Between {
                start_ms,
                end_ms,
                max,
            } => {
                if end_ms <= HISTORY_START_MS {
                    return Ok(Vec::new());
                }
                let to = end_ms.min(now);
                // One more than wanted, whose close is the first one's open.
                let reach = (max as i64).saturating_add(1).saturating_mul(nominal);
                let from = to
                    .saturating_sub(reach)
                    .max(start_ms.saturating_sub(nominal));
                (start_ms, end_ms, from, to)
            }
        };
        let spans = plan::plan(coarse, timeframe, from, to, now);
        let finest = spans.last().map(|span| span.interval);
        let (mut readings, first_window) = self.read_spans(spans, (from, to), now)?;
        // A page that ends in the past has no open candle to close on the figure of now.
        if finest != Some(Interval::Minutes5) && end_ms > now {
            self.push_newest(&mut readings, now);
        }
        // Before the first reading the website answers, an older page has none.
        if readings.is_empty() && matches!(request.span, CandleSpan::Between { .. }) {
            return Ok(Vec::new());
        }
        let composition = self.composition()?;
        let (readings, _) =
            self.completed(index.needs(), &composition, (from, to), now, readings)?;
        let readings = self.counted(&composition, &readings)?;
        let mut candles = candles(index, timeframe, first_window, &readings);
        candles.retain(|candle| candle.open_time >= start_ms && candle.open_time < end_ms);
        candles.drain(..candles.len().saturating_sub(request.span.count()));
        // An empty page is the start of this index's history; an empty chart is an error.
        if candles.is_empty() && matches!(request.span, CandleSpan::Latest(_)) {
            return Err(ProviderError::new(DataSource::CryptoCap, ErrorKind::NoData));
        }
        Ok(candles)
    }
}

impl CryptoCap {
    /// The readings of `spans`, oldest first, each span's own, and where the first window begins.
    /// A span that cannot be read (a request that failed with nothing kept, or an answer with no
    /// readings) is left to the span before it, which then reads on past its own end, so no candle
    /// is made of two spacings; the oldest span failing is the chart's error.
    fn read_spans(
        &self,
        mut spans: Vec<Span>,
        (from_ms, to_ms): (i64, i64),
        now_ms: i64,
    ) -> Result<(Vec<Reading>, Option<i64>), ProviderError> {
        let mut taken: Vec<Vec<Reading>> = Vec::new();
        let mut index = spans.len();
        while index > 0 {
            index -= 1;
            let span = spans[index].clone();
            let read = windows::readings(
                &*self.cache,
                span.interval,
                &span.windows,
                now_ms,
                |interval, window| rest::fetch_window(&self.site, interval, window),
            );
            match read {
                Ok(readings) if index == 0 || !readings.is_empty() => {
                    taken.push(
                        readings
                            .into_iter()
                            .filter(|r| span.takes(r.time_ms))
                            .collect(),
                    );
                }
                Err(error) if index == 0 => return Err(error),
                _ => {
                    spans[index - 1] = spans[index - 1].absorbing(&span, from_ms, to_ms);
                }
            }
        }
        taken.reverse();
        let first_window = spans
            .first()
            .and_then(|span| span.windows.first())
            .map(|window| window.start_ms);
        Ok((taken.concat(), first_window))
    }

    /// Ends `readings` with the newest five-minute reading, when it is newer than theirs: the
    /// candle still open closes on the figure the watchlist shows, whichever spacing it is made of
    /// (a quarter of daily readings would otherwise close on one up to a day old). Only that one
    /// reading is added, so the rest of the candle keeps its own spacing; a request that fails
    /// leaves the close where its spacing has it.
    fn push_newest(&self, readings: &mut Vec<Reading>, now_ms: i64) {
        let spacing = Interval::Minutes5.spacing_ms();
        let newest = windows::readings(
            &*self.cache,
            Interval::Minutes5,
            &Interval::Minutes5.windows(now_ms - 2 * spacing, now_ms),
            now_ms,
            |interval, window| rest::fetch_window(&self.site, interval, window),
        );
        if let Ok(fine) = newest
            && let Some(newest) = fine.last()
            && readings
                .last()
                .is_none_or(|last| newest.time_ms > last.time_ms)
        {
            readings.push(*newest);
        }
    }

    /// `readings` with what `index` is made of and the global history has no figure of, asked
    /// for then and for no other index: Tether's cap for its dominance, the caps of the coins
    /// `OTHERS` leaves out (those of the past and those of `composition`). With them the instant
    /// up to which every coin read for the newest of them has been heard from: a later reading
    /// holds an older figure of one.
    fn completed(
        &self,
        needs: Needs,
        composition: &Composition,
        (from_ms, to_ms): (i64, i64),
        now_ms: i64,
        mut readings: Vec<Reading>,
    ) -> Result<(Vec<Reading>, i64), ProviderError> {
        if needs.ether {
            readings = self.filled_ether(readings, now_ms)?;
        }
        let grid = plan::region_start(Interval::Hour1, now_ms);
        match needs.coins {
            None => Ok((readings, i64::MAX)),
            Some(Coins::Tether) => {
                let (hourly, daily) =
                    self.coin_history(TETHER_ID, grid, (from_ms, to_ms), now_ms)?;
                let heard = hourly.last().or(daily.last()).map(|cap| cap.time_ms);
                Ok((
                    with_tether(&readings, &hourly, &daily),
                    heard.unwrap_or(i64::MAX),
                ))
            }
            Some(Coins::Leaders) => {
                // The days held need no coin. After them the coins are read, from a little
                // before so their shares are held into the first reading.
                let end = self.past.end_ms();
                let held = readings.partition_point(|reading| reading.time_ms < end);
                let (past, recent) = readings.split_at(held);
                let mut filled = self.past.filled(past);
                if recent.is_empty() {
                    return Ok((filled, i64::MAX));
                }
                let from_ms = from_ms.max(end - HELD_FOR_MS);
                // Each coin over the span it may have been among them; one in the listing's ten
                // that the list does not have up to now, over as much of the chart as is asked for.
                let mut spans: BTreeMap<u64, (i64, i64)> = BTreeMap::new();
                for (id, from, to) in leaders(from_ms, to_ms) {
                    let span = spans.entry(id).or_insert((from, to));
                    *span = (span.0.min(from), span.1.max(to));
                }
                for id in composition.leader_ids {
                    if ![0, BITCOIN_ID, ETHER_ID].contains(&id) {
                        let span = spans.entry(id).or_insert((from_ms, to_ms));
                        span.1 = to_ms;
                    }
                }
                // The whole market the shares are of, at the spacing of the coins' points and
                // not of the chart.
                let hourly_from = grid.max(from_ms - Interval::Hour1.spacing_ms());
                let hourly_market = if to_ms >= hourly_from {
                    self.market(Interval::Hour1, (hourly_from, to_ms), now_ms)?
                } else {
                    Vec::new()
                };
                let daily_market = if from_ms - Interval::Hour1.spacing_ms() < hourly_from {
                    let from = from_ms - Interval::Day1.spacing_ms();
                    self.market(Interval::Day1, (from, hourly_from.min(to_ms)), now_ms)?
                } else {
                    Vec::new()
                };
                let mut heard = i64::MAX;
                let coins = spans
                    .into_iter()
                    .map(|(id, (from, to))| {
                        let (hourly, mut daily) =
                            self.coin_history(id, grid, (from, to), now_ms)?;
                        // One series: the daily points up to where the hourly ones begin.
                        if let Some(first) = hourly.first() {
                            daily.retain(|cap| cap.time_ms < first.time_ms);
                        }
                        let mut points = altcoin_shares(&daily_market, &daily);
                        points.extend(altcoin_shares(&hourly_market, &hourly));
                        if to >= now_ms
                            && let Some(last) = points.last()
                        {
                            heard = heard.min(last.0);
                        }
                        Ok(Coin { id, shares: points })
                    })
                    .collect::<Result<Vec<_>, ProviderError>>()?;
                filled.extend(with_others(recent, &coins));
                Ok((filled, heard))
            }
        }
    }

    /// The global history at `interval` over `span`, as the charts keep it.
    fn market(
        &self,
        interval: Interval,
        (from_ms, to_ms): (i64, i64),
        now_ms: i64,
    ) -> Result<Vec<Reading>, ProviderError> {
        windows::readings(
            &*self.cache,
            interval,
            &interval.windows(from_ms, to_ms),
            now_ms,
            |interval, window| rest::fetch_window(&self.site, interval, window),
        )
    }

    /// `readings` with Ether's share where the global history has none, from the daily history of
    /// Ether itself, which only a chart reaching that far back asks for.
    fn filled_ether(
        &self,
        readings: Vec<Reading>,
        now_ms: i64,
    ) -> Result<Vec<Reading>, ProviderError> {
        let mut lacking = readings.iter().filter(|reading| lacks_ether(reading));
        let Some(first) = lacking.next() else {
            return Ok(readings);
        };
        let last = lacking.next_back().unwrap_or(first);
        let interval = Interval::Day1;
        let caps = windows::coin_caps(
            &*self.cache,
            ETHER_ID,
            interval,
            &interval.windows(first.time_ms - interval.spacing_ms(), last.time_ms),
            now_ms,
            |interval, window| rest::fetch_coin_window(&self.site, ETHER_ID, interval, window),
        )?;
        Ok(with_ether(&readings, &caps))
    }

    /// The hourly and daily caps of one coin behind a chart, over `span` of it. Hourly points are
    /// read from `grid_ms` on, or from just before the span begins, and only when it reaches
    /// there; daily ones only when it begins before the hourly ones do.
    fn coin_history(
        &self,
        id: u64,
        grid_ms: i64,
        (from_ms, to_ms): (i64, i64),
        now_ms: i64,
    ) -> Result<(Vec<CoinCap>, Vec<CoinCap>), ProviderError> {
        let read = |interval: Interval, from: i64, to: i64| {
            windows::coin_caps(
                &*self.cache,
                id,
                interval,
                &interval.windows(from, to),
                now_ms,
                |interval, window| rest::fetch_coin_window(&self.site, id, interval, window),
            )
        };
        let hourly_from = grid_ms.max(from_ms - Interval::Hour1.spacing_ms());
        let hourly = if to_ms >= hourly_from {
            read(Interval::Hour1, hourly_from, to_ms)?
        } else {
            Vec::new()
        };
        let daily = if from_ms - Interval::Hour1.spacing_ms() < hourly_from {
            read(
                Interval::Day1,
                from_ms - Interval::Day1.spacing_ms(),
                hourly_from.min(to_ms),
            )?
        } else {
            Vec::new()
        };
        Ok((hourly, daily))
    }
}

/// The index a chart's symbol names.
pub(crate) fn index_of(symbol: &VenueSymbol) -> Result<&'static Index, ProviderError> {
    crypto_cap::find(symbol.as_str())
        .ok_or_else(|| ProviderError::new(DataSource::CryptoCap, ErrorKind::UnknownSymbol))
}

/// The candles of `index` the readings of `windows` make, oldest first. A candle opens where the
/// one before it closed, which the readings do not say of their first bucket when the windows do
/// not reach the start of the history: that one is cut by the first window, so it is left out
/// (unless it is all there is), and a candle is the same whichever window it was asked in.
fn candles(
    index: &Index,
    timeframe: Timeframe,
    first_window_start: Option<i64>,
    readings: &[Reading],
) -> Vec<Kline> {
    let mut candles = samples::fold_samples(&index.samples(readings), timeframe);
    let reaches_start = first_window_start.is_some_and(|start| start <= HISTORY_START_MS);
    if !reaches_start && candles.len() > 1 {
        candles.remove(0);
    }
    candles
}
