//! FOREX.com's markets are asked for by the start of a name, a bounded page at a time. A saved
//! market is filed under its name (`EUR_USD`), so its number is looked up by searching again.

use super::ForexCom;
use super::wire::{error, field, integer, malformed};
use crate::error::{ErrorKind, ProviderError};
use crate::url::encode_component;
use crate::venue::search::{Cut, Found, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::forexcom::{ForexComCredentials, market_id};
use degenview_market_core::market::grammar;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;

/// The most markets a search answers.
const MAX_RESULTS: usize = 200;
/// The most hits kept of one search.
const HITS: usize = 30;

/// Market numbers by id. They differ between accounts, so they are kept apart by user.
#[derive(Default)]
pub(super) struct Markets(Mutex<HashMap<(String, String), i64>>);

/// One market of a search answer.
struct Listed {
    number: i64,
    name: String,
}

impl ForexCom {
    fn listed(
        &self,
        login: &ForexComCredentials,
        query: &str,
    ) -> Result<Vec<Listed>, ProviderError> {
        let value = self.api.get(login, |session| {
            format!(
                "/market/search?searchByMarketName=true&searchByMarketCode=true&cfdProductType={}&spreadProductType={}&query={}&maxResults={MAX_RESULTS}&ClientAccountId={}",
                !session.spread_betting,
                session.spread_betting,
                encode_component(query),
                session.client_account,
            )
        })?;
        let rows = field(&value, "markets")
            .and_then(Value::as_array)
            .ok_or_else(|| malformed("expected a market list"))?;
        let listed: Vec<Listed> = rows
            .iter()
            .filter_map(|row| {
                Some(Listed {
                    number: integer(field(row, "marketId")?)?,
                    name: field(row, "name")?.as_str()?.to_owned(),
                })
            })
            .collect();
        let mut known = lock(&self.markets.0);
        for market in &listed {
            known.insert(
                (login.username.clone(), market_id(&market.name)),
                market.number,
            );
        }
        Ok(listed)
    }

    /// The number of the market `id` names. The search matches the start of a name as FOREX.com
    /// writes it, so the id is tried with each separator it may stand for, then by its first word.
    pub(super) fn market_number(
        &self,
        login: &ForexComCredentials,
        id: &str,
    ) -> Result<i64, ProviderError> {
        let key = (login.username.clone(), id.to_owned());
        let known = || lock(&self.markets.0).get(&key).copied();
        if let Some(number) = known() {
            return Ok(number);
        }
        let first = id.split('_').next().unwrap_or(id).to_owned();
        for query in [id.replacen('_', "/", 1), id.replace('_', " "), first] {
            self.listed(login, &query)?;
            if let Some(number) = known() {
                return Ok(number);
            }
        }
        Err(error(ErrorKind::UnknownSymbol))
    }
}

impl SymbolSearch for ForexCom {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let login = self.login()?;
        let query = query.trim();
        if query.is_empty() {
            return Ok(Found::ranked(Vec::new(), query, Cut::First(HITS)));
        }
        // `eurusd` begins no name FOREX.com writes (`EUR/USD`): a pair typed joined is asked
        // for as one.
        let written = grammar::of(DataSource::ForexCom)
            .joined_pair(query)
            .map_or_else(|| query.to_owned(), |id| id.replace('_', "/"));
        let hits = self
            .listed(&login, &written)?
            .into_iter()
            .map(|market| hit(&market.name))
            .collect();
        Ok(Found::ranked(hits, written, Cut::First(HITS)))
    }
}

fn hit(name: &str) -> SearchResult {
    let id = market_id(name);
    let grammar = grammar::of(DataSource::ForexCom);
    let result = SearchResult::new(DataSource::ForexCom, id.clone(), id.clone());
    match grammar.quote_asset(&id) {
        Some(quote) => result.pair(grammar.base_asset(&id), quote),
        None => result.named(Some(name), None),
    }
}
