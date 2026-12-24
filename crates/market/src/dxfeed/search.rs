//! Search: dxFeed's published list of instruments (the public demo's, which is small), and a
//! lookup of the symbol typed, which finds anything else the connection serves.

use super::{DxFeed, failed, wire};
use crate::catalog::Catalog;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::context::MarketContext;
use crate::ports::dxlink::Error;
use crate::ports::http::Request;
use crate::venue::search::{Cut, Found, NAME_SEPARATOR, SearchResult, StockListing, SymbolSearch};
use degenview_market_core::market::asset_name::company_name;
use degenview_market_core::market::grammar::{self, dxfeed::Class};
use degenview_market_core::market::search_text::normalize;
use degenview_market_core::{DataSource, Listing};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;

/// The demo's instrument list and its published login (`demo`/`demo`).
const LIST: &str = "https://demo.dxfeed.com/ipf?TYPE=STOCK,ETF,INDEX,FOREX,FUTURE";
const LIST_LOGIN: [(&str, &str); 1] = [("Authorization", "Basic ZGVtbzpkZW1v")];
const LOOKUP_DEADLINE: Duration = Duration::from_secs(3);
const HITS: usize = 30;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Instrument {
    pub symbol: String,
    pub description: String,
    pub fund: bool,
}

/// The list in dxFeed's profile format: `#STOCK::=TYPE,SYMBOL,DESCRIPTION,…` names the columns of
/// the rows of that type.
fn parse_list(text: &str) -> Vec<Instrument> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut fields = fields(line).into_iter();
            let kind = fields.next()?;
            let symbol = fields.next().filter(|symbol| !symbol.is_empty())?;
            let description = fields.next().unwrap_or_default();
            Some(Instrument {
                fund: kind == "ETF",
                symbol,
                description,
            })
        })
        .collect()
}

/// A line's comma-separated fields; one in quotes may hold commas, and a doubled quote is one.
fn fields(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                fields.last_mut().into_iter().for_each(|f| f.push('"'));
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(String::new()),
            c => fields.last_mut().into_iter().for_each(|f| f.push(c)),
        }
    }
    fields
}

pub fn catalog(context: &MarketContext) -> Catalog<Instrument> {
    Catalog::new(
        Listing::spot(DataSource::DxFeed),
        "dxfeed_instruments",
        context,
    )
}

impl DxFeed {
    fn list(&self) -> Result<std::sync::Arc<Vec<Instrument>>, ProviderError> {
        self.instruments.get(|| {
            let request = Request::get(LIST).headers(&LIST_LOGIN);
            Ok(parse_list(&self.http.fetch(DataSource::DxFeed, &request)?))
        })
    }

    /// What the instrument list calls `ticker`, for a chart's header and a watchlist row. It
    /// names no exchange.
    pub fn stock_listing(&self, ticker: &str) -> Result<Option<StockListing>, ProviderError> {
        self.link.connection().map_err(failed)?;
        Ok(self
            .list()?
            .iter()
            .find(|one| one.symbol.eq_ignore_ascii_case(ticker.trim()) && described(one))
            .map(|one| StockListing {
                company: company_name(&one.description),
                exchange: None,
            }))
    }

    /// The description of `symbol`, where the connection knows it.
    fn lookup(&self, symbol: &str) -> Result<Option<Instrument>, ProviderError> {
        let connection = self.link.connection().map_err(failed)?;
        let session = wire::session(
            &connection,
            vec![json!({"type": "Profile", "symbol": symbol})],
        );
        let mut found = None;
        let mut refusals = wire::Refusals::default();
        let mut refused = None;
        let answered = self.link.converse(&session, LOOKUP_DEADLINE, &mut |text| {
            found = wire::events(text)
                .iter()
                .find(|event| wire::event_market(event) == Some(symbol))
                .map(|event| Instrument {
                    symbol: symbol.to_owned(),
                    description: event["description"].as_str().unwrap_or_default().to_owned(),
                    fund: false,
                });
            refused = refused.take().or_else(|| refusals.read(text));
            found.is_some() || refused.is_some()
        });
        if let Some(error) = refused {
            return Err(failed(error));
        }
        match answered {
            Err(Error::Silent) => Ok(None),
            other => other.map_err(failed).map(|()| found),
        }
    }
}

/// Whether the instrument came with words for it.
fn described(instrument: &Instrument) -> bool {
    !instrument.description.is_empty() && instrument.description != "NaN"
}

fn hit(instrument: &Instrument) -> SearchResult {
    let symbol = instrument.symbol.as_str();
    let naming = grammar::of(DataSource::DxFeed);
    let class = grammar::dxfeed::class(symbol);
    let pair = naming
        .quote_asset(symbol)
        .filter(|_| matches!(class, Class::Forex | Class::Crypto));
    let label = match pair {
        None if described(instrument) => {
            format!("{symbol}{NAME_SEPARATOR}{}", instrument.description)
        }
        _ => symbol.to_owned(),
    };
    let result = SearchResult::new(DataSource::DxFeed, label, symbol).fund(instrument.fund);
    match pair {
        Some(quote) => result.pair(naming.base_asset(symbol), quote),
        None => result,
    }
}

impl SymbolSearch for DxFeed {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // Off is said before anything is listed.
        self.link.connection().map_err(failed)?;
        let needle = normalize(query);
        if needle.is_empty() {
            return Ok(Found::none());
        }
        let typed: String = query.trim().to_uppercase();
        let list = self.list();
        let listed = list
            .as_ref()
            .map(|list| list.as_slice())
            .unwrap_or_default();
        let named = |one: &&Instrument| normalize(&one.symbol).contains(&needle);
        let worded =
            |one: &&Instrument| !named(one) && normalize(&one.description).contains(&needle);
        let mut hits: Vec<SearchResult> = listed
            .iter()
            .filter(named)
            .chain(listed.iter().filter(worded))
            .map(hit)
            .collect();
        // What the list does not hold may still be served: ask about the symbol as typed.
        let exact = listed.iter().any(|one| one.symbol == typed);
        if !exact && !typed.is_empty() && typed.len() <= 24 && !typed.contains(char::is_whitespace)
        {
            match self.lookup(&typed) {
                Ok(Some(instrument)) => hits.insert(0, hit(&instrument)),
                Ok(None) => {}
                Err(error) if hits.is_empty() => return Err(error),
                Err(_) => {}
            }
        }
        if hits.is_empty()
            && let Err(error) = list
            && error.kind != ErrorKind::NoData
        {
            return Err(error);
        }
        Ok(Found::ranked(hits, needle, Cut::First(HITS)))
    }
}
