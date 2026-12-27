//! A perpetual's open interest as a market of its own (`BTCUSDT.P_OI`), for the venues that keep
//! its history: candles made from samples of it, a watchlist price, and the search that finds it.
//! The venue only says how samples and the current reading are asked for ([`Samples`]); what was
//! read is kept ([`SampleCache`]). A chart's finest samples are kept on this computer too, and of
//! its readings the range seen within each five minutes, so that its candles are the same after a
//! relaunch.
//!
//! TradingView builds these candles from readings taken several times a minute, and the venues'
//! histories hold one every five. So the recent candles are made from the five-minute history,
//! and the forming one also from the current reading, which leaves its wick behind.

mod cache;

pub(crate) use cache::SampleCache;

use crate::error::{ErrorKind, ProviderError, Scope};
use crate::ports::archive::{CandleArchive, Series};
use crate::venue::candles::{CandleRequest, Span};
use crate::venue::quotes::{Outcome, QuoteRequest};
use crate::venue::search::Found;
use degenview_market_core::Listing;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::{
    OPEN_INTEREST_SUFFIX, split_market, split_open_interest,
};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::market::search_text::normalize;
use degenview_market_core::{DataSource, Kline, Timeframe};

const DAY_MS: i64 = 86_400_000;
/// How far back candles are made from the finest samples: all but a day of what Binance keeps.
/// A year of them would be a thousand requests to Bybit, so older candles are read coarser.
/// How far back one page reads what the venue has forgotten, further where a candle is longer.
const OLDER_PAGE_MS: i64 = 128 * DAY_MS;
const FINE_MS: i64 = 29 * DAY_MS;

/// The open interest held at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sample {
    pub time_ms: i64,
    pub value: f64,
}

/// A venue's history of open interest.
pub(crate) trait Samples {
    /// The samples of `symbol`'s perpetual taken `period` apart from `from_ms` to `to_ms`, both
    /// included, oldest first. Those the venue no longer keeps are left out.
    fn samples(
        &self,
        perpetual: &str,
        period: Timeframe,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<Sample>, ProviderError>;

    /// The open interest of `symbol`'s perpetual now, at the venue's time of reading it.
    fn reading(&self, perpetual: &str) -> Result<Sample, ProviderError>;

    /// How far back [`Self::samples`] reaches, for a venue whose history forgets.
    fn kept_from(&self, _now_ms: i64) -> Option<i64> {
        None
    }

    /// What is older than that, from wherever else the venue has it: all there is from `from_ms`
    /// to `to_ms`, ascending, fine enough for candles made from samples `period` apart. None
    /// where the venue has nothing that fine.
    fn older(
        &self,
        _perpetual: &str,
        _period: Timeframe,
        _from_ms: i64,
        _to_ms: i64,
    ) -> Result<Vec<Sample>, ProviderError> {
        Ok(Vec::new())
    }

    fn cache(&self) -> &SampleCache;

    fn archive(&self) -> &dyn CandleArchive;
}

/// The finest samples kept on this computer: each a candle of one value, in the venue's archive.
fn kept_series(source: DataSource, symbol: &str) -> Series {
    // Release candidate 60 filed Bybit's under the symbol itself, counted one side only: half of
    // what is read now, so they are left where they are and not read.
    let symbol = match source {
        DataSource::Bybit => format!("{symbol}#both"),
        _ => symbol.to_owned(),
    };
    Series {
        source,
        symbol,
        length: Timeframe::MINUTE_5,
    }
}

/// Stores those of `samples` this run has not stored yet. An archive that cannot be written
/// leaves the chart as it is, with candles that may be narrower after a relaunch.
fn keep(venue: &impl Samples, series: &Series, samples: &[Sample]) {
    let new = venue.cache().unkept(&series.symbol, samples);
    if new.is_empty() {
        return;
    }
    let step = series.length.nominal_ms();
    let candles: Vec<Kline> = new
        .iter()
        .map(|sample| Kline {
            open_time: sample.time_ms,
            close_time: sample.time_ms + step - 1,
            open: sample.value,
            high: sample.value,
            low: sample.value,
            close: sample.value,
            volume: 0.0,
        })
        .collect();
    let _ = venue.archive().store(series, &candles, None);
}

/// What the readings of each five minutes reached: one candle for all of them, however often the
/// venue is asked.
fn seen_series(kept: &Series) -> Series {
    Series {
        symbol: format!("{}#seen", kept.symbol),
        ..kept.clone()
    }
}

/// Widens the kept candle of `reading`'s five minutes to take it in.
fn note(venue: &impl Samples, series: &Series, reading: Sample) {
    let step = series.length.nominal_ms();
    let open_time = reading.time_ms - reading.time_ms.rem_euclid(step);
    let value = reading.value;
    let _ = venue.archive().merge(series, open_time, &mut |held, _| {
        let mut seen = held.cloned().unwrap_or(Kline {
            open_time,
            close_time: open_time + step - 1,
            open: value,
            high: value,
            low: value,
            close: value,
            volume: 0.0,
        });
        seen.high = seen.high.max(value);
        seen.low = seen.low.min(value);
        seen.close = value;
        // The same reading again writes nothing.
        let unchanged = held.is_some_and(|held| {
            (held.high, held.low, held.close) == (seen.high, seen.low, seen.close)
        });
        (!unchanged).then_some(seen)
    });
}

/// The samples kept from `from_ms` to `to_ms`, both included.
fn kept(venue: &impl Samples, series: &Series, (from_ms, to_ms): (i64, i64)) -> Vec<Sample> {
    venue
        .archive()
        .candles(series, from_ms, to_ms + 1, usize::MAX)
        .unwrap_or_default()
        .into_iter()
        .map(|candle| Sample {
            time_ms: candle.open_time,
            value: candle.close,
        })
        .collect()
}

/// The samples from `from_ms` to `to_ms`, both included, read `page_ms` at a time and several
/// pages at once: a month of them is dozens of requests. `inherit` carries the caller's network
/// settings to each thread.
pub(crate) fn paged(
    listing: Listing,
    (from_ms, to_ms): (i64, i64),
    page_ms: i64,
    inherit: impl Fn() + Sync,
    page: impl Fn(i64, i64) -> Result<Vec<Sample>, ProviderError> + Sync,
) -> Result<Vec<Sample>, ProviderError> {
    const PARALLEL: usize = 8;
    let starts: Vec<i64> = (0..)
        .map(|index| from_ms + index * page_ms)
        .take_while(|start| *start <= to_ms)
        .collect();
    let (inherit, page) = (&inherit, &page);
    let mut samples = Vec::new();
    for batch in starts.chunks(PARALLEL) {
        let pages: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|&from| {
                    scope.spawn(move || {
                        inherit();
                        page(from, (from + page_ms - 1).min(to_ms))
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|_| Err(ProviderError::interrupted(listing)))
                })
                .collect()
        });
        for read in pages {
            samples.extend(read?);
        }
    }
    samples.sort_by_key(|sample| sample.time_ms);
    samples.dedup_by_key(|sample| sample.time_ms);
    Ok(samples)
}

