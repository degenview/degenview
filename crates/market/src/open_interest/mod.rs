//! A perpetual's open interest as a market of its own (`BTCUSDT.P_OI`), for the venues that keep
//! its history: candles made from samples of it, a watchlist price, and the search that finds it.
//! The venue only says how samples are asked for ([`Samples`]); what was read is kept
//! ([`SampleCache`]), and a chart's finest samples are kept on this computer too, so that its
//! candles are the same after a relaunch.

mod cache;

pub(crate) use cache::SampleCache;

use crate::error::{ErrorKind, ProviderError, Scope};
use crate::ports::archive::{CandleArchive, Series};
use crate::venue::candles::{CandleRequest, Span};
use crate::venue::quotes::{Outcome, QuoteRequest};
use crate::venue::search::Found;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::{
    OPEN_INTEREST_SUFFIX, split_market, split_open_interest,
};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::market::search_text::normalize;
use degenview_market_core::{DataSource, Kline, Timeframe};

const DAY_MS: i64 = 86_400_000;
/// The longest forming candle that is read in the finest samples from its open.
const MOST_FINE_MS: i64 = 8 * DAY_MS;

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

    fn cache(&self) -> &SampleCache;

    fn archive(&self) -> &dyn CandleArchive;
}

/// The finest samples kept on this computer: each a candle of one value, in the venue's archive.
fn kept_series(source: DataSource, symbol: &str) -> Series {
    Series {
        source,
        symbol: symbol.to_owned(),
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

/// How far apart the samples are that a candle of `length` is made from: fine enough that its
/// high and low are more than its two ends.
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
    let mut samples = read(venue, perpetual, period, (from, to), now_ms)?;
    if period == Timeframe::MINUTE_5 {
        keep(venue, &series, &samples);
    } else {
        // The forming candle and the one before it are made from the finest samples; those
        // before have what was kept of them when they formed. A longer candle (a week of days)
        // is fine from its open.
        if to == now_ms {
            let span = step.max(timeframe.nominal_ms().min(MOST_FINE_MS));
            let since = (now_ms - now_ms.rem_euclid(step) - span).max(from);
            let fine = read(venue, perpetual, Timeframe::MINUTE_5, (since, to), now_ms)?;
            keep(venue, &series, &fine);
            samples.extend(fine);
        }
        samples.extend(kept(venue, &series, (from, to)));
        samples.sort_by_key(|sample| sample.time_ms);
        samples.dedup_by_key(|sample| sample.time_ms);
    }
    let mut candles = candles_of(&samples, base);
    candles.retain(|candle| candle.open_time >= start_ms && candle.open_time < end_ms);
    if candles.len() > requested {
        candles.drain(..candles.len() - requested);
    }
    Ok(plan.shape(candles, requested, max))
}

/// The watchlist price of each open interest series of `requests`: the newest sample, against the
/// one a day before it.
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
            Ok(samples) => match quote_of(&samples) {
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
