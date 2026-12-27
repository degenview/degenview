//! Yahoo Finance listings outside the US, named by suffix: shares and ETFs on supported
//! central-European exchanges, on the Toronto ones (`.TO` the TSX, `.V` TSX Venture) and on
//! Taiwan's (`.TW` the Taiwan Stock Exchange, `.TWO` the Taipei Exchange), shares and funds on the
//! Saudi Exchange (`.SR`, Tadawul), on the Bolsa de Valores de Colombia (`.CL`, `BVC`) and on the
//! National Stock Exchange of India (`.NS`, `NSE`).
//!
//! Each is one row of [`LISTINGS`]: what its prices are in, where its candles are cut and when its
//! exchange trades ([`schedule`]). A new market is a new row. An index calculated on an exchange
//! abroad has no suffix; its entry names the exchange (`index::IndexHours::Abroad`): [`NSE`],
//! [`TWSE`], [`TOKYO`] or [`HONG_KONG`].
//!
//! The Saudi Exchange cuts its buckets on the Riyadh clock (`Grid::Zoned`), Taiwan's exchanges,
//! Tokyo and Hong Kong on theirs, the National Stock Exchange on India's, the intraday ones from
//! its 09:15 open, and the Colombian one on Bogotá's, though its hours are New York's
//! ([`schedule::BVC`]). The Toronto exchanges keep New York's hours on their own calendar
//! (`Grid::Toronto`), which says when they trade. The European ones do not use the New York
//! session: we normalize Yahoo's daily stamps (the exchange's open) to UTC dates and use a weekday
//! UTC grid, and their intraday candles are cut on UTC.

use crate::Timeframe;
use crate::market::bucket::{
    BOGOTA_ZONE, Grid, HONG_KONG_ZONE, KOLKATA_ZONE, RIYADH_ZONE, TAIPEI_ZONE, TOKYO_ZONE,
};
use crate::market::euronext;
use crate::market::price_rules::{Bands, PriceRules};
use crate::market::schedule::{self, Clock, Schedule};
use std::time::Duration;

/// Which days a listing's session statistics count, and so what a screen says of them. Every
/// row names one, so a new market cannot take another's words by default.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionDays {
    /// The exchange's trading date, on Central European hours.
    CentralEurope,
    /// The regular session in Toronto.
    Toronto,
    /// The Saudi Exchange's trading date.
    Riyadh,
    /// The Colombian exchange's trading date.
    Bogota,
    /// The National Stock Exchange of India's trading date.
    Kolkata,
    /// The trading date of an exchange in Taipei, Tokyo or Hong Kong, whose session lies in one
    /// UTC date.
    EastAsia,
}

/// What becomes of the one more price, with no volume, that Yahoo stamps where a session shuts, in
/// an intraday answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClosingPrint {
    /// None is stamped.
    Absent,
    /// It closes the session's last candle.
    Closes,
    /// It is in no candle: the official closing price, which TradingView's intraday candles do
    /// not take either, and which Yahoo has for the newest day alone. Nor is any other row with no
    /// volume where the day has shut or pauses ([`Schedule::is_after_close`]): an index's value
    /// goes on being stamped into the lunch break. A row with volume there is a trade and stays.
    LeftOut,
}

/// A supported listing outside the US, read from its symbol.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Listing {
    /// What its prices are in.
    pub currency: &'static str,
    /// The exchange as TradingView names it, where the app knows it. One name can stand for
    /// several rows (`EURONEXT`), and then the ticker says which ([`suffix_for`]).
    pub exchange: Option<&'static str>,
    /// Where its days, weeks and intraday buckets are cut.
    pub grid: Grid,
    /// When its exchange trades; `None` where the grid's session says that.
    pub schedule: Option<&'static Schedule>,
    /// Whether its shares are charted, and not its ETFs alone.
    pub shares: bool,
    pub closing_print: ClosingPrint,
    /// The candle lengths Yahoo cuts where [`Self::grid`] does, shortest first, where they are not
    /// all it has (`DataSource::natives`).
    pub natives: Option<&'static [Timeframe]>,
    /// How late its prices are published (`DataSource::data_delay`); `None` where that was not
    /// looked into, or they are current.
    pub delay: Option<Duration>,
    /// What a day of it is in session statistics.
    pub days: SessionDays,
    /// The steps between the prices of an order.
    pub price_rules: PriceRules,
}

