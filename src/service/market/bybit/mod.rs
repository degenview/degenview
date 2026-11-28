//! Bybit spot. Public v5 endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it), `wire` (the envelope every answer comes in and what its statuses mean),
//! `quotes` (watchlist prices), `candle_stream` and `quote_stream` (its public spot socket),
//! `depth`, `liquidations` and `taker_flow`.

mod candle_stream;
mod catalog;
mod depth;
mod klines;
mod liquidations;
mod quote_stream;
mod quotes;
mod taker_flow;
mod wire;

use self::catalog::Pair;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::{CandleSource, Spans};
use super::venue::depth::DepthSource;
use super::venue::exchange::ExchangeVenue;
use super::venue::flows::{LiquidationStream, TakerFlowStream};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::model::{DataSource, Listing};
use crate::service::net::ws::Keepalive;
use std::sync::Arc;

pub(crate) const BASE_URL: &str = "https://api.bybit.com/v5/market";

pub struct Bybit {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that is trading, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Bybit {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Bybit), "catalog_bybit", context),
        }
    }
}

/// Bybit's heartbeat on every public socket: `{"op":"ping"}`, answered by a reply that starts
/// `{"success":true,"ret_msg":"pong"`.
pub const KEEPALIVE: Keepalive = Keepalive::Text {
    ping: r#"{"op":"ping"}"#,
    pong: r#"{"success":true,"ret_msg":"pong""#,
};

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Bybit,
    caching: Caching::WhenFolded,
    spans: Spans::Any,
    paced_hosts: &[],
};

impl Venue for Bybit {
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

    fn exchange(&self) -> Option<&dyn ExchangeVenue> {
        Some(self)
    }
}

impl ExchangeVenue for Bybit {
    fn depth(&self) -> &dyn DepthSource {
        self
    }

    fn liquidations(&self) -> &dyn LiquidationStream {
        self
    }

    fn taker_flow(&self) -> &dyn TakerFlowStream {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Timeframe, VenueSymbol};
    use crate::service::ProviderError;
    use crate::service::market::venue::candles::{CandleRequest, CandleSource};

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Bybit, text)
    }

    /// Run with `cargo test --lib bybit::tests::live -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bybit_serves_candles_pairs_and_every_native() {
        let hits = crate::service::wiring::venues()
            .bybit
            .search_tickers("btc-usdt")
            .expect("search");
        assert_eq!(hits[0].symbol, "BTCUSDT");
        assert_eq!(hits[0].quote.as_deref(), Some("USDT"));
        for native in DataSource::Bybit.natives() {
            // More than one page of the shortest bars, so paging is exercised.
            let wanted = if *native == Timeframe::MINUTE_1 {
                1_500
            } else {
                350
            };
            let candles = crate::service::wiring::venues()
                .bybit
                .fetch_candles(&CandleRequest::latest(&symbol("BTCUSDT"), *native, wanted))
                .expect("candles");
            // Weeks and months reach back only to the market's listing.
            if *native >= Timeframe::WEEK_1 {
                assert!(candles.len() > 30, "{native}");
            } else {
                assert_eq!(candles.len(), wanted, "{native}");
            }
            assert!(
                candles
                    .windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{native}"
            );
        }
        // A 22-minute chart of 500 candles is eleven thousand one-minute ones: 12 pages.
        let folded = crate::service::wiring::venues()
            .bybit
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTCUSDT"),
                Timeframe::parse("22m").unwrap(),
                500,
            ))
            .expect("folded candles");
        assert_eq!(folded.len(), 500);
        let error = crate::service::wiring::venues()
            .bybit
            .fetch_candles(&CandleRequest::latest(
                &symbol("NOPEUSDT"),
                Timeframe::HOUR_1,
                5,
            ))
            .unwrap_err();
        assert_eq!(
            error,
            ProviderError::refused(DataSource::Bybit, "Not supported symbols")
        );
    }
}
