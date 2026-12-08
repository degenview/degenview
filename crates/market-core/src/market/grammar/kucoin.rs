//! KuCoin writes `BASE-QUOTE`; a bare asset is quoted in USDT.

use super::{SymbolGrammar, dashed, split_at_known_quote};

/// What KuCoin's spot pairs are priced in (checked against its listing on 2026-12-08), longest
/// first. A ticker written without the dash, as TradingView writes it (`XRPKCS`), is split here.
const QUOTES: [&str; 10] = [
    "USDT", "USDC", "USD1", "USDG", "DOGE", "BTC", "ETH", "KCS", "EUR", "TRX",
];

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        dashed::id(symbol, "USDT")
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        dashed::quote_asset(symbol)
    }

    /// A pair priced in something KuCoin does not trade is still read, so that it can be looked
    /// for on another exchange.
    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        QUOTES
            .iter()
            .find_map(|quote| {
                let base = symbol.strip_suffix(quote)?;
                (!base.is_empty()).then_some((base, *quote))
            })
            .or_else(|| split_at_known_quote(symbol))
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}-{quote}"))
    }
}
