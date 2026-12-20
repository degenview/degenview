//! The account's markets by name or description: `search`. The bridge holds the list and orders
//! its matches best first.

use super::CTrader;
use super::wire::{malformed, name};
use crate::error::ProviderError;
use crate::venue::search::{Found, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use serde_json::{Value, json};

const MOST: usize = 100;
/// The most characters of a description kept.
const DESCRIBED: usize = 120;

impl SymbolSearch for CTrader {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // `EUR/USD` is the bridge's `EURUSD`.
        let query = query.trim().replace('/', "");
        let answer = self.ask("search", json!({"query": query, "limit": MOST}), None)?;
        let rows = answer
            .get("symbols")
            .and_then(Value::as_array)
            .ok_or_else(|| malformed("expected symbols"))?;
        Ok(Found::answered(
            rows.iter().filter_map(hit).take(MOST).collect(),
        ))
    }
}

fn hit(row: &Value) -> Option<SearchResult> {
    let symbol = name(row.get("symbol"))?;
    let text = |field: &str| name(row.get(field));
    let mut hit = SearchResult::new(DataSource::CTrader, symbol, symbol);
    // An index or a share is one thing, whatever currency it is priced in.
    let pair = matches!(
        row.get("class").and_then(Value::as_str),
        Some("forex" | "crypto" | "commodity")
    );
    if pair && let (Some(base), Some(quote)) = (text("base"), text("quote")) {
        hit = hit.pair(base, quote);
    }
    let described = row
        .get("description")
        .and_then(Value::as_str)
        .map(|words| {
            words
                .chars()
                .filter(|c| !c.is_control())
                .take(DESCRIBED)
                .collect::<String>()
        })
        .filter(|words| !words.trim().is_empty());
    Some(hit.named(described.as_deref(), None))
}
