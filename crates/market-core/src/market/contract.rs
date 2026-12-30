//! The futures and currency pairs Yahoo charts, and the index futures Vietcap charts. A fixed
//! list, as [`index`](super::index)'s is, so that every answer about one (its name, the places it
//! is quoted in, whether it has volume, that it is no share) comes from the symbol alone, with no
//! request.
//!
//! Yahoo's `GC=F` is the front month of COMEX gold, rolled by Yahoo, and `EURUSD=X` a spot rate.
//! All trade from Sunday evening to Friday evening and name a trading day by the date it closes
//! on, opening it the evening before, so their days, weeks and months are the forex ones. Where
//! intraday bars are cut and when each trades is its [`Grid`]: a pair's from 17:00 New York, a
//! metal's, energy, index or Treasury future's from 18:00, a grain's from 20:00 with most of the afternoon
//! shut. Yahoo lists many more (`ZO=F`, `LE=F`, `DX-Y.NYB`); those keep other hours or are too
//! thin to chart and are not here.
//!
//! Vietcap's `VN30F1M` is the front month of HNX's VN30 index future, rolled by Vietcap, and
//! likewise the next month (`F2M`) and the two quarter ends after it (`F1Q`, `F2Q`), for the
//! VN30 and the VN100. They keep the hours of Vietcap's other markets, not the forex trading day,
//! and their prices are index points.

use std::time::Duration;

use super::bucket::{Grid, VIETNAM_ZONE};
use super::cme;
use super::search_text::normalize;
use super::session::forex;
use crate::DataSource;

/// What a contract is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContractKind {
    /// A futures contract: Yahoo's `instrumentType` is `FUTURE`, or `ALTSYMBOL` for `CL=F`.
    Future,
    /// A currency pair: `CURRENCY`.
    Currency,
}

/// One market, as its source names it.
#[derive(Debug, PartialEq)]
pub struct Contract {
    /// Who charts it: Yahoo or Vietcap.
    pub source: DataSource,
    /// The source's id: `GC=F`, `VN30F1M`.
    pub symbol: &'static str,
    pub name: &'static str,
    /// Other tickers people type for it (`GOLD`, TradingView's `EURUSD`).
    pub aliases: &'static [&'static str],
    pub kind: ContractKind,
    /// What its prices are in, as Yahoo's chart `currency` says: a pair's second currency. For
    /// one quoted [in points](Self::in_points), what a point is paid in.
    pub currency: &'static str,
    /// Whether its price is an index's level, written as a bare number, and not a sum of money.
    pub in_points: bool,
    /// The contract's size: what one whole point of the price is worth on it, in
    /// [`Self::currency`], so TradingView's `syminfo.pointvalue` (corn's 5,000 bushels: 5,000
    /// cents a cent). `1.0` for a currency pair, whose amount is the quantity.
    pub multiplier: f64,
    /// The decimal places its price is quoted in.
    pub decimals: u8,
    /// Where its bars are cut: [`Grid::Forex`] for a currency pair, [`Grid::Globex`] or
    /// [`Grid::Grains`] for a US future, which also say when it trades
    /// ([`Self::keeps_trading_day`]); Ho Chi Minh's clock for a Vietnamese one.
    pub grid: Grid,
    /// Whether its daily volume is the day's. Yahoo's is not for the grains: a day holds a few
    /// thousand contracts, where its half hours add up to more than a hundred thousand.
    pub has_daily_volume: bool,
    /// The smallest step between two of its prices: the exchange's tick, a pair's last quoted
    /// place. As TradingView's `syminfo.mintick`, read 2026-12-19, except Kansas wheat, which
    /// is the exchange's quarter cent where TradingView says an eighth. Vietnam's is HNX's tenth of a
    /// point.
    pub tick: f64,
    /// How many price steps make a point, where the step is a binary fraction (a Treasury's). Yahoo
    /// cuts such a quote short (`105.859` for a candle's `105.859375`): [`Self::on_step`] puts it
    /// back.
    pub steps_per_point: Option<u32>,
    /// How late Yahoo publishes it; `None` where it is current. Measured 2026-12-07 in the
    /// session: quotes and candles of every future were 602 seconds old or a little more (longer
    /// since the last trade of a quiet one), the currency pairs' a second.
    pub delay: Option<Duration>,
}

/// The delay of the futures.
const DELAYED: Option<Duration> = Some(Duration::from_secs(10 * 60));

