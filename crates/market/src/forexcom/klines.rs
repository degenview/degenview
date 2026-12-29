//! FOREX.com candles: mid prices with no volume. The newest come from `barhistory` (with the
//! forming bar beside them), older pages from `barhistorybefore`.

use super::ForexCom;
use super::wire::{field, malformed};
use crate::error::{ErrorKind, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::market::forexcom::ForexComCredentials;
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// The most bars one request returns.
const MAX_PER_REQUEST: usize = 4_000;

// One row is left for a bar returned at the cursor boundary. A short page is not known to be the
// start of a market's history (gaps are left out), so only an empty one is.
const PAGING: Paging = Paging {
    page: MAX_PER_REQUEST - 1,
    max_candles: 20 * (MAX_PER_REQUEST - 1),
    pause: Duration::ZERO,
    history_start: HistoryStart::EmptyPage,
};

/// `interval` and `span` of a native length.
fn interval(bar: Timeframe) -> (&'static str, u32) {
    match bar.unit() {
        TimeUnit::Second | TimeUnit::Minute => ("MINUTE", bar.count().into()),
        TimeUnit::Hour => ("HOUR", bar.count().into()),
        TimeUnit::Day => ("DAY", 1),
        TimeUnit::Week => ("WEEK", 1),
        TimeUnit::Month => ("MONTH", 1),
    }
}

struct Klines<'a> {
    venue: &'a ForexCom,
    login: &'a ForexComCredentials,
    now_ms: i64,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::ForexCom;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let number = self.venue.market_number(self.login, id)?;
        let (interval, span) = interval(base);
        let query = format!("interval={interval}&span={span}&priceType=MID");
        // An end still to come asks for the newest bars, as a chart's does while its last bar
        // forms: only `barhistory` answers that one.
        let before = before.filter(|before| *before <= self.now_ms);
        let path = match before {
            None => format!(
                "/market/{number}/barhistory?{query}&PriceBars={}",
                limit.clamp(1, MAX_PER_REQUEST)
            ),
            // The end is in whole seconds and may be answered with a bar that opens at it: one
            // more is asked for and what does not open before is dropped.
            Some(before) => format!(
                "/market/{number}/barhistorybefore?{query}&toTimestampUTC={}&maxResults={}",
                before.div_euclid(1_000),
                (limit + 1).min(MAX_PER_REQUEST)
            ),
        };
        let value = match self.venue.api.get(self.login, |_| path.clone()) {
            Err(failure) if failure.kind == ErrorKind::NoData => return Ok(Vec::new()),
            answer => answer?,
        };
        let mut candles = parse_bars(&value, base)?;
        if let Some(before) = before {
            candles.retain(|candle| candle.open_time < before);
        }
        let extra = candles.len().saturating_sub(limit);
        candles.drain(..extra);
        Ok(candles)
    }
}

impl CandleSource for ForexCom {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let login = self.login()?;
        let now_ms = self.clock.now_ms();
        let endpoint = Klines {
            venue: self,
            login: &login,
            now_ms,
        };
        kline_endpoint::candles(&endpoint, now_ms, request)
    }
}

/// `{"PriceBars": [{"BarDate","Open","High","Low","Close"}], "PartialPriceBar": {…}}`, oldest
/// first. The partial bar is the one forming, and is kept.
pub(super) fn parse_bars(value: &Value, bar: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let rows = field(value, "priceBars")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected price bars"))?;
    let mut candles = rows
        .iter()
        .map(|row| parse_bar(row, bar))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(partial) = field(value, "partialPriceBar") {
        let partial = parse_bar(partial, bar)?;
        if candles
            .last()
            .is_none_or(|last| last.open_time < partial.open_time)
        {
            candles.push(partial);
        }
    }
    Ok(candles)
}

fn parse_bar(row: &Value, bar: Timeframe) -> Result<Kline, ProviderError> {
    let open_time = field(row, "barDate")
        .and_then(Value::as_str)
        .and_then(parse_date)
        .ok_or_else(|| malformed("invalid bar date"))?;
    let price = |key: &str| {
        field(row, key)
            .and_then(Value::as_f64)
            .ok_or_else(|| malformed(format!("invalid price {key}")))
    };
    Ok(Kline {
        open_time,
        close_time: open_time + bar.nominal_ms() - 1,
        open: price("open")?,
        high: price("high")?,
        low: price("low")?,
        close: price("close")?,
        volume: 0.0,
    })
}

/// A date as version 1 writes it (`/Date(1700000000000)/`, with or without an offset) or as
/// version 2 does (ISO 8601).
fn parse_date(text: &str) -> Option<i64> {
    match text
        .strip_prefix("/Date(")
        .and_then(|rest| rest.strip_suffix(")/"))
    {
        // The number is UTC milliseconds; an offset after it only says where to show it.
        Some(inner) => {
            let end = inner
                .char_indices()
                .skip(1)
                .find(|(_, c)| matches!(c, '+' | '-'))
                .map_or(inner.len(), |(at, _)| at);
            inner[..end].parse().ok()
        }
        None => degenview_market_core::calendar::parse_iso8601(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_ways_of_writing_a_date_are_read() {
        for (text, ms) in [
            ("/Date(1700000000000)/", 1_700_000_000_000),
            ("/Date(1700000000000+0100)/", 1_700_000_000_000),
            ("2023-11-14T22:13:20Z", 1_700_000_000_000),
        ] {
            assert_eq!(parse_date(text), Some(ms), "{text}");
        }
        assert_eq!(parse_date("yesterday"), None);
    }
}
