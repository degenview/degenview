//! Where watchlist prices come from: one batched call per source. The live provider
//! wraps each exchange's endpoint; tests substitute a recorder. Parsers are pure so the
//! response shapes are covered without a network.

use crate::lock::lock;
use crate::model::exchange::Market;
use crate::model::market::oanda::{OandaCredentials, OandaEnvironment};
use crate::model::watchlist::quote::{SourceQuote, VolumeKind};
use crate::model::{DataSource, Kline, Listing, Timeframe};
use crate::service::market::error::{Asked, ErrorKind, Scope, Statuses};
use crate::service::market::venue::quotes::{Outcome, QuoteRequest, QuoteSource};
use crate::service::market::venue::ticker::{
    CONSECUTIVE_FAILURES, DOLLAR_QUOTES, from_change_percent, json, number, symbols_of,
};
use crate::service::market::{kalshi::Kalshi, polymarket::Polymarket};
use crate::service::{ProviderError, for_source, venues, work_queue};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the engine asks for prices of: a source's markets in one round, answered by `Outcome`.
pub trait QuoteProvider: Send + Sync {
    /// `requests` are all of `listing`'s markets.
    fn quotes(&self, listing: Listing, requests: &[QuoteRequest])
    -> Result<Outcome, ProviderError>;

    /// The network of a DEX pair saved without one, from its address.
    fn resolve_chain(&self, address: &str) -> Option<String>;
}

// MARK: Live provider

/// The prices the app's venues give.
pub struct LiveProvider;

impl QuoteProvider for LiveProvider {
    fn quotes(
        &self,
        listing: Listing,
        requests: &[QuoteRequest],
    ) -> Result<Outcome, ProviderError> {
        if requests.is_empty() {
            return Ok(Outcome::default());
        }
        let Some(venue) = for_source(listing.source).quotes() else {
            return Ok(Outcome::default());
        };
        let mut outcome = venue.fetch_quotes(listing.market, requests)?;
        // What the venue left for after the round runs on its lane, so a slow look-up (Oanda's
        // prices a day ago) cannot hold this round's prices back.
        for job in std::mem::take(&mut outcome.background) {
            work_queue::submit_for(listing.source, move || job.run());
        }
        Ok(outcome)
    }

    fn resolve_chain(&self, address: &str) -> Option<String> {
        venues().find_map(|venue| venue.pool_chains()?.resolve_chain(address))
    }
}

/// One request carries this many markets where the venue sets no limit of its own.
const DEFAULT_BATCH: usize = 100;
// The venues' quote capability, delegating to the adapters below.

impl QuoteSource for Polymarket {
    fn batch_size(&self, _: Market) -> usize {
        DEFAULT_BATCH
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Outcome, ProviderError> {
        Ok(prediction(DataSource::Polymarket, requests))
    }
}

impl QuoteSource for Kalshi {
    fn batch_size(&self, _: Market) -> usize {
        DEFAULT_BATCH
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Outcome, ProviderError> {
        Ok(prediction(DataSource::Kalshi, requests))
    }
}

/// A GET whose failures are the venue's own kinds, its statuses meaning nothing beyond a rate
/// limit.
fn get(
    venue: impl Into<Listing>,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<String, ProviderError> {
    get_with(venue, &[], url, headers)
}

/// A GET whose statuses mean what `statuses` says: the table of the kind of request this is,
/// which depends on whether it names the markets it asks for.
fn get_with(
    venue: impl Into<Listing>,
    statuses: Statuses,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<String, ProviderError> {
    let venue = venue.into();
    crate::service::net::http::get_text(url, headers, crate::service::net::http::Retry::Never)
        .map_err(|error| ProviderError::http_with(venue, statuses, error.into()))
}

/// The hourly points a prediction market's quote reads: a month of them, from which the price a
/// day before the last one is picked.
const PREDICTION_POINTS: u32 = 720;

/// The price a day before the last point of `series` (oldest first), or the oldest one when the
/// market has not been traded that long.
fn day_before(series: &[Kline]) -> Option<f64> {
    const DAY_MS: i64 = 86_400_000;
    let last = series.last()?;
    series
        .iter()
        .find(|point| point.open_time >= last.open_time - DAY_MS)
        .map(|point| point.close)
}

/// Last price of a prediction market's hourly series, and its price a day earlier as the
/// comparison.
fn prediction(source: DataSource, requests: &[QuoteRequest]) -> Outcome {
    let mut outcome = Outcome::default();
    let mut streak = 0;
    for (index, request) in requests.iter().enumerate() {
        let series = match crate::service::fetch_klines(
            source,
            &request.symbol,
            Timeframe::HOUR_1,
            PREDICTION_POINTS,
        ) {
            Ok(series) => {
                streak = 0;
                series
            }
            Err(error) => {
                streak += 1;
                let stop = streak >= CONSECUTIVE_FAILURES;
                let upto = if stop { requests.len() } else { index + 1 };
                outcome
                    .failed
                    .push((symbols_of(&requests[index..upto]), error));
                if stop {
                    break;
                }
                continue;
            }
        };
        if let (Some(before), Some(last)) = (day_before(&series), series.last()) {
            outcome.quotes.insert(
                request.symbol.clone(),
                SourceQuote {
                    price: last.close,
                    previous_day_price: Some(before),
                    ..SourceQuote::default()
                },
            );
        }
    }
    outcome
}

// MARK: Parsers

#[cfg(test)]
mod tests {
    use super::*;

    fn request(symbol: &str) -> QuoteRequest {
        QuoteRequest {
            symbol: symbol.to_owned(),
            chain: None,
        }
    }

    #[test]
    fn a_prediction_quote_compares_with_the_price_a_day_earlier() {
        use Kline;
        let point = |hours: i64, price: f64| Kline {
            open_time: hours * 3_600_000,
            close_time: hours * 3_600_000,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 0.0,
        };
        let month: Vec<Kline> = (0..=720).map(|hour| point(hour, hour as f64)).collect();
        assert_eq!(super::day_before(&month), Some(696.0));
        // A market younger than a day compares with its first price.
        assert_eq!(
            super::day_before(&[point(0, 0.4), point(5, 0.5)]),
            Some(0.4)
        );
        assert_eq!(super::day_before(&[]), None);
    }

    #[test]
    fn each_venue_carries_as_many_markets_a_request_as_its_api_takes() {
        let batch = |source: DataSource, market: Market| {
            for_source(source)
                .quotes()
                .map(|quotes| quotes.batch_size(market))
        };
        let expected = [
            (DataSource::Binance, Some(100)),
            (DataSource::Coinbase, Some(20)),
            (DataSource::Okx, Some(2_000)),
            (DataSource::Kraken, Some(100)),
            (DataSource::Bybit, Some(2_000)),
            (DataSource::Gate, Some(2_500)),
            (DataSource::Mexc, Some(2_500)),
            (DataSource::CoinGecko, Some(250)),
            (DataSource::DexScreener, Some(30)),
            (DataSource::Alpaca, Some(200)),
            (DataSource::Oanda, Some(100)),
            (DataSource::Polymarket, Some(100)),
            (DataSource::Kalshi, Some(100)),
            (DataSource::CoinMarketCap, None),
        ];
        assert_eq!(expected.map(|(source, _)| source), DataSource::ALL);
        for (source, size) in expected {
            assert_eq!(batch(source, Market::Spot), size, "{source:?}");
        }
        // The futures API ignores a list: one call answers every market.
        assert_eq!(
            batch(DataSource::Binance, Market::Perpetual),
            Some(usize::MAX)
        );
    }
}
