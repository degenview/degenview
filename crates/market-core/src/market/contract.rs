//! The futures and currency pairs Yahoo charts. A fixed list, as [`index`](super::index)'s is, so
//! that every answer about one (its name, the places it is quoted in, whether it has volume, that
//! it is no share) comes from the symbol alone, with no request.
//!
//! Yahoo's `GC=F` is the front month of COMEX gold, rolled by Yahoo, and `EURUSD=X` a spot rate.
//! Both trade from Sunday evening to Friday evening and open their trading day at 17:00 New York:
//! the futures' break is that hour, and a currency pair's day rolls over then, so both are cut on
//! the forex grid ([`Grid::Forex`](crate::market::bucket::Grid::Forex)). Yahoo lists many more
//! (`ES=F`, `ZC=F`, `DX-Y.NYB`); those keep other hours and are not here.

use super::search_text::normalize;
use super::session::{self, forex};

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// What a contract is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContractKind {
    /// A futures contract: Yahoo's `instrumentType` is `FUTURE`, or `ALTSYMBOL` for `CL=F`.
    Future,
    /// A currency pair: `CURRENCY`.
    Currency,
}

/// One market, as Yahoo names it.
#[derive(Debug, Eq, PartialEq)]
pub struct Contract {
    /// Yahoo's id: `GC=F`.
    pub symbol: &'static str,
    pub name: &'static str,
    /// Other tickers people type for it (`GOLD`, TradingView's `EURUSD`).
    pub aliases: &'static [&'static str],
    pub kind: ContractKind,
    /// What its prices are in, as Yahoo's chart `currency` says: a pair's second currency.
    pub currency: &'static str,
    /// The decimal places its price is quoted in.
    pub decimals: u8,
}

const fn future(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    decimals: u8,
) -> Contract {
    Contract {
        symbol,
        name,
        aliases,
        kind: ContractKind::Future,
        currency: "USD",
        decimals,
    }
}

const fn pair(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    currency: &'static str,
) -> Contract {
    Contract {
        symbol,
        name,
        aliases,
        kind: ContractKind::Currency,
        currency,
        // Five places, three where the second currency is the yen: as OANDA and TradingView quote
        // them ([`DataSource::quoted_decimals`](crate::DataSource::quoted_decimals)).
        decimals: if matches!(currency.as_bytes(), b"JPY") {
            3
        } else {
            5
        },
    }
}

/// Measured 2026-12-06: each answers a chart with its `instrumentType` and `currency` as above,
/// bars of 1 minute to a day from Sunday 18:00 New York to Friday 17:00 (futures send an empty row
/// for the hour of the break, which no bar is made of), and a quote.
pub const CONTRACTS: [Contract; 17] = [
    future("GC=F", "Gold", &["GC", "GOLD"], 2),
    future("SI=F", "Silver", &["SI", "SILVER"], 3),
    future("CL=F", "WTI Crude Oil", &["CL", "WTI", "USOIL"], 2),
    future("BZ=F", "Brent Crude Oil", &["BZ", "BRENT", "UKOIL"], 2),
    future("NG=F", "Natural Gas", &["NG", "NATGAS"], 3),
    future("HG=F", "Copper", &["HG", "COPPER"], 4),
    future("PL=F", "Platinum", &["PL", "PLATINUM"], 2),
    future("PA=F", "Palladium", &["PA", "PALLADIUM"], 2),
    pair("EURUSD=X", "Euro / US Dollar", &["EURUSD"], "USD"),
    pair("GBPUSD=X", "British Pound / US Dollar", &["GBPUSD"], "USD"),
    pair(
        "AUDUSD=X",
        "Australian Dollar / US Dollar",
        &["AUDUSD"],
        "USD",
    ),
    pair(
        "NZDUSD=X",
        "New Zealand Dollar / US Dollar",
        &["NZDUSD"],
        "USD",
    ),
    pair("USDJPY=X", "US Dollar / Japanese Yen", &["USDJPY"], "JPY"),
    pair(
        "USDCAD=X",
        "US Dollar / Canadian Dollar",
        &["USDCAD"],
        "CAD",
    ),
    pair("USDCHF=X", "US Dollar / Swiss Franc", &["USDCHF"], "CHF"),
    pair("EURGBP=X", "Euro / British Pound", &["EURGBP"], "GBP"),
    pair("EURJPY=X", "Euro / Japanese Yen", &["EURJPY"], "JPY"),
];

