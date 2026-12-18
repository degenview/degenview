//! Yahoo Finance listings outside the US, named by suffix: ETFs on supported central-European
//! exchanges, shares and ETFs on the Toronto exchanges (`.TO` the TSX, `.V` TSX Venture), shares
//! and funds on the Saudi Exchange (`.SR`, Tadawul) and shares and funds on the Bolsa de Valores
//! de Colombia (`.CL`, `BVC`).
//!
//! The Saudi Exchange trades Sunday to Thursday on the Riyadh clock ([`saudi_hours`]) and cuts its
//! buckets there (`Grid::Zoned`). The Colombian exchange trades on Bogotá's clock (UTC-5 all year,
//! `BOGOTA_ZONE`) and cuts its buckets there. The Toronto exchanges keep New York's hours on their
//! own calendar (`Grid::Toronto`). The
//! European ones do not use the New York session: we normalize Yahoo's local-midnight daily stamps
//! to UTC dates and use a weekday UTC grid. All European listings trade 09:00 to 17:30 in Central
//! European time ([`is_open`]); Colombian listings trade 09:30 to 16:00 in Bogotá time. These
//! hours say when a quote is current; intraday candles are still cut on UTC for the European ones,
//! and holidays are not modeled for any of them.

/// Where a supported listing outside the US trades.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Region {
    Europe,
    Canada,
    /// The Saudi Exchange, Tadawul: trades Sunday to Thursday on the Riyadh clock.
    Saudi,
    /// The Bolsa de Valores de Colombia (`BVC`): trades weekdays on Bogotá's clock, UTC-5 all year.
    Colombia,
}

/// A supported listing outside the US, read from its symbol.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Listing {
    pub region: Region,
    /// What its prices are in.
    pub currency: &'static str,
    /// The exchange as TradingView names it, where the app knows it.
    pub exchange: Option<&'static str>,
}

/// The suffix Yahoo writes after a ticker of `exchange`, an exchange as TradingView names it.
pub fn suffix_of(exchange: &str) -> Option<&'static str> {
    [
        ("TSX", "TO"),
        ("TSXV", "V"),
        ("TADAWUL", "SR"),
        ("BVC", "CL"),
    ]
    .into_iter()
    .find(|(name, _)| name.eq_ignore_ascii_case(exchange.trim()))
    .map(|(_, suffix)| suffix)
}