/// The money a future priced in `currency` is counted in: dollars for one in US cents.
pub(super) fn money_of(currency: &'static str) -> &'static str {
    if currency == "USX" { "USD" } else { currency }
}

/// How many units of a future's `currency` make one of [`money_of`] it.
pub(super) fn units_per_money(currency: &str) -> f64 {
    if currency == "USX" { 100.0 } else { 1.0 }
}

const fn future(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    decimals: u8,
    tick: f64,
    multiplier: f64,
) -> Contract {
    Contract {
        source: DataSource::Yahoo,
        symbol,
        name,
        aliases,
        kind: ContractKind::Future,
        currency: "USD",
        in_points: false,
        multiplier,
        decimals,
        tick,
        grid: Grid::Globex,
        has_daily_volume: true,
        delay: DELAYED,
        steps_per_point: None,
    }
}

/// A US Treasury future. It trades in thirty-seconds of a point and parts of one, `steps_per_point`
/// in all, and is written to five places, which keeps every step apart.
const fn treasury(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    steps_per_point: u32,
    multiplier: f64,
) -> Contract {
    Contract {
        steps_per_point: Some(steps_per_point),
        ..future(
            symbol,
            name,
            aliases,
            5,
            1.0 / steps_per_point as f64,
            multiplier,
        )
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
    tick: f64,
    multiplier: f64,
) -> Contract {
    Contract {
        source: DataSource::Yahoo,
        symbol,
        name,
        aliases,
        kind: ContractKind::Future,
        currency,
        in_points: false,
        multiplier,
        decimals,
        tick,
        grid: Grid::Grains,
        has_daily_volume: false,
        delay: DELAYED,
        steps_per_point: None,
    }
}

const fn pair(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    currency: &'static str,
) -> Contract {
    Contract {
        source: DataSource::Yahoo,
        symbol,
        name,
        aliases,
        kind: ContractKind::Currency,
        currency,
        in_points: false,
        multiplier: 1.0,
        // Five places, three where the second currency is the yen: as OANDA and TradingView quote
        // them ([`DataSource::quoted_decimals`](crate::DataSource::quoted_decimals)).
        decimals: if matches!(currency.as_bytes(), b"JPY") {
            3
        } else {
            5
        },
        tick: if matches!(currency.as_bytes(), b"JPY") {
            0.001
        } else {
            0.000_01
        },
        grid: Grid::Forex,
        has_daily_volume: false,
        delay: None,
        steps_per_point: None,
    }
}

/// One of HNX's index futures as Vietcap rolls it: quoted in points to one place, each point
/// worth 100,000 dong a contract (both the VN30's and the VN100's).
const fn vietnam_future(symbol: &'static str, name: &'static str) -> Contract {
    Contract {
        source: DataSource::Vci,
        symbol,
        name,
        aliases: &[],
        kind: ContractKind::Future,
        currency: "VND",
        in_points: true,
        multiplier: 100_000.0,
        decimals: 1,
        tick: 0.1,
        grid: Grid::Zoned(&VIETNAM_ZONE),
        has_daily_volume: true,
        delay: None,
        steps_per_point: None,
    }
}

/// Yahoo's: measured 2026-12-06, the Treasuries and the crosses 2026-12-07: each answers a chart with its `instrumentType` and `currency` as above,
/// bars of 1 minute to a day from Sunday 18:00 New York to Friday 17:00 (futures send an empty row
/// for the hour of the break, which no bar is made of), and a quote.
/// Vietcap's: measured 2026-12-19, each answers minute, hour and day bars.
pub const CONTRACTS: [Contract; 58] = [
    future("GC=F", "Gold", &["GC", "GOLD"], 2, 0.1, 100.0),
    future("SI=F", "Silver", &["SI", "SILVER"], 3, 0.005, 5_000.0),
    future(
        "CL=F",
        "WTI Crude Oil",
        &["CL", "WTI", "USOIL"],
        2,
        0.01,
        1_000.0,
    ),
    future(
        "BZ=F",
        "Brent Crude Oil",
        &["BZ", "BRENT", "UKOIL"],
        2,
        0.01,
        1_000.0,
    ),
    future("NG=F", "Natural Gas", &["NG", "NATGAS"], 3, 0.001, 10_000.0),
    future("HG=F", "Copper", &["HG", "COPPER"], 4, 0.0005, 25_000.0),
    future("PL=F", "Platinum", &["PL", "PLATINUM"], 2, 0.1, 50.0),
    future("PA=F", "Palladium", &["PA", "PALLADIUM"], 2, 0.5, 100.0),
    future("ES=F", "E-mini S&P 500", &["ES"], 2, 0.25, 50.0),
    future("NQ=F", "E-mini Nasdaq 100", &["NQ"], 2, 0.25, 20.0),
    future("YM=F", "E-mini Dow", &["YM"], 0, 1.0, 5.0),
    future("RTY=F", "E-mini Russell 2000", &["RTY"], 1, 0.1, 50.0),
    treasury("ZT=F", "2-Year Treasury Note", &["ZT"], 256, 2_000.0),
    treasury("ZF=F", "5-Year Treasury Note", &["ZF"], 128, 1_000.0),
    treasury("ZN=F", "10-Year Treasury Note", &["ZN"], 64, 1_000.0),
    treasury("ZB=F", "30-Year Treasury Bond", &["ZB"], 32, 1_000.0),
    grain("ZC=F", "Corn", &["ZC", "CORN"], "USX", 2, 0.25, 5_000.0),
    grain(
        "ZW=F",
        "Chicago Wheat",
        &["ZW", "WHEAT"],
        "USX",
        2,
        0.25,
        5_000.0,
    ),
    grain(
        "KE=F",
        "KC Hard Red Wheat",
        &["KE", "KCWHEAT"],
        "USX",
        2,
        0.25,
        5_000.0,
    ),
    grain(
        "ZS=F",
        "Soybeans",
        &["ZS", "SOYBEANS"],
        "USX",
        2,
        0.25,
        5_000.0,
    ),
    grain(
        "ZM=F",
        "Soybean Meal",
        &["ZM", "SOYMEAL"],
        "USD",
        1,
        0.1,
        100.0,
    ),
    grain(
        "ZL=F",
        "Soybean Oil",
        &["ZL", "SOYOIL"],
        "USX",
        2,
        0.01,
        60_000.0,
    ),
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
    pair("EURCHF=X", "Euro / Swiss Franc", &["EURCHF"], "CHF"),
    pair("EURAUD=X", "Euro / Australian Dollar", &["EURAUD"], "AUD"),
    pair("EURCAD=X", "Euro / Canadian Dollar", &["EURCAD"], "CAD"),
    pair("EURNZD=X", "Euro / New Zealand Dollar", &["EURNZD"], "NZD"),
    pair(
        "GBPJPY=X",
        "British Pound / Japanese Yen",
        &["GBPJPY"],
        "JPY",
    ),
    pair(
        "GBPCHF=X",
        "British Pound / Swiss Franc",
        &["GBPCHF"],
        "CHF",
    ),
    pair(
        "GBPAUD=X",
        "British Pound / Australian Dollar",
        &["GBPAUD"],
        "AUD",
    ),
    pair(
        "GBPCAD=X",
        "British Pound / Canadian Dollar",
        &["GBPCAD"],
        "CAD",
    ),
    pair(
        "GBPNZD=X",
        "British Pound / New Zealand Dollar",
        &["GBPNZD"],
        "NZD",
    ),
    pair(
        "AUDJPY=X",
        "Australian Dollar / Japanese Yen",
        &["AUDJPY"],
        "JPY",
    ),
    pair(
        "AUDCHF=X",
        "Australian Dollar / Swiss Franc",
        &["AUDCHF"],
        "CHF",
    ),
    pair(
        "AUDCAD=X",
        "Australian Dollar / Canadian Dollar",
        &["AUDCAD"],
        "CAD",
    ),
    pair(
        "AUDNZD=X",
        "Australian Dollar / New Zealand Dollar",
        &["AUDNZD"],
        "NZD",
    ),
    pair(
        "NZDJPY=X",
        "New Zealand Dollar / Japanese Yen",
        &["NZDJPY"],
        "JPY",
    ),
    pair(
        "NZDCHF=X",
        "New Zealand Dollar / Swiss Franc",
        &["NZDCHF"],
        "CHF",
    ),
    pair(
        "NZDCAD=X",
        "New Zealand Dollar / Canadian Dollar",
        &["NZDCAD"],
        "CAD",
    ),
    pair(
        "CADJPY=X",
        "Canadian Dollar / Japanese Yen",
        &["CADJPY"],
        "JPY",
    ),
    pair(
        "CADCHF=X",
        "Canadian Dollar / Swiss Franc",
        &["CADCHF"],
        "CHF",
    ),
    pair("CHFJPY=X", "Swiss Franc / Japanese Yen", &["CHFJPY"], "JPY"),
    vietnam_future("VN30F1M", "VN30 Futures, 1st month"),
    vietnam_future("VN30F2M", "VN30 Futures, 2nd month"),
    vietnam_future("VN30F1Q", "VN30 Futures, 1st quarter"),
    vietnam_future("VN30F2Q", "VN30 Futures, 2nd quarter"),
    vietnam_future("VN100F1M", "VN100 Futures, 1st month"),
    vietnam_future("VN100F2M", "VN100 Futures, 2nd month"),
    vietnam_future("VN100F1Q", "VN100 Futures, 1st quarter"),
    vietnam_future("VN100F2Q", "VN100 Futures, 2nd quarter"),
];

/// The contracts `source` charts, in the list's order. Interactive Brokers' are its CME Group
/// futures' front months ([`cme`]).
pub fn listed_by(source: DataSource) -> impl Iterator<Item = &'static Contract> {
    CONTRACTS
        .iter()
        .chain(cme::PRODUCTS.iter().map(|product| &product.contract))
        .filter(move |contract| contract.source == source)
}

/// The contract `source` calls `symbol`, in any case.
pub fn find(source: DataSource, symbol: &str) -> Option<&'static Contract> {
    let symbol = symbol.trim();
    // A dated month is its product's contract too.
    if source == DataSource::Ibkr {
        return cme::parse(symbol).map(|(product, _)| &product.contract);
    }
    listed_by(source).find(|contract| contract.symbol.eq_ignore_ascii_case(symbol))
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

    /// The price `value` stands for: the nearest step, where the steps are known
    /// ([`Self::steps_per_point`]), else `value` itself.
    pub fn on_step(&self, value: f64) -> f64 {
        self.steps_per_point.map_or(value, |steps| {
            (value * f64::from(steps)).round() / f64::from(steps)
        })
    }

    /// The price a person who typed `value` means. A Treasury's step takes more places than its
    /// prices are written in ([`Self::decimals`]), so a step shown rounded (`112.01562` for
    /// `112.015625`) stands for that step; any other `value` is itself.
    pub fn typed(&self, value: f64) -> f64 {
        let step = self.on_step(value);
        // Rounded either way, with room for what a float adds.
        let rounding = 0.5 / 10f64.powi(i32::from(self.decimals));
        if (step - value).abs() <= rounding * (1.0 + 1e-6) {
            step
        } else {
            value
        }
    }

    /// The money a contract's value is counted in: [`Self::currency`], but dollars for a price
    /// written in US cents.
    pub fn money(&self) -> &'static str {
        money_of(self.currency)
    }

    /// How many units of [`Self::currency`] make one of [`Self::money`].
    pub fn units_per_money(&self) -> f64 {
        units_per_money(self.currency)
    }

    /// Whether its day is the forex trading day, so that its grid says when it trades. A
    /// Vietnamese future's hours are its exchange's, as for its source's other markets.
    pub fn keeps_trading_day(&self) -> bool {
        !matches!(self.grid, Grid::Zoned(_))
    }

    /// Whether the market trades at `t_ms` ([`Grid::trades_at`]), for one that
    /// [keeps the trading day](Self::keeps_trading_day).
    pub fn trades_at(&self, t_ms: i64) -> bool {
        self.grid.trades_at(t_ms)
    }

    /// Where trading stops in the bar that opens at `opened_ms` and is followed by the one that
    /// opens at `next_ms`: `next_ms` where the market trades up to it, else the last moment in
    /// between at which the market shuts. A grain's hour that begins at 14:00 ends at 14:20, a
    /// day's last trade is at 14:20, and a week's is Friday's; none of them has a bar that runs
    /// to its bucket's end.
    pub fn bar_end_ms(&self, opened_ms: i64, next_ms: i64) -> i64 {
        // A market that trades up to the bucket's end, whatever it did before, has a bar to it.
        if self.trades_at(next_ms - 1) {
            return next_ms;
        }
        // The latest close is within the last week of the bar: every market rests at the weekend.
        let last_day = forex::trading_day(next_ms);
        let first_day = forex::trading_day(opened_ms).max(last_day - 8) - 1;
        (first_day..=last_day)
            .rev()
            .flat_map(|day| self.grid.session_stops_ms(day).rev())
            .find(|stop| {
                (opened_ms < *stop && *stop <= next_ms)
                    && self.trades_at(stop - 1)
                    && !self.trades_at(*stop)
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

/// The contracts of `source` that a search for `query` finds, in the list's order.
pub fn matching(source: DataSource, query: &str) -> impl Iterator<Item = &'static Contract> {
    let needle = normalize(query);
    listed_by(source).filter(move |contract| !needle.is_empty() && contract.is_found_by(&needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE_MS: i64 = 60_000;
    const HOUR_MS: i64 = 3_600_000;
    const DAY_MS: i64 = 86_400_000;

    /// Yahoo's, which most of these are about.
    fn find(symbol: &str) -> Option<&'static Contract> {
        super::find(DataSource::Yahoo, symbol)
    }

    fn matching(query: &str) -> impl Iterator<Item = &'static Contract> {
        super::matching(DataSource::Yahoo, query)
    }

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
        let yen = [
            "USDJPY=X", "EURJPY=X", "GBPJPY=X", "AUDJPY=X", "NZDJPY=X", "CADJPY=X", "CHFJPY=X",
        ];
        assert_eq!(found("yen"), yen);
        assert_eq!(found("treasury"), ["ZT=F", "ZF=F", "ZN=F", "ZB=F"]);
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
    fn every_two_of_the_eight_major_currencies_are_listed_once() {
        const MAJORS: [&str; 8] = ["USD", "EUR", "GBP", "JPY", "CHF", "AUD", "NZD", "CAD"];
        let pairs: Vec<&Contract> = CONTRACTS
            .iter()
            .filter(|contract| contract.kind == ContractKind::Currency)
            .collect();
        assert_eq!(pairs.len(), MAJORS.len() * (MAJORS.len() - 1) / 2);
        for (place, first) in MAJORS.iter().enumerate() {
            for second in &MAJORS[place + 1..] {
                let names = [format!("{first}{second}=X"), format!("{second}{first}=X")];
                let listed = names.iter().filter(|symbol| find(symbol).is_some()).count();
                assert_eq!(listed, 1, "{names:?}");
            }
        }
        for contract in pairs {
            // Priced in the second currency, under the ticker people type.
            assert_eq!(
                contract.currency,
                &contract.symbol[3..6],
                "{}",
                contract.symbol
            );
            assert_eq!(contract.aliases, [&contract.symbol[..6]]);
        }
    }

    #[test]
    fn a_treasurys_short_quote_is_put_back_on_its_step() {
        for (symbol, quoted, traded) in [
            ("ZT=F", 101.80078, 101.800_781_25),
            ("ZF=F", 104.23438, 104.234_375),
            ("ZN=F", 105.859, 105.859_375),
            ("ZB=F", 106.0, 106.0),
        ] {
            let contract = find(symbol).expect(symbol);
            assert_eq!(contract.on_step(quoted), traded, "{symbol}");
            assert_eq!(contract.on_step(traded), traded, "{symbol}");
            // Five places keep one step from the next.
            let step = 1.0 / f64::from(contract.steps_per_point.expect(symbol));
            assert!(step > 1e-5 && contract.decimals == 5, "{symbol}");
        }
        assert_eq!(find("GC=F").expect("gold").on_step(3783.3), 3783.3);
    }

    #[test]
    fn a_treasury_price_typed_as_it_is_written_is_its_step() {
        for (symbol, typed, meant) in [
            // 112 1/64, rounded down and up.
            ("ZN=F", 112.015_62, 112.015_625),
            ("ZN=F", 112.015_63, 112.015_625),
            ("ZN=F", 112.015_625, 112.015_625),
            ("ZF=F", 104.007_81, 104.007_812_5),
            ("ZT=F", 101.800_78, 101.800_781_25),
            // Not how a step is written.
            ("ZN=F", 112.0156, 112.0156),
            ("ZN=F", 112.015_61, 112.015_61),
            ("ZN=F", 112.015_64, 112.015_64),
            ("ZN=F", 112.01, 112.01),
            ("GC=F", 3783.33, 3783.33),
            // A sign or a size no price has changes nothing about the rule.
            ("ZN=F", -112.015_62, -112.015_625),
            ("ZN=F", f64::MAX, f64::MAX),
            ("ZN=F", f64::INFINITY, f64::INFINITY),
        ] {
            assert_eq!(
                find(symbol).expect(symbol).typed(typed),
                meant,
                "{symbol} {typed}"
            );
        }
        // Every step within a point comes back from its written form, on a high price too.
        for contract in CONTRACTS {
            let Some(steps) = contract.steps_per_point else {
                continue;
            };
            for step in 0..steps {
                let price = 199.0 + f64::from(step) / f64::from(steps);
                let written = format!("{price:.*}", usize::from(contract.decimals));
                let typed = contract.typed(written.parse().unwrap());
                assert_eq!(typed, price, "{} {written}", contract.symbol);
            }
        }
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
        let hours = |symbol: &str| find(symbol).expect(symbol).grid.open_week_ms();
        // Five days of twenty-four hours.
        assert_eq!(hours("EURUSD=X"), 120 * HOUR_MS);
        // The same less the hour of the break on each of the five days it falls in.
        assert_eq!(hours("GC=F"), 115 * HOUR_MS);
        // Five sessions of 12h45m and 4h50m.
        assert_eq!(hours("ZC=F"), 5 * (17 * HOUR_MS + 35 * MINUTE_MS));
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
