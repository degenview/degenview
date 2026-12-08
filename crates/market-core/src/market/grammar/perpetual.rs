//! Binance, Bybit and Bitget write base and quote together, `BTCUSDT`, and share one namespace
//! between their two markets: `BTCUSDT` is the spot pair and `BTCUSDT.P` the linear perpetual of it. The
//! suffix is read and written here and nowhere else. A bare asset is quoted in USDT.

use super::joined::{quoted_in_usdt, requoted_pair, split_binance_pair};
use super::{SymbolGrammar, head_of};
use crate::exchange::Market;

pub struct Grammar {
    /// Whether releases that quoted ids in USDT again saved keys of this venue. Only those keys
    /// are read back as the pair's: on a venue added since, a key that looks requoted is a
    /// market of its own (Bitget's `BGSOLUSDT` is BGSOL/USDT).
    pub(super) requoted: bool,
}

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        let upper = symbol.to_uppercase().replace(['/', '-'], "");
        let (pair, market) = split_market(&upper);
        join_market(&quoted_in_usdt(pair), market)
    }

    fn base_asset(&self, symbol: &str) -> String {
        let upper = symbol.to_uppercase();
        let head = split_market(head_of(&upper)).0;
        split_binance_pair(head)
            .map(|(base, _)| base)
            .unwrap_or(head)
            .to_owned()
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let upper = symbol.to_uppercase();
        split_binance_pair(split_market(&upper).0).map(|(_, quote)| quote.to_owned())
    }

    fn market(&self, id: &str) -> Market {
        split_market(id).1
    }

    fn short_name(&self, asset: &str, market: Market) -> String {
        join_market(asset, market)
    }

    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        split_binance_pair(split_market(symbol).0)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}{quote}"))
    }

    fn requoted_pair<'a>(&self, symbol: &'a str) -> Option<&'a str> {
        requoted_pair(symbol).filter(|_| self.requoted)
    }
}

const PERPETUAL_SUFFIX: &str = ".P";

/// The pair `symbol` names, as the venue's APIs spell it when `symbol` is an id, and which of
/// its two markets.
pub fn split_market(symbol: &str) -> (&str, Market) {
    let split = symbol.len().checked_sub(PERPETUAL_SUFFIX.len());
    match split.and_then(|at| symbol.split_at_checked(at)) {
        Some((pair, suffix)) if suffix.eq_ignore_ascii_case(PERPETUAL_SUFFIX) => {
            (pair, Market::Perpetual)
        }
        _ => (symbol, Market::Spot),
    }
}

/// The app's symbol for `pair` on `market`: the inverse of [`split_market`].
pub fn join_market(pair: &str, market: Market) -> String {
    match market {
        Market::Spot => pair.to_owned(),
        Market::Perpetual => format!("{pair}{PERPETUAL_SUFFIX}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_suffix_names_the_perpetual_and_round_trips() {
        for (symbol, pair, market) in [
            ("BTCUSDT", "BTCUSDT", Market::Spot),
            ("BTCUSDT.P", "BTCUSDT", Market::Perpetual),
            ("btc.p", "btc", Market::Perpetual),
            ("P", "P", Market::Spot),
            ("", "", Market::Spot),
            ("龙虾USDT.P", "龙虾USDT", Market::Perpetual),
            ("龙", "龙", Market::Spot),
        ] {
            assert_eq!(split_market(symbol), (pair, market), "{symbol}");
        }
        assert_eq!(join_market("BTCUSDT", Market::Perpetual), "BTCUSDT.P");
        assert_eq!(join_market("BTCUSDT", Market::Spot), "BTCUSDT");
    }

    #[test]
    fn split_pair_strips_suffix_before_splitting() {
        let grammar = Grammar { requoted: true };
        // Perpetuals with USDT quote
        assert_eq!(grammar.split_pair("BTCUSDT.P"), Some(("BTC", "USDT")));
        assert_eq!(grammar.split_pair("ETHUSDT.P"), Some(("ETH", "USDT")));
        assert_eq!(grammar.split_pair("ENAUSDT.P"), Some(("ENA", "USDT")));
        assert_eq!(grammar.split_pair("HYPEUSDT.P"), Some(("HYPE", "USDT")));
        assert_eq!(grammar.split_pair("LINKUSDT.P"), Some(("LINK", "USDT")));
        assert_eq!(grammar.split_pair("LTCUSDT.P"), Some(("LTC", "USDT")));
        assert_eq!(grammar.split_pair("NEARUSDT.P"), Some(("NEAR", "USDT")));
        assert_eq!(grammar.split_pair("XLMUSDT.P"), Some(("XLM", "USDT")));
        assert_eq!(grammar.split_pair("XRPUSDT.P"), Some(("XRP", "USDT")));
        // Perpetual with USD quote (TradingView format for Bybit)
        assert_eq!(grammar.split_pair("BTCUSD.P"), Some(("BTC", "USD")));
        // Short form (no quote in symbol) returns None
        assert_eq!(grammar.split_pair("BTC.P"), None);
        // Spot pairs still work
        assert_eq!(grammar.split_pair("BTCUSDT"), Some(("BTC", "USDT")));
        assert_eq!(grammar.split_pair("BTC/USDT"), Some(("BTC/", "USDT")));
    }
}
