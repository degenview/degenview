//! The US stock market indices Yahoo charts. A fixed list, so that every answer about one (its
//! name, whether it has volume, that it is no share) comes from the symbol alone, with no request.
//!
//! All but `^VIX` are calculated over the regular US stock session (09:30 to 16:00 New York) and
//! share a stock's time grid; `^VIX` has its own ([`IndexHours`]). Yahoo lists many more under a
//! `^`, among them ones with other hours (`^TNX`, `^VXN`): those need hours of their own and are
//! not here.

use super::search_text::{finds_entry, normalize};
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
    /// The Egyptian Exchange's session on the Cairo clock
    /// ([`Grid::Zoned`](crate::market::bucket::Grid::Zoned), [`CAIRO_ZONE`](crate::market::bucket::CAIRO_ZONE)).
    Cairo,
}

/// One index, as Yahoo names it.
#[derive(Debug, Eq, PartialEq)]
pub struct StockIndex {
    /// Yahoo's id: `^GSPC`.
    pub symbol: &'static str,
    pub name: &'static str,
    /// Other tickers people type for it (TradingView's `SPX`, a broker's `US500`).
    pub aliases: &'static [&'static str],
    /// The currency the index's level is published in: dollars, or Egyptian pounds on EGX.
    pub currency: &'static str,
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
        currency: "USD",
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

const fn cairo(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
) -> StockIndex {
    StockIndex {
        currency: "EGP",
        hours: IndexHours::Cairo,
        volume: IndexVolume::Never,
        ..index(symbol, name, aliases, IndexVolume::Never)
    }
}

pub const STOCK_INDICES: [StockIndex; 15] = [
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
    cairo("^CASE30", "EGX 30 Price Return Index", &["EGX30"]),
    cairo("^EGX30CAPPED.CA", "EGX30 Capped", &["EGX30CAPPED"]),
    cairo("^EGX70EWI.CA", "EGX70 EWI", &["EGX70"]),
    cairo("^EGX100EWI.CA", "EGX100 EWI", &["EGX100"]),
];

/// The index Yahoo calls `symbol`, in any case.
pub fn find(symbol: &str) -> Option<&'static StockIndex> {
    let symbol = symbol.trim();
    STOCK_INDICES
        .iter()
        .find(|index| index.symbol.eq_ignore_ascii_case(symbol))
}

impl StockIndex {
    /// Whether an answer Yahoo describes as `currency` is this index's own currency. Cairo's
    /// indices sometimes arrive with no currency at all; the published ones must agree.
    pub fn accepts_currency(&self, currency: Option<&str>) -> bool {
        currency.is_some_and(|reported| reported.eq_ignore_ascii_case(self.currency))
            || (self.currency != "USD" && currency.is_none())
    }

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

    /// Whether a search for `needle` (as [`normalize`] writes text) finds this index, by the one
    /// rule of the app's fixed lists ([`finds_entry`]): the start of a ticker, of the name or of a
    /// later word of it.
    pub fn is_found_by(&self, needle: &str) -> bool {
        finds_entry(
            std::iter::once(self.symbol).chain(self.aliases.iter().copied()),
            self.name,
            needle,
        )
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
        assert_eq!(found("EGX30"), ["^CASE30", "^EGX30CAPPED.CA"]);
        assert_eq!(found("EGX100"), ["^EGX100EWI.CA"]);
    }

    #[test]
    fn egx_indices_are_in_pounds_on_the_cairo_clock() {
        let index = find("^case30").expect("EGX 30");
        assert_eq!(index.name, "EGX 30 Price Return Index");
        assert_eq!(index.currency, "EGP");
        assert_eq!(index.hours, IndexHours::Cairo);
        assert!(index.accepts_currency(Some("EGP")));
        assert!(index.accepts_currency(None));
        assert!(!index.accepts_currency(Some("USD")));
        assert!(find("^GSPC").expect("S&P 500").accepts_currency(Some("usd")));
        assert!(!find("^GSPC").expect("S&P 500").accepts_currency(None));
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
