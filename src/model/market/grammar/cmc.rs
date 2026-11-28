//! CoinMarketCap's symbols are the dashboard keys of its charts (`cmc.fear_and_greed_latest`),
//! named by their titles.

use super::SymbolGrammar;
use crate::model::market::cmc;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn display(&self, symbol: &str) -> String {
        cmc::title(symbol.trim()).to_owned()
    }
}
