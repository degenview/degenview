//! Vietcap's list of markets (the public listing endpoint) and the search over it: by ticker
//! and by company name, since a Vietnamese company's name is not spelled by its ticker. The
//! headline indices are not in the listing, so they are carried here and always found.

use super::wire::USER_AGENT;
use super::{LISTING_URL, Vci};
use crate::catalog::search::HITS;
use crate::error::ProviderError;
use crate::ports::http::Request;
use crate::venue::search::{
    Cut, Found, NAME_SEPARATOR, NamedAssets, SearchResult, StockListing, SymbolSearch,
};
use degenview_market_core::DataSource;
use degenview_market_core::market::grammar;
use degenview_market_core::market::grammar::vci;
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One listed market: all the search needs of it, with its ticker and name pre-folded for
/// matching (see [`fold`]) so a keystroke does not redo the work per instrument.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Instrument {
    ticker: String,
    name: String,
    #[serde(default)]
    ticker_norm: String,
    #[serde(default)]
    name_norm: String,
}

impl Instrument {
    fn new(ticker: impl Into<String>, name: impl Into<String>) -> Self {
        let (ticker, name) = (ticker.into(), name.into());
        Self {
            ticker_norm: fold(&normalize(&ticker)),
            name_norm: fold(&normalize(&name)),
            ticker,
            name,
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

    fn matches(&self, needle: &str) -> bool {
        self.ticker_norm.contains(needle) || self.name_norm.contains(needle)
    }
}

/// Vietnamese letters folded to their ASCII base (the text is already upper-cased by
/// [`normalize`]): an unaccented "cong ty" finds "Công ty …".
fn fold(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'À' | 'Á' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ằ' | 'Ắ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ầ' | 'Ấ'
            | 'Ẩ' | 'Ẫ' | 'Ậ' => 'A',
            'È' | 'É' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ề' | 'Ế' | 'Ể' | 'Ễ' | 'Ệ' => {
                'E'
            }
            'Ì' | 'Í' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
            'Ò' | 'Ó' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ồ' | 'Ố' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ờ' | 'Ớ'
            | 'Ở' | 'Ỡ' | 'Ợ' => 'O',
            'Ù' | 'Ú' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ử' | 'Ữ' | 'Ự' => {
                'U'
            }
            'Ỳ' | 'Ý' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
            'Đ' => 'D',
            _ => c,
        })
        .collect()
}

/// A query as [`Instrument::matches`] compares it: normalized, in the venue's spelling, folded.
fn needle(query: &str) -> String {
    fold(&grammar::of(DataSource::Vci).listed_as(&normalize(query)))
}

/// The headline indices, which the listing does not carry.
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

impl SymbolSearch for Vci {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let needle = needle(query);
        if needle.is_empty() {
            return Ok(Found::none());
        }
        let listed = self.catalog.get(|| self.download_instruments())?;
        let hits = listed
            .iter()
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
        let hits = all_indices()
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
                listed
                    .iter()
                    .filter(|instrument| !instrument.name.is_empty())
                    .map(|instrument| (instrument.ticker.to_uppercase(), instrument.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Vci {
    /// What Vietcap lists `ticker` as, for a chart's header and a watchlist row saved by its
    /// ticker alone: the company, from the same list the search reads. The listing names no
    /// exchange. `None` for a ticker it does not list; a list that cannot be had is an error, so
    /// the lookup is asked again.
    pub fn stock_listing(&self, ticker: &str) -> Result<Option<StockListing>, ProviderError> {
        let ticker = ticker.trim();
        let listed = self.catalog.get(|| self.download_instruments())?;
        Ok(listed
            .iter()
            .find(|instrument| instrument.ticker.eq_ignore_ascii_case(ticker))
            .filter(|instrument| !instrument.name.is_empty())
            .map(|instrument| StockListing {
                company: instrument.name.clone(),
                exchange: None,
            }))
    }

    fn download_instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        let request = Request::get(LISTING_URL).headers(&[("User-Agent", USER_AGENT)]);
        let body = self.http.fetch(DataSource::Vci, &request)?;
        let mut listed = parse_instruments(&body)?;
        let mut seen: std::collections::HashSet<String> =
            listed.iter().map(|i| i.ticker.to_uppercase()).collect();
        for index in all_indices() {
            if seen.insert(index.ticker.to_uppercase()) {
                listed.push(index);
            }
        }
        Ok(listed)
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
