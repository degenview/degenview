//! A cTrader market's name is the broker's own, as the bridge gives it (`EURUSD`, `XAUUSD`,
//! `US500`, `EURUSD.a`, `US Tech 100`): the app stores it unchanged and asks for it unchanged, and
//! the bridge matches it ignoring case. What a name trades is read out of the usual spellings.

use super::SymbolGrammar;
use super::biquote::CURRENCIES;

pub struct Grammar;

/// Index CFD symbols commonly listed on cTrader brokers without a currency suffix.
const INDICES: &[&str] = &[
    "AU200", "AUS200", "CA60", "CH20", "CHINA50", "CHINAH", "CN50", "DE30", "DE40", "DXY", "ES35",
    "ESPIX", "EU50", "EUSTX50", "F40", "FR40", "FRA40", "GER30", "GER40", "HK33", "HK50", "IT40",
    "JP225", "JPN225", "NAS100", "NETH25", "NL25", "SG30", "SPA35", "SPX500", "STOXX50", "SWI20",
    "UK100", "US100", "US2000", "US30", "US500", "USTEC",
];

/// Common crypto bases offered as CFDs on cTrader brokers.
const CRYPTO_BASES: [&str; 20] = [
    "AAVE", "ADA", "AVAX", "BCH", "BNB", "BTC", "DOGE", "DOT", "ETH", "LINK", "LTC", "MATIC",
    "NEAR", "POL", "SHIB", "SOL", "TON", "TRX", "UNI", "XRP",
];

/// Metals and energies quoted against currencies (`XAUUSD`, `XTIUSD`, `XBRUSD`, `XNGUSD`).
const COMMODITIES: &[&str] = &[
    "XAG", "XAL", "XAU", "XCU", "XNI", "XPB", "XPD", "XPT", "XZN", "XTI", "XBR", "XNG", "USO",
    "UKO", "USOIL", "UKOIL", "COPPER",
];

const CRYPTO_QUOTES: [&str; 4] = ["USDT", "USDC", "BTC", "ETH"];

/// Whether `symbol` names a known cTrader index CFD (ignoring any broker suffix like `.cash`).
pub fn is_index(symbol: &str) -> bool {
    let stem = stem_of(&plain(symbol));
    INDICES.contains(&stem.as_str())
}

/// Whether `symbol` names a crypto CFD on cTrader (for symbol picker tab & `syminfo.type`).
pub fn is_crypto(symbol: &str) -> bool {
    let stem = stem_of(&plain(symbol));
    if is_index(&stem) {
        return false;
    }
    if let Some((base, quote)) = split_stem(&stem) {
        return CRYPTO_BASES.contains(&base) || CRYPTO_QUOTES.contains(&quote);
    }
    CRYPTO_BASES.contains(&stem.as_str())
}

/// Whether `symbol` is a currency pair or a commodity, which shut for the weekend. What is not
/// known to be one (crypto, an index, a name read no further) is not taken to: its candles are
/// whatever the broker serves.
pub fn shuts_at_weekends(symbol: &str) -> bool {
    !is_crypto(symbol) && split_stem(&stem_of(&plain(symbol))).is_some()
}

/// `symbol` in capitals without separators, to read what it trades: `eur/usd` as `EURUSD`.
fn plain(symbol: &str) -> String {
    symbol
        .chars()
        .filter(|c| !matches!(c, '/' | '-' | ' '))
        .collect::<String>()
        .to_uppercase()
}

/// Strips a broker suffix (`.a`, `.raw`, `_sb`, etc.) when parsing base/quote or index class.
fn stem_of(id: &str) -> String {
    id.split(['.', '_']).next().unwrap_or(id).to_owned()
}

fn is_valid_base(base: &str) -> bool {
    (CURRENCIES.contains(&base) || COMMODITIES.contains(&base) || CRYPTO_BASES.contains(&base))
        && base.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn split_stem(stem: &str) -> Option<(&str, &str)> {
    if is_index(stem) {
        return None;
    }
    for quote in CRYPTO_QUOTES {
        if let Some(base) = stem.strip_suffix(quote)
            && !base.is_empty()
            && is_valid_base(base)
        {
            return Some((base, quote));
        }
    }
    let at = stem.len().checked_sub(3).filter(|at| *at >= 3)?;
    let (base, quote) = (stem.get(..at)?, stem.get(at..)?);
    if CURRENCIES.contains(&quote) && is_valid_base(base) {
        Some((base, quote))
    } else {
        None
    }
}

impl SymbolGrammar for Grammar {
    fn display(&self, symbol: &str) -> String {
        symbol.to_owned()
    }

    fn base_asset(&self, symbol: &str) -> String {
        let stem = stem_of(&plain(symbol));
        split_stem(&stem).map_or_else(|| stem.clone(), |(base, _)| base.to_owned())
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let stem = stem_of(&plain(symbol));
        split_stem(&stem).map(|(_, quote)| quote.to_owned())
    }

    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        if is_index(symbol) {
            return None;
        }
        // Only split direct ticker text without suffixes so the slice borrows from `symbol`.
        for quote in CRYPTO_QUOTES {
            if let Some(base) = symbol.strip_suffix(quote)
                && !base.is_empty()
                && is_valid_base(base)
            {
                return Some((base, quote));
            }
        }
        let at = symbol.len().checked_sub(3).filter(|at| *at >= 3)?;
        let (base, quote) = (symbol.get(..at)?, symbol.get(at..)?);
        let found = CURRENCIES.iter().find(|known| **known == quote)?;
        is_valid_base(base).then_some((base, *found))
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(plain(&format!("{base}{quote}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_market_keeps_the_brokers_name_and_is_read_however_it_is_spelt() {
        for name in ["EURUSD", "EURUSD.a", "US Tech 100"] {
            assert_eq!(Grammar.id(name), name);
            assert_eq!(Grammar.display(name), name);
        }
        for typed in ["eurusd", "EUR/USD", "eur-usd", "EUR USD"] {
            assert_eq!(Grammar.base_asset(typed), "EUR", "{typed}");
        }
    }

    #[test]
    fn pairs_indices_metals_and_crypto_split_as_expected() {
        assert_eq!(Grammar.base_asset("EURUSD"), "EUR");
        assert_eq!(Grammar.quote_asset("EURUSD").as_deref(), Some("USD"));
        assert_eq!(Grammar.base_asset("XAUUSD"), "XAU");
        assert_eq!(Grammar.quote_asset("XAUUSD").as_deref(), Some("USD"));
        assert_eq!(Grammar.base_asset("XTIUSD"), "XTI");
        assert_eq!(Grammar.quote_asset("XTIUSD").as_deref(), Some("USD"));
        assert_eq!(Grammar.base_asset("EURUSD.a"), "EUR");
        assert_eq!(Grammar.quote_asset("EURUSD.a").as_deref(), Some("USD"));

        assert!(is_index("US500"));
        assert!(is_index("DE40.cash"));
        for pepperstone in ["GER40", "US100", "SPA35", "NETH25", "SWI20", "EUSTX50"] {
            assert!(is_index(pepperstone), "{pepperstone}");
        }
        assert_eq!(Grammar.base_asset("US500"), "US500");
        assert_eq!(Grammar.quote_asset("US500"), None);

        assert!(is_crypto("BTCUSD"));
        assert!(is_crypto("ETHUSDT"));
        assert!(!is_crypto("EURUSD"));
        assert!(!is_crypto("XAUUSD"));
        assert!(!is_crypto("US500"));
    }
}
