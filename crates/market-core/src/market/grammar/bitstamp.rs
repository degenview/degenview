//! Bitstamp writes base and quote together, `BTCUSD`, as its API does in lower case. A bare asset
//! is quoted in USD.

use super::joined::split_bitstamp_pair;
use super::{SymbolGrammar, head_of};

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        let upper = symbol.to_uppercase().replace(['/', '-', '_', ' '], "");
        if split_bitstamp_pair(&upper).is_some() {
            upper
        } else {
            format!("{upper}USD")
        }
    }

    fn base_asset(&self, symbol: &str) -> String {
        let upper = symbol.to_uppercase();
        let head = head_of(&upper);
        split_bitstamp_pair(head)
            .map(|(base, _)| base)
            .unwrap_or(head)
            .to_owned()
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        split_bitstamp_pair(&symbol.to_uppercase()).map(|(_, quote)| quote.to_owned())
    }

    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        split_bitstamp_pair(symbol)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}{quote}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_is_one_market_however_it_is_typed() {
        for typed in ["BTCUSD", "btc", "btc/usd", "BTC-USD", "btc_usd"] {
            assert_eq!(Grammar.id(typed), "BTCUSD", "{typed}");
        }
    }

    #[test]
    fn listed_ids_split_where_bitstamp_splits_them() {
        for (id, base, quote) in [
            ("XRPRLUSD", "XRP", "RLUSD"),
            ("BTCEURCV", "BTC", "EURCV"),
            ("ETHBTC", "ETH", "BTC"),
            ("SUSD", "S", "USD"),
            ("WEUR", "W", "EUR"),
            ("PYUSDUSD", "PYUSD", "USD"),
        ] {
            assert_eq!(Grammar.id(id), id);
            assert_eq!(Grammar.base_asset(id), base, "{id}");
            assert_eq!(Grammar.quote_asset(id).as_deref(), Some(quote), "{id}");
        }
    }

    #[test]
    fn an_asset_that_reads_like_a_pair_is_quoted_in_dollars() {
        for (asset, id) in [
            ("PYUSD", "PYUSDUSD"),
            ("RLUSD", "RLUSDUSD"),
            ("EURC", "EURCUSD"),
            ("USDC", "USDCUSD"),
            ("WBTC", "WBTCUSD"),
        ] {
            assert_eq!(Grammar.id(asset), id, "{asset}");
        }
    }
}
