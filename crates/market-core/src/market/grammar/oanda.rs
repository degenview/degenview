//! Oanda writes `BASE_QUOTE` (`EUR_USD`, `XAU_USD`) in capitals. Its ids are filed upper-case.

use super::SymbolGrammar;

pub struct Grammar;

/// What Oanda prices instruments in.
const CURRENCIES: [&str; 21] = [
    "AUD", "CAD", "CHF", "CNH", "CZK", "DKK", "EUR", "GBP", "HKD", "HUF", "JPY", "MXN", "NOK",
    "NZD", "PLN", "SEK", "SGD", "THB", "TRY", "USD", "ZAR",
];

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.to_uppercase()
    }

    /// Every Oanda instrument is priced in a currency, written last: `XAUUSD`, `SPX500USD`.
    fn joined_pair(&self, ticker: &str) -> Option<String> {
        let upper = ticker.to_ascii_uppercase();
        if !upper.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        let (base, quote) = upper.split_at_checked(upper.len().checked_sub(3)?)?;
        (!base.is_empty() && CURRENCIES.contains(&quote)).then(|| format!("{base}_{quote}"))
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let upper = symbol.to_uppercase();
        let (base, quote) = upper.split_once('_')?;
        (!base.is_empty() && !quote.is_empty() && !quote.contains(['-', '/', ' ', '_']))
            .then(|| quote.to_owned())
    }
}
