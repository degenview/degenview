//! CME Group futures (CME, CBOT, NYMEX, COMEX) as Interactive Brokers lists them: the products
//! charted, how an id names one, and which contract month is the front one on a day.
//!
//! An id is TradingView's: `ES1!` is the front month, rolled here, and `ESZ2026` the December 2026
//! contract (month code and a four digit year). The source's program lists the months themselves
//! (`ports::gateway::Gateway::futures`); what rolls when is decided here, so that the history of
//! `ES1!` is cut the same way for every page.
//!
//! The front month on a day is the first listed month of the product's cycle whose last front day
//! is not past. When each product leaves a month ([`Roll`]) and which months it takes (its cycle)
//! follow TradingView's `1!` charts, read on its daily bars in December 2026. The series is not
//! adjusted at a roll: each day shows the contract that was in front then.

use super::bucket::Grid;
use super::contract::{Contract, ContractKind};
use super::emblem::Mark;
use super::session::is_trading_day;
use crate::DataSource;
use crate::calendar::{civil_from_days, days_from_civil};

/// What the source calls the front month of a product, after its root.
const CONTINUOUS: &str = "1!";
/// The letter of each month, January first.
const MONTH_CODES: &str = "FGHJKMNQUVXZ";
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// When a product leaves its front month: the next one is in front from this many sessions
/// before the anchor day, or from the first session on it for zero.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Roll {
    /// Anchored on the last trading day.
    BeforeExpiry(u8),
    /// Anchored on the first day of the contract month, for contracts that go to delivery.
    BeforeDeliveryMonth(u8),
}

/// One product.
#[derive(Debug, PartialEq)]
pub struct Product {
    /// The front month's market: its id is `ES1!`.
    pub contract: Contract,
    /// The exchange's ticker, `ES`.
    pub root: &'static str,
    /// The exchange as the program names it: `CME`, `CBOT`, `NYMEX` or `COMEX`.
    pub exchange: &'static str,
    /// The program's symbol, which for currency futures is the currency (`EUR` for `6E`).
    pub ib_symbol: &'static str,
    /// The program's multiplier, where two products share a symbol (`SI` and `SIL`).
    pub ib_multiplier: Option<&'static str>,
    /// The month letters of the contracts that are traded: the chart's roll skips the others.
    pub cycle: &'static str,
    pub roll: Roll,
    /// What stands for it beside its name; `None` for a market with no mark to draw (a grain).
    pub mark: Option<Mark>,
}

/// Which contract of a product an id names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Term {
    Continuous,
    Month(Month),
}

/// A contract month.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Month {
    pub year: u16,
    /// January is 1.
    pub month: u8,
}

/// A contract month the program lists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Listed {
    pub month: Month,
    /// The last trading day, in days since 1970-01-01.
    pub last_trade_day: i64,
}

/// The days a month is the front one, both ends counted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Segment {
    pub listed: Listed,
    pub first_day: i64,
    pub last_day: i64,
}

impl Month {
    pub fn code(self) -> char {
        MONTH_CODES
            .chars()
            .nth(usize::from(self.month.saturating_sub(1)))
            .unwrap_or('?')
    }

    /// `Dec 2026`.
    pub fn label(self) -> String {
        let name = MONTHS
            .get(usize::from(self.month.saturating_sub(1)))
            .unwrap_or(&"?");
        format!("{name} {}", self.year)
    }

    fn from_code(code: char, year: u16) -> Option<Self> {
        let index = MONTH_CODES.find(code)?;
        Some(Self {
            year,
            month: index as u8 + 1,
        })
    }
}

