//! Yahoo Finance for US stocks and ETFs, Toronto listings, supported European ETFs and US stock
//! options: candles, search, prices and option chains, with no key.
//!
//! Its concerns are beside this file: `auth` (the cookie and crumb Yahoo asks of some requests,
//! and the one place every request is sent through), `wire` (the answers' shapes), `klines`
//! (candles; `daily` and `pair_days` make its days), `search` (symbol search), `quotes` (watchlist prices), `options` (option
//! chains) and `news` (headlines). The request flow and wire formats are adapted from
//! yfinance-rs (MIT), see `NOTICE.md`.

mod auth;
mod daily;
mod klines;
mod news;
mod options;
mod pair_days;
mod quotes;
mod search;
#[cfg(test)]
mod tests;
mod wire;

use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::options::OptionChains;
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use degenview_market_core::DataSource;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Yahoo {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// The cookie and crumb of the last handshake, `None` before the first one or after Yahoo
    /// refused them.
    session: Mutex<Option<Arc<auth::Session>>>,
    /// Held while a handshake is made, so requests refused together share one new session.
    refresh: Mutex<()>,
    /// Until when a handshake that failed is not tried again, in the clock's milliseconds: a
    /// refused host is not asked twice for every request that wants a session.
    handshake_barred_until: std::sync::atomic::AtomicI64,
    /// The finished days of the currency pairs asked for, by symbol.
    pair_days: Mutex<HashMap<String, pair_days::Kept>>,
}

impl Yahoo {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            session: Mutex::default(),
            refresh: Mutex::default(),
            handshake_barred_until: std::sync::atomic::AtomicI64::new(i64::MIN),
            pair_days: Mutex::default(),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Yahoo,
    caching: Caching::Always(Duration::ZERO),
    // shortcut: an intraday range that ends before a split comes back unadjusted, so a kept page
    // would disagree with the newest window; reuse them once pages are checked for that.
    older_pages: OlderPages::Refetch,
    pace: None,
};

impl Venue for Yahoo {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn option_chains(&self) -> Option<&dyn OptionChains> {
        Some(self)
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}