/// [`Samples::samples`], asking the venue only for what it has not answered before.
fn read(
    venue: &impl Samples,
    perpetual: &str,
    period: Timeframe,
    span: (i64, i64),
    now_ms: i64,
) -> Result<Vec<Sample>, ProviderError> {
    venue
        .cache()
        .read(perpetual, period, span, now_ms, |from, to| {
            venue.samples(perpetual, period, from, to)
        })
}

/// How far apart the samples are that a candle of `length` older than [`FINE_MS`] is made from:
/// fine enough that its high and low are more than its two ends.
fn sample_period(length: Timeframe) -> Timeframe {
    const HOUR: i64 = 3_600_000;
    match length.nominal_ms() {
        ms if ms < HOUR => Timeframe::MINUTE_5,
        ms if ms == HOUR => Timeframe::MINUTE_15,
        ms if ms == 2 * HOUR => Timeframe::MINUTE_30,
        ms if ms <= 6 * HOUR => Timeframe::HOUR_1,
        ms if ms < DAY_MS => Timeframe::HOUR_2,
        _ => Timeframe::HOUR_4,
    }
}

/// Candles of `length` from `samples` (ascending): each opens at the first sample in its span and
/// closes at the one that opens the next, or at its newest while there is none yet.
fn candles_of(samples: &[Sample], length: Timeframe) -> Vec<Kline> {
    let step = length.nominal_ms();
    let mut candles: Vec<Kline> = Vec::new();
    for sample in samples {
        let open_time = sample.time_ms - sample.time_ms.rem_euclid(step);
        let value = sample.value;
        if let Some(last) = candles.last_mut() {
            // The sample on a boundary ends the candle before it as well.
            if sample.time_ms == open_time && last.open_time + step == open_time {
                last.close = value;
                last.high = last.high.max(value);
                last.low = last.low.min(value);
            }
            if last.open_time == open_time {
                last.close = value;
                last.high = last.high.max(value);
                last.low = last.low.min(value);
                continue;
            }
        }
        candles.push(Kline {
            open_time,
            close_time: open_time + step - 1,
            open: value,
            high: value,
            low: value,
            close: value,
            volume: 0.0,
        });
    }
    candles
}

