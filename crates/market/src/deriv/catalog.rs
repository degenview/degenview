//! Deriv's list of synthetic indices and the search over it: `active_symbols`, downloaded at most
//! once a day. Its forex, stock-index, commodity and crypto markets are left out, being other
//! providers' markets quoted again.

use super::Deriv;
use crate::error::ProviderError;
use crate::ports::http::Pace;
use crate::venue::search::{Cut, Found, NAME_SEPARATOR, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One index the search can offer.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct ListedIndex {
    /// What the API takes: `R_75`, `stpRNG`.
    id: String,
    /// What Deriv calls it: `Volatility 75 Index`.
    name: String,
}

impl ListedIndex {
    fn matches(&self, needle: &str) -> bool {
        normalize(&self.id).contains(needle) || normalize(&self.name).contains(needle)
    }

    fn hit(&self) -> SearchResult {
        SearchResult::new(
            DataSource::Deriv,
            format!("{}{NAME_SEPARATOR}{}", self.id, self.name),
            self.id.clone(),
        )
    }
}

impl SymbolSearch for Deriv {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let needle = normalize(query);
        if needle.is_empty() {
            return Ok(Found::none());
        }
        let hits = self
            .catalog
            .get(|| self.download_indices())?
            .iter()
            .filter(|index| index.matches(&needle))
            .map(ListedIndex::hit)
            .collect();
        Ok(Found::ranked(hits, needle, Cut::All))
    }
}

impl Deriv {
    fn download_indices(&self) -> Result<Vec<ListedIndex>, ProviderError> {
        let answer = self.ask(&json!({"active_symbols": "brief"}), Some(Pace::Deriv))?;
        parse_indices(&answer)
    }
}

fn parse_indices(answer: &Value) -> Result<Vec<ListedIndex>, ProviderError> {
    let rows = answer
        .get("active_symbols")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Deriv, "expected a market list"))?;
    let text = |row: &Value, name: &str| {
        row.get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    Ok(rows
        .iter()
        .filter(|row| row.get("market").and_then(Value::as_str) == Some("synthetic_index"))
        .filter_map(|row| {
            Some(ListedIndex {
                id: text(row, "underlying_symbol")?,
                name: text(row, "underlying_symbol_name")?,
            })
        })
        .collect())
}
