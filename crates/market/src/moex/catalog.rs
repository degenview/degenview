//! The board's list of securities (one request, cached) and the search over it: by ticker, and by
//! the names the exchange gives each, in Russian and in Latin letters, since a company's ticker
//! does not spell its name (`SBER` is Sberbank, `GMKN` Norilsk Nickel).

use super::wire::table;
use super::{BASE_URL, BOARD, MARKET_PATH, Moex};
use crate::catalog::search::HITS;
use crate::error::ProviderError;
use crate::ports::http::Request;
use crate::venue::search::{
    Cut, Found, NAME_SEPARATOR, NamedAssets, SearchResult, StockListing, SymbolSearch,
};
use crate::venue::ticker::json;
use degenview_market_core::DataSource;
use degenview_market_core::market::grammar;
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};

/// The exchange's name for the listing a stock's chart shows it on.
const EXCHANGE: &str = "MOEX";

/// One listed security: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Instrument {
    ticker: String,
    /// The name shown: the Latin one where the exchange gives it, else the short Russian one.
    name: String,
    /// Every other name the exchange gives it, which a search also reads.
    #[serde(default)]
    other_names: Vec<String>,
    /// An exchange-traded fund, not a company's share.
    #[serde(default)]
    fund: bool,
}

impl Instrument {
    pub(super) fn hit(&self) -> SearchResult {
        let symbol = if self.name.is_empty() || self.name == self.ticker {
            self.ticker.clone()
        } else {
            format!("{}{NAME_SEPARATOR}{}", self.ticker, self.name)
        };
        SearchResult::new(DataSource::Moex, symbol, &self.ticker).fund(self.fund)
    }

    /// Whether `needle` (as [`needle`] writes a query) is inside the ticker or one of the names,
    /// all normalized as the query is.
    fn matches(&self, needle: &str) -> bool {
        normalize(&self.ticker).contains(needle)
            || normalize(&self.name).contains(needle)
            || self
                .other_names
                .iter()
                .any(|name| normalize(name).contains(needle))
    }
}

/// A query as [`Instrument::matches`] compares it: normalized, in the venue's spelling.
fn needle(query: &str) -> String {
    grammar::of(DataSource::Moex).listed_as(&normalize(query))
}

impl SymbolSearch for Moex {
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
}

impl NamedAssets for Moex {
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

impl Moex {
    /// What the exchange lists `ticker` as, for a chart's header and a watchlist row saved by its
    /// ticker alone: the company, from the same list the search reads. `None` for a ticker it
    /// does not list; a list that cannot be had is an error, so the lookup is asked again.
    pub fn stock_listing(&self, ticker: &str) -> Result<Option<StockListing>, ProviderError> {
        let ticker = ticker.trim();
        let listed = self.catalog.get(|| self.download_instruments())?;
        Ok(listed
            .iter()
            .find(|instrument| instrument.ticker.eq_ignore_ascii_case(ticker))
            .filter(|instrument| !instrument.name.is_empty())
            .map(|instrument| StockListing {
                company: instrument.name.clone(),
                exchange: Some(EXCHANGE.to_owned()),
            }))
    }

    fn download_instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        let url = format!(
            "{BASE_URL}/{MARKET_PATH}/boards/{BOARD}/securities.json?iss.meta=off&iss.only=securities&securities.columns=SECID,SHORTNAME,SECNAME,LATNAME,INSTRID"
        );
        let body = self.http.fetch(DataSource::Moex, &Request::get(&url))?;
        parse_instruments(&body)
    }
}

/// What the board's `INSTRID` calls a company's share, preferred share and depositary receipt.
const SHARES: &str = "EQIN";
/// What it calls an exchange-traded fund, in roubles or in another currency.
const FUNDS: [&str; 2] = ["IFTF", "IFAY"];

/// The board's `securities` table: its shares and exchange-traded funds. The board also trades
/// units of open mutual funds (`IFA1`), named by their ISIN and traded a few times a month, which
/// nobody looks for by ticker and are left out. A ticker is listed once; a row with no id is
/// skipped.
pub(super) fn parse_instruments(body: &str) -> Result<Vec<Instrument>, ProviderError> {
    let value = json(DataSource::Moex, body)?;
    let securities = table(&value, "securities");
    if securities.len() == 0 && value.get("securities").is_none() {
        return Err(ProviderError::malformed(
            DataSource::Moex,
            "expected a list of securities",
        ));
    }
    let mut seen = std::collections::HashSet::new();
    Ok(securities
        .rows()
        .filter_map(|row| {
            let ticker = row.text("SECID")?.to_uppercase();
            let kind = row.text("INSTRID");
            let fund = kind.is_some_and(|kind| FUNDS.contains(&kind));
            if kind.is_some_and(|kind| kind != SHARES) && !fund {
                return None;
            }
            let latin = row.text("LATNAME");
            let short = row.text("SHORTNAME");
            let full = row.text("SECNAME");
            let name = latin.or(short).or(full).unwrap_or_default().to_owned();
            let other_names = [short, full, latin]
                .into_iter()
                .flatten()
                .filter(|other| *other != name)
                .map(str::to_owned)
                .collect();
            seen.insert(ticker.clone()).then_some(Instrument {
                ticker,
                name,
                other_names,
                fund,
            })
        })
        .collect())
}