/// The candles `request` names of an open interest series, as of `now_ms`.
pub(crate) fn candles(
    venue: &impl Samples,
    now_ms: i64,
    request: &CandleRequest<'_>,
) -> Result<Vec<Kline>, ProviderError> {
    let CandleRequest {
        symbol,
        timeframe,
        span,
    } = *request;
    let Some(perpetual) = split_open_interest(symbol.as_str()) else {
        return Err(ProviderError::new(
            symbol.source(),
            ErrorKind::UnknownSymbol,
        ));
    };
    let plan = crate::candles::market_plan(symbol, timeframe)?;
    let base = plan.base();
    let step = base.nominal_ms();
    let (start_ms, end_ms, max) = match span {
        Span::Latest(count) => (0, now_ms + 1, count),
        Span::Between {
            start_ms,
            end_ms,
            max,
        } => (start_ms.max(0), end_ms, max),
    };
    let requested = plan.base_count(max);
    // The newest candle that opens before `end_ms`, and `requested` of them back from it.
    let newest_open = (end_ms - 1) - (end_ms - 1).rem_euclid(step);
    let from = newest_open
        .saturating_sub((requested as i64 - 1).max(0).saturating_mul(step))
        .max(start_ms);
    let to = (newest_open + step).min(now_ms);
    if from > to {
        return Ok(Vec::new());
    }
    let period = sample_period(base);
    let series = kept_series(symbol.source(), symbol.as_str());
    // From here on the finest samples are read; a whole day, so that no candle is split.
    let fine_from = if period == Timeframe::MINUTE_5 {
        from
    } else {
        (now_ms - now_ms.rem_euclid(DAY_MS) - FINE_MS).max(from)
    };
    let mut samples = Vec::new();
    if from < fine_from {
        samples = read(venue, perpetual, period, (from, to.min(fine_from)), now_ms)?;
    }
    if fine_from <= to {
        let fine = read(
            venue,
            perpetual,
            Timeframe::MINUTE_5,
            (fine_from, to),
            now_ms,
        )?;
        keep(venue, &series, &fine);
        samples.extend(fine);
    }
    // What the venue has forgotten is read from where a candle opens, so that none is partial. A
    // page of the past reads a few months of it; opening a chart only what its forming candle
    // lacks, where that one is longer than the venue keeps.
    let forgotten = venue
        .kept_from(now_ms)
        .filter(|kept_from| from < *kept_from);
    let mut older_from = None;
    if let Some(kept_from) = forgotten {
        let grid = plan.grid();
        let older_to = to.min(kept_from - 1);
        older_from = match span {
            Span::Between { .. } => {
                Some(grid.bucket_start_ms(timeframe, from.max(older_to - OLDER_PAGE_MS)))
            }
            Span::Latest(_) => {
                Some(grid.bucket_start_ms(timeframe, to)).filter(|open| *open < kept_from)
            }
        };
        if let Some(page_from) = older_from {
            let older = venue.older(perpetual, period, page_from, older_to)?;
            // Without any, the candles are those of the venue's own history and no page was read.
            if older.is_empty() {
                older_from = None;
            }
            samples.extend(older);
        }
    }
    // A venue that answered nothing is not asked what the contract holds now.
    let seen_series = seen_series(&series);
    let reading = (to == now_ms && !samples.is_empty())
        .then(|| {
            venue
                .cache()
                .reading(perpetual, now_ms, || venue.reading(perpetual))
        })
        .flatten();
    if let Some(reading) = reading {
        note(venue, &seen_series, reading);
    }
    let seen = venue
        .archive()
        .candles(
            &seen_series,
            from - from.rem_euclid(Timeframe::MINUTE_5.nominal_ms()),
            to + 1,
            usize::MAX,
        )
        .unwrap_or_default();
    samples.extend(kept(venue, &series, (from, to)));
    samples.sort_by_key(|sample| sample.time_ms);
    samples.dedup_by_key(|sample| sample.time_ms);
    // Until the venue publishes the sample that opens a bar, its first reading does.
    let unopened: Vec<Sample> = seen
        .iter()
        .filter(|bar| {
            samples
                .binary_search_by_key(&bar.open_time, |sample| sample.time_ms)
                .is_err()
        })
        .map(|bar| Sample {
            time_ms: bar.open_time,
            value: bar.open,
        })
        .collect();
    samples.extend(unopened);
    samples.extend(reading);
    samples.sort_by_key(|sample| sample.time_ms);
    let mut candles = candles_of(&samples, base);
    for bar in &seen {
        let open_time = bar.open_time - bar.open_time.rem_euclid(step);
        if let Ok(at) = candles.binary_search_by_key(&open_time, |candle| candle.open_time) {
            candles[at].high = candles[at].high.max(bar.high);
            candles[at].low = candles[at].low.min(bar.low);
        }
    }
    candles.retain(|candle| candle.open_time >= start_ms && candle.open_time < end_ms);
    if candles.len() > requested {
        candles.drain(..candles.len() - requested);
    }
    let mut shaped = plan.shape(candles, requested, max);
    match older_from {
        // Readings kept from earlier runs may reach back further than the page did.
        Some(page_from) if matches!(span, Span::Between { .. }) => {
            shaped.retain(|candle| candle.open_time >= page_from);
        }
        // Where the venue's own history starts inside a candle, the next page has all of it.
        None if forgotten.is_some() => {
            if let (Some(candle), Some(sample)) = (shaped.first(), samples.first())
                && sample.time_ms > candle.open_time
            {
                shaped.remove(0);
            }
        }
        _ => {}
    }
    Ok(shaped)
}

