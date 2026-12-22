//! Twelve Data writes a currency pair, a metal, an energy or a coin as `BASE/QUOTE` (`EUR/USD`,
//! `XAU/USD`, `WTI/USD`, `BTC/USD`) and a share or fund as its ticker (`AAPL`, `BRK.B`). Only
//! listings on US exchanges are served: its other exchanges need a plan this app does not read
//! the hours of, so a ticker is always a US one.
//!
//! The one id answers what kind of market it is ([`class`]), as biquote's does, since the source
//! lists currencies, coins and shares alike. A coin and a currency are told apart by what the pair
//! is made of: two currencies, or a metal or an energy against a currency, is forex, anything else
//! a coin. Four codes are both (`MNT`, `RON`, `SCR` and `STN` are currencies and coins): such a
//! pair is the currencies', the one Twelve Data lists first.

use super::SymbolGrammar;

pub struct Grammar;

/// The currencies Twelve Data lists pairs of (its `/forex_pairs`, read 2026-12-22).
const CURRENCIES: [&str; 152] = [
    "AED", "AFN", "ALL", "AMD", "AOA", "ARS", "AUD", "AWG", "AZN", "BAM", "BBD", "BDT", "BGN",
    "BHD", "BIF", "BMD", "BND", "BOB", "BRL", "BSD", "BTN", "BWP", "BYN", "BZD", "CAD", "CDF",
    "CHF", "CLP", "CNH", "CNY", "COP", "CRC", "CUP", "CVE", "CZK", "DJF", "DKK", "DOP", "DZD",
    "EGP", "ETB", "EUR", "FJD", "FKP", "GBP", "GEL", "GHS", "GIP", "GMD", "GNF", "GTQ", "GYD",
    "HKD", "HNL", "HTG", "HUF", "IDR", "ILS", "INR", "IQD", "IRR", "ISK", "JMD", "JOD", "JPY",
    "KES", "KGS", "KHR", "KMF", "KRW", "KWD", "KYD", "KZT", "LAK", "LBP", "LKR", "LRD", "LSL",
    "LYD", "MAD", "MDL", "MGA", "MKD", "MMK", "MNT", "MOP", "MRU", "MUR", "MVR", "MWK", "MXN",
    "MYR", "MZN", "NAD", "NGN", "NIO", "NOK", "NPR", "NZD", "OMR", "PAB", "PEN", "PGK", "PHP",
    "PKR", "PLN", "PYG", "QAR", "RON", "RSD", "RUB", "RWF", "SAR", "SBD", "SCR", "SDG", "SEK",
    "SGD", "SHP", "SLE", "SOS", "SRD", "STN", "SVC", "SYP", "SZL", "THB", "TJS", "TMT", "TND",
    "TOP", "TRY", "TTD", "TWD", "TZS", "UAH", "UGX", "USD", "UYU", "UZS", "VES", "VND", "VUV",
    "WST", "XAF", "XCD", "XDR", "XOF", "XPF", "YER", "ZAR", "ZMW",
];

/// The metals and energies its `/commodities` quotes against a currency (`XAU/USD`, `WTI/USD`):
/// gold, silver (also by the gram and by the ounce), palladium and platinum, WTI and Brent crude.
const COMMODITIES: [&str; 8] = ["XAU", "GAU", "XAG", "XAGG", "XPD", "XPT", "WTI", "XBR"];

/// The commodity futures it lists under a bare code, which no share has: copper.
const FUTURES: [&str; 1] = ["HG1"];

/// What kind of market an id names: a currency pair, a metal, an oil and copper are forex (they shut
/// at the weekend), a coin is crypto (around the clock) and the rest are shares and funds.
pub use super::biquote::Class;

