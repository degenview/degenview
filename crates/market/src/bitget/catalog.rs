//! Bitget's lists of trading markets, one per market kind, and the search over them.

use super::wire::{LIST_STATUSES, data_of, endpoint, listing};
use super::{BASE_URL, Bitget};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, SymbolSearch, TraditionalListings};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::{join_market, split_market};
use degenview_market_core::market::traditional::TraditionalAsset;
use degenview_market_core::{DataSource, InstrumentId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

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
    /// Set for a perpetual of a stock, fund, commodity or currency, not of a coin.
    #[serde(default)]
    traditional: Option<TraditionalAsset>,
    /// The smallest step its price moves in, as written.
    #[serde(default)]
    tick: Option<String>,
}

/// Gold held as a token: flagged a real-world asset (`isRwa`) like a share, but a coin.
const GOLD_TOKENS: [&str; 2] = ["PAXG", "XAUT"];

/// The real-world assets whose base is no US share's ticker, though a US company may carry it:
/// commodities and currencies (`CL` is crude oil, not Colgate), and shares listed elsewhere. The
/// list itself does not tell them apart; an `HKD` suffix marks a Hong Kong quote.
const NOT_US_SHARES: [&str; 14] = [
    "BYD", "BZ", "CL", "COPPER", "EURUSD", "GBPUSD", "NATGAS", "TCS", "USDBRL", "USDJPY", "XAG",
    "XAU", "XPD", "XPT",
];

/// What the real-world asset `base` is. A share whose ticker a coin has is listed as `…STOCK`.
fn traditional_asset(base: &str) -> TraditionalAsset {
    let ticker = base.strip_suffix("STOCK").unwrap_or(base);
    let us_share = !NOT_US_SHARES.contains(&ticker) && !ticker.ends_with("HKD");
    TraditionalAsset {
        us_ticker: us_share.then(|| ticker.to_owned()),
        name: None,
    }
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::Bitget;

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

impl TraditionalListings for Bitget {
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

/// Spot counts a price in places; a perpetual also says how many of the last place a step is.
fn price_step_of(market: Market, row: &Value) -> Option<String> {
    match market {
        Market::Spot => search::step_of_places(row, "pricePrecision"),
        Market::Perpetual => {
            let places: u32 = search::step_field(row, "pricePlace")?.parse().ok()?;
            let end = search::step_field(row, "priceEndStep")?;
            Some(format!("{end}e-{places}"))
        }
    }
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
            let base = base.to_uppercase();
            let real_world = market == Market::Perpetual && field("isRwa") == Some("YES");
            Some(Pair {
                traditional: (real_world && !GOLD_TOKENS.contains(&base.as_str()))
                    .then(|| traditional_asset(&base)),
                base,
                quote: quote.to_uppercase(),
                id,
                tick: price_step_of(market, row),
            })
        })
        .collect())
}

impl PriceSteps for Bitget {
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

    #[test]
    fn a_real_world_perpetual_is_told_from_a_coins() {
        let rig = Rig::new();
        let row = |base: &str, rwa: &str| {
            format!(
                r#"{{"symbol":"{base}USDT","baseCoin":"{base}","quoteCoin":"USDT","symbolType":"perpetual","symbolStatus":"normal","isRwa":"{rwa}"}}"#
            )
        };
        let rows = [
            ("CSTOCK", "YES"),
            ("CL", "YES"),
            ("XIAOMIHKD", "YES"),
            ("PAXG", "YES"),
            ("BTC", "NO"),
        ]
        .map(|(base, rwa)| row(base, rwa))
        .join(",");
        rig.http.on(
            "/mix/market/contracts?productType=USDT-FUTURES",
            &format!(r#"{{"code":"00000","data":[{rows}]}}"#),
        );
        let venue = Bitget::new(&rig.context());
        let us_ticker = |symbol| {
            let listing = venue.traditional_listing(symbol).expect("listing");
            listing.map(|asset| asset.us_ticker)
        };
        assert_eq!(us_ticker("CSTOCKUSDT.P"), Some(Some("C".to_owned())));
        assert_eq!(us_ticker("CLUSDT.P"), Some(None));
        assert_eq!(us_ticker("XIAOMIHKDUSDT.P"), Some(None));
        assert_eq!(us_ticker("PAXGUSDT.P"), None);
        assert_eq!(us_ticker("BTCUSDT.P"), None);
    }
}
