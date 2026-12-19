//! Hyperliquid's market list and the search over it: the main dex, every HIP-3 dex and the spot
//! pairs, one `/info` query each, downloaded at most once a day.
//!
//! - `meta` lists the perpetuals of the main dex (`BTC`), `meta` with a `dex` those of a HIP-3 dex
//!   under its prefix (`xyz:SP500`), and `perpDexs` the dexes. A market no longer traded is
//!   flagged `isDelisted` and left out.
//! - `spotMeta` lists the spot pairs by the indices of their two tokens. A pair is charted by its
//!   `name`, `PURR/USDC` or `@107` for one Hyperliquid numbers, and shown by its tokens.

use super::Hyperliquid;
use crate::catalog::search::HITS;
use crate::error::ProviderError;
use crate::venue::search::{Cut, Found, NAME_SEPARATOR, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

/// The names traders search some perpetuals by, which the listed name would not find: "S&P",
/// "SPX" or "Nasdaq" for trade.xyz's indices, "XAU" or "XAUUSD" for gold.
const ALSO_CALLED: [(&str, &str); 4] = [
    ("xyz:SP500", "S&P 500 (SPX)"),
    ("xyz:XYZ100", "Nasdaq 100 (NDX)"),
    ("xyz:GOLD", "Gold (XAUUSD)"),
    ("PAXG", "PAX Gold (XAUUSD)"),
];

/// One market the search can offer.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct ListedPair {
    /// What the API takes: `BTC`, `xyz:SP500`, `@107`.
    pub(super) id: String,
    /// A spot pair's tokens; `None` for a perpetual.
    pub(super) tokens: Option<(String, String)>,
}

impl ListedPair {
    /// The market as the picker shows it: a pair by its tokens (`HYPE/USDC`), a perpetual by its
    /// name, with what it is also called after it.
    fn label(&self) -> String {
        if let Some((base, quote)) = &self.tokens {
            return format!("{base}/{quote}");
        }
        ALSO_CALLED
            .iter()
            .find(|(id, _)| *id == self.id)
            .map_or_else(
                || self.id.clone(),
                |(id, name)| format!("{id}{NAME_SEPARATOR}{name}"),
            )
    }

    fn matches(&self, needle: &str) -> bool {
        normalize(&self.label()).contains(needle) || normalize(&self.id).contains(needle)
    }

    fn hit(&self) -> SearchResult {
        let hit = SearchResult::new(DataSource::Hyperliquid, self.label(), self.id.clone());
        match &self.tokens {
            Some((base, quote)) => hit.pair(base.clone(), quote.clone()),
            // A perpetual names no quote; its asset is its name without the dex.
            None => SearchResult {
                etf: false,
                base: Some(DataSource::Hyperliquid.base_asset(&self.id)),
                ..hit
            },
        }
    }
}

impl SymbolSearch for Hyperliquid {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // `xyz:SP500`, `xyz sp500` and `XYZSP500` are one query.
        let needle = normalize(query);
        if needle.is_empty() {
            return Ok(Found::none());
        }
        let hits = self
            .catalog
            .get(|| self.download_markets())?
            .iter()
            .filter(|market| market.matches(&needle))
            .map(ListedPair::hit)
            .collect();
        Ok(Found::ranked(hits, needle, Cut::OfEachMarket(HITS)))
    }
}

impl Hyperliquid {
    /// Every market, or the error of the first query that failed: a list without a dex would be
    /// held for a day, so a partial answer is none.
    fn download_markets(&self) -> Result<Vec<ListedPair>, ProviderError> {
        let perps = |query: &Value| self.info(Market::Perpetual, query, false);
        let mut markets = parse_perps(&perps(&json!({"type": "meta"}))?)?;
        for dex in parse_dexes(&perps(&json!({"type": "perpDexs"}))?)? {
            markets.extend(parse_perps(&perps(&json!({"type": "meta", "dex": dex}))?)?);
        }
        let spot = self.info(Market::Spot, &json!({"type": "spotMeta"}), false)?;
        markets.extend(parse_spot(&spot)?);
        Ok(markets)
    }
}

fn malformed(detail: impl std::fmt::Display) -> ProviderError {
    ProviderError::malformed(DataSource::Hyperliquid, detail)
}

fn parse_json(body: &str) -> Result<Value, ProviderError> {
    serde_json::from_str(body).map_err(malformed)
}

fn name(row: &Value) -> Option<&str> {
    row.get("name")?.as_str().filter(|name| !name.is_empty())
}

/// The perpetuals of a `meta` answer that are still traded.
fn parse_perps(body: &str) -> Result<Vec<ListedPair>, ProviderError> {
    let value = parse_json(body)?;
    let universe = value
        .get("universe")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected a market list"))?;
    Ok(universe
        .iter()
        .filter(|row| row.get("isDelisted").and_then(Value::as_bool) != Some(true))
        .filter_map(|row| {
            Some(ListedPair {
                id: name(row)?.to_owned(),
                tokens: None,
            })
        })
        .collect())
}

/// The names of the HIP-3 dexes in a `perpDexs` answer: a list that opens with `null` for the main
/// dex.
fn parse_dexes(body: &str) -> Result<Vec<String>, ProviderError> {
    let value = parse_json(body)?;
    Ok(value
        .as_array()
        .ok_or_else(|| malformed("expected a dex list"))?
        .iter()
        .filter_map(|dex| name(dex).map(str::to_owned))
        .collect())
}

/// The spot pairs of a `spotMeta` answer. A pair names its tokens by their `index`, which is not
/// their position in the list.
fn parse_spot(body: &str) -> Result<Vec<ListedPair>, ProviderError> {
    let value = parse_json(body)?;
    let tokens: HashMap<i64, &str> = value
        .get("tokens")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected a token list"))?
        .iter()
        .filter_map(|token| Some((token.get("index")?.as_i64()?, name(token)?)))
        .collect();
    let universe = value
        .get("universe")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected a pair list"))?;
    Ok(universe
        .iter()
        .filter_map(|row| {
            let [base, quote] = row.get("tokens")?.as_array()?.as_slice() else {
                return None;
            };
            let token = |index: &Value| tokens.get(&index.as_i64()?).map(|name| (*name).to_owned());
            Some(ListedPair {
                id: name(row)?.to_owned(),
                tokens: Some((token(base)?, token(quote)?)),
            })
        })
        .collect())
}