impl Product {
    pub fn continuous_id(&self) -> &'static str {
        self.contract.symbol
    }

    /// The id of one of its months: `ESZ2026`.
    pub fn month_id(&self, month: Month) -> String {
        format!("{}{}{}", self.root, month.code(), month.year)
    }

    /// The last day `listed` is in front.
    pub fn last_front_day(&self, listed: Listed) -> i64 {
        let (anchor, sessions) = match self.roll {
            Roll::BeforeExpiry(sessions) => (listed.last_trade_day, sessions),
            Roll::BeforeDeliveryMonth(sessions) => {
                let month = listed.month;
                let first = days_from_civil(month.year.into(), month.month.into(), 1);
                (first, sessions)
            }
        };
        // The first day the next month is in front, one past the answer.
        let mut next_first = anchor;
        while !is_trading_day(next_first) {
            next_first += 1;
        }
        for _ in 0..sessions {
            next_first -= 1;
            while !is_trading_day(next_first) {
                next_first -= 1;
            }
        }
        next_first.min(listed.last_trade_day) - 1
    }

    /// The first day `listed` is in front: the one after the cycle's month before it left. That
    /// month's expiry is taken to be as far before this one's as the months are apart.
    fn first_front_day(&self, listed: Listed) -> i64 {
        let mut month = listed.month;
        let mut apart = 0;
        loop {
            apart += 1;
            month = match month.month {
                1 => Month {
                    year: month.year - 1,
                    month: 12,
                },
                number => Month {
                    month: number - 1,
                    ..month
                },
            };
            if self.cycle.contains(month.code()) {
                break;
            }
        }
        let before = Listed {
            month,
            last_trade_day: listed.last_trade_day - apart * 61 / 2,
        };
        self.last_front_day(before) + 1
    }

    /// The months of `listed` that take a turn in front, oldest first, with the days of each.
    /// The first one's days begin where it took over, not with its listing.
    pub fn segments(&self, listed: &[Listed]) -> Vec<Segment> {
        let mut months: Vec<Listed> = listed
            .iter()
            .copied()
            .filter(|listed| self.cycle.contains(listed.month.code()))
            .collect();
        months.sort_by_key(|listed| listed.month);
        months.dedup_by_key(|listed| listed.month);
        let mut first_day = months
            .first()
            .map_or(i64::MIN, |listed| self.first_front_day(*listed));
        let mut segments = Vec::with_capacity(months.len());
        for listed in months {
            let last_day = self.last_front_day(listed);
            if last_day < first_day {
                continue;
            }
            segments.push(Segment {
                listed,
                first_day,
                last_day,
            });
            first_day = last_day + 1;
        }
        segments
    }
}

/// The product and contract `symbol` names: `ES1!` or `ESZ2026`, in any case.
pub fn parse(symbol: &str) -> Option<(&'static Product, Term)> {
    let symbol = symbol.trim().to_ascii_uppercase();
    if let Some(root) = symbol.strip_suffix(CONTINUOUS) {
        return Some((product(root)?, Term::Continuous));
    }
    let (head, year) = symbol.split_at_checked(symbol.len().checked_sub(4)?)?;
    let year: u16 = year
        .parse()
        .ok()
        .filter(|year| (2000..2100).contains(year))?;
    let mut head = head.chars();
    let code = head.next_back()?;
    Some((
        product(head.as_str())?,
        Term::Month(Month::from_code(code, year)?),
    ))
}

fn product(root: &str) -> Option<&'static Product> {
    PRODUCTS.iter().find(|product| product.root == root)
}

/// Whether `symbol` names a contract month that is wholly past at `t_ms`: every product stops
/// trading a month in or before the month it is named for, so that one is shut for good.
pub fn month_is_over(symbol: &str, t_ms: i64) -> bool {
    let Some((_, Term::Month(month))) = parse(symbol) else {
        return false;
    };
    let (year, now, _) = civil_from_days(t_ms.div_euclid(86_400_000));
    (i64::from(month.year), i64::from(month.month)) < (year, now)
}