/// The contract Yahoo calls `symbol`, in any case.
pub fn find(symbol: &str) -> Option<&'static Contract> {
    let symbol = symbol.trim();
    CONTRACTS
        .iter()
        .find(|contract| contract.symbol.eq_ignore_ascii_case(symbol))
}

impl Contract {
    /// Whether the market Yahoo describes with `kind` (`instrumentType` of a chart, `quoteType` of
    /// a quote) and `currency` is this one, not another that took its ticker.
    pub fn is_described_by(&self, kind: Option<&str>, currency: Option<&str>) -> bool {
        let kind_matches = match self.kind {
            ContractKind::Future => matches!(kind, Some("FUTURE" | "ALTSYMBOL")),
            ContractKind::Currency => kind == Some("CURRENCY"),
        };
        kind_matches && currency == Some(self.currency)
    }

    /// Whether bars shorter than a day (`intraday`), or of days, carry turnover. A currency pair
    /// has none: it trades between banks, and Yahoo sends zero.
    pub fn has_volume(&self) -> bool {
        self.kind == ContractKind::Future
    }

    /// Whether the market trades at `t_ms`. A pair trades from Sunday 17:00 to Friday 17:00 New
    /// York; a future the same, minus the hour from 17:00 to 18:00 that shuts it every day. Holidays
    /// are not known here, as for [`forex`].
    pub fn trades_at(&self, t_ms: i64) -> bool {
        if !forex::is_open(t_ms) {
            return false;
        }
        let break_start = forex::ROLLOVER_MS;
        let time_of_day = (t_ms + session::eastern_offset_ms(t_ms)).rem_euclid(DAY_MS);
        self.kind == ContractKind::Currency
            || !(break_start..break_start + HOUR_MS).contains(&time_of_day)
    }

    /// Whether `needle` (as [`normalize`] writes text) is a ticker of this contract.
    pub fn is_ticker(&self, needle: &str) -> bool {
        std::iter::once(self.symbol)
            .chain(self.aliases.iter().copied())
            .any(|ticker| normalize(ticker) == needle)
    }

    /// Whether a search for `needle` (as [`normalize`] writes text) finds this contract: the start
    /// of one of its tickers or of its name, or, from three characters, any part of its name.
    fn is_found_by(&self, needle: &str) -> bool {
        let name = normalize(self.name);
        std::iter::once(self.symbol)
            .chain(self.aliases.iter().copied())
            .any(|ticker| normalize(ticker).starts_with(needle))
            || name.starts_with(needle)
            || (needle.len() >= 3 && name.contains(needle))
    }
}

