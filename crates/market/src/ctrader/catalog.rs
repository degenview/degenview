//! cTrader symbol catalog, asset resolution, and `SymbolById` digit lookup.

use super::CTrader;
use super::wire::{
    classify_error_payload, is_error_payload, json_i64, json_u64, payload_type, resolve_account_id,
};
use crate::catalog::search::{self, ListedMarket, WIDE_HITS};
use crate::error::{Asked, ErrorKind, ProviderError};
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::ctrader::{CTraderCredentials, CTraderEnvironment};
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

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

#[derive(Default)]
pub(super) struct AccountCache(Mutex<HashMap<(CTraderEnvironment, String, String), u64>>);

impl AccountCache {
    pub(super) fn get(&self, login: &CTraderCredentials) -> Option<u64> {
        lock(&self.0)
            .get(&(
                login.environment,
                login.client_id.clone(),
                login.account_id.clone(),
            ))
            .copied()
    }

    pub(super) fn set(&self, login: &CTraderCredentials, account_id: u64) {
        lock(&self.0).insert(
            (
                login.environment,
                login.client_id.clone(),
                login.account_id.clone(),
            ),
            account_id,
        );
    }
}

pub(super) fn catalog_key(login: &CTraderCredentials) -> String {
    let env = match login.environment {
        CTraderEnvironment::Live => "live",
        CTraderEnvironment::Demo => "demo",
    };
    let scope = if login.account_id.trim().is_empty() {
        login.client_id.trim()
    } else {
        login.account_id.trim()
    };
    format!("{env}:{scope}")
}

impl CTrader {
    pub(super) fn resolve_account(&self, login: &CTraderCredentials) -> Result<u64, ProviderError> {
        if let Some(cached) = self.accounts.get(login) {
            return Ok(cached);
        }
        let (res_type, payload) = self.port.request(
            login,
            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ,
            json!({ "accessToken": login.access_token }),
        )?;
        if is_error_payload(res_type) {
            return Err(classify_error_payload(Asked::List, &payload));
        }
        let id = resolve_account_id(login, &payload)?;
        self.accounts.set(login, id);
        Ok(id)
    }

    pub(super) fn symbols(
        &self,
        login: &CTraderCredentials,
    ) -> Result<Arc<Vec<SymbolEntry>>, ProviderError> {
        self.catalog
            .get_for(&catalog_key(login), || self.download_symbols(login))
    }

    pub(super) fn resolve_symbol(
        &self,
        login: &CTraderCredentials,
        symbol: &str,
    ) -> Result<(u64, i64, Option<u8>), ProviderError> {
        let account_id = self.resolve_account(login)?;
        let list = self.symbols(login)?;
        let target = DataSource::CTrader.display_symbol(symbol);
        let entry = list
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(&target))
            .or_else(|| {
                let norm = normalize(&target);
                list.iter().find(|entry| normalize(&entry.name) == norm)
            })
            .ok_or_else(|| ProviderError::new(DataSource::CTrader, ErrorKind::UnknownSymbol))?;
        let digits = self.ensure_digits(login, account_id, &[entry.symbol_id])?;
        Ok((
            account_id,
            entry.symbol_id,
            digits.get(&entry.symbol_id).copied(),
        ))
    }

    pub(super) fn ensure_digits(
        &self,
        login: &CTraderCredentials,
        account_id: u64,
        symbol_ids: &[i64],
    ) -> Result<HashMap<i64, u8>, ProviderError> {
        let mut resolved = HashMap::new();
        let mut missing = Vec::new();
        for &id in symbol_ids {
            if let Some(digits) = self.spots.digits(login.environment, id) {
                resolved.insert(id, digits);
            } else if !missing.contains(&id) {
                missing.push(id);
            }
        }
        if missing.is_empty() {
            return Ok(resolved);
        }
        let (res_type, payload) = self.port.request(
            login,
            payload_type::SYMBOL_BY_ID_REQ,
            json!({
                "ctidTraderAccountId": account_id,
                "symbolId": missing,
            }),
        )?;
        if is_error_payload(res_type) {
            return Err(classify_error_payload(Asked::Markets, &payload));
        }
        if let Some(items) = payload.get("symbol").and_then(Value::as_array) {
            for item in items {
                if let (Some(id), Some(digits)) = (
                    item.get("symbolId").and_then(json_i64),
                    item.get("digits").and_then(json_u64),
                ) {
                    let digits = digits.min(8) as u8;
                    self.spots.set_digits(login.environment, id, digits);
                    resolved.insert(id, digits);
                }
            }
        }
        Ok(resolved)
    }

    fn download_symbols(
        &self,
        login: &CTraderCredentials,
    ) -> Result<Vec<SymbolEntry>, ProviderError> {
        let account_id = self.resolve_account(login)?;
        let assets = self.download_assets(login, account_id).unwrap_or_default();
        let (res_type, payload) = self.port.request(
            login,
            payload_type::SYMBOLS_LIST_REQ,
            json!({
                "ctidTraderAccountId": account_id,
                "includeArchivedSymbols": false,
            }),
        )?;
        if is_error_payload(res_type) {
            return Err(classify_error_payload(Asked::List, &payload));
        }
        parse_symbols(&payload, &assets)
    }

    fn download_assets(
        &self,
        login: &CTraderCredentials,
        account_id: u64,
    ) -> Result<HashMap<i64, String>, ProviderError> {
        let (res_type, payload) = self.port.request(
            login,
            payload_type::ASSET_LIST_REQ,
            json!({ "ctidTraderAccountId": account_id }),
        )?;
        if is_error_payload(res_type) {
            return Err(classify_error_payload(Asked::List, &payload));
        }
        let mut map = HashMap::new();
        if let Some(assets) = payload.get("asset").and_then(Value::as_array) {
            for asset in assets {
                if let (Some(id), Some(name)) = (
                    asset.get("assetId").and_then(json_i64),
                    asset.get("name").and_then(Value::as_str),
                ) {
                    map.insert(id, name.trim().to_owned());
                }
            }
        }
        Ok(map)
    }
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