/// What a person typed as a future: a root (`ES`, `/ES`), `ES1!`, or a month with a year of one,
/// two or four digits (`ESZ6`, `ESZ26`, `ESZ2026`). A short year is the one nearest to
/// `this_year`.
pub fn typed(text: &str, this_year: u16) -> Option<(&'static Product, Option<Term>)> {
    let text = text.trim().to_ascii_uppercase();
    let text = text.strip_prefix('/').unwrap_or(&text);
    if let Some(found) = product(text) {
        return Some((found, None));
    }
    if let Some((found, term)) = parse(text) {
        return Some((found, Some(term)));
    }
    let digits = text.len() - text.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if !(1..=2).contains(&digits) {
        return None;
    }
    let (head, short) = text.split_at_checked(text.len() - digits)?;
    let short: u16 = short.parse().ok()?;
    let step = if digits == 1 { 10 } else { 100 };
    // The year ending in those digits, from a year back to the next ones.
    let mut year = this_year - this_year % step + short;
    if year + 1 < this_year {
        year += step;
    }
    let mut head = head.chars();
    let code = head.next_back()?;
    Some((
        product(head.as_str())?,
        Some(Term::Month(Month::from_code(code, year)?)),
    ))
}

macro_rules! product {
    ($root:literal, $name:literal, $aliases:expr, $exchange:literal, $ib:literal, $ib_mult:expr,
     $currency:literal, $decimals:literal, $tick:expr, $multiplier:expr, $grid:ident,
     $cycle:literal, $roll:ident($lead:literal), $mark:expr) => {
        Product {
            contract: Contract {
                source: DataSource::Ibkr,
                symbol: concat!($root, "1!"),
                name: $name,
                aliases: $aliases,
                kind: ContractKind::Future,
                currency: $currency,
                in_points: false,
                multiplier: $multiplier,
                decimals: $decimals,
                grid: Grid::$grid,
                has_daily_volume: true,
                tick: $tick,
                steps_per_point: None,
                // As late as the account's subscription says, which the app is not told.
                delay: None,
            },
            root: $root,
            exchange: $exchange,
            ib_symbol: $ib,
            ib_multiplier: $ib_mult,
            cycle: $cycle,
            roll: Roll::$roll($lead),
            mark: $mark,
        }
    };
}

