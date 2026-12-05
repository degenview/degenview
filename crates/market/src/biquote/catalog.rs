//! biquote's list of markets (`/symbols`) and the search over it. Most of the list has not quoted
//! in a long time, so only what quoted in the last week is asked for (a week, so that a market
//! shut over a weekend or a holiday stays). Searched by the id and by biquote's own description,
//! since `GOLD` or a company's name is not spelled by an id.

use super::{BASE_URL, Biquote};
use crate::catalog::search::WIDE_HITS;
use crate::error::ProviderError;
use crate::ports::http::Request;
use crate::venue::search::{Cut, Found, NamedAssets, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::grammar;
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One market: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Instrument {
    name: String,
    #[serde(default)]
    description: Option<String>,
}

impl Instrument {
    /// What biquote calls the two sides: `Gold / US Dollar` and `Euro vs US Dollar` name both,
    /// anything else names the market. A description that only repeats the id names nothing.
    fn sides_named(&self) -> (Option<&str>, Option<&str>) {
        let Some(text) = self
            .description
            .as_deref()
            .filter(|text| normalize(text) != normalize(&self.name))
        else {
            return (None, None);
        };
        match text.split_once(" / ").or_else(|| text.split_once(" vs ")) {
            Some((base, quote)) => (Some(base), Some(quote)),
            None => (Some(text), None),
        }
    }

    fn hit(&self) -> SearchResult {
        let (base_name, quote_name) = self.sides_named();
        let hit = SearchResult::new(DataSource::Biquote, &*self.name, &*self.name)
            .named(base_name, quote_name);
        let source = DataSource::Biquote;
        match source.quote_asset(&self.name) {
            Some(quote) => hit.pair(source.base_asset(&self.name), quote),
            None => hit,
        }
    }

    fn matches(&self, needle: &str) -> bool {
        normalize(&self.name).contains(needle)
            || self
                .description
                .as_deref()
                .is_some_and(|text| normalize(text).contains(needle))
    }
}

impl SymbolSearch for Biquote {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let needle = normalize(query);
        if needle.is_empty() {
            return Ok(Found::none());
        }
        let needle = grammar::of(DataSource::Biquote).listed_as(&needle);
        let listed = self.catalog.get(|| self.download_instruments())?;
        let hits = listed
            .iter()
            .filter(|instrument| instrument.matches(&needle))
            .map(Instrument::hit)
            .collect();
        Ok(Found::ranked(hits, needle, Cut::First(WIDE_HITS)))
    }
}

impl NamedAssets for Biquote {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        // Only shares: a pair's base is a currency or a coin, named better elsewhere.
        let source = DataSource::Biquote;
        self.catalog
            .get(|| self.download_instruments())
            .map(|listed| {
                listed
                    .iter()
                    .filter(|instrument| source.quote_asset(&instrument.name).is_none())
                    .filter_map(|instrument| {
                        let name = instrument.sides_named().0?;
                        Some((instrument.name.to_uppercase(), name.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Biquote {
    fn download_instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        let url = format!("{BASE_URL}/symbols?quotedWithinDays=7");
        let body = self.http.fetch(DataSource::Biquote, &Request::get(&url))?;
        parse_instruments(&body)
    }
}

/// `[{"name":"EURUSD","description":"Euro / US Dollar","type":"Forex",…}]`.
fn parse_instruments(body: &str) -> Result<Vec<Instrument>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Biquote, error))?;
    Ok(value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Biquote, "expected a market list"))?
        .iter()
        .filter_map(|row| {
            Some(Instrument {
                name: row.get("name")?.as_str()?.to_uppercase(),
                description: row
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect())
}
