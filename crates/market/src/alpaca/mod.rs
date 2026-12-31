//! Alpaca's market data API for US stocks and their options: bars, chains, and the account's
//! asset list for search. All need the saved keys.
//!
//! Its concerns are beside this file: `klines` (bars, and the SIP delay that decides which
//! requests are worth making), `catalog` (the asset list and the search over it), `funds` (which
//! of its assets are ETFs, from the US listing directories), `wire` (the
//! saved keys and what the statuses of each kind of request mean), `plan` (whether the account has
//! the paid market data plan, which picks the feeds), `options` (chains), `quotes`
//! (watchlist prices), `quote_stream` (the trades of the stocks readers name, tick by tick) and
//! `news` (headlines, paged and streamed).

mod catalog;
mod funds;
mod klines;
mod news;
mod options;
mod plan;
mod quote_stream;
mod quotes;
#[cfg(test)]
mod tests;
mod wire;

use self::catalog::Asset;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::http::{Http, Pace};
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::options::OptionChains;
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::QuoteStream;
use degenview_market_core::{DataSource, Listing};
pub use news::{NewsPage, news_of_message, news_refused};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(super) const BARS_URL: &str = "https://data.alpaca.markets/v2/stocks";

pub struct Alpaca {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    /// Every tradable asset (the response is tens of megabytes), downloaded at most once a day.
    catalog: Catalog<Asset>,
    /// The symbols the US listings mark as ETFs, which the asset list does not say.
    funds: Catalog<String>,
    /// What the delayed tape last said of each symbol, so that it is not asked on every quote
    /// round.
    extended: Mutex<HashMap<String, quotes::HeldExtended>>,
    /// The account's market data plan, as last found out.
    plan: plan::Held,
    /// The option contracts of the stocks whose chains were opened lately.
    contracts: Mutex<options::HeldContracts>,
}

impl Alpaca {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            // `_v2`: the list keeps each asset's exchange now; one cached without it would show
            // none for up to a day.
            catalog: Catalog::new(
                Listing::spot(DataSource::Alpaca),
                "catalog_alpaca_v2",
                context,
            ),
            funds: Catalog::new(
                Listing::spot(DataSource::Alpaca),
                "catalog_us_funds_v1",
                context,
            ),
            extended: Mutex::default(),
            plan: plan::Held::default(),
            contracts: Mutex::default(),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Alpaca,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    // The lane of its candle requests; each says itself whether it waits (`klines`).
    pace: Some(Pace::Alpaca { waits: true }),
};

impl Venue for Alpaca {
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

    fn option_chains(&self) -> Option<&dyn OptionChains> {
        Some(self)
    }

    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        Some(self)
    }
}
