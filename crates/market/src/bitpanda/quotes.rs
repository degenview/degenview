//! Fusion's prices for a watchlist. `/tickers?pair=a,b` answers each market's mid price; its
//! high, low and volume are of the last 24 hours, and it states no price of a day ago, so the
//! change is measured against the hourly candle of then. Those are read in the background
//! (`Outcome::background`), one request a market an hour. The ticker's volume is not shown:
//! Fusion does not say what it is counted in.

use super::Bitpanda;
use super::wire::{Api, MARKET_STATUSES, code};
use crate::candles::normalize;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::Retry;
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, Span};
use crate::venue::quotes::{Background, Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const HOUR_MS: i64 = 3_600_000;

#[derive(Clone, Copy)]
struct Reference {
    hour: i64,
    price: Option<f64>,
}

/// The prices a day ago that quotes are measured against, kept between rounds.
#[derive(Default)]
pub(super) struct DayAgo {
    /// By Fusion's name of the market.
    references: Arc<Mutex<HashMap<String, Reference>>>,
    /// Set while a background refresh is pending or running, so rounds do not stack them.
    refreshing: Arc<AtomicBool>,
}

/// The claim on the refresh, held by the job that does it. Dropping the job, run or not, gives it
/// back, so the next round can ask again.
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
    (now - 24 * HOUR_MS).div_euclid(HOUR_MS) * HOUR_MS
}

impl QuoteSource for Bitpanda {
    fn batch_size(&self, _: Market) -> usize {
        100
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let key = self.key()?;
        // A name that is no market's is left out, so it cannot spoil the others' request.
        let asked: Vec<&str> = requests
            .iter()
            .filter_map(|request| code(request.symbol.as_str()).ok())
            .collect();
        if asked.is_empty() {
            return Ok(Fetched::default());
        }
        // Every code is percent-encoded before it reaches the address.
        let encoded: Vec<String> = asked.iter().map(|code| encode_component(code)).collect();
        // The caller owns backoff: a refused round is not asked again.
        let body = self.api.get(
            &key,
            &format!("/tickers?pair={}", encoded.join(",")),
            MARKET_STATUSES,
            Retry::Never,
        )?;
        let mut quotes = parse(&body, requests)?;
        let now = self.clock.now_ms();
        let hour = day_ago_hour(now);
        let mut stale = Vec::new();
        {
            let references = lock(&self.day_ago.references);
            for symbol in &asked {
                match references.get(*symbol).filter(|known| known.hour == hour) {
                    Some(known) => {
                        if let Some(quote) = quotes.get_mut(*symbol) {
                            quote.previous_day_price = known.price;
                        }
                    }
                    None => stale.push(VenueSymbol::new(DataSource::Bitpanda, symbol)),
                }
            }
        }
        let background = if stale.is_empty() {
            None
        } else {
            Refreshing::claim(&self.day_ago.refreshing).map(|claim| {
                let references = Arc::clone(&self.day_ago.references);
                let api = self.api.clone();
                Background::new(move || {
                    let _claim = claim;
                    for symbol in stale {
                        match day_ago_price(&api, &key, &symbol, now) {
                            Ok(price) => {
                                lock(&references)
                                    .insert(symbol.as_str().to_owned(), Reference { hour, price });
                            }
                            // The rest would be refused too: a later round asks for them.
                            Err(error) if error.kind == ErrorKind::RateLimited => break,
                            Err(_) => {}
                        }
                    }
                })
            })
        };
        Ok(Fetched {
            outcome: Outcome::from_quotes(quotes),
            background,
        })
    }
}

/// `[{"pair","price","high","low","volume"}]`, the numbers written as text.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::Bitpanda, body)?;
    let rows = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Bitpanda, "expected a ticker list"))?;
    let mut quotes = HashMap::new();
    for request in requests {
        let symbol = request.symbol.as_str();
        let price = rows
            .iter()
            .find(|row| row.get("pair").and_then(Value::as_str) == Some(symbol))
            .and_then(|row| number(row.get("price")))
            .filter(|price| *price > 0.0);
        if let Some(price) = price {
            quotes.insert(
                symbol.to_owned(),
                SourceQuote {
                    price,
                    ..SourceQuote::default()
                },
            );
        }
    }
    Ok(quotes)
}

/// The open of the hourly candle covering 24 hours ago.
fn day_ago_price(
    api: &Api,
    key: &str,
    symbol: &VenueSymbol,
    now: i64,
) -> Result<Option<f64>, ProviderError> {
    let hour = day_ago_hour(now);
    let candles = api.candles(
        key,
        now,
        &CandleRequest {
            symbol,
            timeframe: Timeframe::HOUR_1,
            span: Span::Between {
                start_ms: hour,
                end_ms: hour + HOUR_MS,
                max: 1,
            },
        },
    )?;
    Ok(normalize(candles)
        .into_iter()
        .find(|candle| candle.open_time == hour)
        .map(|candle| candle.open))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    const TICKERS: &str = r#"[
        {"pair":"BTC-EUR","price":"61500.00","high":"62000.00","low":"60000.00","volume":"25"},
        {"pair":"ETH-EUR","price":"0","high":"0","low":"0","volume":"0"}
    ]"#;

    #[test]
    fn prices_come_at_once_and_the_change_once_the_day_old_candle_is_read() {
        let rig = Rig::new();
        rig.credentials.save_bitpanda("k");
        let hour = day_ago_hour(rig.context().clock.now_ms()) / 1000;
        rig.http.on("/tickers", TICKERS).on("/tickers", TICKERS).on(
            "/candles/BTC-EUR",
            &format!(r#"[{{"timestamp":{hour},"open":60000,"high":60000,"low":60000,"close":60000,"volume":0}}]"#),
        );
        let venue = Bitpanda::new(&rig.context());
        let requests = [
            QuoteRequest::plain(DataSource::Bitpanda, "BTC-EUR"),
            QuoteRequest::plain(DataSource::Bitpanda, "ETH-EUR"),
        ];
        let fetch = || venue.fetch_quotes(Market::Spot, &requests).expect("prices");

        let first = fetch();
        assert!(first.background.is_some());
        assert_eq!(
            rig.http.urls(),
            ["https://api.fusion.bitpanda.com/v1/tickers?pair=BTC-EUR,ETH-EUR"]
        );
        first.background.expect("a job").run();

        let second = fetch();
        let quotes = &second.outcome.quotes;
        assert_eq!(quotes["BTC-EUR"].price, 61_500.0);
        assert_eq!(quotes["BTC-EUR"].previous_day_price, Some(60_000.0));
        assert!(!quotes.contains_key("ETH-EUR"), "no price of nothing");
    }
}
