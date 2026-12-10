//! cTrader's symbol list, with the asset codes its symbols name by number.

use super::CTrader;
use super::wire::{json_i64, payload_type};
use crate::catalog::search::{self, ListedMarket, WIDE_HITS};
use crate::error::{ErrorKind, ProviderError};
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// One active trading symbol from `ProtoOASymbolsListRes`, enriched with asset codes from
/// `ProtoOAAssetListRes`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct SymbolEntry {
    pub symbol_id: i64,
    pub name: String,
    #[serde(default)]
    pub base_asset: Option<String>,
    #[serde(default)]
    pub quote_asset: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

impl SymbolEntry {
    fn described(&self) -> Option<&str> {
        let desc = self.description.as_deref()?.trim();
        (!desc.is_empty() && normalize(desc) != normalize(&self.name)).then_some(desc)
    }
}

impl ListedMarket for SymbolEntry {
    const SOURCE: DataSource = DataSource::CTrader;
    const HITS: usize = WIDE_HITS;
    const FOUND_BY_NAME: bool = true;

    fn id(&self) -> &str {
        &self.name
    }

    fn sides(&self) -> Option<(&str, &str)> {
        let base = self.base_asset.as_deref()?;
        let quote = self.quote_asset.as_deref()?;
        (!base.is_empty() && !quote.is_empty() && base != quote).then_some((base, quote))
    }

    fn names(&self) -> (Option<&str>, Option<&str>) {
        (self.described(), None)
    }
}

impl CTrader {
    /// The symbols of the account `login` trades as. Symbol ids and names are a broker's own, so
    /// each account has its list.
    pub(super) fn symbols(
        &self,
        login: &CTraderCredentials,
    ) -> Result<Arc<Vec<SymbolEntry>>, ProviderError> {
        let account = self.client.account(login)?;
        let owner = format!("{:?}:{account}", login.environment);
        self.catalog
            .get_for(&owner, || self.download_symbols(login))
    }

    pub(super) fn symbol_id(
        &self,
        login: &CTraderCredentials,
        symbol: &str,
    ) -> Result<i64, ProviderError> {
        self.symbols(login)?
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(symbol))
            .map(|entry| entry.symbol_id)
            .ok_or_else(|| ProviderError::new(DataSource::CTrader, ErrorKind::UnknownSymbol))
    }

    fn download_symbols(
        &self,
        login: &CTraderCredentials,
    ) -> Result<Vec<SymbolEntry>, ProviderError> {
        let ask = |request, payload| {
            self.client
                .call(login, request, payload)
                .map_err(|rejection| rejection.error)
        };
        let assets = parse_assets(&ask(payload_type::ASSET_LIST_REQ, json!({}))?);
        let symbols = ask(
            payload_type::SYMBOLS_LIST_REQ,
            json!({ "includeArchivedSymbols": false }),
        )?;
        parse_symbols(&symbols, &assets)
    }
}

fn parse_assets(payload: &Value) -> HashMap<i64, String> {
    payload
        .get("asset")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|asset| {
            Some((
                asset.get("assetId").and_then(json_i64)?,
                asset.get("name").and_then(Value::as_str)?.trim().to_owned(),
            ))
        })
        .collect()
}

impl SymbolSearch for CTrader {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let login = self.login()?;
        search::find(query, || self.symbols(&login))
    }
}

fn parse_symbols(
    payload: &Value,
    assets: &HashMap<i64, String>,
) -> Result<Vec<SymbolEntry>, ProviderError> {
    let rows = payload
        .get("symbol")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::CTrader, "expected symbol list"))?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            if row.get("enabled").and_then(Value::as_bool) == Some(false) {
                return None;
            }
            let symbol_id = row.get("symbolId").and_then(json_i64)?;
            let name = row.get("symbolName").and_then(Value::as_str)?.trim();
            if name.is_empty() {
                return None;
            }
            let canonical = DataSource::CTrader.display_symbol(name);
            let base_id = row.get("baseAssetId").and_then(json_i64);
            let quote_id = row.get("quoteAssetId").and_then(json_i64);
            let base_asset = base_id.and_then(|id| assets.get(&id).cloned()).or_else(|| {
                (!DataSource::CTrader.is_index(&canonical))
                    .then(|| DataSource::CTrader.base_asset(&canonical))
            });
            let quote_asset = quote_id
                .and_then(|id| assets.get(&id).cloned())
                .or_else(|| DataSource::CTrader.quote_asset(&canonical));
            let description = row
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            Some(SymbolEntry {
                symbol_id,
                name: canonical,
                base_asset,
                quote_asset,
                description,
            })
        })
        .collect())
}
