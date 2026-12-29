//! BingX's lists of trading markets, one per market kind, and the search over them.

use super::wire::{data_of, id_of, listing};
use super::{BASE_URL, BingX};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, SymbolSearch, TraditionalListings};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::market::traditional::TraditionalAsset;
use degenview_market_core::{DataSource, InstrumentId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

impl SymbolSearch for BingX {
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
    /// Set for a perpetual of a stock, fund, commodity, currency or index, not of a coin.
    #[serde(default)]
    traditional: Option<TraditionalAsset>,
    /// The smallest step its price moves in, as written.
    #[serde(default)]
    tick: Option<String>,
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::BingX;

    fn id(&self) -> &str {
        &self.id
    }

    fn price_step(&self) -> Option<&str> {
        self.tick.as_deref()
    }

    fn sides(&self) -> Option<(&str, &str)> {
        Some((&self.base, &self.quote))
    }
}

impl BingX {
    /// Each list comes whole in one answer.
    fn download_pairs(&self, market: Market) -> Result<Vec<Pair>, ProviderError> {
        let path = match market {
            Market::Spot => "spot/v1/common/symbols",
            Market::Perpetual => "swap/v2/quote/contracts",
        };
        let body = self.get(market, &format!("{BASE_URL}/{path}"))?;
        parse_pairs(market, &body)
    }
}

impl TraditionalListings for BingX {
    fn traditional_listings(&self) -> Result<HashMap<String, TraditionalAsset>, ProviderError> {
        let pairs = self
            .catalog(Market::Perpetual)
            .get(|| self.download_pairs(Market::Perpetual))?;
        Ok(pairs
            .iter()
            .filter_map(|pair| Some((pair.id.clone(), pair.traditional.clone()?)))
            .collect())
    }

    fn traditional_listing(&self, symbol: &str) -> Result<Option<TraditionalAsset>, ProviderError> {
        if split_market(symbol).1 != Market::Perpetual {
            return Ok(None);
        }
        let pairs = self.catalog(Market::Perpetual).get_listing(
            |listed| listed.id == symbol,
            || self.download_pairs(Market::Perpetual),
        )?;
        Ok(pairs
            .iter()
            .find(|listed| listed.id == symbol)
            .and_then(|listed| listed.traditional.clone()))
    }
}

/// The perpetuals BingX lists of what is no coin carry the kind of it in a prefix: `NCSK` a share
/// (`NCSKTSLA2USD`), `NCFX` a currency pair, `NCCO` a commodity and `NCSI` an index. Of a share
/// the rest is its US ticker, followed by `2USD` (or, on a few, `USDT`); the others have none.
const SHARE_PREFIX: &str = "NCSK";
const TRADITIONAL_PREFIXES: [&str; 3] = ["NCFX", "NCCO", "NCSI"];

/// What the real-world asset `base` is, if it is one.
fn traditional_asset(base: &str) -> Option<TraditionalAsset> {
    if let Some(rest) = base.strip_prefix(SHARE_PREFIX) {
        let ticker = ["2USD", "USDT", "USD"]
            .iter()
            .find_map(|suffix| rest.strip_suffix(suffix))
            .unwrap_or(rest);
        return Some(TraditionalAsset {
            us_ticker: (!ticker.is_empty()).then(|| ticker.to_owned()),
            name: None,
        });
    }
    TRADITIONAL_PREFIXES
        .iter()
        .any(|prefix| base.starts_with(prefix))
        .then(TraditionalAsset::default)
}

/// Whether a row of `market`'s list is open for trading: `status` 1 (0 is offline, 5 and 10 are
/// not yet or no longer trading, 25 suspended).
fn is_trading(row: &Value) -> bool {
    row.get("status").and_then(Value::as_i64) == Some(1)
}

/// Whether `part` of a market's name is one the app can write: letters and digits. BingX lists
/// retired tokens as `PUMP_OLD` and others with a `$`, which no other source could name.
fn is_plain(part: &str) -> bool {
    !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric())
}

/// A market whose id the app reads back as the pair BingX lists: unchanged, and quoted in what
/// BingX says it is quoted in (a base that ends like a quote would read as another pair).
fn is_nameable(id: &str, quote: &str) -> bool {
    let instrument = InstrumentId::new(DataSource::BingX, id);
    instrument.canonical_symbol() == id
        && DataSource::BingX
            .quote_asset(id)
            .is_some_and(|read| read.eq_ignore_ascii_case(quote))
}