/// The products, by CME's sector order. Tick sizes and multipliers are the exchange's contract
/// specifications. Livestock (other hours) and crypto futures (now around the clock) are left out.
pub static PRODUCTS: [Product; 36] = [
    product!(
        "ES",
        "E-mini S&P 500 Futures",
        &[],
        "CME",
        "ES",
        None,
        "USD",
        2,
        0.25,
        50.0,
        Globex,
        "HMUZ",
        BeforeExpiry(3),
        Some(Mark::Index("500"))
    ),
    product!(
        "NQ",
        "E-mini Nasdaq 100 Futures",
        &[],
        "CME",
        "NQ",
        None,
        "USD",
        2,
        0.25,
        20.0,
        Globex,
        "HMUZ",
        BeforeExpiry(3),
        Some(Mark::Index("100"))
    ),
    product!(
        "YM",
        "E-mini Dow Futures",
        &[],
        "CBOT",
        "YM",
        None,
        "USD",
        0,
        1.0,
        5.0,
        Globex,
        "HMUZ",
        BeforeExpiry(3),
        Some(Mark::Index("30"))
    ),
    product!(
        "RTY",
        "E-mini Russell 2000 Futures",
        &[],
        "CME",
        "RTY",
        None,
        "USD",
        1,
        0.1,
        50.0,
        Globex,
        "HMUZ",
        BeforeExpiry(2),
        Some(Mark::Index("2000"))
    ),
    product!(
        "MES",
        "Micro E-mini S&P 500 Futures",
        &[],
        "CME",
        "MES",
        None,
        "USD",
        2,
        0.25,
        5.0,
        Globex,
        "HMUZ",
        BeforeExpiry(3),
        Some(Mark::Index("500"))
    ),
    product!(
        "MNQ",
        "Micro E-mini Nasdaq 100 Futures",
        &[],
        "CME",
        "MNQ",
        None,
        "USD",
        2,
        0.25,
        2.0,
        Globex,
        "HMUZ",
        BeforeExpiry(3),
        Some(Mark::Index("100"))
    ),
    product!(
        "MYM",
        "Micro E-mini Dow Futures",
        &[],
        "CBOT",
        "MYM",
        None,
        "USD",
        0,
        1.0,
        0.5,
        Globex,
        "HMUZ",
        BeforeExpiry(3),
        Some(Mark::Index("30"))
    ),
    product!(
        "M2K",
        "Micro E-mini Russell 2000 Futures",
        &[],
        "CME",
        "M2K",
        None,
        "USD",
        1,
        0.1,
        5.0,
        Globex,
        "HMUZ",
        BeforeExpiry(2),
        Some(Mark::Index("2000"))
    ),
    product!(
        "ZT",
        "2-Year T-Note Futures",
        &[],
        "CBOT",
        "ZT",
        None,
        "USD",
        5,
        1.0 / 256.0,
        2_000.0,
        Globex,
        "HMUZ",
        BeforeDeliveryMonth(2),
        None
    ),
    product!(
        "ZF",
        "5-Year T-Note Futures",
        &[],
        "CBOT",
        "ZF",
        None,
        "USD",
        5,
        1.0 / 128.0,
        1_000.0,
        Globex,
        "HMUZ",
        BeforeDeliveryMonth(2),
        None
    ),
    product!(
        "ZN",
        "10-Year T-Note Futures",
        &[],
        "CBOT",
        "ZN",
        None,
        "USD",
        5,
        1.0 / 64.0,
        1_000.0,
        Globex,
        "HMUZ",
        BeforeDeliveryMonth(2),
        None
    ),
    product!(
        "ZB",
        "30-Year T-Bond Futures",
        &[],
        "CBOT",
        "ZB",
        None,
        "USD",
        5,
        1.0 / 32.0,
        1_000.0,
        Globex,
        "HMUZ",
        BeforeDeliveryMonth(2),
        None
    ),
    product!(
        "GC",
        "Gold Futures",
        &["GOLD"],
        "COMEX",
        "GC",
        None,
        "USD",
        1,
        0.1,
        100.0,
        Globex,
        "GJMQZ",
        BeforeDeliveryMonth(2),
        Some(Mark::Metal("Au"))
    ),
    product!(
        "MGC",
        "Micro Gold Futures",
        &["GOLD"],
        "COMEX",
        "MGC",
        None,
        "USD",
        1,
        0.1,
        10.0,
        Globex,
        "GJMQZ",
        BeforeDeliveryMonth(2),
        Some(Mark::Metal("Au"))
    ),
    product!(
        "SI",
        "Silver Futures",
        &["SILVER"],
        "COMEX",
        "SI",
        Some("5000"),
        "USD",
        3,
        0.005,
        5_000.0,
        Globex,
        "HKNUZ",
        BeforeDeliveryMonth(2),
        Some(Mark::Metal("Ag"))
    ),
    product!(
        "SIL",
        "Micro Silver Futures",
        &["SILVER"],
        "COMEX",
        "SI",
        Some("1000"),
        "USD",
        3,
        0.005,
        1_000.0,
        Globex,
        "HKNUZ",
        BeforeDeliveryMonth(2),
        Some(Mark::Metal("Ag"))
    ),
    product!(
        "HG",
        "Copper Futures",
        &["COPPER"],
        "COMEX",
        "HG",
        None,
        "USD",
        4,
        0.0005,
        25_000.0,
        Globex,
        "HKNUZ",
        BeforeDeliveryMonth(2),
        Some(Mark::Metal("Cu"))
    ),
    product!(
        "PL",
        "Platinum Futures",
        &["PLATINUM"],
        "NYMEX",
        "PL",
        None,
        "USD",
        1,
        0.1,
        50.0,
        Globex,
        "FJNV",
        BeforeDeliveryMonth(3),
        Some(Mark::Metal("Pt"))
    ),
    product!(
        "PA",
        "Palladium Futures",
        &["PALLADIUM"],
        "NYMEX",
        "PA",
        None,
        "USD",
        1,
        0.5,
        100.0,
        Globex,
        "HMUZ",
        BeforeDeliveryMonth(0),
        Some(Mark::Metal("Pd"))
    ),
    product!(
        "CL",
        "WTI Crude Oil Futures",
        &["WTI", "CRUDE"],
        "NYMEX",
        "CL",
        None,
        "USD",
        2,
        0.01,
        1_000.0,
        Globex,
        "FGHJKMNQUVXZ",
        BeforeExpiry(2),
        Some(Mark::Energy)
    ),
    product!(
        "MCL",
        "Micro WTI Crude Oil Futures",
        &["WTI", "CRUDE"],
        "NYMEX",
        "MCL",
        None,
        "USD",
        2,
        0.01,
        100.0,
        Globex,
        "FGHJKMNQUVXZ",
        BeforeExpiry(1),
        Some(Mark::Energy)
    ),
    product!(
        "BZ",
        "Brent Crude Oil Futures",
        &["BRENT"],
        "NYMEX",
        "BZ",
        None,
        "USD",
        2,
        0.01,
        1_000.0,
        Globex,
        "FGHJKMNQUVXZ",
        BeforeExpiry(2),
        Some(Mark::Energy)
    ),
    product!(
        "NG",
        "Natural Gas Futures",
        &["NATGAS"],
        "NYMEX",
        "NG",
        None,
        "USD",
        3,
        0.001,
        10_000.0,
        Globex,
        "FGHJKMNQUVXZ",
        BeforeExpiry(0),
        Some(Mark::Energy)
    ),
    product!(
        "HO",
        "Heating Oil Futures",
        &[],
        "NYMEX",
        "HO",
        None,
        "USD",
        4,
        0.0001,
        42_000.0,
        Globex,
        "FGHJKMNQUVXZ",
        BeforeExpiry(11),
        Some(Mark::Energy)
    ),
    product!(
        "RB",
        "RBOB Gasoline Futures",
        &["GASOLINE"],
        "NYMEX",
        "RB",
        None,
        "USD",
        4,
        0.0001,
        42_000.0,
        Globex,
        "FGHJKMNQUVXZ",
        BeforeExpiry(11),
        Some(Mark::Energy)
    ),
    product!(
        "ZC",
        "Corn Futures",
        &["CORN"],
        "CBOT",
        "ZC",
        None,
        "USX",
        2,
        0.25,
        5_000.0,
        Grains,
        "HKNUZ",
        BeforeExpiry(10),
        None
    ),
    product!(
        "ZW",
        "Chicago Wheat Futures",
        &["WHEAT"],
        "CBOT",
        "ZW",
        None,
        "USX",
        2,
        0.25,
        5_000.0,
        Grains,
        "HKNUZ",
        BeforeDeliveryMonth(10),
        None
    ),
    product!(
        "KE",
        "KC Hard Red Wheat Futures",
        &["KCWHEAT"],
        "CBOT",
        "KE",
        None,
        "USX",
        2,
        0.25,
        5_000.0,
        Grains,
        "HKNUZ",
        BeforeDeliveryMonth(10),
        None
    ),
    product!(
        "ZS",
        "Soybean Futures",
        &["SOYBEANS"],
        "CBOT",
        "ZS",
        None,
        "USX",
        2,
        0.25,
        5_000.0,
        Grains,
        "FHKNX",
        BeforeDeliveryMonth(10),
        None
    ),
    product!(
        "ZM",
        "Soybean Meal Futures",
        &["SOYMEAL"],
        "CBOT",
        "ZM",
        None,
        "USD",
        1,
        0.1,
        100.0,
        Grains,
        "FHKNZ",
        BeforeDeliveryMonth(10),
        None
    ),
    product!(
        "ZL",
        "Soybean Oil Futures",
        &["SOYOIL"],
        "CBOT",
        "ZL",
        None,
        "USX",
        2,
        0.01,
        60_000.0,
        Grains,
        "FHKNZ",
        BeforeExpiry(16),
        None
    ),
    product!(
        "6E",
        "Euro FX Futures",
        &["EUR"],
        "CME",
        "EUR",
        None,
        "USD",
        5,
        0.00005,
        125_000.0,
        Globex,
        "HMUZ",
        BeforeExpiry(1),
        Some(Mark::Currency("EUR"))
    ),
    product!(
        "6B",
        "British Pound Futures",
        &["GBP"],
        "CME",
        "GBP",
        None,
        "USD",
        4,
        0.0001,
        62_500.0,
        Globex,
        "HMUZ",
        BeforeExpiry(1),
        Some(Mark::Currency("GBP"))
    ),
    product!(
        "6J",
        "Japanese Yen Futures",
        &["JPY", "YEN"],
        "CME",
        "JPY",
        None,
        "USD",
        7,
        0.000_000_5,
        12_500_000.0,
        Globex,
        "HMUZ",
        BeforeExpiry(1),
        Some(Mark::Currency("JPY"))
    ),
    product!(
        "6A",
        "Australian Dollar Futures",
        &["AUD"],
        "CME",
        "AUD",
        None,
        "USD",
        5,
        0.00005,
        100_000.0,
        Globex,
        "HMUZ",
        BeforeExpiry(1),
        Some(Mark::Currency("AUD"))
    ),
    product!(
        "6C",
        "Canadian Dollar Futures",
        &["CAD"],
        "CME",
        "CAD",
        None,
        "USD",
        5,
        0.00005,
        100_000.0,
        Globex,
        "HMUZ",
        BeforeExpiry(1),
        Some(Mark::Currency("CAD"))
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::days_from_civil;

    fn listed(year: u16, month: u8, last: (i64, i64, i64)) -> Listed {
        Listed {
            month: Month { year, month },
            last_trade_day: days_from_civil(last.0, last.1, last.2),
        }
    }

    fn dated(symbol: &str) -> (&'static str, u16, u8) {
        match parse(symbol) {
            Some((product, Term::Month(month))) => (product.root, month.year, month.month),
            other => panic!("{symbol}: {other:?}"),
        }
    }

    #[test]
    fn an_id_is_the_front_month_or_a_month_of_a_listed_product() {
        for product in &PRODUCTS {
            let (found, term) = parse(product.continuous_id()).expect("continuous");
            assert_eq!((found.root, term), (product.root, Term::Continuous));
            let month = Month {
                year: 2026,
                month: 12,
            };
            let (found, term) = parse(&product.month_id(month)).expect("dated");
            assert_eq!((found.root, term), (product.root, Term::Month(month)));
            assert!(product.cycle.chars().all(|c| MONTH_CODES.contains(c)));
        }
        assert_eq!(dated("esz2026"), ("ES", 2026, 12));
        assert_eq!(dated("6EH2027"), ("6E", 2027, 3));
        for other in [
            "ES", "ES=F", "AAPL", "ESZ26", "XX1!", "ZZZ2026", "BRK.B", "ES2!", "é2026",
        ] {
            assert_eq!(parse(other), None, "{other}");
        }
    }

    #[test]
    fn what_a_person_types_names_a_product_and_maybe_a_month() {
        let typed = |text| typed(text, 2026).map(|(product, term)| (product.root, term));
        let december = |year| Some(Term::Month(Month { year, month: 12 }));
        assert_eq!(typed("/es"), Some(("ES", None)));
        assert_eq!(typed("ES1!"), Some(("ES", Some(Term::Continuous))));
        assert_eq!(typed("ESZ6"), Some(("ES", december(2026))));
        assert_eq!(typed("ESZ26"), Some(("ES", december(2026))));
        assert_eq!(typed("ESZ2027"), Some(("ES", december(2027))));
        // A digit that is past names the next decade's.
        assert_eq!(typed("ESZ3"), Some(("ES", december(2033))));
        assert_eq!(typed("AAPL"), None);
        assert_eq!(typed("ES123"), None);
    }

    #[test]
    fn a_futures_base_is_never_its_roots_share_ticker() {
        // `ZM` alone is Zoom: its logo, its name on alerts.
        for id in ["ZM1!", "ZMZ2026", "ES1!"] {
            assert_eq!(DataSource::Ibkr.base_asset(id), id);
        }
    }

    /// The first session TradingView's `1!` chart showed the next month, read on its daily bars.
    #[test]
    fn a_month_is_left_on_the_day_tradingview_leaves_it() {
        for (root, month, expiry, first_day_of_next) in [
            ("RTY", (2026, 12), (2026, 12, 18), (2026, 12, 16)),
            ("MCL", (2026, 12), (2026, 11, 19), (2026, 11, 18)),
            ("BZ", (2027, 1), (2026, 12, 1), (2026, 11, 27)),
            ("ZC", (2026, 9), (2026, 9, 14), (2026, 8, 28)),
            ("ZW", (2026, 12), (2026, 12, 14), (2026, 11, 16)),
            ("KE", (2026, 12), (2026, 12, 14), (2026, 11, 16)),
            ("ZM", (2026, 7), (2026, 7, 14), (2026, 6, 16)),
            ("ZL", (2026, 7), (2026, 7, 14), (2026, 6, 18)),
        ] {
            let (product, _) = parse(&format!("{root}1!")).expect("a product");
            let last = product.last_front_day(listed(month.0, month.1, expiry));
            let next = (last + 1..)
                .find(|day| is_trading_day(*day))
                .expect("a session");
            let (y, m, d) = first_day_of_next;
            assert_eq!(next, days_from_civil(y, m, d), "{root}");
        }
    }

    #[test]
    fn an_index_future_rolls_three_sessions_before_it_expires() {
        let (es, _) = parse("ES1!").unwrap();
        let chain = [
            listed(2026, 12, (2026, 12, 18)),
            listed(2026, 9, (2026, 9, 18)),
        ];
        let segments = es.segments(&chain);
        assert_eq!(segments[0].listed.month.month, 9);
        // The oldest listed one is in front from June's roll, not from its listing.
        let june_roll = days_from_civil(2026, 6, 15);
        assert!((segments[0].first_day - june_roll).abs() <= 3);
        assert_eq!(segments[0].last_day, days_from_civil(2026, 9, 14));
        assert_eq!(segments[1].first_day, days_from_civil(2026, 9, 15));
        // Juneteenth is no session: March 2026's June contract expired on the 18th.
        let june = es.last_front_day(listed(2026, 6, (2026, 6, 18)));
        assert_eq!(june, days_from_civil(2026, 6, 14));
    }

    #[test]
    fn a_delivered_future_leaves_before_the_contract_month_and_skips_months_not_traded() {
        let (gold, _) = parse("GC1!").unwrap();
        let chain = [
            listed(2026, 8, (2026, 8, 27)),
            // October is no month of the front chart's cycle.
            listed(2026, 10, (2026, 10, 28)),
            listed(2026, 12, (2026, 12, 29)),
        ];
        let segments = gold.segments(&chain);
        let months: Vec<u8> = segments.iter().map(|s| s.listed.month.month).collect();
        assert_eq!(months, [8, 12]);
        assert_eq!(segments[0].last_day, days_from_civil(2026, 7, 29));
        assert_eq!(segments[1].last_day, days_from_civil(2026, 11, 26));
    }

    #[test]
    fn an_energy_future_keeps_its_contract_until_near_expiry_the_month_before() {
        let (oil, _) = parse("CL1!").unwrap();
        let chain = [listed(2027, 1, (2026, 12, 21))];
        assert_eq!(
            oil.segments(&chain)[0].last_day,
            days_from_civil(2026, 12, 16)
        );
    }
}
