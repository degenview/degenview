//! The futures and currency pairs Yahoo charts. A fixed list, as [`index`](super::index)'s is, so
//! that every answer about one (its name, the places it is quoted in, whether it has volume, that
//! it is no share) comes from the symbol alone, with no request.
//!
//! Yahoo's `GC=F` is the front month of COMEX gold, rolled by Yahoo, and `EURUSD=X` a spot rate.
//! All trade from Sunday evening to Friday evening and open their trading day at 17:00 New York,
//! the evening before the date it closes on: a currency pair's day rolls over then, and every
//! future's trading day starts at or after it, so all are cut on the forex grid
//! ([`Grid::Forex`](crate::market::bucket::Grid::Forex)). What differs is when each trades within
//! that day ([`Hours`]): the grains are shut for most of the afternoon. Yahoo lists many more
//! (`ZO=F`, `LE=F`, `DX-Y.NYB`); those keep other hours or are too thin to chart and are not here.

use super::search_text::normalize;
use super::session::{self, forex};

const MINUTE_MS: i64 = 60_000;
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

/// When a market trades within the forex week, in New York time. The week itself (Sunday 17:00 to
/// Friday 17:00, [`forex::is_open`]) is the same for all of them; each is also shut for the hours
/// its exchange keeps between sessions. Clock times in New York are fixed: Chicago, where the
/// exchanges sit, changes its clocks on the same days.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hours {
    /// Every hour of the week: a currency pair.
    Week,
    /// COMEX and CME Globex: metals, energy and the equity indices. Shut from 17:00 to 18:00.
    Globex,
    /// CBOT grains and oilseeds: 19:00 to 07:45 and 08:30 to 13:20 in Chicago, so shut from 08:45 to
    /// 09:30 and from 14:20 to 20:00 in New York.
    Grains,
}

/// The windows of a day, as New York milliseconds of it, in which a market of these hours trades.
type Windows = &'static [(i64, i64)];

const WEEK_WINDOWS: Windows = &[(0, DAY_MS)];
const GLOBEX_WINDOWS: Windows = &[(0, 17 * HOUR_MS), (18 * HOUR_MS, DAY_MS)];
const GRAINS_WINDOWS: Windows = &[
    (0, 8 * HOUR_MS + 45 * MINUTE_MS),
    (9 * HOUR_MS + 30 * MINUTE_MS, 14 * HOUR_MS + 20 * MINUTE_MS),
    (20 * HOUR_MS, DAY_MS),
];

impl Hours {
    fn windows(self) -> Windows {
        match self {
            Self::Week => WEEK_WINDOWS,
            Self::Globex => GLOBEX_WINDOWS,
            Self::Grains => GRAINS_WINDOWS,
        }
    }

    /// The windows in which the market trades, on the clock of its trading day: from 0 at its
    /// open (17:00 New York) to a day, as [`Calendar`](crate::market::bucket::Calendar) counts
    /// the bars of a day.
    pub fn day_windows(self) -> &'static [(i64, i64)] {
        match self {
            Self::Week => WEEK_WINDOWS,
            Self::Globex => &[(HOUR_MS, DAY_MS)],
            Self::Grains => &[
                (3 * HOUR_MS, 15 * HOUR_MS + 45 * MINUTE_MS),
                (16 * HOUR_MS + 30 * MINUTE_MS, 21 * HOUR_MS + 20 * MINUTE_MS),
            ],
        }
    }

    /// How long the market trades in a week: from Sunday 17:00 to Friday 17:00 New York, in the
    /// windows of its day. What share of the week's clock time holds bars.
    pub fn open_week_ms(self) -> i64 {
        let within = |from: i64, to: i64| -> i64 {
            self.windows()
                .iter()
                .map(|(start, end)| (end.min(&to) - start.max(&from)).max(0))
                .sum()
        };
        within(forex::ROLLOVER_MS, DAY_MS) + 4 * within(0, DAY_MS) + within(0, forex::ROLLOVER_MS)
    }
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
    pub hours: Hours,
    /// Whether its daily volume is the day's. Yahoo's is not for the grains: a day holds a few
    /// thousand contracts, where its half hours add up to more than a hundred thousand.
    pub has_daily_volume: bool,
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
        hours: Hours::Globex,
        has_daily_volume: true,
    }
}

