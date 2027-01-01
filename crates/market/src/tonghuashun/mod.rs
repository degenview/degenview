//! Tonghuashun: A-share and index daily bars, snapshots and symbol search on
//! `https://fuyao.aicubes.cn`, signed with `X-api-key` (Settings ▸ Market Data ▸ Tonghuashun).
//!
//! Its concerns are beside this file: `klines` (daily candles), `catalog` (search and listings),
//! `wire` (the key, the host, the budget and what the statuses and codes mean) and
//! `quotes` (watchlist prices).
//!
//! It is a snapshot venue: no `CandleStream`, no socket. `Caching::Always(Duration::from_hours(24))` and the `Asia/Shanghai`
//! session are declared on its `VenueInfo`.

mod catalog;
mod klines;
mod quotes;
mod wire;

use self::catalog::Listed;
use self::wire::Api;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::http::Pace;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{NamedAssets, SymbolSearch};
use crate::error::ProviderError;
use crate::url::encode_component;
use crate::venue::ticker::json;
use degenview_market_core::{DataSource, Listing};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The free plan's requests a minute, until the plan says otherwise.
pub(super) const FREE_PER_MINUTE: u16 = 300;

pub struct Tonghuashun {
    api: Api,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    /// Every market the lists name, the same for every key, downloaded at most once a day.
    catalog: Catalog<Listed>,
    /// Resolved asset types for symbols already looked up via `/api/meta/tickers/search`,
    /// so a symbol's type is asked at most once per process lifetime.
    asset_types: Arc<Mutex<HashMap<String, String>>>,
}

impl Tonghuashun {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            api: Api::new(context.http.clone()),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Tonghuashun),
                "catalog_tonghuashun",
                context,
            ),
            asset_types: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Settings ▸ Market Data ▸ Tonghuashun ▸ Test Connection: the key is accepted if the search
    /// endpoint answers it.
    pub fn test_connection(&self) -> Result<(), ProviderError> {
        let key = self.credentials.tonghuashun().ok_or(ProviderError::new(
            DataSource::Tonghuashun,
            crate::error::ErrorKind::MissingKey,
        ))?;
        self.api.get(
            &key,
            "/api/meta/tickers/search?q=test&limit=1",
            self::wire::LIST_STATUSES,
            crate::ports::http::Retry::Never,
        )?;
        Ok(())
    }

    /// The normalised asset type `asset_type` for `thscode`, read from the lightweight
    /// `/api/meta/tickers/search` endpoint. No full catalogue download is required: search
    /// already returns `asset_type` for the matched symbol, which is enough to route OHLC
    /// requests to the right per-type endpoint.
    ///
    /// Network errors are propagated as `Err` so callers can distinguish "network down" from
    /// "symbol does not exist" (`Ok(None)`).
    /// A resolved type is cached in memory so a symbol's asset type is asked at most once per
    /// process lifetime.
    pub(super) fn asset_type_of(&self, symbol: &str) -> Result<Option<String>, ProviderError> {
        let key = self.key()?;
        let symbol = symbol.trim();
        let symbol_upper = symbol.to_uppercase();
        // 1. In-memory cache hit: no network at all.
        if let Some(cached) = self.asset_types.lock().unwrap().get(&symbol_upper) {
            return Ok(Some(cached.clone()));
        }
        let path = format!(
            "/api/meta/tickers/search?q={}&limit=1",
            encode_component(symbol)
        );
        let body = self.api.get(
            &key,
            &path,
            self::wire::LIST_STATUSES,
            crate::ports::http::Retry::Never,
        )?;
        let value = json(DataSource::Tonghuashun, &body)?;
        let asset_type = value
            .get("data")
            .and_then(Value::as_object)
            .and_then(|data| data.get("item").and_then(Value::as_array))
            .and_then(|items| {
                items.iter().find(|row| {
                    row.get("thscode")
                        .and_then(Value::as_str)
                        .is_some_and(|thscode| thscode.eq_ignore_ascii_case(&symbol_upper))
                })
            })
            .and_then(|row| row.get("asset_type").and_then(Value::as_str))
            .map(|asset_type| asset_type.to_owned());
        // 2. Write back to cache so the same symbol is never searched again.
        if let Some(ref at) = asset_type {
            self.asset_types
                .lock()
                .unwrap()
                .insert(symbol_upper, at.clone());
        }
        Ok(asset_type)
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Tonghuashun,
    // A series is asked for again only when a chart needs newer bars: every request is a credit.
    caching: Caching::Always(Duration::from_hours(24)), // 24h trust window for daily bars
    older_pages: OlderPages::Reuse,
    pace: Some(Pace::Tonghuashun {
        per_minute: FREE_PER_MINUTE,
    }),
};

impl Venue for Tonghuashun {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }

    fn asset_names(&self) -> Option<&dyn NamedAssets> {
        Some(self)
    }
}
