//! TqSdk (Shinny) Chinese futures: OAuth login, instrument search, DIFF chart klines, live bars
//! and watchlist quotes.

mod auth;
mod catalog;
mod candle_stream;
mod klines;
mod quotes;
mod wire;

pub use catalog::{FuturesAsset, parse_catalog_nodes};
pub use wire::{parse_kline_entry, parse_quote_entry};

use self::auth::AuthCache;
use super::catalog::Catalog;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::tqsdk_md::TqSdkMd;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::CandleStream;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;

pub struct TqSdk {
    pub(crate) credentials: Arc<dyn Credentials>,
    pub(crate) md: Arc<dyn TqSdkMd>,
    pub(crate) auth: AuthCache,
    catalog: Catalog<FuturesAsset>,
}

impl TqSdk {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            credentials: context.credentials.clone(),
            md: context.tqsdk_md.clone(),
            auth: AuthCache::default(),
            catalog: Catalog::new(
                Listing::spot(DataSource::TqSdk),
                "catalog_tqsdk",
                context,
            ),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::TqSdk,
    caching: Caching::Never,
    pace: None,
};

impl Venue for TqSdk {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Newest(self)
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
}