/// The watchlist price of each open interest series of `requests`: the current reading (the newest
/// sample where there is none), against the sample a day before it.
pub(crate) fn quotes(venue: &impl Samples, now_ms: i64, requests: &[QuoteRequest]) -> Outcome {
    // Each series is asked for by name, so a refusal is the venue's word about it.
    let mut outcome = Outcome {
        complete: true,
        ..Outcome::default()
    };
    for request in requests {
        let symbol = request.symbol.as_str();
        let Some(perpetual) = split_open_interest(symbol) else {
            continue;
        };
        let from = now_ms - DAY_MS - 2 * 3_600_000;
        match read(
            venue,
            perpetual,
            Timeframe::MINUTE_5,
            (from, now_ms),
            now_ms,
        ) {
            Ok(mut samples) => match quote_of({
                if !samples.is_empty()
                    && let Some(reading) = venue
                        .cache()
                        .reading(perpetual, now_ms, || venue.reading(perpetual))
                    && samples
                        .last()
                        .is_some_and(|last| reading.time_ms > last.time_ms)
                {
                    samples.push(reading);
                }
                &samples
            }) {
                Some(quote) => {
                    outcome.quotes.insert(symbol.to_owned(), quote);
                }
                // A day without one count is a contract the venue does not have: Binance
                // answers one it does not list with an empty list.
                None => {
                    outcome.rejected.insert(symbol.to_owned());
                }
            },
            Err(error) if error.kind.scope() == Scope::Symbol => {
                outcome.rejected.insert(symbol.to_owned());
            }
            Err(error) => outcome.failed.push((vec![symbol.to_owned()], error)),
        }
    }
    outcome
}

fn quote_of(samples: &[Sample]) -> Option<SourceQuote> {
    let last = samples.last()?;
    let day_ago = samples
        .iter()
        .rev()
        .find(|sample| sample.time_ms <= last.time_ms - DAY_MS);
    Some(SourceQuote {
        price: last.value,
        previous_day_price: day_ago
            .map(|sample| sample.value)
            .filter(|value| *value > 0.0),
        timestamp_ms: Some(last.time_ms),
        ..SourceQuote::default()
    })
}

/// A venue's search, where a query ending in `_OI` asks for the open interest of its perpetuals:
/// `btc_oi` and `BTCUSDT.P_OI` find the perpetuals `btc` and `BTCUSDT.P` would, as their series.
pub(crate) fn search(
    query: &str,
    markets: impl FnOnce(&str) -> Result<Found, ProviderError>,
) -> Result<Found, ProviderError> {
    let typed = query.trim();
    let Some(market) = typed
        .len()
        .checked_sub(OPEN_INTEREST_SUFFIX.len())
        .and_then(|at| typed.split_at_checked(at))
        .filter(|(_, suffix)| suffix.eq_ignore_ascii_case(OPEN_INTEREST_SUFFIX))
        .map(|(market, _)| market)
    else {
        return markets(query);
    };
    // Only a perpetual has open interest.
    let mut found = markets(market)?;
    found
        .hits
        .retain(|hit| split_market(&hit.symbol).1 == Market::Perpetual);
    for hit in &mut found.hits {
        hit.symbol.push_str(OPEN_INTEREST_SUFFIX);
        hit.full_symbol.push_str(OPEN_INTEREST_SUFFIX);
    }
    if !found.hits.is_empty() {
        found.order = Found::ranked(Vec::new(), normalize(typed), found.cut).order;
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
