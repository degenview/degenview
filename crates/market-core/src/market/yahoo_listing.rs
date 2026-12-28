//! Yahoo Finance listings outside the US, named by suffix: ETFs on supported central-European
//! exchanges, shares and ETFs on the Toronto exchanges (`.TO` the TSX, `.V` TSX Venture), shares
//! and funds on the Saudi Exchange (`.SR`, Tadawul), shares and funds on the Bolsa de Valores
//! de Colombia (`.CL`, `BVC`) and shares and funds on the Egyptian Exchange (`.CA`, `EGX`).
//!
//! Each is one row of [`LISTINGS`]: what its prices are in, where its candles are cut and when its
//! exchange trades ([`schedule`]). A new market is a new row.
//!
//! The Saudi Exchange cuts its buckets on the Riyadh clock (`Grid::Zoned`), the Egyptian one on
//! Cairo's, and the Colombian one on Bogotá's, though its hours are New York's
//! ([`schedule::BVC`]). The Toronto exchanges
//! keep New York's hours on their own calendar (`Grid::Toronto`), which says when they trade. The
//! European ones do not use the New York session: we normalize Yahoo's local-midnight daily stamps
//! to UTC dates and use a weekday UTC grid, and their intraday candles are cut on UTC.

use crate::market::bucket::{BOGOTA_ZONE, CAIRO_ZONE, Grid, RIYADH_ZONE};
use crate::market::schedule::{self, Clock, Schedule};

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
    /// The Egyptian Exchange's trading date.
    Cairo,
}

/// A supported listing outside the US, read from its symbol.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Listing {
    /// What its prices are in.
    pub currency: &'static str,
    /// The country the exchange is in, as an ISO 3166-1 alpha-2 code in lower case.
    pub country: &'static str,
    /// The exchange as TradingView names it, where the app knows it.
    pub exchange: Option<&'static str>,
    /// Where its days, weeks and intraday buckets are cut.
    pub grid: Grid,
    /// When its exchange trades; `None` where the grid's session says that.
    pub schedule: Option<&'static Schedule>,
    /// Whether its shares are charted, and not its ETFs alone.
    pub shares: bool,
    /// Whether Yahoo stamps one more price at the moment a session shuts, with no volume.
    pub closing_print: bool,
    /// Whether Yahoo occasionally reports a fund (`MUTUALFUND`) among its shares here.
    pub funds: bool,
    /// Whether the exchange, not the currency Yahoo reports, decides that a listing is this
    /// market's: some Cairo answers say `USD` though EGX prices are in pounds.
    pub accepts_any_currency: bool,
    /// What a day of it is in session statistics.
    pub days: SessionDays,
}

const EUROPE: Listing = Listing {
    currency: "EUR",
    country: "fr",
    exchange: None,
    grid: Grid::WeekdayUtc,
    schedule: Some(&schedule::CENTRAL_EUROPE),
    shares: false,
    closing_print: false,
    funds: false,
    accepts_any_currency: false,
    days: SessionDays::CentralEurope,
};

const SWITZERLAND: Listing = Listing {
    currency: "CHF",
    country: "ch",
    ..EUROPE
};

const TSX: Listing = Listing {
    currency: "CAD",
    country: "ca",
    exchange: Some("TSX"),
    grid: Grid::Toronto,
    schedule: None,
    shares: true,
    closing_print: false,
    funds: false,
    accepts_any_currency: false,
    days: SessionDays::Toronto,
};

const TSX_VENTURE: Listing = Listing {
    exchange: Some("TSXV"),
    ..TSX
};

const TADAWUL: Listing = Listing {
    currency: "SAR",
    country: "sa",
    exchange: Some("TADAWUL"),
    grid: Grid::Zoned(&RIYADH_ZONE),
    schedule: Some(&schedule::TADAWUL),
    shares: true,
    closing_print: true,
    funds: false,
    accepts_any_currency: false,
    days: SessionDays::Riyadh,
};

const EGX: Listing = Listing {
    currency: "EGP",
    country: "eg",
    exchange: Some("EGX"),
    grid: Grid::Zoned(&CAIRO_ZONE),
    schedule: Some(&schedule::EGX),
    shares: true,
    closing_print: false,
    funds: true,
    accepts_any_currency: true,
    days: SessionDays::Cairo,
};

const BVC: Listing = Listing {
    currency: "COP",
    country: "co",
    exchange: Some("BVC"),
    grid: Grid::Zoned(&BOGOTA_ZONE),
    schedule: Some(&schedule::BVC),
    shares: true,
    closing_print: false,
    funds: false,
    accepts_any_currency: false,
    days: SessionDays::Bogota,
};

