//! Tiingo names a forex pair, a metal or an index in lower case with nothing between the parts and
//! the three-letter currency it is quoted in last: `eurusd`, `xauusd`, `us30usd`. Its ids are
//! filed that way and shown in capitals, as TradingView writes a pair (`EURUSD`); a pair typed as
//! `EUR/USD`, `EUR_USD` or `eur-usd` is the same market.

use super::SymbolGrammar;

pub struct Grammar;

/// The currencies Tiingo quotes its instruments in.
const QUOTES: [&str; 22] = [
    "USD", "EUR", "JPY", "GBP", "CHF", "CAD", "AUD", "NZD", "SEK", "NOK", "DKK", "PLN", "HUF",
    "CZK", "TRY", "ZAR", "MXN", "HKD", "SGD", "CNH", "CNY", "ILS",
];

impl Grammar {
    /// The instrument's base and its quote, when it ends in a currency Tiingo quotes in.
    fn parts(symbol: &str) -> Option<(String, &'static str)> {
        let id = symbol.to_uppercase();
        let base = id.get(..id.len().checked_sub(3)?)?;
        let quote = QUOTES.iter().find(|quote| id.ends_with(*quote))?;
        (!base.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
            .then(|| (base.to_owned(), *quote))
    }
}

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_lowercase()
    }

    fn display(&self, symbol: &str) -> String {
        self.id(symbol).to_uppercase()
    }

    fn base_asset(&self, symbol: &str) -> String {
        let id = self.id(symbol);
        Self::parts(&id).map_or_else(|| id.to_uppercase(), |(base, _)| base)
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        Self::parts(&self.id(symbol)).map(|(_, quote)| quote.to_owned())
    }

    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        let (_, quote) = Self::parts(symbol)?;
        Some((symbol.get(..symbol.len() - 3)?, quote))
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(self.id(&format!("{base}{quote}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_is_one_market_however_it_is_typed() {
        for typed in ["EURUSD", "eur/usd", "EUR_USD", " eur-usd"] {
            assert_eq!(Grammar.id(typed.trim()), "eurusd", "{typed}");
        }
        assert_eq!(Grammar.display("eurusd"), "EURUSD");
    }

    #[test]
    fn the_quote_is_the_currency_at_the_end() {
        assert_eq!(Grammar.base_asset("gbpjpy"), "GBP");
        assert_eq!(Grammar.quote_asset("gbpjpy").as_deref(), Some("JPY"));
        assert_eq!(Grammar.base_asset("us500usd"), "US500");
        assert_eq!(Grammar.split_pair("EURNZD"), Some(("EUR", "NZD")));
        assert_eq!(Grammar.quote_asset("eur"), None);
        assert_eq!(Grammar.pair_symbol("XAU", "USD").as_deref(), Some("xauusd"));
    }
}
