//! FOREX.com's markets have numbers at the API and names for people. The app files one by its name
//! ([`crate::market::forexcom::market_id`]): `EUR_USD`, `GERMANY_40`.

use super::SymbolGrammar;
use crate::market::forexcom::market_id;

pub struct Grammar;

/// The currencies FOREX.com prices pairs in.
const CURRENCIES: [&str; 21] = [
    "AUD", "CAD", "CHF", "CNH", "CZK", "DKK", "EUR", "GBP", "HKD", "HUF", "JPY", "MXN", "NOK",
    "NZD", "PLN", "SEK", "SGD", "THB", "TRY", "USD", "ZAR",
];

/// The two sides of a currency pair, and nothing else's: `GERMANY_40` is one market's name.
fn pair(id: &str) -> Option<(&str, &str)> {
    let (base, quote) = id.split_once('_')?;
    (base.len() == 3 && CURRENCIES.contains(&quote)).then_some((base, quote))
}

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        market_id(symbol)
    }

    fn display(&self, symbol: &str) -> String {
        market_id(symbol)
    }

    fn base_asset(&self, symbol: &str) -> String {
        let id = market_id(symbol);
        match pair(&id) {
            Some((base, _)) => base.to_owned(),
            None => id,
        }
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        pair(&market_id(symbol)).map(|(_, quote)| quote.to_owned())
    }

    /// TradingView writes `FOREXCOM:EURUSD`.
    fn joined_pair(&self, ticker: &str) -> Option<String> {
        let upper = ticker.to_ascii_uppercase();
        if upper.len() != 6 || !upper.chars().all(|c| c.is_ascii_alphabetic()) {
            return None;
        }
        let (base, quote) = upper.split_at(3);
        CURRENCIES
            .contains(&quote)
            .then(|| format!("{base}_{quote}"))
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{}_{}", base.to_uppercase(), quote.to_uppercase()))
    }
}