/// A CBOT grain or oilseed, priced in `currency`: US cents (Yahoo's `USX`) for most, dollars for
/// meal.
const fn grain(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    currency: &'static str,
    decimals: u8,
) -> Contract {
    Contract {
        symbol,
        name,
        aliases,
        kind: ContractKind::Future,
        currency,
        decimals,
        hours: Hours::Grains,
        has_daily_volume: false,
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
        hours: Hours::Week,
        has_daily_volume: false,
    }
}

/// Measured 2026-12-06: each answers a chart with its `instrumentType` and `currency` as above,
/// bars of 1 minute to a day from Sunday 18:00 New York to Friday 17:00 (futures send an empty row
/// for the hour of the break, which no bar is made of), and a quote.
pub const CONTRACTS: [Contract; 27] = [
    future("GC=F", "Gold", &["GC", "GOLD"], 2),
    future("SI=F", "Silver", &["SI", "SILVER"], 3),
    future("CL=F", "WTI Crude Oil", &["CL", "WTI", "USOIL"], 2),
    future("BZ=F", "Brent Crude Oil", &["BZ", "BRENT", "UKOIL"], 2),
    future("NG=F", "Natural Gas", &["NG", "NATGAS"], 3),
    future("HG=F", "Copper", &["HG", "COPPER"], 4),
    future("PL=F", "Platinum", &["PL", "PLATINUM"], 2),
    future("PA=F", "Palladium", &["PA", "PALLADIUM"], 2),
    future("ES=F", "E-mini S&P 500", &["ES"], 2),
    future("NQ=F", "E-mini Nasdaq 100", &["NQ"], 2),
    future("YM=F", "E-mini Dow", &["YM"], 0),
    future("RTY=F", "E-mini Russell 2000", &["RTY"], 1),
    grain("ZC=F", "Corn", &["ZC", "CORN"], "USX", 2),
    grain("ZW=F", "Chicago Wheat", &["ZW", "WHEAT"], "USX", 2),
    grain("KE=F", "KC Hard Red Wheat", &["KE", "KCWHEAT"], "USX", 2),
    grain("ZS=F", "Soybeans", &["ZS", "SOYBEANS"], "USX", 2),
    grain("ZM=F", "Soybean Meal", &["ZM", "SOYMEAL"], "USD", 1),
    grain("ZL=F", "Soybean Oil", &["ZL", "SOYOIL"], "USX", 2),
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

    /// Whether bars of a length (`intraday` when shorter than a day) carry turnover. A currency
    /// pair has none: it trades between banks, and Yahoo sends zero. A grain's days have none that
    /// can be shown ([`Self::has_daily_volume`]), and nor have the weeks and months made of them.
    pub fn has_volume(&self, intraday: bool) -> bool {
        self.kind == ContractKind::Future && (intraday || self.has_daily_volume)
    }

    /// Whether the market trades at `t_ms`: within the forex week ([`forex::is_open`]), in a window
    /// of its [`Hours`]. Holidays are not known here, as for [`forex`].
    pub fn trades_at(&self, t_ms: i64) -> bool {
        if !forex::is_open(t_ms) {
            return false;
        }
        let time_of_day = (t_ms + session::eastern_offset_ms(t_ms)).rem_euclid(DAY_MS);
        self.hours
            .windows()
            .iter()
            .any(|(start, end)| (*start..*end).contains(&time_of_day))
    }

    /// Where trading stops in the bar that opens at `opened_ms` and is followed by the one that
    /// opens at `next_ms`: `next_ms` where the market trades up to it, else the last moment in
    /// between at which the market shuts. A bar of the forex grid is cut on the trading day, but a grain's
    /// hour that begins at 14:00 ends at 14:20, a day's last trade is at 14:20, and a week's is
    /// Friday's; none of them has a bar that runs to its bucket's end.
    pub fn bar_end_ms(&self, opened_ms: i64, next_ms: i64) -> i64 {
        // A market that trades up to the bucket's end, whatever it did before, has a bar to it.
        if self.trades_at(next_ms - 1) {
            return next_ms;
        }
        // The latest close is within the last week of the bar: every market rests at the weekend.
        let last_day = session::local_day(next_ms);
        let first_day = session::local_day(opened_ms).max(last_day - 8);
        (first_day..=last_day)
            .rev()
            .flat_map(|day| {
                let mut shuts: Vec<i64> = self
                    .hours
                    .windows()
                    .iter()
                    .map(|(_, end)| *end)
                    .chain([forex::ROLLOVER_MS])
                    .filter(|end| *end < DAY_MS)
                    .map(|end| session::local_instant(day, end))
                    .collect();
                shuts.sort_unstable_by(|a, b| b.cmp(a));
                shuts
            })
            .find(|shut| {
                (opened_ms < *shut && *shut <= next_ms)
                    && self.trades_at(shut - 1)
                    && !self.trades_at(*shut)
            })
            .unwrap_or(next_ms)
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
        assert_eq!(find("LE=F"), None);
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
        let volume = |symbol, intraday| find(symbol).is_some_and(|c| c.has_volume(intraday));
        assert!(volume("GC=F", true) && volume("GC=F", false));
        assert!(volume("ES=F", false));
        assert!(!volume("EURUSD=X", true));
        // Yahoo's daily volume of a grain is a sliver of the day's.
        assert!(volume("ZC=F", true) && !volume("ZC=F", false));
    }

    #[test]
    fn a_grain_trades_in_two_sessions_a_day_and_not_through_the_afternoon() {
        use crate::calendar::days_from_civil;
        // January: New York is UTC-5.
        let at = |day: i64, hour: i64, minute: i64| {
            days_from_civil(2026, 1, day) * DAY_MS + hour * HOUR_MS + minute * 60_000
        };
        let corn = find("ZC=F").expect("corn");
        // Wednesday 14 January: the night session ends at 08:45 New York, the day session runs
        // from 09:30 to 14:20.
        assert!(corn.trades_at(at(14, 13, 44)));
        assert!(!corn.trades_at(at(14, 13, 45)));
        assert!(!corn.trades_at(at(14, 14, 29)));
        assert!(corn.trades_at(at(14, 14, 30)));
        assert!(corn.trades_at(at(14, 19, 19)));
        assert!(!corn.trades_at(at(14, 19, 20)));
        assert!(!corn.trades_at(at(15, 0, 59)));
        assert!(corn.trades_at(at(15, 1, 0)));
        // Sunday 18 January: the week opens at 20:00 New York, three hours after a currency pair's.
        assert!(!corn.trades_at(at(18, 22, 0)));
        assert!(!corn.trades_at(at(19, 0, 59)));
        assert!(corn.trades_at(at(19, 1, 0)));
        // Friday 16 January shuts at 14:20 and nothing trades until Sunday evening.
        assert!(corn.trades_at(at(16, 19, 19)));
        assert!(!corn.trades_at(at(16, 19, 20)));
        assert!(!corn.trades_at(at(16, 21, 59)));
        // Meal is a grain too.
        assert!(!find("ZM=F").expect("meal").trades_at(at(14, 20, 0)));
    }

    #[test]
    fn a_bar_ends_where_its_market_last_shuts_within_it() {
        use crate::calendar::days_from_civil;
        let at = |day: i64, hour: i64, minute: i64| {
            days_from_civil(2026, 1, day) * DAY_MS + hour * HOUR_MS + minute * 60_000
        };
        let end = |symbol: &str, opened: i64, next: i64| {
            find(symbol).expect(symbol).bar_end_ms(opened, next)
        };
        let (corn, gold, euro) = ("ZC=F", "GC=F", "EURUSD=X");
        // Wednesday 14 January. The hour from 14:00 New York (19:00 UTC) ends at 14:20, the hour
        // from 08:00 at 08:45, and the one from 09:00, which opens at 09:30, at 10:00.
        assert_eq!(end(corn, at(14, 19, 0), at(14, 20, 0)), at(14, 19, 20));
        assert_eq!(end(corn, at(14, 13, 0), at(14, 14, 0)), at(14, 13, 45));
        assert_eq!(end(corn, at(14, 14, 0), at(14, 15, 0)), at(14, 15, 0));
        // A four hour bar from 13:00 to 17:00 New York ends at 14:20 as well.
        assert_eq!(end(corn, at(14, 18, 0), at(14, 22, 0)), at(14, 19, 20));
        assert_eq!(end(gold, at(14, 18, 0), at(14, 22, 0)), at(14, 22, 0));
        // A day, from 17:00 New York to 17:00, ends at the close of its market's last session.
        assert_eq!(end(corn, at(13, 22, 0), at(14, 22, 0)), at(14, 19, 20));
        assert_eq!(end(gold, at(13, 22, 0), at(14, 22, 0)), at(14, 22, 0));
        // A bar that opens at the instant the market shuts does not end there.
        assert_eq!(end(gold, at(14, 22, 0), at(15, 2, 0)), at(15, 2, 0));
        // A week, from Sunday 17:00 to the next, ends on Friday.
        assert_eq!(end(euro, at(11, 22, 0), at(18, 22, 0)), at(16, 22, 0));
        assert_eq!(end(gold, at(11, 22, 0), at(18, 22, 0)), at(16, 22, 0));
        assert_eq!(end(corn, at(11, 22, 0), at(18, 22, 0)), at(16, 19, 20));
        // The pair trades through the afternoon and the evening.
        assert_eq!(end(euro, at(14, 19, 0), at(14, 20, 0)), at(14, 20, 0));
        // A three hour bar from 08:00 to 11:00 New York trades again from 09:30 and runs to its
        // end, though the market shut at 08:45 inside it.
        assert_eq!(end(corn, at(14, 13, 0), at(14, 16, 0)), at(14, 16, 0));
        // One from 11:00 to 14:00 trades to its end too; one from 14:00 to 17:00 shuts at 14:20.
        assert_eq!(end(corn, at(14, 16, 0), at(14, 19, 0)), at(14, 19, 0));
        assert_eq!(end(corn, at(14, 19, 0), at(14, 22, 0)), at(14, 19, 20));
    }

    #[test]
    fn a_market_trades_the_share_of_the_week_its_hours_say() {
        let hours = |symbol: &str| find(symbol).expect(symbol).hours.open_week_ms();
        // Sunday from 17:00, Monday to Thursday whole, Friday to 17:00: 7 + 96 + 17 hours.
        assert_eq!(hours("EURUSD=X"), 120 * HOUR_MS);
        // The same less the hour of the break on each of the five days it falls in.
        assert_eq!(hours("GC=F"), 115 * HOUR_MS);
        // Sunday 20:00 to 24:00, four days of 17h35m, and Friday's 13h35m.
        assert_eq!(
            hours("ZC=F"),
            4 * HOUR_MS + 4 * (17 * HOUR_MS + 35 * MINUTE_MS) + 13 * HOUR_MS + 35 * MINUTE_MS
        );
    }

    #[test]
    fn a_grains_price_is_in_cents_but_meal_is_in_dollars() {
        let currency = |symbol| find(symbol).map(|contract| contract.currency);
        assert_eq!(currency("ZC=F"), Some("USX"));
        assert_eq!(currency("ZL=F"), Some("USX"));
        assert_eq!(currency("ZM=F"), Some("USD"));
        assert_eq!(currency("ES=F"), Some("USD"));
        let corn = find("ZC=F").expect("corn");
        assert!(corn.is_described_by(Some("FUTURE"), Some("USX")));
        assert!(!corn.is_described_by(Some("FUTURE"), Some("USD")));
    }
}
