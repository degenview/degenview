//! Watchlist quotes: the price the live feed holds, else the close of the newest minute, and the
//! price a day ago the change is measured against, read in the background.

use super::CTrader;
use super::wire::{decode_trendbar, payload_type, price, trendbars_request};
use crate::error::{ErrorKind, ProviderError};
use crate::venue::quotes::{Background, Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{Kline, Timeframe};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// An account's symbol.
pub(super) type MarketKey = (u64, i64);

/// The price at the open of `hour`; `None` is an answer too: the market was shut then.
#[derive(Clone, Copy)]
struct Reference {
    hour: i64,
    price: Option<f64>,
}

/// The prices a day ago, each for the hour it was read for.
#[derive(Clone, Default)]
pub(super) struct DayAgo {
    references: Arc<Mutex<HashMap<MarketKey, Reference>>>,
    /// Set while a background refresh is pending or running, so rounds do not stack them.
    refreshing: Arc<AtomicBool>,
}

impl DayAgo {
    /// The reference of `key` as of `now`; the outer `None` says it has not been read.
    pub fn current(&self, key: MarketKey, now: i64) -> Option<Option<f64>> {
        lock(&self.references)
            .get(&key)
            .filter(|reference| reference.hour == day_ago_hour(now))
            .map(|reference| reference.price)
    }
}

struct Refreshing(Arc<AtomicBool>);

impl Refreshing {
    fn claim(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then(|| Self(Arc::clone(flag)))
    }
}

impl Drop for Refreshing {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn day_ago_hour(now: i64) -> i64 {
    (now - DAY_MS).div_euclid(HOUR_MS) * HOUR_MS
}

pub(super) fn quote(last: f64, previous_day_price: Option<f64>, timestamp_ms: i64) -> SourceQuote {
    SourceQuote {
        price: last,
        previous_day_price,
        volume_24h: None,
        volume_kind: None,
        timestamp_ms: Some(timestamp_ms),
        extended: None,
        market_closed: false,
        trade_time_unknown: false,
    }
}

impl QuoteSource for CTrader {
    fn batch_size(&self, _: Market) -> usize {
        50
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let login = self.login()?;
        let now = self.clock.now_ms();
        let account = self.client.account(&login)?;
        let symbols = self.symbols(&login)?;
        let mut quotes = HashMap::new();
        let mut rejected = HashSet::new();
        let mut stale = Vec::new();

        for request in requests {
            let name = request.symbol.as_str();
            let Some(entry) = symbols
                .iter()
                .find(|entry| entry.name.eq_ignore_ascii_case(name))
            else {
                rejected.insert(name.to_owned());
                continue;
            };
            let streamed = self
                .client
                .spot(&login, entry.symbol_id)
                .and_then(|spot| Some((spot.bid?, spot.timestamp_ms)));
            let (last, at) = match streamed {
                Some((bid, at)) => (price(bid as i64), at.unwrap_or(now)),
                None => match self.newest_minute(&login, entry.symbol_id, now) {
                    Ok(Some(bar)) => (bar.close, bar.close_time.min(now)),
                    Ok(None) => continue,
                    Err(error) if error.kind == ErrorKind::UnknownSymbol => {
                        rejected.insert(name.to_owned());
                        continue;
                    }
                    Err(error) => return Err(error),
                },
            };
            let key = (account, entry.symbol_id);
            let reference = self.day_ago.current(key, now);
            if reference.is_none() {
                stale.push(key);
            }
            quotes.insert(name.to_owned(), quote(last, reference.flatten(), at));
        }

        let background = (!stale.is_empty())
            .then(|| Refreshing::claim(&self.day_ago.refreshing))
            .flatten()
            .map(|claim| {
                let venue = self.clone();
                Background::new(move || {
                    let _claim = claim;
                    for key in stale {
                        venue.read_day_ago(&login, key, now);
                    }
                })
            });

        Ok(Fetched {
            outcome: Outcome {
                quotes,
                rejected,
                failed: Vec::new(),
                complete: true,
            },
            background,
        })
    }
}

impl CTrader {
    /// The newest of `symbol_id`'s bars of `period` opening within `from_ms..=to_ms`.
    fn newest_bar(
        &self,
        login: &CTraderCredentials,
        symbol_id: i64,
        (period, bar): (&str, Timeframe),
        (from_ms, to_ms): (i64, i64),
    ) -> Result<Option<Kline>, ProviderError> {
        let request = trendbars_request(symbol_id, period, from_ms, to_ms, 1);
        let payload = self
            .client
            .call(login, payload_type::GET_TRENDBARS_REQ, request)
            .map_err(|rejection| rejection.error)?;
        Ok(payload
            .get("trendbar")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| decode_trendbar(row, bar))
            .max_by_key(|bar| bar.open_time))
    }

    fn newest_minute(
        &self,
        login: &CTraderCredentials,
        symbol_id: i64,
        now: i64,
    ) -> Result<Option<Kline>, ProviderError> {
        // Far enough back to find Friday's last minute over a long weekend.
        self.newest_bar(
            login,
            symbol_id,
            ("M1", Timeframe::MINUTE_1),
            ((now - 5 * DAY_MS).max(0), now),
        )
    }

    /// Reads the open of the hour a day before `now`. A failure is left to be asked again.
    pub(super) fn read_day_ago(&self, login: &CTraderCredentials, key: MarketKey, now: i64) {
        let hour = day_ago_hour(now);
        // The range includes both ends: the next hour's bar is not asked for.
        let Ok(bar) = self.newest_bar(
            login,
            key.1,
            ("H1", Timeframe::HOUR_1),
            (hour, hour + HOUR_MS - 1),
        ) else {
            return;
        };
        let price = bar.filter(|bar| bar.open_time == hour).map(|bar| bar.open);
        lock(&self.day_ago.references).insert(key, Reference { hour, price });
    }
}
