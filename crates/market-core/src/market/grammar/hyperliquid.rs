//! Hyperliquid names its markets as it lists them, and case matters: `BTC`, `kPEPE`, a market of a
//! HIP-3 dex under that dex's prefix (`xyz:SP500`), a spot pair `PURR/USDC` or, for a pair it
//! numbers instead of naming, `@107`. Nothing is folded or completed, so a symbol is its own id.

use super::SymbolGrammar;
use crate::exchange::Market;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn folds_case(&self) -> bool {
        false
    }

    fn display(&self, symbol: &str) -> String {
        symbol.to_owned()
    }

    /// The traded asset without its dex or its quote. A numbered spot pair (`@107`) says nothing
    /// about its assets and is returned as it is.
    fn base_asset(&self, symbol: &str) -> String {
        let head = symbol.split_once('/').map_or(symbol, |(base, _)| base);
        head.split_once(':')
            .map_or(head, |(_, asset)| asset)
            .to_uppercase()
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let (base, quote) = symbol.split_once('/')?;
        (!base.is_empty() && !quote.is_empty()).then(|| quote.to_uppercase())
    }

    /// A spot pair is written `A/B` or `@n`; every other name is a perpetual's.
    fn is_opaque(&self, id: &str) -> bool {
        id.starts_with('@')
    }

    fn multiple_of(&self, id: &str) -> Option<String> {
        // A small `k` before capitals: thousands of a coin. Spot and builder names are not these.
        let coin = id.strip_prefix('k')?;
        (self.market(id) == Market::Perpetual
            && !coin.is_empty()
            && coin
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
        .then(|| coin.to_owned())
    }

    fn market(&self, id: &str) -> Market {
        if id.starts_with('@') || id.contains('/') {
            Market::Spot
        } else {
            Market::Perpetual
        }
    }

    fn short_name(&self, asset: &str, market: Market) -> String {
        match market {
            Market::Spot => asset.to_owned(),
            Market::Perpetual => format!("{asset}.P"),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::exchange::Market;
    use crate::{DataSource, InstrumentId};

    fn id(symbol: &str) -> InstrumentId {
        InstrumentId::new(DataSource::Hyperliquid, symbol)
    }

    #[test]
    fn a_name_is_kept_as_listed() {
        for name in ["BTC", "kPEPE", "xyz:SP500", "PURR/USDC", "@107"] {
            assert_eq!(id(name).canonical_symbol(), name);
            assert_eq!(id(name).key(), format!("HYPERLIQUID:{name}"));
            assert_eq!(DataSource::Hyperliquid.display_symbol(name), name);
        }
    }

    /// Hyperliquid refuses `btc`: a chart of it must not stand for one of `BTC`.
    #[test]
    fn names_that_differ_in_case_are_different_markets() {
        assert!(!id("btc").is_same_market(&id("BTC")));
        assert!(id("kPEPE").is_same_market(&id("kPEPE")));
        let source = DataSource::Hyperliquid;
        assert!(!source.same_id("kPEPE", "KPEPE"));
        assert_ne!(source.id_key("BTC"), source.id_key("btc"));
        assert!(DataSource::Binance.same_id("BTCUSDT", "btcusdt"));
        assert_eq!(DataSource::Binance.id_key("BTCUSDT"), "btcusdt");
    }

    #[test]
    fn spot_pairs_are_told_from_perpetuals_by_their_names() {
        for (name, market) in [
            ("BTC", Market::Perpetual),
            ("xyz:SP500", Market::Perpetual),
            ("PURR/USDC", Market::Spot),
            ("@107", Market::Spot),
        ] {
            assert_eq!(id(name).market(), market, "{name}");
        }
        assert_eq!(id("BTC").short_name("BTC"), "BTC.P");
        assert_eq!(id("@107").short_name("HYPE"), "HYPE");
    }

    #[test]
    fn the_asset_comes_without_dex_or_quote_and_prices_are_dollars() {
        let source = DataSource::Hyperliquid;
        for (name, base) in [
            ("BTC", "BTC"),
            ("kPEPE", "KPEPE"),
            ("xyz:SP500", "SP500"),
            ("PURR/USDC", "PURR"),
            ("@107", "@107"),
        ] {
            assert_eq!(source.base_asset(name), base, "{name}");
        }
        assert_eq!(source.quote_asset("PURR/USDC").as_deref(), Some("USDC"));
        assert_eq!(source.quote_asset("@107"), None);
        assert_eq!(source.price_currency("xyz:SP500"), "USD");
    }

    #[test]
    fn only_a_numbered_pair_says_nothing_and_only_a_builders_market_may_be_no_coin() {
        let source = DataSource::Hyperliquid;
        assert!(source.is_opaque("@107"));
        assert!(!source.is_opaque("PURR/USDC") && !source.is_opaque("xyz:SP500"));
        assert!(source.is_builder_market("xyz:SP500"));
        assert!(!source.is_builder_market("BTC"));
        assert!(!DataSource::Coinbase.is_builder_market("a:b"));
        assert_eq!(source.multiple_of("kPEPE").as_deref(), Some("PEPE"));
        for own in ["BTC", "KAS", "xyz:kPEPE", "@107", "k"] {
            assert_eq!(source.multiple_of(own), None, "{own}");
        }
        assert_eq!(source.base_asset("kPEPE"), "KPEPE");
        assert_eq!(DataSource::Binance.multiple_of("kPEPE"), None);
    }
}
