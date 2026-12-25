//! dxFeed's ids are its own symbols: a US share or index by its ticker (`AAPL`, `SPX`, `$TICK`),
//! a pair with a slash and, for a venue's own quotes, the venue after a colon (`EUR/USD`,
//! `BTC/USD:CXDXF`), and a future with a leading slash (`/ES:XCME`). The id says what kind of
//! market it is ([`class`]).

use super::SymbolGrammar;

pub use super::biquote::Class;

pub struct Grammar;

/// The indices dxFeed quotes under a bare ticker. Its own statistics (`$TICK`, `$ADVN`) are told by
/// their `$`.
const INDICES: [&str; 14] = [
    "SPX", "VIX", "DJX", "OEX", "RUT", "RUI", "DIA.IV", "HSI:HK", "N225:JP", "GDAXI:DE",
    "UKX:FTSE", "PX1:ENI", "N100:ENI", "STI:FTSE",
];

/// The currencies of the pairs that are forex and not coins.
const CURRENCIES: [&str; 22] = crate::market::source::CURRENCIES;

/// Whether `symbol` is a future: `/ES:XCME`, `/CLZ26:XNYM`.
pub fn is_future(symbol: &str) -> bool {
    symbol.starts_with('/')
}

/// The kind of market an id names. A future is listed with forex: it shuts at the weekend and has
/// no company behind it.
pub fn class(symbol: &str) -> Class {
    let id = symbol.to_uppercase();
    if is_future(&id) {
        return Class::Forex;
    }
    if id.starts_with('$') || INDICES.contains(&id.as_str()) {
        return Class::Index;
    }
    match pair(&id) {
        Some((base, quote)) if CURRENCIES.contains(&base) && CURRENCIES.contains(&quote) => {
            Class::Forex
        }
        Some(_) => Class::Crypto,
        None => Class::Stock,
    }
}

/// The base and quote of a pair id, without the venue after its colon.
fn pair(id: &str) -> Option<(&str, &str)> {
    if is_future(id) {
        return None;
    }
    let (base, rest) = id.split_once('/')?;
    let quote = rest.split(':').next().unwrap_or(rest);
    (!base.is_empty() && !quote.is_empty()).then_some((base, quote))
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
        match pair(&id) {
            Some((base, _)) => base.to_owned(),
            None => id
                .trim_start_matches(['/', '$'])
                .split(':')
                .next()
                .unwrap_or_default()
                .to_owned(),
        }
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        pair(&self.id(symbol)).map(|(_, quote)| quote.to_owned())
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}/{quote}").to_uppercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_says_what_kind_of_market_it_names() {
        for (id, kind, base, quote) in [
            ("AAPL", Class::Stock, "AAPL", None),
            ("BRK.B", Class::Stock, "BRK.B", None),
            ("SPX", Class::Index, "SPX", None),
            ("$TICK", Class::Index, "TICK", None),
            ("EUR/USD", Class::Forex, "EUR", Some("USD")),
            ("BTC/USD:CXDXF", Class::Crypto, "BTC", Some("USD")),
            ("/ES:XCME", Class::Forex, "ES", None),
        ] {
            assert_eq!(class(id), kind, "{id}");
            assert_eq!(Grammar.base_asset(id), base, "{id}");
            assert_eq!(Grammar.quote_asset(id).as_deref(), quote, "{id}");
        }
    }
}