const fn minutes(count: u64) -> Option<Duration> {
    Some(Duration::from_secs(count * 60))
}

/// Paris, Amsterdam and Brussels, one exchange to TradingView.
///
/// The European delays are the longer of the two Yahoo states, both read 2026-12-27: its quotes'
/// `exchangeDataDelayedBy` (15 minutes for shares and ETFs alike, 0 for Amsterdam's) and its list
/// of exchanges (<https://help.yahoo.com/kb/SLN2310.html>: 15, Milan 20, Zurich 30).
const EURONEXT: Listing = Listing {
    currency: "EUR",
    exchange: Some("EURONEXT"),
    grid: Grid::WeekdayUtc,
    schedule: Some(&schedule::CENTRAL_EUROPE),
    shares: true,
    closing_print: ClosingPrint::LeftOut,
    natives: None,
    delay: minutes(15),
    days: SessionDays::CentralEurope,
    // By how often a share trades (RTS 11), which its symbol does not say.
    price_rules: PriceRules::Unknown,
};

const XETRA: Listing = Listing {
    exchange: Some("XETR"),
    ..EURONEXT
};

const MILAN: Listing = Listing {
    exchange: Some("MIL"),
    delay: minutes(20),
    ..EURONEXT
};

const MADRID: Listing = Listing {
    exchange: Some("BME"),
    ..EURONEXT
};

const VIENNA: Listing = Listing {
    exchange: Some("VIE"),
    natives: Some(&VIENNA_NATIVES),
    ..EURONEXT
};

const SWITZERLAND: Listing = Listing {
    currency: "CHF",
    exchange: Some("SIX"),
    delay: minutes(30),
    ..EURONEXT
};

/// Yahoo counts Vienna's candles from 08:55, so its half hour stamped 08:55 holds 09:00 to 09:25
/// and its quarter hours are as far off (measured 2026-12-27, `VOE.VI` and `EBS.VI`). Five minutes
/// is the longest length whose cuts are the clock's; the longer ones fold from it.
const VIENNA_NATIVES: [Timeframe; 3] = [Timeframe::MINUTE_1, Timeframe::MINUTE_5, Timeframe::DAY_1];

const TSX: Listing = Listing {
    currency: "CAD",
    exchange: Some("TSX"),
    grid: Grid::Toronto,
    schedule: None,
    shares: true,
    closing_print: ClosingPrint::Absent,
    natives: None,
    delay: None,
    days: SessionDays::Toronto,
    price_rules: PriceRules::Toronto,
};

const TSX_VENTURE: Listing = Listing {
    exchange: Some("TSXV"),
    ..TSX
};

const TADAWUL: Listing = Listing {
    currency: "SAR",
    exchange: Some("TADAWUL"),
    grid: Grid::Zoned(&RIYADH_ZONE),
    schedule: Some(&schedule::TADAWUL),
    shares: true,
    closing_print: ClosingPrint::Closes,
    natives: None,
    delay: None,
    days: SessionDays::Riyadh,
    price_rules: PriceRules::Saudi,
};

const BVC: Listing = Listing {
    currency: "COP",
    exchange: Some("BVC"),
    grid: Grid::Zoned(&BOGOTA_ZONE),
    schedule: Some(&schedule::BVC),
    shares: true,
    closing_print: ClosingPrint::Absent,
    natives: None,
    delay: None,
    days: SessionDays::Bogota,
    // No official table was found.
    price_rules: PriceRules::Unknown,
};

