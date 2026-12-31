//! MetaTrader 5's symbols are the broker's own (`EURUSD.r`, `#AAPL`, `Volatility 75 Index`), told
//! apart by case and kept as written. What one trades is what the terminal says
//! ([`crate::market::metatrader`]).

use super::SymbolGrammar;
use crate::market::metatrader;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn folds_case(&self) -> bool {
        false
    }

    fn display(&self, symbol: &str) -> String {
        symbol.to_owned()
    }

    /// A pair's base; a share's name without what a broker puts around it (`#AAPL`, `AAPL.NAS`);
    /// the name itself where the terminal is not known.
    fn base_asset(&self, symbol: &str) -> String {
        match metatrader::find(symbol) {
            Some(market) if !market.base.is_empty() => market.base.clone(),
            Some(_) => symbol
                .split(['.', '-', '_'])
                .map(|part| part.trim_matches(|c: char| !c.is_alphanumeric()))
                .find(|part| !part.is_empty())
                .unwrap_or(symbol)
                .to_uppercase(),
            None => symbol.to_owned(),
        }
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        metatrader::find(symbol)
            .filter(|market| !market.base.is_empty())
            .map(|market| market.currency.clone())
    }
}
