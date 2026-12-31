//! Twelve Data's market lists and the search over them. It has a search of its own (`/symbol_search`,
//! a credit a keystroke, across every exchange in the world), which a plan of 8 credits a minute
//! cannot spend; the lists are asked for once a day instead, the US shares and funds,
//! the currency pairs, the metals and energies, the coins, and searched here.

use super::TwelveData;
use super::wire::{LIST_STATUSES, error_of};
use crate::catalog::search::WIDE_HITS;
use crate::error::ProviderError;
use crate::ports::http::Retry;
use crate::venue::search::{
    Found, NAME_SEPARATOR, NamedAssets, SearchResult, StockListing, SymbolSearch,
};
use crate::venue::ticker::json;
use degenview_market_core::DataSource;
use degenview_market_core::market::asset_name::company_name;
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// What a listed market is.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) enum Kind {
    Stock,
    Fund,
    Pair,
}

/// One market: all the search and a chart's header need of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Listed {
    /// How Twelve Data writes the market: `AAPL`, `EUR/USD`.
    id: String,
    kind: Kind,
    /// A share's or a fund's name; a pair's base.
    name: String,
    /// A pair's quote, as a name.
    #[serde(default)]
    quote_name: Option<String>,
    /// The exchange as TradingView names it (`NASDAQ`, `NYSE`, `AMEX`).
    #[serde(default)]
    exchange: Option<String>,
}

impl Listed {
    fn matches(&self, needle: &str, upper: &str) -> bool {
        normalize(&self.id).contains(needle) || self.name.to_uppercase().contains(upper)
    }

    fn hit(&self) -> SearchResult {
        match self.kind {
            Kind::Pair => {
                let (base, quote) = self.id.split_once('/').unwrap_or((&self.id, ""));
                SearchResult::new(DataSource::TwelveData, &self.id, &self.id)
                    .pair(base, quote)
                    .named(Some(&self.name), self.quote_name.as_deref())
            }
            Kind::Stock | Kind::Fund => SearchResult::new(
                DataSource::TwelveData,
                format!("{}{NAME_SEPARATOR}{}", self.id, company_name(&self.name)),
                &self.id,
            )
            .fund(self.kind == Kind::Fund),
        }
    }
}

impl SymbolSearch for TwelveData {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // The key first: with none saved, a cached list must not make search seem available.
        let key = self.key()?;
        let needle = normalize(query);
        if needle.is_empty() {
            return Ok(Found::none());
        }
        let upper = query.trim().to_uppercase();
        let markets = self.catalog.get(|| self.download(&key))?;
        let hits = markets
            .iter()
            .filter(|market| market.matches(&needle, &upper))
            .map(Listed::hit)
            .collect();
        Ok(Found::ranked(
            hits,
            needle,
            crate::venue::search::Cut::First(WIDE_HITS),
        ))
    }
}

impl NamedAssets for TwelveData {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        let Ok(key) = self.key() else {
            return Vec::new();
        };
        let Ok(markets) = self.catalog.get(|| self.download(&key)) else {
            return Vec::new();
        };
        markets
            .iter()
            .map(|market| match market.kind {
                Kind::Pair => (
                    market
                        .id
                        .split('/')
                        .next()
                        .unwrap_or_default()
                        .to_uppercase(),
                    market.name.clone(),
                ),
                Kind::Stock | Kind::Fund => (market.id.to_uppercase(), company_name(&market.name)),
            })
            .collect()
    }
}

impl TwelveData {
    /// What Twelve Data lists `ticker` as, from the list searches use: the company and the exchange
    /// it trades on. `None` for a market it does not list as a share or a fund.
    pub fn stock_listing(&self, ticker: &str) -> Result<Option<StockListing>, ProviderError> {
        let key = self.key()?;
        let markets = self.catalog.get(|| self.download(&key))?;
        Ok(markets
            .iter()
            .find(|market| {
                market.kind != Kind::Pair && market.id.eq_ignore_ascii_case(ticker.trim())
            })
            .map(|market| StockListing {
                company: company_name(&market.name),
                exchange: market.exchange.clone(),
            }))
    }