/// The contracts a search for `query` finds, in the list's order.
pub fn matching(query: &str) -> impl Iterator<Item = &'static Contract> {
    let needle = normalize(query);
    CONTRACTS
        .iter()
        .filter(move |contract| !needle.is_empty() && contract.is_found_by(&needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(query: &str) -> Vec<&'static str> {
        matching(query).map(|contract| contract.symbol).collect()
    }

    #[test]
    fn a_contract_is_found_by_its_id_its_other_tickers_and_its_name() {
        assert_eq!(found("gc=f"), ["GC=F"]);
        assert_eq!(found("GOLD"), ["GC=F"]);
        assert_eq!(found("brent"), ["BZ=F"]);
        assert_eq!(found("eurusd"), ["EURUSD=X"]);
        assert_eq!(found("eurusd=x"), ["EURUSD=X"]);
        assert_eq!(found("yen"), ["USDJPY=X", "EURJPY=X"]);
        assert_eq!(found("crude"), ["CL=F", "BZ=F"]);
        assert!(found("").is_empty());
        assert!(found("AAPL").is_empty());
    }

    #[test]
    fn only_a_listed_symbol_is_a_contract() {
        assert_eq!(find(" gc=f ").map(|contract| contract.name), Some("Gold"));
        assert_eq!(find("ES=F"), None);
        assert_eq!(find("GOLD"), None);
        assert_eq!(find("EURUSD"), None);
    }

    #[test]
    fn yahoo_says_what_a_ticker_is_before_it_is_taken_for_one() {
        let gold = find("GC=F").expect("gold");
        assert!(gold.is_described_by(Some("FUTURE"), Some("USD")));
        // `CL=F` is the one Yahoo calls an alternative symbol.
        assert!(
            find("CL=F")
                .expect("oil")
                .is_described_by(Some("ALTSYMBOL"), Some("USD"))
        );
        assert!(!gold.is_described_by(Some("EQUITY"), Some("USD")));
        assert!(!gold.is_described_by(Some("FUTURE"), Some("JPY")));
        assert!(!gold.is_described_by(None, None));
        let yen = find("USDJPY=X").expect("yen");
        assert!(yen.is_described_by(Some("CURRENCY"), Some("JPY")));
        assert!(!yen.is_described_by(Some("CURRENCY"), Some("USD")));
    }

    #[test]
    fn a_pair_is_quoted_in_five_places_and_a_yen_pair_in_three() {
        let places = |symbol| find(symbol).map(|contract| contract.decimals);
        assert_eq!(places("EURUSD=X"), Some(5));
        assert_eq!(places("USDJPY=X"), Some(3));
        assert_eq!(places("EURJPY=X"), Some(3));
        assert_eq!(places("GC=F"), Some(2));
    }

    #[test]
    fn no_ticker_or_alias_belongs_to_two_contracts() {
        let mut tickers: Vec<String> = CONTRACTS
            .iter()
            .flat_map(|contract| {
                std::iter::once(contract.symbol).chain(contract.aliases.iter().copied())
            })
            .map(normalize)
            .collect();
        let all = tickers.len();
        tickers.sort();
        tickers.dedup();
        assert_eq!(tickers.len(), all);
    }

    #[test]
    fn a_future_is_shut_in_its_daily_hour_and_a_pair_is_not() {
        use crate::calendar::days_from_civil;
        // January: New York is UTC-5, so 17:00 there is 22:00 UTC.
        let at = |day: i64, hour: i64, minute: i64| {
            days_from_civil(2026, 1, day) * DAY_MS + hour * HOUR_MS + minute * 60_000
        };
        let gold = find("GC=F").expect("gold");
        let euro = find("EURUSD=X").expect("euro");
        // Wednesday 14 January.
        assert!(gold.trades_at(at(14, 21, 59)));
        assert!(!gold.trades_at(at(14, 22, 0)));
        assert!(!gold.trades_at(at(14, 22, 59)));
        assert!(gold.trades_at(at(14, 23, 0)));
        assert!(euro.trades_at(at(14, 22, 30)));
        // Sunday 18 January: the pair opens at 17:00, the future at 18:00.
        assert!(!euro.trades_at(at(18, 21, 59)));
        assert!(euro.trades_at(at(18, 22, 0)));
        assert!(!gold.trades_at(at(18, 22, 30)));
        assert!(gold.trades_at(at(18, 23, 0)));
        // Friday 16 January shuts both at 17:00; Saturday holds nothing.
        assert!(gold.trades_at(at(16, 21, 59)));
        assert!(!gold.trades_at(at(16, 22, 0)));
        assert!(!euro.trades_at(at(17, 12, 0)));
    }

    #[test]
    fn only_futures_have_volume() {
        assert!(find("GC=F").is_some_and(Contract::has_volume));
        assert!(!find("EURUSD=X").is_some_and(Contract::has_volume));
    }
}