/// The National Stock Exchange of India, and the exchange of `^NSEI` and `^NSEBANK`.
pub(crate) const NSE: Listing = Listing {
    currency: "INR",
    exchange: Some("NSE"),
    grid: Grid::Zoned(&KOLKATA_ZONE),
    schedule: Some(&schedule::NSE),
    shares: true,
    closing_print: ClosingPrint::LeftOut,
    natives: None,
    delay: None,
    days: SessionDays::Kolkata,
    // Not looked into.
    price_rules: PriceRules::Unknown,
};

/// The Taiwan Stock Exchange, and the exchange of `^TWII`. The delay is the 20 minutes of Yahoo's
/// list of exchanges (<https://help.yahoo.com/kb/SLN2310.html>, read 2026-12-27).
pub(crate) const TWSE: Listing = Listing {
    currency: "TWD",
    exchange: Some("TWSE"),
    grid: Grid::Zoned(&TAIPEI_ZONE),
    schedule: Some(&schedule::TAIWAN),
    shares: true,
    closing_print: ClosingPrint::LeftOut,
    natives: None,
    delay: minutes(20),
    days: SessionDays::EastAsia,
    price_rules: PriceRules::Taiwan,
};

const TPEX: Listing = Listing {
    exchange: Some("TPEX"),
    ..TWSE
};

/// The exchange of `^N225`, with the 30 minutes Yahoo's list gives the Nikkei indices. No row of
/// [`LISTINGS`]: Yahoo's intraday rows of Tokyo's shares lack the first minutes of most days, the
/// opening price and often the day's high or low with them (measured 2026-12-27, `7203.T`).
pub(crate) const TOKYO: Listing = Listing {
    currency: "JPY",
    exchange: Some("TSE"),
    grid: Grid::Zoned(&TOKYO_ZONE),
    schedule: Some(&schedule::TOKYO),
    delay: minutes(30),
    price_rules: PriceRules::Unknown,
    ..TWSE
};

/// The exchange of `^HSI`, with the 15 minutes Yahoo's list gives the Hang Seng indices. No row of
/// [`LISTINGS`]: Yahoo's day of a share is one price with no volume on most half days, three a
/// year (measured 2026-12-27, `0700.HK` and `0005.HK`).
pub(crate) const HONG_KONG: Listing = Listing {
    currency: "HKD",
    exchange: Some("HKEX"),
    grid: Grid::Zoned(&HONG_KONG_ZONE),
    schedule: Some(&schedule::HONG_KONG),
    delay: minutes(15),
    price_rules: PriceRules::Unknown,
    ..TWSE
};

/// The supported suffixes and what each says of its market.
const LISTINGS: [(&str, Listing); 15] = [
    ("PA", EURONEXT),
    ("DE", XETRA),
    ("AS", EURONEXT),
    ("MI", MILAN),
    ("MC", MADRID),
    ("BR", EURONEXT),
    ("VI", VIENNA),
    ("SW", SWITZERLAND),
    ("TO", TSX),
    ("V", TSX_VENTURE),
    ("SR", TADAWUL),
    ("CL", BVC),
    ("NS", NSE),
    ("TW", TWSE),
    ("TWO", TPEX),
];

/// Index tickers TradingView lists under the name of an exchange above, beside its shares: the DAX,
/// MDAX, TecDAX and SDAX, the SMI, the ATX and the IBEX 35. With the suffix they name nothing.
const INDEX_TICKERS: [(&str, &str); 7] = [
    ("XETR", "DAX"),
    ("XETR", "MDAX"),
    ("XETR", "TDXP"),
    ("XETR", "SDXP"),
    ("SIX", "SMI"),
    ("VIE", "ATX"),
    ("BME", "IBC"),
];