    /// Every list, as one: US shares, US funds, pairs, metals and energies, and coins: five
    /// requests, so that with the plan's own read the first search fits the minute's budget of
    /// the free plan (8 credits, three quarters kept). The two US lists also hold the over the
    /// counter and the Blue Ocean boards, which [`is_listed`] leaves out. One that cannot be had
    /// leaves the rest in place, unless it is the key that is refused.
    fn download(&self, key: &str) -> Result<Vec<Listed>, ProviderError> {
        let mut markets = Vec::new();
        let mut seen = HashSet::new();
        let mut failure = None;
        let mut add = |list: Result<Vec<Listed>, ProviderError>| match list {
            Ok(rows) => {
                for row in rows {
                    if seen.insert(row.id.clone()) {
                        markets.push(row);
                    }
                }
            }
            Err(error) => failure = failure.take().or(Some(error)),
        };
        add(self.list(key, "/stocks?country=United%20States", Kind::Stock));
        add(self.list(key, "/etfs?country=United%20States", Kind::Fund));
        add(self.list(key, "/forex_pairs", Kind::Pair));
        add(self.list(key, "/commodities", Kind::Pair));
        add(self.list(key, "/cryptocurrencies", Kind::Pair));
        match failure {
            Some(error)
                if markets.is_empty() || error.kind == crate::error::ErrorKind::Unauthorized =>
            {
                Err(error)
            }
            _ => Ok(markets),
        }
    }

    fn list(&self, key: &str, path: &str, kind: Kind) -> Result<Vec<Listed>, ProviderError> {
        let body = self.api.get(key, path, LIST_STATUSES, Retry::Transient)?;
        rows(&body, kind)
    }
}

