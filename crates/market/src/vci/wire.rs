//! Vietcap's wire shapes: the chart answer's parallel arrays, the board's quote rows, and the
//! listing. Prices arrive as strings; a missing OHLC field falls back to the close, as the
//! venue's own chart draws it.

use super::BASE_URL;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::Error as HttpError;
use crate::ports::http::Http;
use crate::ports::http::Request;
use crate::venue::ticker::json;
use degenview_market_core::market::bucket::VIETNAM_ZONE;
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::Value;
use std::collections::HashMap;

pub(super) const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/130.0 Safari/537.36";

/// The headers Vietcap's chart and board endpoints are asked with.
pub(super) const HEADERS: [(&str, &str); 4] = [
    ("User-Agent", USER_AGENT),
    ("Accept", "application/json, text/plain, */*"),
    ("Origin", BASE_URL),
    ("Referer", "https://trading.vietcap.com.vn/"),
];

/// Vietcap's granularity for one of this venue's own candle lengths.
pub(super) fn granularity(base: Timeframe) -> &'static str {
    match base {
        Timeframe::HOUR_1 => "ONE_HOUR",
        Timeframe::DAY_1 => "ONE_DAY",
        _ => "ONE_MINUTE",
    }
}

/// The codes of the index future contracts now listed (`41I1H1000`), from the board's group.
/// An empty group is a broken answer, not a market with no futures.
pub(super) fn parse_group(body: &str) -> Result<Vec<String>, ProviderError> {
    let value = json(DataSource::Vci, body)?;
    let codes: Vec<String> = value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("symbol")?.as_str())
        .map(|code| code.trim().to_owned())
        .filter(|code| !code.is_empty())
        .collect();
    if codes.is_empty() {
        return Err(ProviderError::malformed(
            DataSource::Vci,
            "expected future contracts",
        ));
    }
    Ok(codes)
}

/// A POST of `body` to `url`, answered whatever its status. A 404 names no such market here;
/// every other status is told as at every venue (429 a rate limit, a broken or busy answer a
/// transient transport failure), never as a refusal.
pub(super) fn post(http: &dyn Http, url: &str, body: &str) -> Result<String, ProviderError> {
    let answer = http
        .post_json(&Request::get(url).headers(&HEADERS), body)
        .map_err(|error| ProviderError::http_with(DataSource::Vci, &[], error))?;
    match answer.status {
        200 => Ok(answer.body),
        404 => Err(ProviderError::new(
            DataSource::Vci,
            ErrorKind::UnknownSymbol,
        )),
        status => Err(ProviderError::http_with(
            DataSource::Vci,
            &[],
            HttpError::Status(status),
        )),
    }
}

/// The chart answer: `[ { t, o, h, l, c, v } ]`, parallel arrays of strings, oldest first.
/// Intraday stamps are the bar's true UTC open; a day's is its trading date at 00:00 UTC, put
/// back to the Ho Chi Minh midnight the chart cuts its days on.
pub(super) fn parse_chart(body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let value = json(DataSource::Vci, body)?;
    let rows = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Vci, "expected chart rows"))?;
    // An unknown symbol and a window before the listing both answer an empty list.
    let Some(row) = rows.first() else {
        return Ok(Vec::new());
    };
    let empty: Vec<Value> = Vec::new();
    let column =
        |name: &str| -> &[Value] { row.get(name).and_then(Value::as_array).unwrap_or(&empty) };
    let (times, opens, highs, lows, closes, volumes) = (
        column("t"),
        column("o"),
        column("h"),
        column("l"),
        column("c"),
        column("v"),
    );
    let at = |values: &[Value], i: usize| {
        values
            .get(i)
            .and_then(Value::as_f64)
            .or_else(|| {
                values
                    .get(i)
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse().ok())
            })
            .filter(|n| n.is_finite())
    };
    let mut candles = Vec::with_capacity(times.len());
    for i in 0..times.len() {
        let (Some(t), Some(close)) = (at(times, i), at(closes, i)) else {
            continue;
        };
        // A stamp outside the calendar is a bogus row, not a panic: skip it.
        if !(0.0..=253_402_300_799.0).contains(&t) {
            continue;
        }
        let Some(open_ms) = (t as i64).checked_mul(1_000) else {
            continue;
        };
        // A day is stamped with its trading date as if the clock were UTC: it opens at that
        // date's midnight on the Ho Chi Minh clock.
        let open_time = if base == Timeframe::DAY_1 {
            VIETNAM_ZONE.utc_ms(open_ms)
        } else {
            open_ms
        };
        candles.push(Kline {
            open_time,
            close_time: open_time + base.nominal_ms() - 1,
            open: at(opens, i).unwrap_or(close),
            high: at(highs, i).unwrap_or(close),
            low: at(lows, i).unwrap_or(close),
            close,
            volume: at(volumes, i).unwrap_or(0.0),
        });
    }
    Ok(candles)
}

/// Which of a board row's names its quote is kept under.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BoardKey {
    /// A share's own ticker.
    Symbol,
    /// The rolling name a future contract trades under now: `VN30F1M` for `41I1H1000`.
    RollingName,
}

/// The board answer keyed by upper-case `key`: `(last price, reference price)`. A row's price
/// is its match object or, where the venue writes a bare number, the number itself.
pub(super) fn parse_quotes(
    body: &str,
    key: BoardKey,
) -> Result<HashMap<String, (f64, Option<f64>)>, ProviderError> {
    let value = json(DataSource::Vci, body)?;
    let rows = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Vci, "expected quote rows"))?;
    let number = |v: Option<&Value>| -> Option<f64> {
        v.and_then(Value::as_f64)
            .or_else(|| v.and_then(Value::as_str).and_then(|s| s.parse().ok()))
            .filter(|n| n.is_finite())
    };
    let price_of = |row: &Value| -> Option<f64> {
        match row.get("matchPrice") {
            Some(Value::Object(match_price)) => number(match_price.get("matchPrice")),
            Some(other) => number(Some(other)),
            None => None,
        }
    };
    let reference_of = |row: &Value| -> Option<f64> {
        match row.get("matchPrice") {
            Some(Value::Object(match_price)) => number(match_price.get("referencePrice")),
            _ => None,
        }
    };
    let mut quotes = HashMap::with_capacity(rows.len());
    for row in rows {
        let info = row.get("listingInfo");
        let name = match key {
            BoardKey::Symbol => info
                .and_then(|info| info.get("symbol"))
                .or_else(|| row.get("matchPrice").and_then(|m| m.get("symbol"))),
            BoardKey::RollingName => info.and_then(|info| info.get("mappingSymbol")),
        };
        let symbol = name
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|symbol| !symbol.is_empty());
        let Some(symbol) = symbol else { continue };
        let reference = [
            number(info.and_then(|info| info.get("refPrice"))),
            reference_of(row),
        ]
        .into_iter()
        .flatten()
        .find(|reference| *reference > 0.0);
        // No traded price yet (an illiquid name): the reference price is the last known one.
        let Some(price) = price_of(row).filter(|price| *price > 0.0).or(reference) else {
            continue;
        };
        quotes.insert(symbol.to_uppercase(), (price, reference));
    }
    Ok(quotes)
}
