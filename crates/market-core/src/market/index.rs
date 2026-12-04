//! The US stock market indices Yahoo charts. A fixed list, so that every answer about one (its
//! name, whether it has volume, that it is no share) comes from the symbol alone, with no request.
//!
//! Each is calculated over the regular US stock session (09:30 to 16:00 New York), which is what
//! lets them share a stock's time grid. Yahoo lists many more under a `^`, among them ones with
//! other hours (`^VIX`, `^TNX`): those need a grid of their own and are not here.

use super::search_text::normalize;

/// The decimal places an index level is published in.
pub const DECIMALS: u8 = 2;

/// One index, as Yahoo names it.
#[derive(Debug, Eq, PartialEq)]
pub struct StockIndex {
    /// Yahoo's id: `^GSPC`.
    pub symbol: &'static str,
    pub name: &'static str,
    /// Other tickers people type for it (TradingView's `SPX`, a broker's `US500`).
    pub aliases: &'static [&'static str],
    /// Whether Yahoo's bars carry a traded volume worth drawing.
    pub has_volume: bool,
}

const fn index(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    has_volume: bool,
) -> StockIndex {
    StockIndex {
        symbol,
        name,
        aliases,
        has_volume,
    }
}

pub const STOCK_INDICES: [StockIndex; 10] = [
    index("^GSPC", "S&P 500", &["SPX", "US500"], true),
    index("^NDX", "Nasdaq 100", &["NDX", "NAS100", "US100"], true),
    index("^IXIC", "Nasdaq Composite", &["IXIC"], true),
    index(
        "^DJI",
        "Dow Jones Industrial Average",
        &["DJI", "DJIA", "US30"],
        true,
    ),
    index("^RUT", "Russell 2000", &["RUT", "US2000"], false),
    index("^NYA", "NYSE Composite", &["NYA"], false),
    index("^SOX", "PHLX Semiconductor", &["SOX"], false),
    index("^OEX", "S&P 100", &["OEX"], false),
    index("^MID", "S&P MidCap 400", &["SP400"], false),
    index("^SP600", "S&P SmallCap 600", &["SP600", "SML"], false),
];

/// The index Yahoo calls `symbol`, in any case.
pub fn find(symbol: &str) -> Option<&'static StockIndex> {
    let symbol = symbol.trim();
    STOCK_INDICES
        .iter()
        .find(|index| index.symbol.eq_ignore_ascii_case(symbol))
}

impl StockIndex {
    /// Whether `needle` (as [`normalize`] writes text) is a ticker of this index.
    pub fn is_ticker(&self, needle: &str) -> bool {
        std::iter::once(self.symbol)
            .chain(self.aliases.iter().copied())
            .any(|ticker| normalize(ticker) == needle)
    }

    /// Whether a search for `needle` (as [`normalize`] writes text) finds this index: the start of
    /// one of its tickers or of its name, or, from three characters, any part of its name.
    fn is_found_by(&self, needle: &str) -> bool {
        let name = normalize(self.name);
        std::iter::once(self.symbol)
            .chain(self.aliases.iter().copied())
            .any(|ticker| normalize(ticker).starts_with(needle))
            || name.starts_with(needle)
            || (needle.len() >= 3 && name.contains(needle))
    }
}

/// The indices a search for `query` finds, in the list's order.
pub fn matching(query: &str) -> impl Iterator<Item = &'static StockIndex> {
    let needle = normalize(query);
    STOCK_INDICES
        .iter()
        .filter(move |index| !needle.is_empty() && index.is_found_by(&needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(query: &str) -> Vec<&'static str> {
        matching(query).map(|index| index.symbol).collect()
    }

    #[test]
    fn an_index_is_found_by_its_id_its_other_tickers_and_its_name() {
        assert_eq!(found("^gspc"), ["^GSPC"]);
        assert_eq!(found("spx"), ["^GSPC"]);
        assert_eq!(found("s&p 500"), ["^GSPC"]);
        assert_eq!(found("dow"), ["^DJI"]);
        assert_eq!(found("semiconductor"), ["^SOX"]);
        assert_eq!(found("nasdaq"), ["^NDX", "^IXIC"]);
        assert!(found("").is_empty());
        assert!(found("AAPL").is_empty());
    }

    #[test]
    fn only_a_listed_symbol_is_an_index() {
        assert_eq!(find(" ^gspc ").map(|index| index.name), Some("S&P 500"));
        assert_eq!(find("^VIX"), None);
        assert_eq!(find("SPX"), None);
        assert_eq!(find("AAPL"), None);
    }
}