/// The listing `symbol`'s suffix names; `None` for a US symbol, an unsupported suffix and no
/// ticker before the suffix.
pub fn find(symbol: &str) -> Option<Listing> {
    let (ticker, suffix) = symbol.rsplit_once('.')?;
    if !is_ticker(ticker) {
        return None;
    }
    let europe = |currency| Listing {
        region: Region::Europe,
        currency,
        exchange: None,
    };
    // A Toronto listing is in Canadian dollars, except the US dollar units, `DLR-U.TO`.
    let canada = |exchange| Listing {
        region: Region::Canada,
        currency: if ticker.to_ascii_uppercase().ends_with("-U") {
            "USD"
        } else {
            "CAD"
        },
        exchange: Some(exchange),
    };
    Some(match suffix.to_ascii_uppercase().as_str() {
        "PA" | "DE" | "AS" | "MI" | "MC" | "BR" | "VI" => europe("EUR"),
        "SW" => europe("CHF"),
        "TO" => canada("TSX"),
        "V" => canada("TSXV"),
        "SR" => Listing {
            region: Region::Saudi,
            currency: "SAR",
            exchange: Some("TADAWUL"),
        },
        "CL" => Listing {
            region: Region::Colombia,
            currency: "COP",
            exchange: Some("BVC"),
        },
        _ => return None,
    })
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

/// Whether `symbol` is a supported European ETF listing.
pub fn is_european(symbol: &str) -> bool {
    find(symbol).is_some_and(|listing| listing.region == Region::Europe)
}

/// The UTC midnight of the local trading date to which a European listing's daily candle belongs.
pub fn day_open_ms(symbol: &str, stamp_ms: i64) -> Option<i64> {
    if !is_european(symbol) {
        return None;
    }
    Some((stamp_ms + offset_ms(stamp_ms)).div_euclid(DAY_MS) * DAY_MS)
}

/// Whether `symbol` is a supported Saudi listing.
pub fn is_saudi(symbol: &str) -> bool {
    find(symbol).is_some_and(|listing| listing.region == Region::Saudi)
}

/// Whether `symbol` is a supported Colombian listing (`.CL`, BVC).
pub fn is_colombia(symbol: &str) -> bool {
    find(symbol).is_some_and(|listing| listing.region == Region::Colombia)
}

/// Whether the exchange of `symbol` has hours of its own that say when a quote is current: the
/// European listings', the Saudi Exchange's and the Colombian exchange's. Toronto keeps New
/// York's, a session grid.
pub fn keeps_hours(symbol: &str) -> bool {
    is_european(symbol) || is_saudi(symbol) || is_colombia(symbol)
}

/// Bogotá's offset from UTC all year: UTC-5, with no summer time.
const COLOMBIA_OFFSET_MS: i64 = -5 * HOUR_MS;

/// Whether the exchange `symbol` is listed on trades at `t_ms`: for a European listing a weekday
/// from 09:00 to 17:30 Central European time (the continuous session of Paris, Amsterdam, Brussels,
/// Frankfurt's Xetra, Milan, Madrid, Vienna and Zurich), for a Saudi one Sunday to Thursday from
/// 10:00 to 15:00 in Riyadh ([`saudi_hours`]), for a Colombian one a weekday from 09:30 to 16:00
/// in Bogotá. Holidays count as ordinary days. `false` for any other symbol.
pub fn is_open(symbol: &str, t_ms: i64) -> bool {
    if is_saudi(symbol) {
        return crate::market::saudi_hours::is_open(t_ms);
    }
    if is_colombia(symbol) {
        let local = t_ms + COLOMBIA_OFFSET_MS;
        let into_day = local.rem_euclid(DAY_MS);
        return crate::market::session::is_weekday(local.div_euclid(DAY_MS))
            && (9 * HOUR_MS + HOUR_MS / 2..16 * HOUR_MS).contains(&into_day);
    }
    if !is_european(symbol) {
        return false;
    }
    let local = t_ms + offset_ms(t_ms);
    let into_day = local.rem_euclid(DAY_MS);
    crate::market::session::is_weekday(local.div_euclid(DAY_MS))
        && (9 * HOUR_MS..17 * HOUR_MS + HOUR_MS / 2).contains(&into_day)
}

/// Central European time's offset from UTC at `t_ms`: one hour, two in summer time.
fn offset_ms(t_ms: i64) -> i64 {
    let (year, _, _) = crate::calendar::civil_from_days(t_ms.div_euclid(DAY_MS));
    let daylight = eu_dst_start_ms(year) <= t_ms && t_ms < eu_dst_end_ms(year);
    if daylight { 2 * HOUR_MS } else { HOUR_MS }
}

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

fn eu_dst_start_ms(year: i64) -> i64 {
    last_sunday(year, 3) * DAY_MS + HOUR_MS
}

fn eu_dst_end_ms(year: i64) -> i64 {
    last_sunday(year, 10) * DAY_MS + HOUR_MS
}

fn last_sunday(year: i64, month: i64) -> i64 {
    let next_month = if month == 12 {
        crate::calendar::days_from_civil(year + 1, 1, 1)
    } else {
        crate::calendar::days_from_civil(year, month + 1, 1)
    };
    let last = next_month - 1;
    last - (last + 4).rem_euclid(7)
}

#[cfg(test)]
mod tests {
    use super::currency;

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
    fn a_colombian_suffix_names_the_exchange_currency_and_bogota_hours() {
        use super::{Region, find, is_colombia, is_open, keeps_hours, suffix_of};
        let listing = find("ECOPETROL.CL").expect("Ecopetrol");
        assert_eq!(listing.region, Region::Colombia);
        assert_eq!(listing.exchange, Some("BVC"));
        assert_eq!(listing.currency, "COP");
        assert_eq!(currency("ecopetrol.cl"), Some("COP"));
        assert_eq!(suffix_of("bvc"), Some("CL"));
        assert!(
            is_colombia("ECOPETROL.CL") && !is_colombia("2222.SR") && !is_colombia("ECOPETROL")
        );
        assert!(keeps_hours("ECOPETROL.CL"));
        // Monday 2026-12-14, 09:30 in Bogotá is 14:30 UTC; the session shuts at 16:00, 21:00 UTC.
        let monday = crate::calendar::days_from_civil(2026, 12, 14) * DAY_MS;
        let at = |utc_hour: i64, minute: i64| monday + utc_hour * HOUR_MS + minute * 60_000;
        assert!(!is_open("ECOPETROL.CL", at(14, 29)));
        assert!(is_open("ECOPETROL.CL", at(14, 30)));
        assert!(is_open("ECOPETROL.CL", at(20, 59)));
        assert!(!is_open("ECOPETROL.CL", at(21, 0)));
        // Saturday holds nothing, and no other symbol is on this clock.
        assert!(!is_open("ECOPETROL.CL", at(15, 0) + 5 * DAY_MS));
        assert!(!is_open("AAPL", at(15, 0)));
    }

    #[test]
    fn a_toronto_suffix_names_its_exchange_and_currency() {
        use super::{Region, find, is_european, suffix_of};
        for (symbol, exchange, currency) in [
            ("RY.TO", "TSX", "CAD"),
            ("ry.to", "TSX", "CAD"),
            ("AP-UN.TO", "TSX", "CAD"),
            ("DEF.V", "TSXV", "CAD"),
            ("DLR-U.TO", "TSX", "USD"),
        ] {
            let listing = find(symbol).expect(symbol);
            assert_eq!(listing.region, Region::Canada, "{symbol}");
            assert_eq!(listing.exchange, Some(exchange), "{symbol}");
            assert_eq!(listing.currency, currency, "{symbol}");
            assert!(!is_european(symbol));
        }
        assert_eq!(suffix_of("tsx"), Some("TO"));
        assert_eq!(suffix_of("TSXV"), Some("V"));
        assert_eq!(suffix_of("NYSE"), None);
    }

    #[test]
    fn a_saudi_suffix_names_the_exchange_and_riyadh_hours() {
        use super::{Region, find, is_open, is_saudi, keeps_hours, suffix_of};
        let listing = find("2222.SR").expect("Aramco");
        assert_eq!(listing.region, Region::Saudi);
        assert_eq!(listing.exchange, Some("TADAWUL"));
        assert_eq!(listing.currency, "SAR");
        assert_eq!(currency("1120.sr"), Some("SAR"));
        assert_eq!(suffix_of("tadawul"), Some("SR"));
        assert!(is_saudi("2010.SR") && !is_saudi("2222") && !is_saudi("DCAM.PA"));
        assert!(keeps_hours("2222.SR") && keeps_hours("DCAM.PA") && !keeps_hours("RY.TO"));
        // Sunday 2026-12-13, 11:00 in Riyadh, is 08:00 UTC; Friday the 11th trades nothing.
        let sunday = 1_797_206_400_000 - DAY_MS + 8 * HOUR_MS;
        assert!(is_open("2222.SR", sunday));
        assert!(!is_open("2222.SR", sunday - 2 * DAY_MS));
        assert!(!is_open("2222.SR", sunday - DAY_MS));
        assert!(is_open("2222.SR", sunday + 4 * DAY_MS));
        assert!(!is_open("2222", sunday));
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
    fn the_exchanges_trade_from_nine_to_half_past_five_central_european_time() {
        let day = crate::calendar::days_from_civil;
        let at =
            |date: i64, hour: i64, minute: i64| date * DAY_MS + hour * HOUR_MS + minute * 60_000;
        // Wednesday 2 December 2026, winter time: 09:00 local is 08:00 UTC.
        let winter = day(2026, 12, 2);
        assert!(!super::is_open("DCAM.PA", at(winter, 7, 59)));
        assert!(super::is_open("DCAM.PA", at(winter, 8, 0)));
        assert!(super::is_open("DCAM.PA", at(winter, 16, 29)));
        assert!(!super::is_open("DCAM.PA", at(winter, 16, 30)));
        // Wednesday 1 July 2026, summer time: 09:00 local is 07:00 UTC.
        let summer = day(2026, 7, 1);
        assert!(!super::is_open("DCAM.PA", at(summer, 6, 59)));
        assert!(super::is_open("DCAM.PA", at(summer, 7, 0)));
        assert!(!super::is_open("DCAM.PA", at(summer, 15, 30)));
        // Not at the weekend, and not for a symbol that is no European listing.
        assert!(!super::is_open("DCAM.PA", at(day(2026, 12, 5), 12, 0)));
        assert!(!super::is_open("AAPL", at(winter, 12, 0)));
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
