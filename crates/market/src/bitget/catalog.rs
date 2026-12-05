//! Bitget's lists of trading markets, one per market kind, and the search over them.

use super::wire::{LIST_STATUSES, data_of, endpoint, listing};
use super::{BASE_URL, Bitget};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::join_market;
use degenview_market_core::{DataSource, InstrumentId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Bitget {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::both_markets(query, |market| {
            let list = || self.catalog(market).get(|| self.download_pairs(market));
            Ok(search::find(query, list)?.hits)
        })
    }
}

/// One tradable market: all the search needs of it. `id` is the app's name of it, which for a
/// perpetual ends in `.P`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Pair {
    id: String,
    base: String,
    quote: String,
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::Bitget;

    fn id(&self) -> &str {
        &self.id
    }

    fn sides(&self) -> Option<(&str, &str)> {
        Some((&self.base, &self.quote))
    }
}

impl Bitget {
    /// Each list comes whole in one answer.
    fn download_pairs(&self, market: Market) -> Result<Vec<Pair>, ProviderError> {
        let (path, product) = endpoint(market);
        let url = match market {
            Market::Spot => format!("{BASE_URL}/{path}/public/symbols"),
            Market::Perpetual => format!("{BASE_URL}/{path}/market/contracts?{product}"),
        };
        parse_pairs(market, &self.get(market, &url, LIST_STATUSES)?)
    }
}

/// Whether a row of `market`'s list is open for trading.
fn is_trading(market: Market, row: &Value) -> bool {
    let is = |key: &str, value: &str| row.get(key).and_then(Value::as_str) == Some(value);
    match market {
        Market::Spot => is("status", "online"),
        Market::Perpetual => is("symbolType", "perpetual") && is("symbolStatus", "normal"),
    }
}

/// Whether `base` is a Reality stock token (`rNKE`, a lower-case `r` before the ticker). Their
/// spot markets answer only some candle lengths and cut days, weeks and months at 16:00 UTC, so
/// they cannot be charted like the rest and are not offered.
fn is_reality_token(base: &str) -> bool {
    base.strip_prefix('r')
        .is_some_and(|ticker| ticker.starts_with(|c: char| c.is_ascii_uppercase()))
}

/// A market whose id the app reads back as the pair Bitget lists: unchanged, and quoted in what
/// Bitget says it is quoted in (`USDTUSD` would read as USD/TUSD).
fn is_nameable(id: &str, quote: &str) -> bool {
    let instrument = InstrumentId::new(DataSource::Bitget, id);
    instrument.canonical_symbol() == id
        && DataSource::Bitget
            .quote_asset(id)
            .is_some_and(|read| read.eq_ignore_ascii_case(quote))
}

/// The trading markets of `market`'s list.
fn parse_pairs(market: Market, body: &str) -> Result<Vec<Pair>, ProviderError> {
    Ok(data_of(market, body)?
        .as_array()
        .ok_or_else(|| ProviderError::malformed(listing(market), "expected a market list"))?
        .iter()
        .filter(|row| is_trading(market, row))
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            let id = join_market(field("symbol")?, market);
            let (base, quote) = (field("baseCoin")?, field("quoteCoin")?);
            if is_reality_token(base) || !is_nameable(&id, quote) {
                return None;
            }
            Some(Pair {
                base: base.to_uppercase(),
                quote: quote.to_uppercase(),
                id,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    #[test]
    fn the_spot_list_keeps_the_markets_that_trade_and_can_be_charted_and_named() {
        let body = r#"{"code":"00000","data":[
            {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"online"},
            {"symbol":"RNKEUSDT","baseCoin":"rNKE","quoteCoin":"USDT","status":"online"},
            {"symbol":"RENDERUSDT","baseCoin":"RENDER","quoteCoin":"USDT","status":"online"},
            {"symbol":"OLDUSDT","baseCoin":"OLD","quoteCoin":"USDT","status":"halt"},
            {"symbol":"USDTUSD","baseCoin":"USDT","quoteCoin":"USD","status":"online"},
            {"symbol":"USDTVND","baseCoin":"USDT","quoteCoin":"VND","status":"online"}
        ]}"#;
        let pairs = parse_pairs(Market::Spot, body).expect("pairs");
        let ids: Vec<&str> = pairs.iter().map(|pair| pair.id.as_str()).collect();
        assert_eq!(ids, ["BTCUSDT", "RENDERUSDT"]);
    }

    #[test]
    fn a_search_answers_both_markets_and_the_perpetual_carries_its_suffix() {
        let rig = Rig::new();
        rig.http.on(
            "/spot/public/symbols",
            r#"{"code":"00000","data":[{"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"online"}]}"#,
        );
        rig.http.on(
            "/mix/market/contracts?productType=USDT-FUTURES",
            r#"{"code":"00000","data":[
                {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","symbolType":"perpetual","symbolStatus":"normal"},
                {"symbol":"BTCDOWNUSDT","baseCoin":"BTCDOWN","quoteCoin":"USDT","symbolType":"perpetual","symbolStatus":"off"}
            ]}"#,
        );
        let found = Bitget::new(&rig.context())
            .search_tickers("btc")
            .expect("hits");
        let symbols: Vec<&str> = found.hits.iter().map(|hit| hit.symbol.as_str()).collect();
        assert_eq!(symbols, ["BTCUSDT", "BTCUSDT.P"]);
        assert!(
            found
                .hits
                .iter()
                .all(|hit| hit.source == DataSource::Bitget)
        );
    }
}