fn text(row: &Value, field: &str) -> Option<String> {
    row.get(field)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Whether a US listing is on an exchange this app charts: Nasdaq, NYSE with its Arca and American
/// boards, and Cboe. Not the over the counter markets, nor Blue Ocean's night session, nor IEX.
fn is_listed(exchange: &str) -> bool {
    matches!(exchange, "NASDAQ" | "NYSE" | "CBOE")
}

/// How TradingView names the exchange behind Twelve Data's `mic_code`, which tells the boards of
/// NYSE apart (measured on its legend: NYSE Arca's funds read `AMEX`).
fn exchange_name(exchange: &str, mic: Option<&str>) -> String {
    match (exchange, mic) {
        ("NYSE", Some("ARCX" | "XASE")) => "AMEX".to_owned(),
        (other, _) => other.to_owned(),
    }
}

/// `{"data":[{…}],"status":"ok"}`, or `{"code":…,"status":"error"}`.
fn rows(body: &str, kind: Kind) -> Result<Vec<Listed>, ProviderError> {
    let value = json(DataSource::TwelveData, body)?;
    if value.get("status").and_then(Value::as_str) == Some("error") {
        return Err(error_of(&value));
    }
    let rows = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::TwelveData, "expected a list"))?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let id = text(row, "symbol")?;
            match kind {
                Kind::Pair => Some(Listed {
                    kind,
                    name: text(row, "currency_base").or_else(|| text(row, "name"))?,
                    quote_name: text(row, "currency_quote"),
                    exchange: None,
                    id,
                }),
                Kind::Stock | Kind::Fund => {
                    // Only what is traded in the United States, in dollars: the lists of the two
                    // exchanges hold the cross-listings of others too.
                    if row.get("country").and_then(Value::as_str) != Some("United States") {
                        return None;
                    }
                    let exchange = text(row, "exchange").filter(|exchange| is_listed(exchange))?;
                    let exchange = exchange_name(&exchange, text(row, "mic_code").as_deref());
                    Some(Listed {
                        kind,
                        name: text(row, "name")?,
                        quote_name: None,
                        exchange: Some(exchange),
                        id,
                    })
                }
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;

    fn answer(rig: &Rig, forex: &str) {
        rig.http
            .on("/stocks?country=United%20States", r#"{"data":[
                {"symbol":"AAPL","name":"Apple Inc.","exchange":"NASDAQ","mic_code":"XNGS","country":"United States"},
                {"symbol":"AAPL","name":"Apple Inc.","exchange":"NASDAQ","mic_code":"XNGS","country":"United States"},
                {"symbol":"AAPL","name":"Apple Inc.","exchange":"BLUE OCEAN","mic_code":"OCEA","country":"United States"},
                {"symbol":"APPL","name":"Apple Penny Stock","exchange":"OTC","mic_code":"PINX","country":"United States"},
                {"symbol":"APLE","name":"Apple Hospitality","exchange":"NASDAQ","country":"Germany"}],"status":"ok"}"#)
            .on("/etfs?country=United%20States", r#"{"data":[
                {"symbol":"SPY","name":"SPDR S&P 500 ETF Trust","exchange":"NYSE","mic_code":"ARCX","country":"United States"},
                {"symbol":"IVV","name":"iShares Core S&P 500 ETF","exchange":"CBOE","mic_code":"BATS","country":"United States"}],"status":"ok"}"#)
            .on("/forex_pairs", forex)
            .on("/commodities", r#"{"data":[
                {"symbol":"XAU/USD","name":"Gold Spot","category":"Precious Metal"}],"status":"ok"}"#)
            .on("/cryptocurrencies", r#"{"data":[
                {"symbol":"BTC/USD","available_exchanges":["Binance"],"currency_base":"Bitcoin","currency_quote":"US Dollar"}],"status":"ok"}"#);
    }

    #[test]
    fn shares_pairs_and_coins_are_found_by_ticker_name_or_pair() {
        let rig = Rig::new();
        answer(
            &rig,
            r#"{"data":[{"symbol":"EUR/USD","currency_group":"Major","currency_base":"Euro","currency_quote":"US Dollar"}],"status":"ok"}"#,
        );
        rig.credentials.save_twelvedata("k");
        let venue = TwelveData::new(&rig.context());
        let symbols = |query: &str| -> Vec<String> {
            venue
                .search_tickers(query)
                .expect("hits")
                .hits
                .into_iter()
                .map(|hit| hit.full_symbol)
                .collect()
        };
        assert_eq!(
            symbols("apple"),
            ["AAPL"],
            "listed once; abroad, over the counter and Blue Ocean left out"
        );
        assert_eq!(symbols("ivv"), ["IVV"], "Cboe's funds are listed");
        assert_eq!(symbols("eurusd"), ["EUR/USD"]);
        assert_eq!(symbols("btc/usd"), ["BTC/USD"]);
        assert_eq!(symbols("xau"), ["XAU/USD"]);
        assert_eq!(symbols("gold"), ["XAU/USD"], "a metal by its name");
        assert_eq!(symbols("bitcoin"), ["BTC/USD"], "a coin by its name");
        let fund = venue.search_tickers("spy").expect("hits").hits;
        assert!(fund[0].etf);
        let stock = venue.stock_listing("aapl").expect("list").expect("listed");
        assert_eq!(stock.company, "Apple Inc.");
        assert_eq!(stock.exchange.as_deref(), Some("NASDAQ"));
        let fund = venue.stock_listing("SPY").expect("list").expect("listed");
        assert_eq!(fund.exchange.as_deref(), Some("AMEX"));
        assert_eq!(
            rig.http.urls().len(),
            6,
            "the plan once, every list once a day"
        );
    }

    #[test]
    fn without_a_key_search_says_so_and_asks_nobody() {
        let rig = Rig::new();
        let venue = TwelveData::new(&rig.context());
        let error = venue.search_tickers("aapl").expect_err("no key");
        assert_eq!(error.kind, ErrorKind::MissingKey);
        assert!(venue.fetch_asset_names().is_empty());
        assert!(rig.http.urls().is_empty());
    }

    #[test]
    fn a_refused_key_is_the_answer_whatever_else_came() {
        let rig = Rig::new();
        answer(
            &rig,
            r#"{"code":401,"message":"apikey is incorrect","status":"error"}"#,
        );
        rig.credentials.save_twelvedata("k");
        let venue = TwelveData::new(&rig.context());
        let error = venue.search_tickers("apple").expect_err("refused");
        assert_eq!(error.kind, ErrorKind::Unauthorized);
    }
}
