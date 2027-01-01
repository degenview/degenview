//! biquote names a market in capitals with nothing between its parts: a pair (`EURUSD`,
//! `XAUUSD`, `BTCUSD`, `BTCUSDT`), a share (`AAPL`) or an index (`US500`). The Turkish bazaar
//! quotes of two dealers carry the dealer's suffix (`USDTRY_HKN`, `ATAESKI_HRM`) and are priced in
//! lira where the name says no other currency. A pair typed as `EUR/USD` or `eur-usd` is the same
//! market. The one id answers what kind of market it is ([`class`]), since the source lists
//! currencies, indices, shares and coins alike.

use super::SymbolGrammar;

pub struct Grammar;

/// The stock market indices biquote quotes, the scaled copies of two of them included.
const INDICES: [&str; 15] = [
    "AUS200",
    "DE30",
    "DXY",
    "FR40",
    "HK50",
    "JP225",
    "STOXX50",
    "UK100",
    "US30",
    "US30_X10",
    "US500",
    "US500_X100",
    "USTEC",
    "USTEC_X100",
    "USTEC_X10",
];

/// The currencies biquote quotes against each other (read from its list, 2026-12-05).
pub(crate) const CURRENCIES: [&str; 78] = [
    "AED", "AMD", "AOA", "ARS", "AUD", "AZN", "BDT", "BGN", "BHD", "BND", "BRL", "BWP", "CAD",
    "CHF", "CLP", "CNH", "CNY", "COP", "CZK", "DKK", "DZD", "EGP", "EUR", "GBP", "GEL", "GHS",
    "GTQ", "HKD", "HNL", "HRK", "HUF", "IDR", "ILS", "INR", "IQD", "ISK", "JOD", "JPY", "KES",
    "KGS", "KRW", "KWD", "KZT", "LBP", "LKR", "MAD", "MXN", "MYR", "NGN", "NOK", "NPR", "NZD",
    "OMR", "PHP", "PKR", "PLN", "QAR", "RON", "RUB", "RUR", "SAR", "SEK", "SGD", "SYP", "THB",
    "TJS", "TMT", "TND", "TRY", "TWD", "UAH", "UGX", "USD", "UZS", "VND", "VUV", "XOF", "ZAR",
];

/// Metals, written like currencies.
const METALS: [&str; 9] = [
    "XAG", "XAL", "XAU", "XCU", "XNI", "XPB", "XPD", "XPT", "XZN",
];

/// Energies quoted under names of their own.
const ENERGIES: [&str; 3] = ["UKOIL", "USOIL", "XNGUSD"];

/// The dealers of the bazaar quotes.
const DEALERS: [&str; 2] = ["_HKN", "_HRM"];

/// Whether `symbol` is a bazaar quote of a dealer, who trades on Saturdays too.
pub fn is_bazaar(symbol: &str) -> bool {
    let id = symbol.to_uppercase();
    DEALERS.iter().any(|dealer| id.ends_with(dealer))
}

/// What a biquote market is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Class {
    /// Currency pairs, metals, oil and gas, and the bazaar quotes.
    Forex,
    Index,
    /// Coins against a currency, and the USDT markets (coins, and tokens of shares and
    /// commodities).
    Crypto,
    /// Shares with a company behind them.
    Stock,
    /// Exchange-traded funds, listed open-ended funds and over-the-counter funds.
    Fund,
    /// Commodity and financial futures.
    Future,
    /// Equity and index options.
    Option,
}

/// The kind of market the id `symbol` names.
pub fn class(symbol: &str) -> Class {
    let id = symbol.to_uppercase();
    if INDICES.contains(&id.as_str()) {
        return Class::Index;
    }
    if ENERGIES.contains(&id.as_str()) || is_bazaar(&id) {
        return Class::Forex;
    }
    match parts(&id) {
        Some((base, quote)) if is_money(base) && is_money(quote) => Class::Forex,
        Some(_) => Class::Crypto,
        None => Class::Stock,
    }
}

fn is_money(code: &str) -> bool {
    CURRENCIES.contains(&code) || METALS.contains(&code)
}