/// Whether `ticker` is an index and no share on `exchange`, both as TradingView names them, and not
/// charted here (`index::listed_on` finds those that are).
pub fn is_index_ticker(exchange: &str, ticker: &str) -> bool {
    INDEX_TICKERS.iter().any(|(listed_on, index)| {
        listed_on.eq_ignore_ascii_case(exchange.trim()) && index.eq_ignore_ascii_case(ticker.trim())
    })
}

/// Whether `exchange`, as TradingView names it, is one of the listings here.
pub fn is_exchange(exchange: &str) -> bool {
    is_shared_exchange(exchange) || suffix_of(exchange).is_some()
}

/// Whether the name stands for several suffixes, so that only the ticker says which: `EURONEXT`
/// is Paris, Amsterdam and Brussels ([`euronext`]).
pub fn is_shared_exchange(exchange: &str) -> bool {
    EURONEXT
        .exchange
        .is_some_and(|name| name.eq_ignore_ascii_case(exchange.trim()))
}

/// Whether `ticker` names no listing of `exchange`: an index TradingView puts among its shares, or
/// a Euronext ticker the app's list does not have, which is not guessed at. A prefix with nothing
/// after it yet names none either way.
pub fn names_no_listing(exchange: &str, ticker: &str) -> bool {
    let unlisted = is_shared_exchange(exchange)
        && !ticker.trim().is_empty()
        && euronext::suffix(ticker).is_none();
    unlisted || is_index_ticker(exchange, ticker)
}

/// The suffix Yahoo writes after `ticker` on `exchange`, an exchange as TradingView names it.
pub fn suffix_for(exchange: &str, ticker: &str) -> Option<&'static str> {
    if is_shared_exchange(exchange) {
        euronext::suffix(ticker)
    } else {
        suffix_of(exchange)
    }
}

/// The one suffix of `exchange`; `None` for a name several rows share.
fn suffix_of(exchange: &str) -> Option<&'static str> {
    let exchange = exchange.trim();
    let mut suffixes = LISTINGS
        .iter()
        .filter(|(_, listing)| {
            listing
                .exchange
                .is_some_and(|name| name.eq_ignore_ascii_case(exchange))
        })
        .map(|(suffix, _)| *suffix);
    let suffix = suffixes.next()?;
    suffixes.next().is_none().then_some(suffix)
}

/// The listing `symbol`'s suffix names; `None` for a US symbol, an unsupported suffix and no
/// ticker before the suffix.
pub fn find(symbol: &str) -> Option<Listing> {
    let (ticker, suffix) = symbol.rsplit_once('.')?;
    // Indian tickers hold an ampersand: `M&M`, `J&KBANK`.
    let spelled = if suffix.eq_ignore_ascii_case("NS") {
        ticker.replace('&', "")
    } else {
        ticker.to_owned()
    };
    if !is_ticker(&spelled) {
        return None;
    }
    let (_, mut listing) = *LISTINGS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(suffix))?;
    // A Toronto listing is in Canadian dollars, except the US dollar units, `DLR-U.TO`.
    if listing.grid == Grid::Toronto && ticker.to_ascii_uppercase().ends_with("-U") {
        listing.currency = "USD";
    }
    Some(listing)
}

/// The price bands of the listing `symbol` names at `at_ms`, where its exchange's rule is known.
pub fn price_bands(symbol: &str, at_ms: i64) -> Option<Bands> {
    let (ticker, _) = symbol.rsplit_once('.')?;
    find(symbol)?.price_rules.bands(ticker, at_ms)
}