/// The supported suffixes and what each says of its market.
const LISTINGS: [(&str, Listing); 13] = [
    ("PA", EUROPE),
    ("DE", Listing { country: "de", ..EUROPE }),
    ("AS", Listing { country: "nl", ..EUROPE }),
    ("MI", Listing { country: "it", ..EUROPE }),
    ("MC", Listing { country: "es", ..EUROPE }),
    ("BR", Listing { country: "be", ..EUROPE }),
    ("VI", Listing { country: "at", ..EUROPE }),
    ("SW", SWITZERLAND),
    ("TO", TSX),
    ("V", TSX_VENTURE),
    ("SR", TADAWUL),
    ("CL", BVC),
    ("CA", EGX),
];

/// The suffix Yahoo writes after a ticker of `exchange`, an exchange as TradingView names it.
pub fn suffix_of(exchange: &str) -> Option<&'static str> {
    let exchange = exchange.trim();
    LISTINGS
        .iter()
        .find(|(_, listing)| {
            listing
                .exchange
                .is_some_and(|name| name.eq_ignore_ascii_case(exchange))
        })
        .map(|(suffix, _)| *suffix)
}

/// The listing `symbol`'s suffix names; `None` for a US symbol, an unsupported suffix and no
/// ticker before the suffix.
pub fn find(symbol: &str) -> Option<Listing> {
    let (ticker, suffix) = symbol.rsplit_once('.')?;
    if !is_ticker(ticker) {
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

/// Whether `text` is shaped like a ticker of these exchanges: letters and digits (`3USL`), with a
/// hyphen before a class, unit or series (`AP-UN`, `ENB-PF-A`).
fn is_ticker(text: &str) -> bool {
    text.len() <= 20
        && text
            .split('-')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Quote currency for a supported listing outside the US.
pub fn currency(symbol: &str) -> Option<&'static str> {
    find(symbol).map(|listing| listing.currency)
}

/// The country the exchange of `symbol` is in, when its suffix is a supported listing abroad.
pub fn country(symbol: &str) -> Option<&'static str> {
    find(symbol).map(|listing| listing.country)
}

/// The countries the supported listings abroad trade in, one per suffix.
pub fn countries() -> impl Iterator<Item = &'static str> {
    LISTINGS.iter().map(|(_, listing)| listing.country)
}

/// The UTC midnight of the local trading date to which a European listing's daily candle belongs:
/// Yahoo stamps it at its local midnight. `None` for any other symbol.
pub fn day_open_ms(symbol: &str, stamp_ms: i64) -> Option<i64> {
    find(symbol).filter(|listing| listing.grid == Grid::WeekdayUtc)?;
    Some(Clock::CentralEurope.local_ms(stamp_ms).div_euclid(DAY_MS) * DAY_MS)
}

const DAY_MS: i64 = 86_400_000;

#[cfg(test)]
mod tests {
    use super::{BOGOTA_ZONE, CAIRO_ZONE, Grid, RIYADH_ZONE, currency, schedule};

    const DAY_MS: i64 = 86_400_000;
    const HOUR_MS: i64 = 3_600_000;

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
    fn a_colombian_suffix_names_the_exchange_its_currency_and_hours() {
        use super::{find, suffix_of};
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
    fn a_toronto_suffix_names_its_exchange_and_currency() {
        use super::{find, suffix_of};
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
    fn an_egx_suffix_names_the_exchange_its_clock_and_its_hours() {
        use super::{find, suffix_of};
        let listing = find("COMI.CA").expect("CIB");
        assert_eq!(listing.exchange, Some("EGX"));
        assert_eq!(listing.currency, "EGP");
        assert_eq!(listing.country, "eg");
        assert_eq!(listing.grid, Grid::Zoned(&CAIRO_ZONE));
        assert_eq!(listing.schedule, Some(&schedule::EGX));
        assert!(listing.shares && listing.funds && listing.accepts_any_currency);
        assert!(!listing.closing_print);
        assert_eq!(currency("comi.ca"), Some("EGP"));
        assert_eq!(suffix_of("egx"), Some("CA"));
        assert_eq!(find("COMI"), None);
    }

    #[test]
    fn a_saudi_suffix_names_the_exchange_its_clock_and_its_hours() {
        use super::{find, suffix_of};
        let listing = find("2222.SR").expect("Aramco");
        assert_eq!(listing.exchange, Some("TADAWUL"));
        assert_eq!(listing.currency, "SAR");
        assert_eq!(listing.grid, Grid::Zoned(&RIYADH_ZONE));
        assert_eq!(listing.schedule, Some(&schedule::TADAWUL));
        assert!(listing.shares && listing.closing_print);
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
        use super::find;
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
        // Monday 30 March 2026, the day after summer time began: local midnight is 22:00 UTC the
        // evening before, and the exchange's open 07:00 UTC.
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
