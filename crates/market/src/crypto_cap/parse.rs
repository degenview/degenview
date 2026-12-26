//! The global-metrics history as CoinMarketCap's website answers it. Pure: no request is made here.

use crate::error::ProviderError;
use crate::ports::http;
use degenview_market_core::DataSource;
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::market::crypto_cap::{BITCOIN_ID, CoinCap, Reading};
use serde_json::Value;

/// The readings of a response, oldest first. A reading without a time or the figures an index is
/// made of is left out.
pub(super) fn readings(body: &str) -> Result<Vec<Reading>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::CryptoCap, error))?;
    check_status(&value)?;
    let rows = value
        .pointer("/data/quotes")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::malformed(DataSource::CryptoCap, "expected a quotes array")
        })?;
    let mut readings: Vec<Reading> = rows.iter().filter_map(reading).collect();
    readings.sort_by_key(|reading| reading.time_ms);
    readings.dedup_by_key(|reading| reading.time_ms);
    Ok(readings)
}

fn reading(row: &Value) -> Option<Reading> {
    let quote = row.pointer("/quote/0")?;
    Some(Reading {
        time_ms: parse_iso8601(row.get("timestamp")?.as_str()?)?,
        total_cap: finite(quote.get("totalMarketCap")?)?,
        altcoin_cap: finite(quote.get("altcoinMarketCap")?)?,
        btc_dominance: finite(row.get("btcDominance")?)?,
        // Ether did not exist when the history starts.
        eth_dominance: row.get("ethDominance").and_then(finite).unwrap_or(0.0),
        tether_cap: None,
        leaders_share: None,
    })
}

/// One coin's own history as the same website answers it: one point per hour or day, whose cap is
/// the one at the point's `timestamp` (the end of its hour or day). Oldest first; a point without
/// a time or a cap is left out.
pub(super) fn coin_caps(body: &str) -> Result<Vec<CoinCap>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::CryptoCap, error))?;
    check_status(&value)?;
    let rows = value
        .pointer("/data/quotes")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::malformed(DataSource::CryptoCap, "expected a quotes array")
        })?;
    let mut caps: Vec<CoinCap> = rows.iter().filter_map(coin_cap).collect();
    caps.sort_by_key(|cap| cap.time_ms);
    caps.dedup_by_key(|cap| cap.time_ms);
    Ok(caps)
}

fn coin_cap(row: &Value) -> Option<CoinCap> {
    let quote = row.get("quote")?;
    let time = quote
        .get("timestamp")
        .or_else(|| row.get("timeClose"))?
        .as_str()?;
    Some(CoinCap {
        time_ms: parse_iso8601(time)?,
        market_cap: finite(quote.get("marketCap")?).filter(|cap| *cap > 0.0)?,
    })
}

/// CoinMarketCap's listing of coins by market cap: each coin's id and cap in dollars, and the
/// instant the snapshot was made at.
#[derive(Debug, PartialEq)]
pub(super) struct Listing {
    /// `(id, market cap in dollars)` in the order the listing has them. A coin with no cap in
    /// dollars is left out; the listing's own rank is not read, only what each coin is worth.
    pub coins: Vec<(u64, f64)>,
    /// When the snapshot was made: Bitcoin's `lastUpdated` (every coin of a snapshot has the
    /// same, and a snapshot is made every two and a half minutes or so). `None` where it has none
    /// that can be read.
    pub time_ms: Option<i64>,
}

pub(super) fn listing(body: &str) -> Result<Listing, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::CryptoCap, error))?;
    check_status(&value)?;
    let coins = value
        .pointer("/data/cryptoCurrencyList")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::malformed(DataSource::CryptoCap, "expected a list of coins")
        })?;
    let time_ms = coins
        .iter()
        .find(|row| row.get("id").and_then(Value::as_u64) == Some(BITCOIN_ID))
        .and_then(|row| {
            usd(row)
                .and_then(|quote| quote.get("lastUpdated"))
                .or_else(|| row.get("lastUpdated"))
        })
        .and_then(Value::as_str)
        .and_then(parse_iso8601);
    Ok(Listing {
        coins: coins.iter().filter_map(coin).collect(),
        time_ms,
    })
}

fn usd(row: &Value) -> Option<&Value> {
    row.get("quotes")?
        .as_array()?
        .iter()
        .find(|quote| quote.get("name").and_then(Value::as_str) == Some("USD"))
}

fn coin(row: &Value) -> Option<(u64, f64)> {
    Some((
        row.get("id")?.as_u64()?,
        finite(usd(row)?.get("marketCap")?).filter(|cap| *cap > 0.0)?,
    ))
}

fn finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

/// The website's API answers HTTP 200 with its own status: `error_code` is a string, `"0"` for
/// success. A code in the range of HTTP errors is that error (`"500"` is "the system is busy" and
/// also a request it refuses, `"429"` a rate limit); any other code is the API's own refusal.
fn check_status(value: &Value) -> Result<(), ProviderError> {
    let Some(status) = value.get("status") else {
        return Ok(());
    };
    let code = match status.get("error_code") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::String(text)) => text.trim().parse::<u16>().ok(),
        Some(number) => number.as_u64().and_then(|code| u16::try_from(code).ok()),
    };
    match code {
        Some(0) => Ok(()),
        Some(code @ 400..=599) => Err(ProviderError::http(
            DataSource::CryptoCap,
            http::Error::Status(code),
        )),
        Some(_) => Err(ProviderError::refused_because(
            DataSource::CryptoCap,
            status.get("error_message").and_then(Value::as_str),
        )),
        None => Err(ProviderError::malformed(
            DataSource::CryptoCap,
            "unreadable status code",
        )),
    }
}
