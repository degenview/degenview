//! Tonghuashun names an A-share or index as a full thscode with an exchange suffix:
//! `600519.SH`, `000001.SZ`, `399001.SZ`. The suffix is part of the id and must not be guessed:
//! it comes from `/api/meta/tickers/search`. Only the part before the dot is the exchange-free
//! ticker.
//!
//! The venue lists both shares and indices under one id, so [`class`] guesses the kind from the
//! code segment: the Shenzhen index segment (`399…`) is an index, everything else a share. This
//! is a heuristic; the authoritative asset type comes from the search endpoint and is kept by the
//! venue's catalog.

use super::SymbolGrammar;
pub use super::biquote::Class;

/// The kind of market the id `symbol` names.
pub fn class(symbol: &str) -> Class {
    let id = symbol.trim();
    // Strip the exchange suffix (`.SH`, `.SZ`, `.BJ`, `.SHF`, …) to read the code segment.
    let code = id.split('.').next().unwrap_or(id);
    // Shenzhen index codes live in the `399…` segment. Everything else is treated as a share;
    // the search endpoint's `asset_type` is authoritative and kept by the catalog.
    if code.starts_with("399") {
        return Class::Index;
    }
    // Futures carry an exchange suffix (`.SHF`, `.DCE`, `.CZCE`, `.CFFEX`, `.INE`).
    if id
        .split('.')
        .nth(1)
        .is_some_and(|suffix| matches!(suffix, "SHF" | "DCE" | "CZCE" | "CFFEX" | "INE"))
    {
        return Class::Future;
    }
    // Funds: ETFs (`50…`, `51…`, `52…`, `53…`) and LOFs (`15…`, `16…`), six digits.
    if (code.starts_with('5') || code.starts_with("15") || code.starts_with("16"))
        && code.len() == 6
    {
        return Class::Fund;
    }
    Class::Stock
}

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.trim().to_uppercase()
    }

    fn display(&self, symbol: &str) -> String {
        self.id(symbol)
    }

    fn base_asset(&self, symbol: &str) -> String {
        self.id(symbol)
            .split('.')
            .next()
            .unwrap_or(symbol)
            .to_owned()
    }

    fn quote_asset(&self, _symbol: &str) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shenzhen_index_is_an_index() {
        assert_eq!(class("399001.SZ"), Class::Index);
        assert_eq!(class("399006.SZ"), Class::Index);
    }

    #[test]
    fn a_share_is_a_stock() {
        assert_eq!(class("600519.SH"), Class::Stock);
        assert_eq!(class("000001.SZ"), Class::Stock);
        assert_eq!(class("000300.SH"), Class::Stock);
    }

    #[test]
    fn an_index_is_an_index() {
        assert_eq!(class("399001.SZ"), Class::Index);
        assert_eq!(class("399006.SZ"), Class::Index);
    }

    #[test]
    fn a_future_is_a_future() {
        assert_eq!(class("CU2601.SHF"), Class::Future);
        assert_eq!(class("AU2412.INE"), Class::Future);
    }

    #[test]
    fn a_fund_is_a_fund() {
        assert_eq!(class("510300.SH"), Class::Fund);
        assert_eq!(class("150001.SZ"), Class::Fund);
        assert_eq!(class("510050.SH"), Class::Fund);
    }

    #[test]
    fn ids_are_folded_to_capitals() {
        let grammar = Grammar;
        assert_eq!(grammar.id(" 600519.sh "), "600519.SH");
    }

    #[test]
    fn the_ticker_is_the_part_before_the_exchange_suffix() {
        let grammar = Grammar;
        assert_eq!(grammar.base_asset("600519.SH"), "600519");
        assert_eq!(grammar.base_asset("399001.SZ"), "399001");
        assert_eq!(grammar.quote_asset("600519.SH"), None);
    }
}
