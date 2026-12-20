//! A formula market is named by its formula, filed in its canonical spelling
//! ([`crate::market::formula`]) and shown without the venues.

use super::SymbolGrammar;
use crate::DataSource;
use crate::market::formula;

pub struct Grammar;

/// The venue of the US exchanges' prefixes in text that reaches a grammar, which cannot know who
/// serves the user's stocks. What the app builds names its provider already.
const US_STOCKS: DataSource = DataSource::Yahoo;

impl SymbolGrammar for Grammar {
    /// Text that is no formula is kept as it is: it names no market, and its venue says so.
    fn id(&self, symbol: &str) -> String {
        formula::parse(symbol, US_STOCKS)
            .map_or_else(|_| symbol.to_owned(), |formula| formula.canonical())
    }

    /// Its legs may be told apart by case.
    fn folds_case(&self) -> bool {
        false
    }

    fn display(&self, symbol: &str) -> String {
        formula::parse(symbol, US_STOCKS)
            .map_or_else(|_| symbol.to_owned(), |formula| formula.title())
    }

    /// The whole formula: it trades no one asset.
    fn base_asset(&self, symbol: &str) -> String {
        self.display(symbol)
    }

    /// No formula is a pair, whatever its text ends in.
    fn split_pair<'a>(&self, _symbol: &'a str) -> Option<(&'a str, &'static str)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::{DataSource, InstrumentId};

    #[test]
    fn a_formula_is_filed_and_read_back_in_one_spelling() {
        let typed = InstrumentId::new(DataSource::Formula, "(btcusdt / ethusdt)-total2");
        let key = "FORMULA:BINANCE:BTCUSDT/BINANCE:ETHUSDT-CRYPTOCAP:TOTAL2";
        assert_eq!(typed.key(), key);
        assert_eq!(InstrumentId::rekey(key), Some(key.to_owned()));
        assert_eq!(
            DataSource::Formula.display_symbol(&typed.symbol),
            "BTCUSDT/ETHUSDT-TOTAL2"
        );
        assert_eq!(DataSource::Formula.quote_asset(&typed.symbol), None);
        let json = serde_json::to_string(&typed).unwrap();
        assert_eq!(serde_json::from_str::<InstrumentId>(&json).unwrap(), typed);
    }
}
