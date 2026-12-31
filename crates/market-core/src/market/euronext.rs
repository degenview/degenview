//! Where a Euronext ticker trades. TradingView writes Paris, Amsterdam and Brussels as one
//! exchange (`EURONEXT:ASML`) and Yahoo Finance gives each its own suffix, so the name alone does
//! not say which. `euronext.txt` does, a ticker and a suffix per line, from Euronext's own lists
//! of shares and funds; `tools/euronext-tickers.py` rewrites it.

use std::collections::HashMap;
use std::sync::LazyLock;

/// The suffixes Euronext's cities have.
pub const SUFFIXES: [&str; 3] = ["PA", "AS", "BR"];

static TICKERS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    include_str!("euronext.txt")
        .lines()
        .filter_map(|line| line.split_once(' '))
        .collect()
});

/// The suffix of the city `ticker` trades in, in any case. A ticker already written with one of
/// Euronext's suffixes keeps it; `None` for a ticker the list does not have.
pub fn suffix(ticker: &str) -> Option<&'static str> {
    let ticker = ticker.trim().to_ascii_uppercase();
    match ticker.rsplit_once('.') {
        Some((name, written)) => SUFFIXES
            .into_iter()
            .find(|suffix| !name.is_empty() && *suffix == written),
        None => TICKERS.get(ticker.as_str()).copied(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_the_list_is_one_ticker_and_one_of_the_three_cities() {
        let lines = include_str!("euronext.txt").lines().count();
        assert_eq!(TICKERS.len(), lines, "a malformed or repeated line");
        for (ticker, suffix) in TICKERS.iter() {
            assert!(
                ticker
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
                "{ticker}"
            );
            assert!(SUFFIXES.contains(suffix), "{ticker} {suffix}");
        }
    }
}
