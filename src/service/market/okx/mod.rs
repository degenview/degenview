//! OKX spot. Public endpoints, no key.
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
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::{CandleSource, Spans};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::model::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

const BASE_URL: &str = "https://www.okx.com/api/v5";

pub struct Okx {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that is live, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Okx {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Okx), "catalog_okx", context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Okx,
    caching: Caching::Always(Duration::ZERO),
    spans: Spans::Any,
    paced_hosts: &[],
};

impl Venue for Okx {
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
        VenueSymbol::new(DataSource::Okx, text)
    }

    /// Run with `cargo test --lib okx::tests::live -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_okx_serves_candles_pairs_and_a_chart_of_every_native() {
        let okx = &crate::service::wiring::venues().okx;
        let hits = okx.search_tickers("btc-usdt").expect("search");
        assert_eq!(hits[0].symbol, "BTC-USDT");
        assert_eq!(hits[0].quote.as_deref(), Some("USDT"));
        for native in DataSource::Okx.natives() {
            let candles = okx
                .fetch_candles(&CandleRequest::latest(&symbol("BTC-USDT"), *native, 350))
                .expect("candles");
            // Months and quarters reach back only to the market's listing.
            if *native >= Timeframe::MONTH_1 {
                assert!(candles.len() > 30, "{native}");
            } else {
                assert_eq!(candles.len(), 350, "{native}");
            }
            assert!(
                candles
                    .windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{native}"
            );
        }
        // A 22-minute chart of 500 candles is eleven thousand one-minute ones: 37 pages.
        let folded = okx
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC-USDT"),
                Timeframe::parse("22m").unwrap(),
                500,
            ))
            .expect("folded candles");
        assert_eq!(folded.len(), 500);
        let error = okx
            .fetch_candles(&CandleRequest::latest(
                &symbol("NOPE-USDT"),
                Timeframe::HOUR_1,
                5,
            ))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }
}