/// The base and quote the id spells out. A bazaar quote that names no currency is in lira; a
/// share, an index or an oil names none.
fn parts(id: &str) -> Option<(&str, &str)> {
    if INDICES.contains(&id) {
        return None;
    }
    if let Some(stem) = DEALERS.iter().find_map(|dealer| id.strip_suffix(dealer)) {
        return Some(split(stem).unwrap_or((stem, "TRY")));
    }
    split(id)
}

/// `id` split before the quote it ends in: `USDT`, a currency or a metal, after a base of at
/// least three characters (one for `USDT`, whose coins have short names).
fn split(id: &str) -> Option<(&str, &str)> {
    if let Some(base) = id.strip_suffix("USDT").filter(|base| !base.is_empty()) {
        return Some((base, "USDT"));
    }
    let at = id.len().checked_sub(3).filter(|at| *at >= 3)?;
    let (base, quote) = (id.get(..at)?, id.get(at..)?);
    (is_money(quote) && base.bytes().all(|byte| byte.is_ascii_alphabetic()))
        .then_some((base, quote))
}

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol
            .chars()
            .filter(|c| !matches!(c, '/' | '-' | ' '))
            .collect::<String>()
            .to_uppercase()
    }

    fn display(&self, symbol: &str) -> String {
        self.id(symbol)
    }

    fn base_asset(&self, symbol: &str) -> String {
        let id = self.id(symbol);
        parts(&id).map_or_else(|| id.clone(), |(base, _)| base.to_owned())
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        parts(&self.id(symbol)).map(|(_, quote)| quote.to_owned())
    }

    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        let (base, quote) = split(symbol)?;
        let quote = CURRENCIES
            .iter()
            .chain(&METALS)
            .chain(&["USDT"])
            .find(|known| **known == quote)?;
        Some((symbol.get(..base.len())?, quote))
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
        for typed in ["eurusd", "EUR/USD", "eur-usd", "EUR USD"] {
            assert_eq!(Grammar.id(typed), "EURUSD", "{typed}");
        }
        assert_eq!(Grammar.id("ataeski_hrm"), "ATAESKI_HRM");
    }

    #[test]
    fn the_quote_is_what_the_id_ends_in() {
        for (id, base, quote) in [
            ("EURUSD", "EUR", Some("USD")),
            ("USDTRY", "USD", Some("TRY")),
            ("BTCUSD", "BTC", Some("USD")),
            ("BTCXAU", "BTC", Some("XAU")),
            ("DOGEUSD", "DOGE", Some("USD")),
            ("BTCUSDT", "BTC", Some("USDT")),
            ("SUSDT", "S", Some("USDT")),
            ("USDTRY_HKN", "USD", Some("TRY")),
            ("XAUUSD_HRM", "XAU", Some("USD")),
            ("ATAESKI_HRM", "ATAESKI", Some("TRY")),
            ("USDINR", "USD", Some("INR")),
            ("BWPUSD", "BWP", Some("USD")),
            // biquote calls this one a share.
            ("USDUGX", "USD", Some("UGX")),
            ("AAPL", "AAPL", None),
            ("US500_X100", "US500_X100", None),
            ("STOXX50", "STOXX50", None),
            ("USOIL", "USOIL", None),
        ] {
            assert_eq!(Grammar.base_asset(id), base, "{id}");
            assert_eq!(Grammar.quote_asset(id).as_deref(), quote, "{id}");
        }
    }

    #[test]
    fn the_id_says_what_the_market_is() {
        for (id, kind) in [
            ("EURUSD", Class::Forex),
            ("XAUEUR", Class::Forex),
            ("USOIL", Class::Forex),
            ("XNGUSD", Class::Forex),
            ("ATAESKI_HRM", Class::Forex),
            ("US500", Class::Index),
            ("DXY", Class::Index),
            ("BTCUSD", Class::Crypto),
            ("AAPLUSDT", Class::Crypto),
            ("AAPL", Class::Stock),
            ("GOOGL", Class::Stock),
        ] {
            assert_eq!(class(id), kind, "{id}");
        }
    }
}
