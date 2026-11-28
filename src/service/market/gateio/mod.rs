//! Gate.io spot. Public v4 endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it), `wire` (what its statuses mean and the one request every call goes
//! through), `quotes` (watchlist prices), `candle_stream` and `quote_stream` (its public
//! sockets).

mod candle_stream;
mod catalog;
mod klines;
mod quote_stream;
mod quotes;
pub(in crate::service) mod wire;

use self::catalog::Pair;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::{CandleSource, Spans};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{NamedAssets, SymbolSearch};
use super::venue::streams::{CandleStream, QuoteStream};
use crate::model::{DataSource, Listing};
use std::sync::Arc;

pub(crate) const BASE_URL: &str = "https://api.gateio.ws/api/v4/spot";

pub struct Gate {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that is tradable, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Gate {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Gate),
                "catalog_gateio_v2",
                context,
            ),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Gate,
    caching: Caching::WhenFolded,
    spans: Spans::Any,
    pace: None,
};

impl Venue for Gate {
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

    fn asset_names(&self) -> Option<&dyn NamedAssets> {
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
        VenueSymbol::new(DataSource::Gate, text)
    }

    /// Run with `cargo test --lib gateio::tests::live -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_gate_serves_candles_pairs_and_every_native() {
        let gate = &crate::service::wiring::venues().gate;
        let hits = gate.search_tickers("btc-usdt").expect("search");
        assert_eq!(hits[0].symbol, "BTC_USDT");
        assert_eq!(hits[0].quote.as_deref(), Some("USDT"));
        for native in DataSource::Gate.natives() {
            // More than one page of the shortest bars, so paging is exercised.
            let wanted = if *native == Timeframe::MINUTE_1 {
                1_500
            } else {
                350
            };
            let candles = gate
                .fetch_candles(&CandleRequest::latest(&symbol("BTC_USDT"), *native, wanted))
                .expect("candles");
            // Months reach back only to the market's listing.
            if *native == Timeframe::MONTH_1 {
                assert!(candles.len() > 30, "{native}");
            } else {
                assert_eq!(candles.len(), wanted as usize, "{native}");
            }
            assert!(
                candles
                    .windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{native}"
            );
        }
        // A 22-minute chart wants eleven thousand one-minute candles and Gate.io reaches back to
        // 8,900 of them: about 408 candles (days restart the buckets), none of them a fragment.
        let folded = gate
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC_USDT"),
                Timeframe::parse("22m").unwrap(),
                500,
            ))
            .expect("folded candles");
        assert!((395..=420).contains(&folded.len()), "{}", folded.len());
        // Paging back from the first 500 reaches the end of what Gate.io holds without an error,
        // and the page after it is empty.
        let hour = gate
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC_USDT"),
                Timeframe::MINUTE_1,
                500,
            ))
            .expect("minutes");
        let mut end = hour[0].open_time;
        let mut total = hour.len();
        loop {
            let page = gate
                .fetch_candles(&CandleRequest::between(
                    &symbol("BTC_USDT"),
                    Timeframe::MINUTE_1,
                    0,
                    end,
                    1_000,
                ))
                .expect("an older page, or an empty one at the end");
            let Some(first) = page.first() else { break };
            total += page.len();
            end = first.open_time;
        }
        assert!((8_800..=8_900).contains(&total), "{total}");
        let error = gate
            .fetch_candles(&CandleRequest::latest(
                &symbol("NOPE_USDT"),
                Timeframe::HOUR_1,
                5,
            ))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }
}
