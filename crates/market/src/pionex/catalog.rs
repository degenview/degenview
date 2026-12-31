//! Pionex's lists of trading markets, one per market kind, and the search over them.
//!
//! Its perpetuals of shares and commodities (`AAPLX_USDT_PERP`, `XAU_USDT_PERP`) are listed like
//! any coin's: nothing in the list says what they are, and an `X` at the end does not (`AVAX`,
//! `IMX`), so they are not told apart.

use super::wire::{id_of, listing, native, rows};
use super::{BASE_URL, Pionex};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::ports::http::Retry;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::{DataSource, InstrumentId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

impl SymbolSearch for Pionex {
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
    /// The smallest step its price moves in, as written.
    tick: Option<String>,
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::Pionex;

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

/// What Pionex calls a kind of market in its requests.
pub(super) fn kind(market: Market) -> &'static str {
    match market {
        Market::Spot => "SPOT",
        Market::Perpetual => "PERP",
    }
}

impl Pionex {
    /// The markets of a kind that have a price: those in its ticker list, described by its symbol
    /// list. Each comes whole in one answer. The symbol list alone does not say it (measured
    /// 2026-12-31): 49 of its spot markets marked `enable: false` were trading, `HYPE_USDT` among
    /// them, and 47 marked `true` had neither a price nor candles.
    fn download_pairs(&self, market: Market) -> Result<Vec<Pair>, ProviderError> {
        let url = format!("{BASE_URL}/common/symbols?type={}", kind(market));
        let symbols = rows(
            market,
            &self.get(market, &url, 5, Retry::Transient)?,
            "symbols",
        )?;
        let url = format!("{BASE_URL}/market/tickers?type={}", kind(market));
        let tickers = rows(
            market,
            &self.get(market, &url, 1, Retry::Transient)?,
            "tickers",
        )?;
        let priced: HashSet<&str> = tickers.iter().filter_map(name).collect();
        Ok(symbols
            .iter()
            .filter(|row| name(row).is_some_and(|name| priced.contains(name)))
            .filter_map(|row| pair(market, row))
            .collect())
    }
}

fn name(row: &Value) -> Option<&str> {
    row.get("symbol")?.as_str()
}

/// A row's market, if the app reads its id back as the pair Pionex lists. A coin-margined
/// perpetual quoted in a coin that is no quote elsewhere (`USDT_PEPE_PERP`) would read as an
/// asset of its own (`USDTPEPE`). Nor is one listed whose name the id does not lead back to.
fn pair(market: Market, row: &Value) -> Option<Pair> {
    let symbol = name(row)?;
    // The names in the symbol, not `baseCurrency`: that is an inner one (`ZEROG` for `0G`).
    let mut parts = symbol.split('_');
    let (base, quote) = (parts.next()?, parts.next()?);
    let id = id_of(symbol);
    let instrument = InstrumentId::new(DataSource::Pionex, &id);
    let reads_back = instrument.canonical_symbol() == id
        && instrument.listing() == listing(market)
        && DataSource::Pionex.quote_asset(&id).as_deref() == Some(quote)
        && native(&id).is_some_and(|(name, _)| name == symbol);
    reads_back.then(|| Pair {
        base: base.to_owned(),
        quote: quote.to_owned(),
        id,
        tick: search::step_of_places(row, "quotePrecision"),
    })
}

impl PriceSteps for Pionex {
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
    fn a_search_answers_the_trading_markets_of_both_lists() {
        let rig = Rig::new();
        rig.http.on(
            "/common/symbols?type=SPOT",
            r#"{"result":true,"data":{"symbols":[
                {"symbol":"BTC_USDT","enable":true,"quotePrecision":2},
                {"symbol":"mBTC_USDT","enable":false,"quotePrecision":2},
                {"symbol":"BTCOLD_USDT","enable":true,"quotePrecision":2},
                {"symbol":"xBTC_USDT","enable":true,"quotePrecision":2}
            ]}}"#,
        );
        rig.http.on(
            "/common/symbols?type=PERP",
            r#"{"result":true,"data":{"symbols":[
                {"symbol":"BTC_USDT_PERP","status":"TRADING","quotePrecision":1},
                {"symbol":"USDT_BTC_PERP","status":"TRADING","quotePrecision":8},
                {"symbol":"BTC_PEPE_PERP","status":"TRADING","quotePrecision":8},
                {"symbol":"BTCDOM_USDT_PERP","status":"HALT","quotePrecision":1}
            ]}}"#,
        );
        rig.http.on(
            "/market/tickers?type=SPOT",
            r#"{"result":true,"data":{"tickers":[
                {"symbol":"BTC_USDT"},{"symbol":"mBTC_USDT"},{"symbol":"xBTC_USDT"}
            ]}}"#,
        );
        rig.http.on(
            "/market/tickers?type=PERP",
            r#"{"result":true,"data":{"tickers":[
                {"symbol":"BTC_USDT_PERP"},{"symbol":"USDT_BTC_PERP"},{"symbol":"BTC_PEPE_PERP"}
            ]}}"#,
        );
        let venue = Pionex::new(&rig.context());
        let found = venue.search_tickers("btc").expect("hits");
        let mut symbols: Vec<&str> = found.hits.iter().map(|hit| hit.symbol.as_str()).collect();
        symbols.sort_unstable();
        assert_eq!(symbols, ["BTCUSDT", "BTCUSDT.P", "MBTCUSDT", "USDTBTC.P"]);
        assert_eq!(venue.price_step("BTCUSDT.P"), Ok(Some(0.1)));
    }
}
