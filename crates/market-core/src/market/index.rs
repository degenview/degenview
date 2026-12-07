//! The US stock market indices Yahoo charts. A fixed list, so that every answer about one (its
//! name, whether it has volume, that it is no share) comes from the symbol alone, with no request.
//!
//! All but `^VIX` are calculated over the regular US stock session (09:30 to 16:00 New York) and
//! share a stock's time grid; `^VIX` has its own ([`IndexHours`]). Yahoo lists many more under a
//! `^`, among them ones with other hours (`^TNX`, `^VXN`): those need hours of their own and are
//! not here.

use super::search_text::normalize;
use std::time::Duration;

/// The decimal places an index level is published in.
pub const DECIMALS: u8 = 2;

/// Which of Yahoo's bars carry an index's own turnover. Measured 2026-12-04 over 297 days:
/// `^NDX`'s daily volume is `^IXIC`'s (equal on 296 days, its 30 minute bars on none of 490), as
/// `^RUT`'s, `^NYA`'s and `^OEX`'s are `^GSPC`'s with none intraday, and `^SP600`'s daily figure is
/// some 800 times smaller than the sum of its intraday bars.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndexVolume {
    /// Intraday and daily bars.
    Always,
    /// Intraday bars: the daily figure is not this index's.
    Intraday,
    Never,
}

/// When an index is calculated, which decides its time grid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndexHours {
    /// The regular stock session.
    Stocks,
    /// Cboe's full day for `^VIX`: 03:15 to 16:15 New York, cut again at 09:30
    /// ([`Grid::CboeFull`](crate::market::bucket::Grid::CboeFull)).
    CboeFull,
}

/// One index, as Yahoo names it.
#[derive(Debug, Eq, PartialEq)]
pub struct StockIndex {
    /// Yahoo's id: `^GSPC`.
    pub symbol: &'static str,
    pub name: &'static str,
    /// Other tickers people type for it (TradingView's `SPX`, a broker's `US500`).
    pub aliases: &'static [&'static str],
    pub volume: IndexVolume,
    pub hours: IndexHours,
    /// How late Yahoo publishes it; `None` where it is current. Measured 2026-12-04 in the
    /// session: quotes and candles of the delayed ones were 901 to 912 seconds old, the others'
    /// 1 to 6. Yahoo's own `exchangeDataDelayedBy` says 15 for AAPL, which arrives in 2 seconds,
    /// so it is not read.
    pub delay: Option<Duration>,
}

/// The delay of the indices published late.
const DELAYED: Option<Duration> = Some(Duration::from_secs(15 * 60));

const fn index(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    volume: IndexVolume,
) -> StockIndex {
    StockIndex {
        symbol,
        name,
        aliases,
        volume,
        hours: IndexHours::Stocks,
        delay: None,
    }
}

/// [`index`] published [`DELAYED`].
const fn late(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    volume: IndexVolume,
) -> StockIndex {
    StockIndex {
        delay: DELAYED,
        ..index(symbol, name, aliases, volume)
    }
}

use IndexVolume::{Always, Intraday, Never};

pub const STOCK_INDICES: [StockIndex; 11] = [
    index("^GSPC", "S&P 500", &["SPX", "US500"], Always),
    index("^NDX", "Nasdaq 100", &["NDX", "NAS100", "US100"], Intraday),
    index("^IXIC", "Nasdaq Composite", &["IXIC"], Always),
    index(
        "^DJI",
        "Dow Jones Industrial Average",
        &["DJI", "DJIA", "US30"],
        Always,
    ),
    late("^RUT", "Russell 2000", &["RUT", "US2000"], Never),
    late("^NYA", "NYSE Composite", &["NYA"], Never),
    index("^SOX", "PHLX Semiconductor", &["SOX"], Never),
    late("^OEX", "S&P 100", &["OEX"], Never),
    late("^MID", "S&P MidCap 400", &["SP400"], Never),
    index("^SP600", "S&P SmallCap 600", &["SP600", "SML"], Intraday),
    StockIndex {
        hours: IndexHours::CboeFull,
        ..late("^VIX", "Cboe Volatility Index", &["VIX"], Never)
    },
];

/// The index Yahoo calls `symbol`, in any case.
pub fn find(symbol: &str) -> Option<&'static StockIndex> {
    let symbol = symbol.trim();
    STOCK_INDICES
        .iter()
        .find(|index| index.symbol.eq_ignore_ascii_case(symbol))
}

impl StockIndex {
    /// Whether bars shorter than a day (`intraday`), or of days, carry this index's turnover.
    pub fn has_volume(&self, intraday: bool) -> bool {
        match self.volume {
            IndexVolume::Always => true,
            IndexVolume::Intraday => intraday,
            IndexVolume::Never => false,
        }
    }

    /// Whether `needle` (as [`normalize`] writes text) is a ticker of this index.
    pub fn is_ticker(&self, needle: &str) -> bool {
        std::iter::once(self.symbol)
            .chain(self.aliases.iter().copied())
            .any(|ticker| normalize(ticker) == needle)
    }

    /// Whether a search for `needle` (as [`normalize`] writes text) finds this index: the start of
    /// one of its tickers or of its name, or, from three characters, any part of its name.
    pub fn is_found_by(&self, needle: &str) -> bool {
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
        assert_eq!(found("vix"), ["^VIX"]);
    }

    #[test]
    fn five_indices_are_published_a_quarter_hour_late() {
        let late: Vec<_> = STOCK_INDICES
            .iter()
            .filter(|index| index.delay.is_some())
            .map(|index| index.symbol)
            .collect();
        assert_eq!(late, ["^RUT", "^NYA", "^OEX", "^MID", "^VIX"]);
        assert!(
            STOCK_INDICES
                .iter()
                .all(|index| index.delay.is_none_or(|delay| delay.as_secs() == 900))
        );
    }

    #[test]
    fn only_a_listed_symbol_is_an_index() {
        assert_eq!(find(" ^gspc ").map(|index| index.name), Some("S&P 500"));
        assert_eq!(find("^TNX"), None);
        assert_eq!(
            find("^vix").map(|index| index.hours),
            Some(IndexHours::CboeFull)
        );
        assert_eq!(find("SPX"), None);
        assert_eq!(find("AAPL"), None);
    }
}
