//! BTC/USD history from Bitstamp, one daily close at a time, merged into what is cached.

use super::cache::{BITCOIN_FILE, BitcoinCache, save};
use super::day::DAY_MS;
use super::error::FxError;
use super::transport::TransportError;
use super::{FxRateService, State};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const HISTORICAL_TOLERANCE_MS: i64 = 7 * DAY_MS;
const BTC_HISTORY_LIFETIME_MS: i64 = 12 * 60 * 60 * 1_000;
const BITSTAMP: &str = "https://www.bitstamp.net/api/v2/ohlc/btcusd/";
pub(super) const BITSTAMP_BATCH: usize = 1_000;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct DailyClose {
    pub date_ms: i64,
    pub close: f64,
}

/// Newest wins on a date clash; oldest first.
pub fn merge_closes(old: &[DailyClose], new: &[DailyClose]) -> Vec<DailyClose> {
    let mut by_date: BTreeMap<i64, DailyClose> = old.iter().map(|c| (c.date_ms, *c)).collect();
    for close in new {
        by_date.insert(close.date_ms, *close);
    }
    by_date.into_values().collect()
}

/// Bitstamp's OHLC answer → daily closes; rows with a bad timestamp or close are dropped.
pub fn parse_bitstamp(body: &str) -> Result<Vec<DailyClose>, FxError> {
    #[derive(Deserialize)]
    struct Ohlc {
        timestamp: String,
        close: String,
    }
    #[derive(Deserialize)]
    struct Data {
        ohlc: Vec<Ohlc>,
    }
    #[derive(Deserialize)]
    struct Response {
        data: Data,
    }
    let response: Response =
        serde_json::from_str(body).map_err(|_| FxError::InvalidResponse("Bitstamp".to_owned()))?;
    let closes: Vec<DailyClose> = response
        .data
        .ohlc
        .iter()
        .filter_map(|item| {
            let seconds: f64 = item.timestamp.parse().ok()?;
            let close: f64 = item.close.parse().ok()?;
            (seconds.is_finite() && close.is_finite() && close > 0.0).then_some(DailyClose {
                date_ms: (seconds * 1_000.0) as i64,
                close,
            })
        })
        .collect();
    Ok(merge_closes(&[], &closes))
}

/// The last close on or before `day_ms`, no more than a week old.
pub(super) fn close_on(closes: &[DailyClose], day_ms: i64) -> Option<f64> {
    closes
        .iter()
        .rev()
        .find(|close| close.date_ms <= day_ms && day_ms - close.date_ms <= HISTORICAL_TOLERANCE_MS)
        .map(|close| close.close)
}

impl FxRateService {
    /// Daily BTC/USD closes, oldest first. Fresh for twelve hours; a failed refresh falls back
    /// to whatever is cached.
    pub(super) fn refresh_bitcoin(
        &self,
        state: &mut State,
        force: bool,
    ) -> Result<Vec<DailyClose>, FxError> {
        let now = self.now();
        let cached = state.bitcoin.clone();
        if !force
            && let Some(cache) = &cached
            && now - cache.fetched_at < BTC_HISTORY_LIFETIME_MS
        {
            return Ok(cache.closes.clone());
        }
        let fetched = (|| {
            let closes = match &cached {
                Some(cache) if !cache.closes.is_empty() => {
                    merge_closes(&cache.closes, &self.bitcoin_batch(now)?)
                }
                _ => self.bitcoin_full_history(now)?,
            };
            if closes.is_empty() {
                return Err(FxError::EmptyBitcoinHistory);
            }
            Ok(closes)
        })();
        match fetched {
            Ok(closes) => {
                let next = BitcoinCache {
                    fetched_at: now,
                    closes: closes.clone(),
                };
                save(&self.directory, BITCOIN_FILE, &next);
                state.bitcoin = Some(next);
                Ok(closes)
            }
            Err(error) => match cached {
                Some(cache) if !cache.closes.is_empty() => Ok(cache.closes),
                _ => Err(error),
            },
        }
    }

    fn bitcoin_full_history(&self, end_ms: i64) -> Result<Vec<DailyClose>, FxError> {
        let mut result: Vec<DailyClose> = Vec::new();
        let mut cursor = end_ms;
        loop {
            let batch = self.bitcoin_batch(cursor)?;
            if batch.is_empty() {
                break;
            }
            result = merge_closes(&result, &batch);
            let earliest = batch[0].date_ms;
            let next = earliest - 1_000;
            if batch.len() != BITSTAMP_BATCH || next >= cursor {
                break;
            }
            cursor = next;
        }
        Ok(result)
    }

    fn bitcoin_batch(&self, end_ms: i64) -> Result<Vec<DailyClose>, FxError> {
        let url = format!(
            "{BITSTAMP}?step=86400&limit={BITSTAMP_BATCH}&end={}&exclude_current_candle=true",
            end_ms.div_euclid(1_000)
        );
        let reply = self.transport.get(&url).map_err(|error| {
            FxError::Network(match error {
                TransportError::Retryable(m) | TransportError::Fatal(m) => m,
            })
        })?;
        if !(200..300).contains(&reply.status) {
            return Err(FxError::InvalidResponse("Bitstamp".to_owned()));
        }
        parse_bitstamp(&reply.body)
    }
}