/// The trading markets of `market`'s list: spot's are under `data.symbols`, the perpetuals' in
/// `data`.
fn parse_pairs(market: Market, body: &str) -> Result<Vec<Pair>, ProviderError> {
    let data = data_of(market, body)?;
    let rows = match market {
        Market::Spot => data.get("symbols"),
        Market::Perpetual => Some(&data),
    }
    .and_then(Value::as_array)
    .ok_or_else(|| ProviderError::malformed(listing(market), "expected a market list"))?;
    Ok(rows
        .iter()
        .filter(|row| is_trading(row))
        .filter_map(|row| {
            let (base, quote) = row.get("symbol")?.as_str()?.split_once('-')?;
            if !is_plain(base) || !is_plain(quote) {
                return None;
            }
            let id = id_of(&format!("{base}-{quote}"), market);
            if !is_nameable(&id, quote) {
                return None;
            }
            let base = base.to_uppercase();
            Some(Pair {
                traditional: (market == Market::Perpetual)
                    .then(|| traditional_asset(&base))
                    .flatten(),
                base,
                quote: quote.to_uppercase(),
                id,
                tick: match market {
                    Market::Spot => search::step_field(row, "tickSize"),
                    Market::Perpetual => search::step_of_places(row, "pricePrecision"),
                },
            })
        })
        .collect())
}

impl PriceSteps for BingX {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        let market = split_market(symbol).1;
        search::price_step(self.catalog(market), symbol, || self.download_pairs(market))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    #[test]
    fn the_spot_list_keeps_the_markets_that_trade_and_can_be_named() {
        let body = r#"{"code":0,"msg":"","data":{"symbols":[
            {"symbol":"BTC-USDT","status":1},
            {"symbol":"ETH-BTC","status":1},
            {"symbol":"OLD-USDT","status":0},
            {"symbol":"PUMP_OLD-USDT","status":1},
            {"symbol":"$RIF-USDT","status":1},
            {"symbol":"L3-L3","status":1},
            {"symbol":"HALT-USDT","status":25}
        ]}}"#;
        let pairs = parse_pairs(Market::Spot, body).expect("pairs");
        let ids: Vec<&str> = pairs.iter().map(|pair| pair.id.as_str()).collect();
        assert_eq!(ids, ["BTCUSDT", "ETHBTC"]);
        assert!(pairs.iter().all(|pair| pair.traditional.is_none()));
    }

    #[test]
    fn a_search_answers_both_markets_and_the_perpetual_carries_its_suffix() {
        let rig = Rig::new();
        rig.http.on(
            "/spot/v1/common/symbols",
            r#"{"code":0,"data":{"symbols":[{"symbol":"BTC-USDT","status":1}]}}"#,
        );
        rig.http.on(
            "/swap/v2/quote/contracts",
            r#"{"code":0,"data":[
                {"symbol":"BTC-USDT","asset":"BTC","currency":"USDT","status":1},
                {"symbol":"BTC-USDC","asset":"BTC","currency":"USDC","status":1},
                {"symbol":"BTCDOWN-USDT","asset":"BTCDOWN","currency":"USDT","status":25}
            ]}"#,
        );
        let found = BingX::new(&rig.context())
            .search_tickers("btc")
            .expect("hits");
        let mut symbols: Vec<&str> = found.hits.iter().map(|hit| hit.symbol.as_str()).collect();
        symbols.sort_unstable();
        assert_eq!(symbols, ["BTCUSDC.P", "BTCUSDT", "BTCUSDT.P"]);
        assert!(found.hits.iter().all(|hit| hit.source == DataSource::BingX));
    }

    #[test]
    fn a_perpetual_that_is_no_coins_is_told_from_one_that_is() {
        let rig = Rig::new();
        let row = |symbol: &str| format!(r#"{{"symbol":"{symbol}","status":1}}"#);
        let rows = [
            "NCSKTSLA2USD-USDT",
            "NCSKTMFUSDT-USDT",
            "NCFXEUR2USD-USDT",
            "NCCOGOLD2USD-USDT",
            "NCSINASDAQ1002USD-USDT",
            "PAXG-USDT",
            "BTC-USDT",
        ]
        .map(row)
        .join(",");
        rig.http.on(
            "/swap/v2/quote/contracts",
            &format!(r#"{{"code":0,"data":[{rows}]}}"#),
        );
        let venue = BingX::new(&rig.context());
        let ticker = |symbol| {
            let listing = venue.traditional_listing(symbol).expect("listing");
            listing.map(|asset| asset.us_ticker)
        };
        assert_eq!(ticker("NCSKTSLA2USDUSDT.P"), Some(Some("TSLA".to_owned())));
        assert_eq!(ticker("NCSKTMFUSDTUSDT.P"), Some(Some("TMF".to_owned())));
        assert_eq!(ticker("NCFXEUR2USDUSDT.P"), Some(None));
        assert_eq!(ticker("NCCOGOLD2USDUSDT.P"), Some(None));
        assert_eq!(ticker("NCSINASDAQ1002USDUSDT.P"), Some(None));
        assert_eq!(ticker("PAXGUSDT.P"), None);
        assert_eq!(ticker("BTCUSDT.P"), None);
        assert_eq!(venue.traditional_listing("NCSKTSLA2USDUSDT"), Ok(None));
    }
}
