//! Vietcap's list of markets (the public listing endpoint) and the search over it: by ticker
//! and by company name, since a Vietnamese company's name is not spelled by its ticker. The
//! indices and the index futures are not in the listing, so they are carried here and always
//! found. They are added to the list as it is read, not to the cached copy, so a build that
//! learns of one finds it at once.

use super::wire::USER_AGENT;
use super::{LISTING_URL, Vci};
use crate::catalog::search::HITS;
use crate::error::ProviderError;
use crate::ports::http::Request;
use crate::venue::search::{
    Cut, Found, NAME_SEPARATOR, NamedAssets, SearchResult, StockListing, SymbolSearch,
};
use degenview_market_core::DataSource;
use degenview_market_core::market::contract;
use degenview_market_core::market::grammar;
use degenview_market_core::market::grammar::vci;
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One listed market: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Instrument {
    ticker: String,
    name: String,
}

impl Instrument {
    fn new(ticker: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            ticker: ticker.into(),
            name: name.into(),
        }
    }

    fn hit(&self) -> SearchResult {
        let symbol = if self.name.is_empty() || self.name == self.ticker {
            self.ticker.clone()
        } else {
            format!("{}{NAME_SEPARATOR}{}", self.ticker, self.name)
        };
        SearchResult::new(DataSource::Vci, symbol, &self.ticker)
    }

    /// Whether `needle` (as [`needle`] writes a query) is inside the ticker or the name, both
    /// normalized as the query is, so an unaccented query finds an accented name.
    fn matches(&self, needle: &str) -> bool {
        normalize(&self.ticker).contains(needle) || normalize(&self.name).contains(needle)
    }
}

/// A query as [`Instrument::matches`] compares it: normalized, in the venue's spelling.
fn needle(query: &str) -> String {
    grammar::of(DataSource::Vci).listed_as(&normalize(query))
}

/// The headline indices, with the names VCI's own lists give them.
fn indices() -> Vec<Instrument> {
    vci::HEADLINE_INDICES
        .iter()
        .map(|(ticker, name)| Instrument::new(*ticker, *name))
        .collect()
}

/// Every index VCI charts, the headline boards with their names and the sector boards by ticker.
fn all_indices() -> Vec<Instrument> {
    let mut listed = indices();
    for ticker in vci::INDICES {
        if !listed.iter().any(|index| index.ticker == ticker) {
            listed.push(Instrument::new(ticker, ticker));
        }
    }
    listed
}

/// The markets the listing does not carry: every index and every index future.
fn unlisted() -> Vec<Instrument> {
    let mut unlisted = all_indices();
    unlisted.extend(
        contract::listed_by(DataSource::Vci)
            .map(|future| Instrument::new(future.symbol, future.name)),
    );
    unlisted
}

/// [`unlisted`] without what `listed` already carries, so a market is found once.
fn missing_from(listed: &[Instrument]) -> Vec<Instrument> {
    let seen: std::collections::HashSet<String> =
        listed.iter().map(|i| i.ticker.to_uppercase()).collect();
    unlisted()
        .into_iter()
        .filter(|instrument| !seen.contains(&instrument.ticker.to_uppercase()))
        .collect()
}

impl SymbolSearch for Vci {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let needle = needle(query);
        if needle.is_empty() {
            return Ok(Found::none());
        }
        let listed = self.catalog.get(|| self.download_instruments())?;
        let unlisted = missing_from(&listed);
        let hits = listed
            .iter()
            .chain(&unlisted)
            .filter(|instrument| instrument.matches(&needle))
            .map(Instrument::hit)
            .collect();
        Ok(Found::ranked(hits, needle, Cut::First(HITS)))
    }

    fn known_tickers(&self, query: &str) -> Found {
        let needle = needle(query);
        if needle.is_empty() {
            return Found::none();
        }
        let hits = unlisted()
            .iter()
            .filter(|instrument| instrument.matches(&needle))
            .map(Instrument::hit)
            .collect();
        Found::ranked(hits, needle, Cut::First(HITS))
    }
}

impl NamedAssets for Vci {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        self.catalog
            .get(|| self.download_instruments())
            .map(|listed| {
                let unlisted = missing_from(&listed);
                listed
                    .iter()
                    .chain(&unlisted)
                    .filter(|instrument| !instrument.name.is_empty())
                    .map(|instrument| (instrument.ticker.to_uppercase(), instrument.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Vci {
    /// What Vietcap lists `ticker` as, for a chart's header and a watchlist row saved by its
    /// ticker alone: the company, from the same list the search reads, or the name of an index or
    /// future, which needs no list. The listing names no exchange. `None` for a ticker it does not
    /// list; a list that cannot be had is an error, so the lookup is asked again.
    pub fn stock_listing(&self, ticker: &str) -> Result<Option<StockListing>, ProviderError> {
        let ticker = ticker.trim();
        let named = |instruments: &[Instrument]| {
            instruments
                .iter()
                .find(|instrument| instrument.ticker.eq_ignore_ascii_case(ticker))
                .filter(|instrument| !instrument.name.is_empty())
                .map(|instrument| StockListing {
                    company: instrument.name.clone(),
                    exchange: None,
                })
        };
        if let Some(listing) = named(&unlisted()) {
            return Ok(Some(listing));
        }
        let listed = self.catalog.get(|| self.download_instruments())?;
        Ok(named(&listed))
    }

    fn download_instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        let request = Request::get(LISTING_URL).headers(&[("User-Agent", USER_AGENT)]);
        let body = self.http.fetch(DataSource::Vci, &request)?;
        parse_instruments(&body)
    }
}

/// `{"ticker_info":[{"ticker","organ_name"}]}`.
pub(super) fn parse_instruments(body: &str) -> Result<Vec<Instrument>, ProviderError> {
    let value: Value =
        serde_json::from_str(body).map_err(|e| ProviderError::malformed(DataSource::Vci, e))?;
    let rows = value
        .get("ticker_info")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Vci, "expected a market list"))?;
    // The list repeats some tickers; the first row wins, so a market is listed once.
    let mut seen = std::collections::HashSet::new();
    Ok(rows
        .iter()
        .filter_map(|row| {
            let ticker = row.get("ticker")?.as_str()?.trim().to_uppercase();
            if ticker.is_empty() {
                return None;
            }
            Some(Instrument::new(
                ticker,
                row.get("organ_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned(),
            ))
        })
        .filter(|instrument| seen.insert(instrument.ticker.clone()))
        .collect())
}
