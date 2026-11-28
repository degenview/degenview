//! MEXC spot. Public v3 endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it), `wire` (what its statuses mean and the envelope an error comes in),
//! `quotes` (watchlist prices) and `candle_stream` (its public socket).

mod candle_stream;
mod catalog;
mod klines;
pub(in crate::service) mod quotes;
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
use super::venue::streams::CandleStream;
use crate::model::{DataSource, Listing};
use std::sync::Arc;

pub(crate) const BASE_URL: &str = "https://api.mexc.com/api/v3";

pub struct Mexc {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that is enabled, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Mexc {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Mexc), "catalog_mexc_v2", context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Mexc,
    caching: Caching::WhenFolded,
    spans: Spans::Any,
    pace: None,
};

impl Venue for Mexc {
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
        VenueSymbol::new(DataSource::Mexc, text)
    }

    /// Run with `cargo test --lib mexc::tests::live -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_mexc_serves_candles_pairs_and_every_native() {
        let mexc = &crate::service::wiring::venues().mexc;
        let hits = mexc.search_tickers("btc-usdt").expect("search");
        assert_eq!(hits[0].symbol, "BTCUSDT");
        assert_eq!(hits[0].quote.as_deref(), Some("USDT"));
        for native in DataSource::Mexc.natives() {
            // More than one page of the shortest bars, so paging is exercised.
            let wanted = if *native == Timeframe::MINUTE_1 {
                1_200
            } else {
                350
            };
            let candles = mexc
                .fetch_candles(&CandleRequest::latest(&symbol("BTCUSDT"), *native, wanted))
                .expect("candles");
            // Weeks and months reach back only as far as the grid does.
            if *native >= Timeframe::WEEK_1 {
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
        // A 22-minute chart of 500 candles is eleven thousand one-minute ones: 22 pages.
        let folded = mexc
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTCUSDT"),
                Timeframe::parse("22m").unwrap(),
                500,
            ))
            .expect("folded candles");
        assert_eq!(folded.len(), 500);
        // Daily history is on the grid all the way: no candle cut at UTC+8 midnight remains.
        let mut days = mexc
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTCUSDT"),
                Timeframe::DAY_1,
                500,
            ))
            .expect("days");
        loop {
            let end = days[0].open_time;
            let page = mexc
                .fetch_candles(&CandleRequest::between(
                    &symbol("BTCUSDT"),
                    Timeframe::DAY_1,
                    0,
                    end,
                    1_000,
                ))
                .expect("an older page");
            if page.is_empty() {
                break;
            }
            days.splice(0..0, page);
        }
        assert!(days.len() > 2_500, "{}", days.len());
        assert!(days.iter().all(|day| day.open_time % 86_400_000 == 0));
        let error = mexc
            .fetch_candles(&CandleRequest::latest(
                &symbol("NOPEUSDT"),
                Timeframe::HOUR_1,
                5,
            ))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }
}