/// Whether `text` is shaped like a ticker of these exchanges: letters and digits (`3USL`), with a
/// hyphen before a class, unit or series (`AP-UN`, `ENB-PF-A`).
fn is_ticker(text: &str) -> bool {
    text.len() <= 20
        && text
            .split('-')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// The UTC midnight of the local trading date to which a European listing's daily candle belongs:
/// Yahoo stamps it at the exchange's open (09:00, Vienna's 08:55, 08:00 on a few of Xetra's days).
/// `None` for any other symbol.
pub fn day_open_ms(symbol: &str, stamp_ms: i64) -> Option<i64> {
    find(symbol).filter(|listing| listing.grid == Grid::WeekdayUtc)?;
    Some(Clock::CentralEurope.local_ms(stamp_ms).div_euclid(DAY_MS) * DAY_MS)
}

const DAY_MS: i64 = 86_400_000;

#[cfg(test)]
mod tests {
    use super::{BOGOTA_ZONE, ClosingPrint, Grid, RIYADH_ZONE, find, schedule, suffix_of};
    use crate::Timeframe;

    const DAY_MS: i64 = 86_400_000;
    const HOUR_MS: i64 = 3_600_000;

    fn currency(symbol: &str) -> Option<&'static str> {
        find(symbol).map(|listing| listing.currency)
    }

    #[test]
    fn maps_yahoo_exchange_suffixes_to_quote_currencies() {
        for (symbol, expected) in [
            ("DCAM.PA", "EUR"),
            ("VUSA.AS", "EUR"),
            ("SPY.SW", "CHF"),
            ("ECOPETROL.CL", "COP"),
        ] {
            assert_eq!(currency(symbol), Some(expected), "{symbol}");
        }
        assert_eq!(currency("SPY"), None);
        assert_eq!(currency("EWJ.T"), None);
    }

    #[test]
    fn a_european_suffix_names_its_exchange_and_charts_its_shares() {
        for (symbol, exchange, currency, suffix) in [
            ("ASML.AS", "EURONEXT", "EUR", None),
            ("MC.PA", "EURONEXT", "EUR", None),
            ("ABI.BR", "EURONEXT", "EUR", None),
            ("SAP.DE", "XETR", "EUR", Some("DE")),
            ("ENI.MI", "MIL", "EUR", Some("MI")),
            ("SAN.MC", "BME", "EUR", Some("MC")),
            ("VOE.VI", "VIE", "EUR", Some("VI")),
            ("NESN.SW", "SIX", "CHF", Some("SW")),
        ] {
            let listing = find(symbol).expect(symbol);
            assert!(listing.shares, "{symbol}");
            assert_eq!(listing.exchange, Some(exchange), "{symbol}");
            assert_eq!(listing.currency, currency, "{symbol}");
            assert_eq!(listing.grid, Grid::WeekdayUtc, "{symbol}");
            assert_eq!(
                listing.schedule,
                Some(&schedule::CENTRAL_EUROPE),
                "{symbol}"
            );
            assert_eq!(listing.closing_print, ClosingPrint::LeftOut, "{symbol}");
            assert_eq!(suffix_of(exchange), suffix, "{symbol}");
        }
        // Exchanges whose data was not checked stay out: London, Frankfurt's floor, Stockholm,
        // Copenhagen, Helsinki, Lisbon, Dublin and Oslo.
        for symbol in [
            "VOD.L",
            "SAP.F",
            "VOLV-B.ST",
            "NOVO-B.CO",
            "NOKIA.HE",
            "EDP.LS",
            "RYA.IR",
            "EQNR.OL",
        ] {
            assert_eq!(find(symbol), None, "{symbol}");
        }
    }

    /// Lengths Yahoo cuts off the grid are asked of no exchange: Vienna's longer ones fold.
    #[test]
    fn vienna_folds_every_longer_candle_from_five_minutes() {
        use crate::{DataSource, VenueSymbol};
        let base = |symbol: &str, length| {
            VenueSymbol::new(DataSource::Yahoo, symbol)
                .plan(length)
                .expect(symbol)
                .base()
        };
        for length in [
            Timeframe::MINUTE_15,
            Timeframe::MINUTE_30,
            Timeframe::HOUR_1,
            Timeframe::HOUR_4,
        ] {
            assert_eq!(base("VOE.VI", length), Timeframe::MINUTE_5, "{length}");
        }
        for length in [Timeframe::MINUTE_1, Timeframe::MINUTE_5, Timeframe::DAY_1] {
            assert_eq!(base("VOE.VI", length), length, "{length}");
        }
        assert_eq!(base("SAP.DE", Timeframe::MINUTE_30), Timeframe::MINUTE_30);
        assert_eq!(base("SAP.DE", Timeframe::HOUR_1), Timeframe::MINUTE_30);
    }

    #[test]
    fn a_taiwanese_suffix_names_its_exchange_and_no_other_asian_one_is_known() {
        for (symbol, exchange, suffix) in [
            ("2330.TW", "TWSE", "TW"),
            ("0050.tw", "TWSE", "TW"),
            ("6488.TWO", "TPEX", "TWO"),
            ("00679B.TWO", "TPEX", "TWO"),
        ] {
            let listing = find(symbol).expect(symbol);
            assert_eq!(listing.exchange, Some(exchange), "{symbol}");
            assert_eq!(listing.currency, "TWD", "{symbol}");
            assert_eq!(
                listing.grid,
                Grid::Zoned(&crate::market::bucket::TAIPEI_ZONE)
            );
            assert_eq!(listing.schedule, Some(&schedule::TAIWAN), "{symbol}");
            assert!(listing.shares, "{symbol}");
            assert_eq!(listing.closing_print, ClosingPrint::LeftOut, "{symbol}");
            assert_eq!(suffix_of(exchange), Some(suffix), "{symbol}");
        }
        // Yahoo's data of these is not whole: the first minutes of Tokyo's days, Hong Kong's half
        // days, the last half hour of Korea's.
        for symbol in ["7203.T", "0700.HK", "005930.KS", "247540.KQ"] {
            assert_eq!(find(symbol), None, "{symbol}");
        }
        for exchange in ["TSE", "HKEX", "KRX"] {
            assert_eq!(suffix_of(exchange), None, "{exchange}");
        }
    }

    #[test]
    fn a_colombian_suffix_names_the_exchange_its_currency_and_hours() {
        let listing = find("ECOPETROL.CL").expect("Ecopetrol");
        assert_eq!(listing.exchange, Some("BVC"));
        assert_eq!(listing.currency, "COP");
        assert_eq!(listing.grid, Grid::Zoned(&BOGOTA_ZONE));
        assert_eq!(listing.schedule, Some(&schedule::BVC));
        assert!(listing.shares);
        assert_eq!(currency("ecopetrol.cl"), Some("COP"));
        assert_eq!(suffix_of("bvc"), Some("CL"));
    }

    #[test]
    fn an_indian_suffix_names_the_exchange_its_currency_and_hours() {
        let listing = find("RELIANCE.NS").expect("Reliance");
        assert_eq!(listing.exchange, Some("NSE"));
        assert_eq!(listing.currency, "INR");
        assert_eq!(listing.schedule, Some(&schedule::NSE));
        assert!(listing.shares);
        assert_eq!(listing.closing_print, ClosingPrint::LeftOut);
        assert_eq!(suffix_of("nse"), Some("NS"));
        for symbol in ["M&M.NS", "bajaj-auto.ns", "J&KBANK.NS"] {
            assert!(find(symbol).is_some(), "{symbol}");
        }
        assert_eq!(find("&.NS"), None);
        assert_eq!(find("M&M.TO"), None);
    }

    #[test]
    fn a_toronto_suffix_names_its_exchange_and_currency() {
        for (symbol, exchange, currency) in [
            ("RY.TO", "TSX", "CAD"),
            ("ry.to", "TSX", "CAD"),
            ("AP-UN.TO", "TSX", "CAD"),
            ("DEF.V", "TSXV", "CAD"),
            ("DLR-U.TO", "TSX", "USD"),
        ] {
            let listing = find(symbol).expect(symbol);
            assert_eq!(listing.grid, Grid::Toronto, "{symbol}");
            assert_eq!(listing.schedule, None, "{symbol}");
            assert_eq!(listing.exchange, Some(exchange), "{symbol}");
            assert_eq!(listing.currency, currency, "{symbol}");
        }
        assert_eq!(suffix_of("tsx"), Some("TO"));
        assert_eq!(suffix_of("TSXV"), Some("V"));
        assert_eq!(suffix_of("NYSE"), None);
    }

    #[test]
    fn a_saudi_suffix_names_the_exchange_its_clock_and_its_hours() {
        let listing = find("2222.SR").expect("Aramco");
        assert_eq!(listing.exchange, Some("TADAWUL"));
        assert_eq!(listing.currency, "SAR");
        assert_eq!(listing.grid, Grid::Zoned(&RIYADH_ZONE));
        assert_eq!(listing.schedule, Some(&schedule::TADAWUL));
        assert!(listing.shares);
        assert_eq!(listing.closing_print, ClosingPrint::Closes);
        assert_eq!(currency("1120.sr"), Some("SAR"));
        assert_eq!(suffix_of("tadawul"), Some("SR"));
        assert_eq!(find("2222"), None);
    }

    /// A row with no schedule of its own has its hours from its grid, which only a US or
    /// Toronto session grid has: on any other it would never read as shut.
    #[test]
    fn a_listing_without_a_schedule_is_on_a_session_grid() {
        for (suffix, listing) in super::LISTINGS {
            assert!(
                listing.schedule.is_some() || listing.grid.is_us_session(),
                "{suffix}"
            );
        }
    }

    #[test]
    fn a_suffix_without_a_ticker_names_no_listing() {
        for symbol in ["3USL.MI", "ENB-PF-A.TO"] {
            assert!(find(symbol).is_some(), "{symbol}");
        }
        for symbol in [".TO", "-.TO", "RY-.TO", "A B.TO", "RY.TO.TO", "TO"] {
            assert_eq!(find(symbol), None, "{symbol}");
        }
    }

    #[test]
    fn a_daily_stamp_around_the_clock_changes_keeps_its_trading_date() {
        let day = crate::calendar::days_from_civil;
        // Monday 30 March 2026, the day after summer time began: the exchange's open is 07:00 UTC,
        // and its midnight, the day's edge, 22:00 UTC the evening before.
        for stamp in [
            day(2026, 3, 30) * DAY_MS - 2 * HOUR_MS,
            day(2026, 3, 30) * DAY_MS + 7 * HOUR_MS,
        ] {
            assert_eq!(
                super::day_open_ms("DCAM.PA", stamp),
                Some(day(2026, 3, 30) * DAY_MS)
            );
        }
        // Friday 23 October, still summer time, and Monday 26 October, the day after it ended.
        assert_eq!(
            super::day_open_ms("DCAM.PA", day(2026, 10, 23) * DAY_MS - 2 * HOUR_MS),
            Some(day(2026, 10, 23) * DAY_MS)
        );
        assert_eq!(
            super::day_open_ms("DCAM.PA", day(2026, 10, 26) * DAY_MS - HOUR_MS),
            Some(day(2026, 10, 26) * DAY_MS)
        );
    }

    #[test]
    fn maps_a_daily_stamp_to_the_central_european_trading_date_across_dst() {
        let day = crate::calendar::days_from_civil;
        assert_eq!(
            super::day_open_ms("DCAM.PA", day(2026, 1, 5) * DAY_MS - HOUR_MS),
            Some(day(2026, 1, 5) * DAY_MS)
        );
        assert_eq!(
            super::day_open_ms("DCAM.PA", day(2026, 7, 6) * DAY_MS - 2 * HOUR_MS),
            Some(day(2026, 7, 6) * DAY_MS)
        );
    }
}