/// The kind of market the id `symbol` names.
pub fn class(symbol: &str) -> Class {
    let id = symbol.to_uppercase();
    if FUTURES.contains(&id.as_str()) {
        return Class::Forex;
    }
    match pair(&id) {
        Some((base, quote)) if is_money(base) && CURRENCIES.contains(&quote) => Class::Forex,
        Some(_) => Class::Crypto,
        None => Class::Stock,
    }
}

fn is_money(code: &str) -> bool {
    CURRENCIES.contains(&code) || COMMODITIES.contains(&code)
}

/// The base and quote of a pair id, `None` for a share's or a future's.
fn pair(id: &str) -> Option<(&str, &str)> {
    let (base, quote) = id.split_once('/')?;
    (!base.is_empty() && !quote.is_empty() && !quote.contains('/')).then_some((base, quote))
}

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.trim().to_uppercase()
    }

    fn display(&self, symbol: &str) -> String {
        self.id(symbol)
    }

    fn base_asset(&self, symbol: &str) -> String {
        let id = self.id(symbol);
        pair(&id).map_or_else(|| id.clone(), |(base, _)| base.to_owned())
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        pair(&self.id(symbol)).map(|(_, quote)| quote.to_owned())
    }

    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        let quote = CURRENCIES
            .iter()
            .copied()
            .chain(["USDT"])
            .filter(|known| symbol.len() >= known.len() + 2 && symbol.ends_with(*known))
            .max_by_key(|known| known.len())?;
        Some((symbol.get(..symbol.len() - quote.len())?, quote))
    }

    fn joined_pair(&self, ticker: &str) -> Option<String> {
        let upper = ticker.to_uppercase();
        let (base, quote) = self.split_pair(&upper)?;
        let id = format!("{base}/{quote}");
        (class(&id) != Class::Stock && is_money(base)).then_some(id)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}/{quote}").to_uppercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_market_is_what_its_id_is_made_of() {
        for (id, expected) in [
            ("EUR/USD", Class::Forex),
            ("USD/JPY", Class::Forex),
            ("XAU/USD", Class::Forex),
            ("WTI/USD", Class::Forex),
            ("XAGg/USD", Class::Forex),
            ("HG1", Class::Forex),
            ("BTC/USD", Class::Crypto),
            ("ETH/BTC", Class::Crypto),
            ("1000SATS/USD", Class::Crypto),
            ("AAPL", Class::Stock),
            ("BRK.B", Class::Stock),
        ] {
            assert_eq!(class(id), expected, "{id}");
        }
        // A code that is a currency and a coin is the currency's pair.
        assert_eq!(class("MNT/USD"), Class::Forex);
    }

    #[test]
    fn an_id_is_filed_in_capitals() {
        let grammar = Grammar;
        assert_eq!(grammar.id(" aapl "), "AAPL");
        assert_eq!(grammar.id("eur/usd"), "EUR/USD");
        assert_eq!(grammar.display("brk.b"), "BRK.B");
    }

    #[test]
    fn the_parts_of_a_market_are_read_from_its_id() {
        let grammar = Grammar;
        assert_eq!(grammar.base_asset("eur/usd"), "EUR");
        assert_eq!(grammar.quote_asset("eur/usd").as_deref(), Some("USD"));
        assert_eq!(grammar.base_asset("BTC/USDT"), "BTC");
        assert_eq!(grammar.base_asset("AAPL"), "AAPL");
        assert_eq!(grammar.quote_asset("AAPL"), None);
        assert_eq!(
            grammar.pair_symbol("btc", "usd").as_deref(),
            Some("BTC/USD")
        );
    }

    #[test]
    fn a_pair_written_as_tradingview_joins_it_is_read_apart() {
        let grammar = Grammar;
        assert_eq!(grammar.joined_pair("EURUSD").as_deref(), Some("EUR/USD"));
        assert_eq!(grammar.joined_pair("xauusd").as_deref(), Some("XAU/USD"));
        // A coin is not a currency: only the money's pairs are written apart without a hint.
        assert_eq!(grammar.joined_pair("AAPL"), None);
    }
}
