//! Kraken spot. Public endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it), `wire` (the envelope every answer comes in), `quotes` (watchlist prices),
//! `candle_stream` and `quote_stream` (its public socket).

mod candle_stream;
mod catalog;
mod klines;
mod quote_stream;
mod quotes;
mod wire;

use self::catalog::Pair;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::{Http, Pace};
use super::venue::Venue;
use super::venue::candles::{CandleSource, Spans};
use super::venue::info::{Caching, PacedHost, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::model::{DataSource, Listing};
use std::sync::Arc;

pub(crate) const BASE_URL: &str = "https://api.kraken.com/0/public";

pub struct Kraken {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every market that is online, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Kraken {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Kraken), "catalog_kraken", context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Kraken,
    caching: Caching::Never,
    // Its OHLC answers the newest 720 candles whatever is asked: the chart's first 500 leave the
    // rest for the first older page, and a second page is empty.
    spans: Spans::Any,
    paced_hosts: &[PacedHost {
        host: "api.kraken.com",
        pace: Pace::Kraken,
    }],
};

impl Venue for Kraken {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> &dyn CandleSource {
        self
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }

    fn candle_stream(&self) -> Option<&dyn CandleStream> {
        Some(self)
    }

    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Timeframe, VenueSymbol};
    use crate::service::market::error::ErrorKind;
    use crate::service::market::venue::candles::{CandleRequest, CandleSource};

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Kraken, text)
    }

    /// Run with `cargo test --lib kraken::tests::live -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_kraken_serves_candles_pairs_and_every_native() {
        let kraken = &crate::service::wiring::venues().kraken;
        let hits = kraken.search_tickers("xbt/usd").expect("search");
        assert_eq!(hits[0].symbol, "BTC/USD");
        assert_eq!(hits[0].quote.as_deref(), Some("USD"));
        for native in DataSource::Kraken.natives() {
            let candles = kraken
                .fetch_candles(&CandleRequest::latest(&symbol("BTC/USD"), *native, 100))
                .expect("candles");
            assert_eq!(candles.len(), 100, "{native}");
            assert!(
                candles
                    .windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{native}"
            );
        }
        // A weekly chart is folded from the 720 days Kraken holds.
        let weekly = kraken
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC/USD"),
                Timeframe::WEEK_1,
                500,
            ))
            .expect("weekly");
        assert!((90..=105).contains(&weekly.len()), "{}", weekly.len());
        // The chart's first 500 leave the rest of the 720 for one older page, then nothing.
        let shown = kraken
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC/USD"),
                Timeframe::HOUR_1,
                500,
            ))
            .expect("hourly");
        let end = shown[0].open_time;
        let older = kraken
            .fetch_candles(&CandleRequest::between(
                &symbol("BTC/USD"),
                Timeframe::HOUR_1,
                0,
                end,
                1_000,
            ))
            .expect("older page");
        assert!((200..=225).contains(&older.len()), "{}", older.len());
        let end = older[0].open_time;
        let none = kraken
            .fetch_candles(&CandleRequest::between(
                &symbol("BTC/USD"),
                Timeframe::HOUR_1,
                0,
                end,
                1_000,
            ))
            .expect("second older page");
        assert!(none.is_empty());
        // A tail refresh asks for little.
        let tail = kraken
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC/USD"),
                Timeframe::MINUTE_1,
                4,
            ))
            .expect("tail");
        assert_eq!(tail.len(), 4);
        let error = kraken
            .fetch_candles(&CandleRequest::latest(
                &symbol("NOPE/USD"),
                Timeframe::HOUR_1,
                5,
            ))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }
}
