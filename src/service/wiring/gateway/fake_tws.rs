//! A fake Trader Workstation: a TCP server that speaks the part of the TWS API protocol the
//! gateway uses (`ibapi` 6.2, protobuf framing, server version 228), so the real client in
//! `service::wiring::gateway` can be tried without Interactive Brokers.
//!
//! It serves a few US shares (and some listings the gateway must leave out) with prices that are
//! a pure function of time, so every bar size agrees with the others: a 5 minute bar is exactly
//! the five 1 minute bars it holds, in shares of volume. Days are the NYSE's (09:30 to 16:00 New
//! York, weekends and the full holidays shut; half days are not modelled).
//!
//! What it is not: a model of the program's real behaviour. Everything it does is what the
//! protocol says or what `docs/interactive-brokers.md` assumed, so a green run against it proves
//! the client and the gateway agree on the wire, nothing about Interactive Brokers' data.
//!
//! The file names only `std` and `prost`, so `examples/fake_tws.rs` includes it by path to run
//! the same server as a program (for the Windows VM).
#![allow(dead_code)]

use prost::Message;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SERVER_VERSION: i32 = 228;
const PROTOBUF: i32 = 200;

// Incoming (server to client) message ids.
const TICK_PRICE: i32 = 1;
const TICK_SIZE: i32 = 2;
const ERROR: i32 = 4;
const NEXT_VALID_ID: i32 = 9;
const CONTRACT_DATA: i32 = 10;
const MANAGED_ACCOUNTS: i32 = 15;
const HISTORICAL_DATA: i32 = 17;
const CONTRACT_DATA_END: i32 = 52;
const MARKET_DATA_TYPE: i32 = 58;
const SYMBOL_SAMPLES: i32 = 79;
const HISTORICAL_DATA_UPDATE: i32 = 90;
const HISTORICAL_DATA_END: i32 = 108;
const OPTION_PARAMETER: i32 = 75;
const OPTION_PARAMETER_END: i32 = 76;

// Outgoing (client to server) message ids.
const REQUEST_MARKET_DATA: i32 = 1;
const CANCEL_MARKET_DATA: i32 = 2;
const REQUEST_CONTRACT_DATA: i32 = 9;
const REQUEST_HISTORICAL_DATA: i32 = 20;
const CANCEL_HISTORICAL_DATA: i32 = 25;
const REQUEST_MARKET_DATA_TYPE: i32 = 59;
const START_API: i32 = 71;
const REQUEST_MATCHING_SYMBOLS: i32 = 81;
const REQUEST_OPTION_PARAMETERS: i32 = 78;

/// The program's own codes the gateway reads.
pub const NO_SECURITY_DEFINITION: i32 = 200;
pub const CLIENT_ID_IN_USE: i32 = 326;
pub const NOT_SUBSCRIBED: i32 = 354;
pub const DELAYED_INSTEAD: i32 = 10167;
pub const PACING_VIOLATION: i32 = 162;

/// The protobuf messages, by the field numbers of IB's `.proto` files, the ones used here only.
mod wire {
    use std::collections::HashMap;

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct StartApiRequest {
        #[prost(int32, optional, tag = "1")]
        pub client_id: Option<i32>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct NextValidId {
        #[prost(int32, optional, tag = "1")]
        pub order_id: Option<i32>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ManagedAccounts {
        #[prost(string, optional, tag = "1")]
        pub accounts_list: Option<String>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ErrorMessage {
        #[prost(int32, optional, tag = "1")]
        pub id: Option<i32>,
        #[prost(int64, optional, tag = "2")]
        pub error_time: Option<i64>,
        #[prost(int32, optional, tag = "3")]
        pub error_code: Option<i32>,
        #[prost(string, optional, tag = "4")]
        pub error_msg: Option<String>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Contract {
        #[prost(int32, optional, tag = "1")]
        pub con_id: Option<i32>,
        #[prost(string, optional, tag = "2")]
        pub symbol: Option<String>,
        #[prost(string, optional, tag = "3")]
        pub sec_type: Option<String>,
        #[prost(string, optional, tag = "4")]
        pub last_trade_date: Option<String>,
        #[prost(double, optional, tag = "5")]
        pub strike: Option<f64>,
        #[prost(string, optional, tag = "6")]
        pub right: Option<String>,
        #[prost(double, optional, tag = "7")]
        pub multiplier: Option<f64>,
        #[prost(string, optional, tag = "8")]
        pub exchange: Option<String>,
        #[prost(string, optional, tag = "9")]
        pub primary_exch: Option<String>,
        #[prost(string, optional, tag = "10")]
        pub currency: Option<String>,
        #[prost(string, optional, tag = "11")]
        pub local_symbol: Option<String>,
        #[prost(string, optional, tag = "12")]
        pub trading_class: Option<String>,
        #[prost(bool, optional, tag = "18")]
        pub include_expired: Option<bool>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct OptionParametersRequest {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(string, optional, tag = "2")]
        pub underlying_symbol: Option<String>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct OptionParameter {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(string, optional, tag = "2")]
        pub exchange: Option<String>,
        #[prost(int32, optional, tag = "3")]
        pub underlying_con_id: Option<i32>,
        #[prost(string, optional, tag = "4")]
        pub trading_class: Option<String>,
        #[prost(string, optional, tag = "5")]
        pub multiplier: Option<String>,
        #[prost(string, repeated, tag = "6")]
        pub expirations: Vec<String>,
        #[prost(double, repeated, tag = "7")]
        pub strikes: Vec<f64>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ContractDetails {
        #[prost(string, optional, tag = "1")]
        pub market_name: Option<String>,
        #[prost(string, optional, tag = "2")]
        pub min_tick: Option<String>,
        #[prost(string, optional, tag = "4")]
        pub valid_exchanges: Option<String>,
        #[prost(string, optional, tag = "7")]
        pub long_name: Option<String>,
        #[prost(string, optional, tag = "8")]
        pub contract_month: Option<String>,
        #[prost(string, optional, tag = "22")]
        pub real_expiration_date: Option<String>,
        #[prost(string, optional, tag = "12")]
        pub time_zone_id: Option<String>,
        #[prost(string, optional, tag = "21")]
        pub market_rule_ids: Option<String>,
        #[prost(string, optional, tag = "23")]
        pub stock_type: Option<String>,
        #[prost(int32, optional, tag = "5")]
        pub price_magnifier: Option<i32>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ContractData {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(message, optional, tag = "2")]
        pub contract: Option<Contract>,
        #[prost(message, optional, tag = "3")]
        pub contract_details: Option<ContractDetails>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ContractDataEnd {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ContractDataRequest {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(message, optional, tag = "2")]
        pub contract: Option<Contract>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct MatchingSymbolsRequest {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(string, optional, tag = "2")]
        pub pattern: Option<String>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ContractDescription {
        #[prost(message, optional, tag = "1")]
        pub contract: Option<Contract>,
        #[prost(string, repeated, tag = "2")]
        pub derivative_sec_types: Vec<String>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct SymbolSamples {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(message, repeated, tag = "2")]
        pub contract_descriptions: Vec<ContractDescription>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct HistoricalDataRequest {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(message, optional, tag = "2")]
        pub contract: Option<Contract>,
        #[prost(string, optional, tag = "3")]
        pub end_date_time: Option<String>,
        #[prost(string, optional, tag = "4")]
        pub bar_size_setting: Option<String>,
        #[prost(string, optional, tag = "5")]
        pub duration: Option<String>,
        #[prost(bool, optional, tag = "6")]
        pub use_rth: Option<bool>,
        #[prost(string, optional, tag = "7")]
        pub what_to_show: Option<String>,
        #[prost(int32, optional, tag = "8")]
        pub format_date: Option<i32>,
        #[prost(bool, optional, tag = "9")]
        pub keep_up_to_date: Option<bool>,
        #[prost(map = "string, string", tag = "10")]
        pub chart_options: HashMap<String, String>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct HistoricalDataBar {
        #[prost(string, optional, tag = "1")]
        pub date: Option<String>,
        #[prost(double, optional, tag = "2")]
        pub open: Option<f64>,
        #[prost(double, optional, tag = "3")]
        pub high: Option<f64>,
        #[prost(double, optional, tag = "4")]
        pub low: Option<f64>,
        #[prost(double, optional, tag = "5")]
        pub close: Option<f64>,
        #[prost(string, optional, tag = "6")]
        pub volume: Option<String>,
        #[prost(string, optional, tag = "7")]
        pub wap: Option<String>,
        #[prost(int32, optional, tag = "8")]
        pub bar_count: Option<i32>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct HistoricalData {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(message, repeated, tag = "2")]
        pub historical_data_bars: Vec<HistoricalDataBar>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct HistoricalDataUpdate {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(message, optional, tag = "2")]
        pub historical_data_bar: Option<HistoricalDataBar>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct HistoricalDataEnd {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(string, optional, tag = "2")]
        pub start_date_str: Option<String>,
        #[prost(string, optional, tag = "3")]
        pub end_date_str: Option<String>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct CancelRequest {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct MarketDataRequest {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(message, optional, tag = "2")]
        pub contract: Option<Contract>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct MarketDataTypeRequest {
        #[prost(int32, optional, tag = "1")]
        pub market_data_type: Option<i32>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct MarketDataType {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(int32, optional, tag = "2")]
        pub market_data_type: Option<i32>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct TickPrice {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(int32, optional, tag = "2")]
        pub tick_type: Option<i32>,
        #[prost(double, optional, tag = "3")]
        pub price: Option<f64>,
        #[prost(string, optional, tag = "4")]
        pub size: Option<String>,
        #[prost(int32, optional, tag = "5")]
        pub attr_mask: Option<i32>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct TickSize {
        #[prost(int32, optional, tag = "1")]
        pub req_id: Option<i32>,
        #[prost(int32, optional, tag = "2")]
        pub tick_type: Option<i32>,
        #[prost(string, optional, tag = "3")]
        pub size: Option<String>,
    }
}

// ---- Time: civil dates and the New York session, without a time zone database. ----

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 0 is Monday.
fn weekday(days: i64) -> i64 {
    (days + 3).rem_euclid(7)
}

/// The `n`th `wd` of a month; `n` of -1 is the last.
fn nth_weekday(year: i64, month: i64, wd: i64, n: i64) -> i64 {
    if n > 0 {
        let first = days_from_civil(year, month, 1);
        first + (wd - weekday(first)).rem_euclid(7) + (n - 1) * 7
    } else {
        let (ny, nm) = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
        let last = days_from_civil(ny, nm, 1) - 1;
        last - (weekday(last) - wd).rem_euclid(7)
    }
}

/// A holiday that falls on a weekend is kept on the Friday before or the Monday after.
fn observed(year: i64, month: i64, day: i64) -> i64 {
    let days = days_from_civil(year, month, day);
    match weekday(days) {
        5 => days - 1,
        6 => days + 1,
        _ => days,
    }
}

fn easter(year: i64) -> i64 {
    let a = year % 19;
    let b = year / 100;
    let c = year % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    days_from_civil(year, month, day)
}

fn is_holiday(days: i64) -> bool {
    let (year, _, _) = civil_from_days(days);
    [
        observed(year, 1, 1),
        nth_weekday(year, 1, 0, 3),
        nth_weekday(year, 2, 0, 3),
        easter(year) - 2,
        nth_weekday(year, 5, 0, -1),
        observed(year, 6, 19),
        observed(year, 7, 4),
        nth_weekday(year, 9, 0, 1),
        nth_weekday(year, 11, 3, 4),
        observed(year, 12, 25),
    ]
    .contains(&days)
}

fn is_session_day(days: i64) -> bool {
    weekday(days) < 5 && !is_holiday(days)
}

/// Whether New York keeps daylight saving time on that date (the switch is at 02:00 on a Sunday,
/// before any session).
fn is_dst(days: i64) -> bool {
    let (year, _, _) = civil_from_days(days);
    days >= nth_weekday(year, 3, 6, 2) && days < nth_weekday(year, 11, 6, 1)
}

const MINUTE: i64 = 60;
const SESSION_MINUTES: i64 = 390;

/// The session's open as a Unix time.
fn open_of(days: i64) -> i64 {
    let offset = if is_dst(days) { 4 } else { 5 };
    days * 86_400 + (9 * 3600 + 30 * 60) + offset * 3600
}

fn close_of(days: i64) -> i64 {
    open_of(days) + SESSION_MINUTES * MINUTE
}

/// The date a Unix time falls on in New York.
fn local_days(secs: i64) -> i64 {
    let days = secs.div_euclid(86_400);
    let offset = if is_dst(days) { 4 } else { 5 };
    (secs - offset * 3600).div_euclid(86_400)
}

fn is_open(secs: i64) -> bool {
    let days = local_days(secs);
    is_session_day(days) && secs >= open_of(days) && secs < close_of(days)
}

/// The latest instant the market has traded up to: now while open, else the last close.
fn traded_until(now: i64) -> i64 {
    if is_open(now) {
        return now;
    }
    let mut days = local_days(now);
    if is_session_day(days) && now >= close_of(days) {
        return close_of(days);
    }
    loop {
        days -= 1;
        if is_session_day(days) {
            return close_of(days);
        }
    }
}

fn day_string(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}{m:02}{d:02}")
}

fn clock_string(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rest = secs.rem_euclid(86_400);
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        day_string(days),
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// `20261223 14:30:00 ...` or `20261223` read as a Unix time (UTC); empty is None.
fn parse_end(text: &str) -> Option<i64> {
    let mut parts = text.split_whitespace();
    let date = parts.next()?;
    if date.len() != 8 {
        return None;
    }
    let (y, m, d) = (
        date[0..4].parse().ok()?,
        date[4..6].parse().ok()?,
        date[6..8].parse().ok()?,
    );
    let mut secs = days_from_civil(y, m, d) * 86_400;
    if let Some(time) = parts.next() {
        let mut fields = time.split(':');
        secs += fields.next()?.parse::<i64>().ok()? * 3600;
        secs += fields.next()?.parse::<i64>().ok()? * 60;
        secs += fields.next()?.parse::<i64>().ok()?;
    } else {
        secs += 86_399;
    }
    Some(secs)
}

// ---- The market ----

#[derive(Clone)]
pub struct Stock {
    pub con_id: i32,
    pub symbol: &'static str,
    pub name: &'static str,
    pub primary: &'static str,
    pub currency: &'static str,
    pub sec_type: &'static str,
    pub stock_type: &'static str,
    pub base: f64,
    /// A future's contract month (`YYYYMM`), last trading day (`YYYYMMDD`) and multiplier; empty
    /// for a share.
    pub month: &'static str,
    pub expiry: &'static str,
    pub multiplier: f64,
}

impl Stock {
    /// Interactive Brokers writes a share class with a space.
    fn local(&self) -> &str {
        self.symbol
    }
}

const STOCKS: &[Stock] = &[
    Stock {
        con_id: 265_598,
        symbol: "AAPL",
        name: "APPLE INC",
        primary: "NASDAQ",
        currency: "USD",
        sec_type: "STK",
        stock_type: "COMMON",
        base: 190.0,
        month: "",
        expiry: "",
        multiplier: 0.0,
    },
    Stock {
        con_id: 272_093,
        symbol: "MSFT",
        name: "MICROSOFT CORP",
        primary: "NASDAQ",
        currency: "USD",
        sec_type: "STK",
        stock_type: "COMMON",
        base: 420.0,
        month: "",
        expiry: "",
        multiplier: 0.0,
    },
    Stock {
        con_id: 756_733,
        symbol: "SPY",
        name: "SPDR S&P 500 ETF TRUST",
        primary: "ARCA",
        currency: "USD",
        sec_type: "STK",
        stock_type: "ETF",
        base: 560.0,
        month: "",
        expiry: "",
        multiplier: 0.0,
    },
    Stock {
        con_id: 72_063_691,
        symbol: "BRK B",
        name: "BERKSHIRE HATHAWAY INC-CL B",
        primary: "NYSE",
        currency: "USD",
        sec_type: "STK",
        stock_type: "COMMON",
        base: 470.0,
        month: "",
        expiry: "",
        multiplier: 0.0,
    },
    // Listings a search finds that the gateway leaves out: another currency, another kind, a pink
    // sheet.
    Stock {
        con_id: 38_709_041,
        symbol: "AAPL",
        name: "APPLE INC",
        primary: "MEXI",
        currency: "MXN",
        sec_type: "STK",
        stock_type: "COMMON",
        base: 3_300.0,
        month: "",
        expiry: "",
        multiplier: 0.0,
    },
    Stock {
        con_id: 265_599,
        symbol: "AAPL",
        name: "APPLE INC WARRANT",
        primary: "EUWAX",
        currency: "EUR",
        sec_type: "WAR",
        stock_type: "",
        base: 12.0,
        month: "",
        expiry: "",
        multiplier: 0.0,
    },
    Stock {
        con_id: 99_000_001,
        symbol: "AAPLX",
        name: "APPLE PINK SHEET LISTING",
        primary: "PINK",
        currency: "USD",
        sec_type: "STK",
        stock_type: "COMMON",
        base: 2.0,
        month: "",
        expiry: "",
        multiplier: 0.0,
    },
];

const fn future(
    con_id: i32,
    symbol: &'static str,
    exchange: &'static str,
    month: &'static str,
    expiry: &'static str,
    multiplier: f64,
    base: f64,
) -> Stock {
    Stock {
        con_id,
        symbol,
        name: "FUTURE",
        primary: exchange,
        currency: "USD",
        sec_type: "FUT",
        stock_type: "",
        base,
        month,
        expiry,
        multiplier,
    }
}

/// E-mini S&P 500 quarters around the tests' day, silver beside the micro that shares its
/// symbol, and a monthly (oil), a delivered (gold), a grain (corn) and a small-priced (yen)
/// product, and the euro beside the mini listed under its symbol.
const FUTURES: &[Stock] = &[
    future(500_001, "ES", "CME", "202609", "20260918", 50.0, 6_000.0),
    future(500_002, "ES", "CME", "202612", "20261218", 50.0, 6_050.0),
    future(500_003, "ES", "CME", "202703", "20270319", 50.0, 6_100.0),
    future(500_004, "ES", "CME", "202706", "20270618", 50.0, 6_150.0),
    future(500_005, "SI", "COMEX", "202703", "20270329", 5_000.0, 30.0),
    future(500_006, "SI", "COMEX", "202703", "20270329", 1_000.0, 30.0),
    future(500_007, "CL", "NYMEX", "202607", "20260622", 1_000.0, 70.0),
    future(500_008, "CL", "NYMEX", "202608", "20260721", 1_000.0, 70.0),
    future(500_009, "CL", "NYMEX", "202609", "20260820", 1_000.0, 70.0),
    future(500_010, "CL", "NYMEX", "202610", "20260922", 1_000.0, 70.0),
    future(500_011, "CL", "NYMEX", "202611", "20261020", 1_000.0, 70.0),
    future(500_012, "CL", "NYMEX", "202612", "20261120", 1_000.0, 70.0),
    future(500_013, "CL", "NYMEX", "202701", "20261221", 1_000.0, 70.0),
    future(500_014, "CL", "NYMEX", "202702", "20270120", 1_000.0, 70.0),
    future(500_015, "CL", "NYMEX", "202703", "20270222", 1_000.0, 70.0),
    future(500_016, "CL", "NYMEX", "202704", "20270322", 1_000.0, 70.0),
    future(500_017, "GC", "COMEX", "202608", "20260827", 100.0, 2_600.0),
    future(500_018, "GC", "COMEX", "202610", "20261028", 100.0, 2_600.0),
    future(500_019, "GC", "COMEX", "202612", "20261229", 100.0, 2_600.0),
    future(500_020, "GC", "COMEX", "202702", "20270224", 100.0, 2_600.0),
    future(500_021, "GC", "COMEX", "202704", "20270428", 100.0, 2_600.0),
    future(500_022, "ZC", "CBOT", "202609", "20260914", 5_000.0, 450.0),
    future(500_023, "ZC", "CBOT", "202612", "20261214", 5_000.0, 450.0),
    future(500_024, "ZC", "CBOT", "202703", "20270312", 5_000.0, 450.0),
    future(500_025, "ZC", "CBOT", "202705", "20270514", 5_000.0, 450.0),
    future(
        500_026,
        "JPY",
        "CME",
        "202609",
        "20260914",
        12_500_000.0,
        0.0064,
    ),
    future(
        500_027,
        "JPY",
        "CME",
        "202612",
        "20261214",
        12_500_000.0,
        0.0064,
    ),
    future(
        500_028,
        "JPY",
        "CME",
        "202703",
        "20270315",
        12_500_000.0,
        0.0064,
    ),
    future(
        500_029,
        "JPY",
        "CME",
        "202706",
        "20270614",
        12_500_000.0,
        0.0064,
    ),
    future(500_030, "EUR", "CME", "202703", "20270315", 125_000.0, 1.08),
    future(500_031, "EUR", "CME", "202703", "20270315", 62_500.0, 1.08),
    // Kept in dollars, which the program does not do for wheat: the units are read, not assumed.
    future(500_032, "KE", "CBOT", "202703", "20270312", 5_000.0, 5.5),
];

fn price_at(base: f64, secs: f64) -> f64 {
    let wave = 1.0
        + 0.03 * (secs / (86_400.0 * 6.3)).sin()
        + 0.004 * (secs / 5400.0).sin()
        + 0.001 * (secs / 300.0).sin();
    round(base, base * wave)
}

/// `value` to the places a market priced around `base` is quoted in.
fn round(base: f64, value: f64) -> f64 {
    let places = if base < 1.0 { 10_000_000.0 } else { 100.0 };
    (value * places).round() / places
}

/// One minute of trading: open, high, low, close, volume in shares.
#[derive(Clone, Copy)]
pub struct Candle {
    pub start: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i64,
}

/// The minute that begins at `start`, as far as `now` has seen of it.
fn minute(stock: &Stock, start: i64, now: i64) -> Candle {
    let end = (start + MINUTE).min(now);
    let open = price_at(stock.base, start as f64);
    let close = price_at(stock.base, end as f64);
    let m = start / MINUTE;
    let reach = stock.base * 0.0004 * ((m % 7) + 1) as f64;
    let high = round(stock.base, open.max(close) + reach);
    let low = round(stock.base, open.min(close) - reach);
    let share = (end - start) as f64 / MINUTE as f64;
    Candle {
        start,
        open,
        high,
        low,
        close,
        volume: ((800 + (m % 37) * 20) as f64 * share).round() as i64,
    }
}

/// The bar of `size` seconds from `start`, made of the minutes it holds that have begun by `now`
/// and end by `limit`. `None` when it has begun none.
fn bar_of(stock: &Stock, start: i64, size: i64, limit: i64, now: i64) -> Option<Candle> {
    let end = (start + size).min(limit);
    let mut bar: Option<Candle> = None;
    let mut at = start;
    while at < end && at < now {
        let candle = minute(stock, at, now);
        bar = Some(match bar {
            None => candle,
            Some(held) => Candle {
                start: held.start,
                open: held.open,
                high: held.high.max(candle.high),
                low: held.low.min(candle.low),
                close: candle.close,
                volume: held.volume + candle.volume,
            },
        });
        at += MINUTE;
    }
    bar
}

#[derive(Clone, Copy)]
enum Window {
    Days(i64),
    Seconds(i64),
}

fn parse_duration(text: &str) -> Option<Window> {
    let mut parts = text.split_whitespace();
    let count: i64 = parts.next()?.parse().ok()?;
    Some(match parts.next()? {
        "S" => Window::Seconds(count),
        "D" => Window::Days(count),
        "W" => Window::Days(count * 5),
        "M" => Window::Days(count * 21),
        "Y" => Window::Days(count * 252),
        _ => return None,
    })
}

/// 0 for a day.
fn parse_bar_size(text: &str) -> Option<i64> {
    Some(match text {
        "1 min" => 60,
        "2 mins" => 120,
        "3 mins" => 180,
        "5 mins" => 300,
        "10 mins" => 600,
        "15 mins" => 900,
        "20 mins" => 1200,
        "30 mins" => 1800,
        "1 day" => 0,
        _ => return None,
    })
}

fn is_grain(stock: &Stock) -> bool {
    stock.sec_type == "FUT" && stock.primary == "CBOT"
}

/// When `stock`'s session of `day` opens and closes: a future's runs from 18:00 the evening
/// before to 17:00.
fn hours_of(stock: &Stock, day: i64) -> (i64, i64) {
    if is_grain(stock) {
        // 20:00 the evening before to 14:20, with a break `history` leaves out.
        (
            open_of(day) - 13 * 3600 - 1800,
            open_of(day) + 4 * 3600 + 3000,
        )
    } else if stock.sec_type == "FUT" {
        (
            open_of(day) - 15 * 3600 - 1800,
            open_of(day) + 7 * 3600 + 1800,
        )
    } else {
        (open_of(day), close_of(day))
    }
}

/// The bars a history request for `stock` answers, oldest first, as the program cuts them: from
/// the session's open in steps of `size`, the last only as far as `now` has seen.
fn history(
    stock: &Stock,
    size: i64,
    end: i64,
    window: Window,
    now: i64,
) -> Vec<(Option<i64>, Candle)> {
    let hours = |day| hours_of(stock, day);
    let last_day = stock
        .expiry
        .parse::<i64>()
        .ok()
        .map(|date| days_from_civil(date / 10_000, date / 100 % 100, date % 100));
    let mut days = Vec::new();
    let mut day = local_days(end);
    let floor = day - 4000;
    while day > floor {
        if is_session_day(day) && hours(day).0 < end && last_day.is_none_or(|last| day <= last) {
            let wanted = match window {
                Window::Days(n) => (days.len() as i64) < n,
                Window::Seconds(n) => hours(day).1 > end - n,
            };
            if !wanted {
                break;
            }
            days.push(day);
        }
        day -= 1;
    }
    days.reverse();
    let mut bars = Vec::new();
    for day in days {
        let (open, close) = hours(day);
        if size == 0 {
            if let Some(candle) = bar_of(stock, open, close - open, close, end.min(now)) {
                bars.push((Some(day), candle));
            }
            continue;
        }
        let mut start = open;
        while start < close && start < end {
            let complete = start + size <= end.min(now);
            let current = end >= now && start <= now;
            // Grains rest from 08:45 to 09:30.
            let resting = is_grain(stock) && (open_of(day) - 2700..open_of(day)).contains(&start);
            if (complete || current) && !resting {
                if let Window::Seconds(n) = window
                    && start < end - n
                {
                    start += size;
                    continue;
                }
                if let Some(candle) = bar_of(stock, start, size, close, end.min(now)) {
                    bars.push((None, candle));
                }
            }
            start += size;
        }
    }
    bars
}

fn bar_message(day: Option<i64>, candle: Candle) -> wire::HistoricalDataBar {
    wire::HistoricalDataBar {
        date: Some(match day {
            Some(day) => day_string(day),
            None => candle.start.to_string(),
        }),
        open: Some(candle.open),
        high: Some(candle.high),
        low: Some(candle.low),
        close: Some(candle.close),
        volume: Some(candle.volume.to_string()),
        wap: Some(format!("{:.2}", (candle.high + candle.low) / 2.0)),
        bar_count: Some(1),
    }
}

// ---- The server ----

/// What a test or the example changes about the program's behaviour.
#[derive(Clone)]
pub struct Options {
    /// The account has no real-time subscription: only delayed data answers.
    pub delayed_only: bool,
    /// Contracts nobody has traded or bids for: the program's `-1` for a side with no quote,
    /// and no last price.
    pub untraded_options: bool,
    /// History is answered and kept bars never update, without a word: what the program does with
    /// no real-time permission.
    pub silent_updates: bool,
    /// No data is served at all, as for an account with no subscription and no delayed data:
    /// requests for prices and for history are refused.
    pub refuse_market_data: bool,
    /// A history request this soon after another is refused with the pacing code.
    pub pacing_gap: Option<Duration>,
    /// How often the live bars and prices tick.
    pub update_every: Duration,
    /// Client ids another connection holds.
    pub held_ids: HashSet<i32>,
    /// The program closes the connection after this many requests.
    pub drop_after: Option<usize>,
    /// Questions about contracts and history get no answer at all, as when its data service
    /// stalls.
    pub silent_answers: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            delayed_only: false,
            untraded_options: false,
            silent_updates: false,
            refuse_market_data: false,
            pacing_gap: None,
            update_every: Duration::from_millis(300),
            held_ids: HashSet::new(),
            drop_after: None,
            silent_answers: false,
        }
    }
}

/// A request the program was sent, for a test to count.
#[derive(Clone, Debug)]
pub struct Request {
    pub kind: &'static str,
    pub detail: String,
    pub at: Instant,
}

struct Shared {
    options: Mutex<Options>,
    now: AtomicI64,
    stop: AtomicBool,
    log: Mutex<Vec<Request>>,
    streams: Mutex<Vec<TcpStream>>,
    last_history: Mutex<Option<Instant>>,
    accepted: Mutex<Vec<i32>>,
}

impl Shared {
    fn now(&self) -> i64 {
        match self.now.load(Ordering::Relaxed) {
            0 => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|since| since.as_secs() as i64)
                .unwrap_or(0),
            fixed => fixed,
        }
    }

    fn note(&self, kind: &'static str, detail: String) {
        self.log.lock().unwrap().push(Request {
            kind,
            detail,
            at: Instant::now(),
        });
    }
}

pub struct FakeTws {
    address: SocketAddr,
    shared: Arc<Shared>,
}

impl FakeTws {
    /// Listens on `address` (`127.0.0.1:0` picks a port).
    pub fn start(address: &str) -> std::io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        let address = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared {
            options: Mutex::new(Options::default()),
            now: AtomicI64::new(0),
            stop: AtomicBool::new(false),
            log: Mutex::new(Vec::new()),
            streams: Mutex::new(Vec::new()),
            last_history: Mutex::new(None),
            accepted: Mutex::new(Vec::new()),
        });
        let accepting = shared.clone();
        std::thread::Builder::new()
            .name("fake-tws".to_owned())
            .spawn(move || {
                // Polled rather than blocked on, so `stop` needs no connection of its own to wake it.
                while !accepting.stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let shared = accepting.clone();
                            let _ = std::thread::Builder::new()
                                .name("fake-tws-client".to_owned())
                                .spawn(move || {
                                    let _ = serve(stream, shared);
                                });
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
            })?;
        Ok(Self { address, shared })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    pub fn options(&self) -> MutexGuard<'_, Options> {
        self.shared.options.lock().unwrap()
    }

    /// Pins the program's clock (Unix seconds); 0 follows the system's.
    pub fn set_now(&self, secs: i64) {
        self.shared.now.store(secs, Ordering::Relaxed);
    }

    pub fn now(&self) -> i64 {
        self.shared.now()
    }

    /// Every request received so far, oldest first.
    pub fn requests(&self) -> Vec<Request> {
        self.shared.log.lock().unwrap().clone()
    }

    pub fn requests_of(&self, kind: &str) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|request| request.kind == kind)
            .collect()
    }

    /// The requests of `kind` once `count` of them are in, or those there are after two seconds:
    /// for what the program sends without waiting for an answer.
    pub fn wait_for(&self, kind: &str, count: usize) -> Vec<Request> {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            let found = self.requests_of(kind);
            if found.len() >= count || std::time::Instant::now() >= deadline {
                return found;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The client ids that connected, in order.
    pub fn client_ids(&self) -> Vec<i32> {
        self.shared.accepted.lock().unwrap().clone()
    }

    /// Closes every connection, as the program does when it is restarted or loses its login.
    pub fn disconnect_all(&self) {
        for stream in self.shared.streams.lock().unwrap().drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.disconnect_all();
    }
}

impl Drop for FakeTws {
    fn drop(&mut self) {
        self.stop();
    }
}

type Writer = Arc<Mutex<TcpStream>>;

fn frame(id: i32, message: &impl Message) -> Vec<u8> {
    let body = message.encode_to_vec();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&((4 + body.len()) as u32).to_be_bytes());
    out.extend_from_slice(&(id + PROTOBUF).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn send(writer: &Writer, id: i32, message: &impl Message) -> std::io::Result<()> {
    writer.lock().unwrap().write_all(&frame(id, message))
}

fn send_error(
    writer: &Writer,
    shared: &Shared,
    req_id: i32,
    code: i32,
    text: &str,
) -> std::io::Result<()> {
    send(
        writer,
        ERROR,
        &wire::ErrorMessage {
            id: Some(req_id),
            error_time: Some(shared.now() * 1000),
            error_code: Some(code),
            error_msg: Some(text.to_owned()),
        },
    )
}

fn read_exact(stream: &mut TcpStream, len: usize) -> std::io::Result<Vec<u8>> {
    let mut buffer = vec![0u8; len];
    stream.read_exact(&mut buffer)?;
    Ok(buffer)
}

fn read_frame(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let len = u32::from_be_bytes(read_exact(stream, 4)?.try_into().unwrap()) as usize;
    if len > 1 << 20 {
        return Err(std::io::Error::other("frame too long"));
    }
    read_exact(stream, len)
}

enum Sub {
    Bars { stock: Stock, size: i64, sent: i64 },
    Ticks { stock: Stock, delayed: bool },
}

/// The stocks or futures `contract` names at `now` (Unix seconds): an expired future only for a
/// request that asks for expired ones, as the program answers.
fn find(contract: &wire::Contract, now: i64) -> Vec<&'static Stock> {
    let (year, month, day) = degenview_market_core::calendar::civil_from_days(now / 86_400);
    let today = format!("{year}{month:02}{day:02}");
    let expired_too = contract.include_expired.unwrap_or(false);
    let symbol = contract
        .symbol
        .clone()
        .unwrap_or_default()
        .replace('.', " ");
    let primary = contract.primary_exch.clone().unwrap_or_default();
    let currency = contract.currency.clone().unwrap_or_default();
    let sec_type = contract.sec_type.clone().unwrap_or_default();
    let wanted = contract.con_id.unwrap_or(0);
    // Options are priced as their share is, which is enough for the wire. A contract is named by
    // its local symbol, a date's list by the share's.
    if sec_type == "OPT" {
        let local = contract.local_symbol.clone().unwrap_or_default();
        let root = match local.get(..6) {
            Some(root) => root.trim().to_owned(),
            None => symbol.replace(' ', ""),
        };
        return STOCKS
            .iter()
            .filter(|stock| stock.symbol.replace(' ', "") == root)
            .collect();
    }
    if sec_type == "FUT" || FUTURES.iter().any(|future| future.con_id == wanted) {
        let exchange = contract.exchange.clone().unwrap_or_default();
        return FUTURES
            .iter()
            .filter(|future| expired_too || future.expiry >= today.as_str())
            .filter(|future| {
                if wanted != 0 {
                    future.con_id == wanted
                } else {
                    future.symbol == symbol && future.primary == exchange
                }
            })
            .collect();
    }
    STOCKS
        .iter()
        .filter(|stock| {
            if wanted != 0 {
                return stock.con_id == wanted;
            }
            (stock.symbol.eq_ignore_ascii_case(&symbol)
                || stock.local().eq_ignore_ascii_case(&symbol))
                && (sec_type.is_empty() || stock.sec_type == sec_type)
                && (primary.is_empty() || stock.primary == primary)
                && (currency.is_empty() || stock.currency == currency)
        })
        .collect()
}

/// The trading class of a future: the exchange's root, which is not always the program's symbol.
fn class_of(stock: &Stock) -> &'static str {
    match (stock.symbol, stock.multiplier as i64) {
        ("SI", 1_000) => "SIL",
        ("JPY", _) => "6J",
        ("EUR", 125_000) => "6E",
        ("EUR", _) => "E7",
        (symbol, _) => symbol,
    }
}

fn contract_of(stock: &Stock) -> wire::Contract {
    if stock.sec_type == "FUT" {
        return wire::Contract {
            con_id: Some(stock.con_id),
            symbol: Some(stock.symbol.to_owned()),
            sec_type: Some(stock.sec_type.to_owned()),
            exchange: Some(stock.primary.to_owned()),
            currency: Some(stock.currency.to_owned()),
            last_trade_date: Some(stock.expiry.to_owned()),
            multiplier: Some(stock.multiplier),
            local_symbol: Some(stock.symbol.to_owned()),
            trading_class: Some(class_of(stock).to_owned()),
            ..Default::default()
        };
    }
    wire::Contract {
        con_id: Some(stock.con_id),
        symbol: Some(stock.symbol.to_owned()),
        sec_type: Some(stock.sec_type.to_owned()),
        exchange: Some("SMART".to_owned()),
        primary_exch: Some(stock.primary.to_owned()),
        currency: Some(stock.currency.to_owned()),
        local_symbol: Some(stock.symbol.to_owned()),
        trading_class: Some(stock.symbol.replace(' ', "")),
        ..Default::default()
    }
}

/// The dates every share's options expire on.
pub const EXPIRIES: [&str; 2] = ["20261218", "20270115"];

/// Calls and puts at five strikes around the share's base price.
fn options_of(stock: &Stock, expiry: &str) -> Vec<wire::Contract> {
    let middle = (stock.base / 5.0).round() * 5.0;
    let root = stock.symbol.replace(' ', "");
    (-2..=2)
        .flat_map(|step| ["C", "P"].map(|right| (middle + f64::from(step) * 5.0, right)))
        .map(|(strike, right)| wire::Contract {
            con_id: Some(stock.con_id),
            symbol: Some(stock.symbol.to_owned()),
            sec_type: Some("OPT".to_owned()),
            last_trade_date: Some(expiry.to_owned()),
            strike: Some(strike),
            right: Some(right.to_owned()),
            multiplier: Some(100.0),
            exchange: Some("SMART".to_owned()),
            currency: Some(stock.currency.to_owned()),
            local_symbol: Some(format!(
                "{root:<6}{}{right}{:08}",
                &expiry[2..],
                (strike * 1000.0) as u64
            )),
            trading_class: Some(root.clone()),
            ..Default::default()
        })
        .collect()
}

fn serve(mut stream: TcpStream, shared: Arc<Shared>) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    shared.streams.lock().unwrap().push(stream.try_clone()?);
    // The handshake: "API\0", then "v213..228" with a length.
    let prefix = read_exact(&mut stream, 4)?;
    if prefix != b"API\0" {
        return Ok(());
    }
    let _versions = read_frame(&mut stream)?;
    let ack = format!("{SERVER_VERSION}\0{}\0", clock_string(shared.now()));
    let mut packet = (ack.len() as u32).to_be_bytes().to_vec();
    packet.extend_from_slice(ack.as_bytes());
    stream.write_all(&packet)?;
    let writer: Writer = Arc::new(Mutex::new(stream.try_clone()?));
    let subs: Arc<Mutex<HashMap<i32, Sub>>> = Arc::new(Mutex::new(HashMap::new()));
    let closed = Arc::new(AtomicBool::new(false));
    let mut market_data_type = 1;
    let mut requests = 0usize;
    let mut ticker_started = false;
    loop {
        let body = match read_frame(&mut stream) {
            Ok(body) => body,
            Err(error) => {
                closed.store(true, Ordering::Relaxed);
                return Err(error);
            }
        };
        if body.len() < 4 {
            continue;
        }
        let id = i32::from_be_bytes(body[0..4].try_into().unwrap());
        let id = if id > PROTOBUF { id - PROTOBUF } else { id };
        let payload = &body[4..];
        requests += 1;
        let drop_after = shared.options.lock().unwrap().drop_after;
        if id != START_API && drop_after.is_some_and(|limit| requests > limit) {
            closed.store(true, Ordering::Relaxed);
            let _ = stream.shutdown(Shutdown::Both);
            return Ok(());
        }
        if matches!(id, REQUEST_CONTRACT_DATA | REQUEST_HISTORICAL_DATA)
            && shared.options.lock().unwrap().silent_answers
        {
            continue;
        }
        match id {
            START_API => {
                let request = wire::StartApiRequest::decode(payload).unwrap_or_default();
                let client_id = request.client_id.unwrap_or(0);
                shared.note("start", format!("client {client_id}"));
                if shared.options.lock().unwrap().held_ids.contains(&client_id) {
                    send_error(
                        &writer,
                        &shared,
                        -1,
                        CLIENT_ID_IN_USE,
                        "Unable to connect as the client id is already in use. Retry with a unique client id.",
                    )?;
                    closed.store(true, Ordering::Relaxed);
                    let _ = stream.shutdown(Shutdown::Both);
                    return Ok(());
                }
                shared.accepted.lock().unwrap().push(client_id);
                send(
                    &writer,
                    NEXT_VALID_ID,
                    &wire::NextValidId { order_id: Some(1) },
                )?;
                send(
                    &writer,
                    MANAGED_ACCOUNTS,
                    &wire::ManagedAccounts {
                        accounts_list: Some("DU0000000".to_owned()),
                    },
                )?;
                if !ticker_started {
                    ticker_started = true;
                    let (writer, subs, closed, shared) =
                        (writer.clone(), subs.clone(), closed.clone(), shared.clone());
                    std::thread::Builder::new()
                        .name("fake-tws-ticker".to_owned())
                        .spawn(move || ticker(writer, subs, closed, shared))?;
                }
            }
            REQUEST_MARKET_DATA_TYPE => {
                let request = wire::MarketDataTypeRequest::decode(payload).unwrap_or_default();
                market_data_type = request.market_data_type.unwrap_or(1);
                shared.note("market-data-type", market_data_type.to_string());
            }
            REQUEST_MATCHING_SYMBOLS => {
                let request = wire::MatchingSymbolsRequest::decode(payload).unwrap_or_default();
                let pattern = request.pattern.unwrap_or_default().to_uppercase();
                shared.note("search", pattern.clone());
                let descriptions = STOCKS
                    .iter()
                    .filter(|stock| {
                        !pattern.is_empty()
                            && (stock.symbol.starts_with(&pattern) || stock.name.contains(&pattern))
                    })
                    .map(|stock| wire::ContractDescription {
                        contract: Some(contract_of(stock)),
                        derivative_sec_types: vec!["OPT".to_owned()],
                    })
                    .collect();
                send(
                    &writer,
                    SYMBOL_SAMPLES,
                    &wire::SymbolSamples {
                        req_id: request.req_id,
                        contract_descriptions: descriptions,
                    },
                )?;
            }
            REQUEST_CONTRACT_DATA => {
                let request = wire::ContractDataRequest::decode(payload).unwrap_or_default();
                let req_id = request.req_id.unwrap_or(0);
                let found = request
                    .contract
                    .as_ref()
                    .map(|contract| find(contract, shared.now()))
                    .unwrap_or_default();
                shared.note(
                    "contract",
                    request
                        .contract
                        .as_ref()
                        .and_then(|contract| contract.symbol.clone())
                        .unwrap_or_default(),
                );
                if found.is_empty() {
                    send_error(
                        &writer,
                        &shared,
                        req_id,
                        NO_SECURITY_DEFINITION,
                        "No security definition has been found for the request",
                    )?;
                    continue;
                }
                let asked = request.contract.clone().unwrap_or_default();
                if asked.sec_type.as_deref() == Some("OPT") {
                    let expiry = asked.last_trade_date.unwrap_or_default();
                    for contract in options_of(found[0], &expiry) {
                        send(
                            &writer,
                            CONTRACT_DATA,
                            &wire::ContractData {
                                req_id: Some(req_id),
                                contract: Some(contract),
                                contract_details: Some(wire::ContractDetails::default()),
                            },
                        )?;
                    }
                    send(
                        &writer,
                        CONTRACT_DATA_END,
                        &wire::ContractDataEnd {
                            req_id: Some(req_id),
                        },
                    )?;
                    continue;
                }
                for stock in found {
                    let month = Some(stock.month.to_owned()).filter(|month| !month.is_empty());
                    let expiry = Some(stock.expiry.to_owned()).filter(|day| !day.is_empty());
                    send(
                        &writer,
                        CONTRACT_DATA,
                        &wire::ContractData {
                            req_id: Some(req_id),
                            contract: Some(contract_of(stock)),
                            contract_details: Some(wire::ContractDetails {
                                market_name: Some(stock.symbol.replace(' ', "")),
                                min_tick: Some("0.01".to_owned()),
                                valid_exchanges: Some("SMART,NYSE,NASDAQ,ARCA".to_owned()),
                                long_name: Some(stock.name.to_owned()),
                                time_zone_id: Some("US/Eastern".to_owned()),
                                market_rule_ids: Some("26".to_owned()),
                                stock_type: Some(stock.stock_type.to_owned()),
                                contract_month: month,
                                real_expiration_date: expiry,
                                price_magnifier: Some(if stock.symbol == "ZC" { 100 } else { 1 }),
                            }),
                        },
                    )?;
                }
                send(
                    &writer,
                    CONTRACT_DATA_END,
                    &wire::ContractDataEnd {
                        req_id: Some(req_id),
                    },
                )?;
            }
            REQUEST_OPTION_PARAMETERS => {
                let request = wire::OptionParametersRequest::decode(payload).unwrap_or_default();
                shared.note(
                    "option-parameters",
                    request.underlying_symbol.unwrap_or_default(),
                );
                send(
                    &writer,
                    OPTION_PARAMETER,
                    &wire::OptionParameter {
                        req_id: request.req_id,
                        exchange: Some("SMART".to_owned()),
                        underlying_con_id: None,
                        trading_class: None,
                        multiplier: Some("100".to_owned()),
                        expirations: EXPIRIES.map(str::to_owned).to_vec(),
                        strikes: Vec::new(),
                    },
                )?;
                send(
                    &writer,
                    OPTION_PARAMETER_END,
                    &wire::ContractDataEnd {
                        req_id: request.req_id,
                    },
                )?;
            }
            REQUEST_HISTORICAL_DATA => {
                let request = wire::HistoricalDataRequest::decode(payload).unwrap_or_default();
                let req_id = request.req_id.unwrap_or(0);
                let contract = request.contract.clone().unwrap_or_default();
                let size_text = request.bar_size_setting.clone().unwrap_or_default();
                let duration_text = request.duration.clone().unwrap_or_default();
                let keep = request.keep_up_to_date.unwrap_or(false);
                shared.note(
                    "historical",
                    format!(
                        "{} {size_text} {duration_text} end={:?} keep={keep}",
                        contract.symbol.clone().unwrap_or_default(),
                        request.end_date_time.clone().unwrap_or_default()
                    ),
                );
                let (gap, refused) = {
                    let options = shared.options.lock().unwrap();
                    (options.pacing_gap, options.refuse_market_data)
                };
                if refused {
                    send_error(
                        &writer,
                        &shared,
                        req_id,
                        PACING_VIOLATION,
                        "Historical Market Data Service error message:No market data permissions for NASDAQ STK",
                    )?;
                    continue;
                }
                let slow = {
                    let mut last = shared.last_history.lock().unwrap();
                    let slow = matches!((*last, gap), (Some(at), Some(gap)) if at.elapsed() < gap);
                    *last = Some(Instant::now());
                    slow
                };
                if slow {
                    send_error(
                        &writer,
                        &shared,
                        req_id,
                        PACING_VIOLATION,
                        "Historical Market Data Service error message:Historical data request pacing violation",
                    )?;
                    continue;
                }
                let found = find(&contract, shared.now());
                let (Some(stock), Some(size), Some(window)) = (
                    found.first().copied(),
                    parse_bar_size(&size_text),
                    parse_duration(&duration_text),
                ) else {
                    send_error(
                        &writer,
                        &shared,
                        req_id,
                        NO_SECURITY_DEFINITION,
                        "No security definition has been found for the request",
                    )?;
                    continue;
                };
                let now = shared.now();
                let end = request
                    .end_date_time
                    .as_deref()
                    .and_then(parse_end)
                    .unwrap_or(now);
                let bars = history(stock, size, end, window, now);
                let start = bars.first().map_or(end, |(_, candle)| candle.start);
                send(
                    &writer,
                    HISTORICAL_DATA,
                    &wire::HistoricalData {
                        req_id: Some(req_id),
                        historical_data_bars: bars
                            .iter()
                            .map(|(daily, candle)| bar_message(*daily, *candle))
                            .collect(),
                    },
                )?;
                send(
                    &writer,
                    HISTORICAL_DATA_END,
                    &wire::HistoricalDataEnd {
                        req_id: Some(req_id),
                        start_date_str: Some(clock_string(start)),
                        end_date_str: Some(clock_string(end)),
                    },
                )?;
                if keep {
                    let sent = bars.last().map_or(0, |(_, candle)| candle.start);
                    subs.lock().unwrap().insert(
                        req_id,
                        Sub::Bars {
                            stock: stock.clone(),
                            size,
                            sent,
                        },
                    );
                }
            }
            CANCEL_HISTORICAL_DATA => {
                let request = wire::CancelRequest::decode(payload).unwrap_or_default();
                shared.note("cancel-historical", request.req_id.unwrap_or(0).to_string());
                subs.lock().unwrap().remove(&request.req_id.unwrap_or(0));
            }
            REQUEST_MARKET_DATA => {
                let request = wire::MarketDataRequest::decode(payload).unwrap_or_default();
                let req_id = request.req_id.unwrap_or(0);
                let contract = request.contract.clone().unwrap_or_default();
                shared.note("market-data", contract.symbol.clone().unwrap_or_default());
                let found = find(&contract, shared.now());
                let Some(stock) = found.first().copied() else {
                    send_error(
                        &writer,
                        &shared,
                        req_id,
                        NO_SECURITY_DEFINITION,
                        "No security definition has been found for the request",
                    )?;
                    continue;
                };
                let options = shared.options.lock().unwrap().clone();
                // Real-time only when the account subscribes; the delayed types (3 and 4) take
                // what there is.
                let delayed = options.delayed_only;
                if options.refuse_market_data || (delayed && market_data_type == 1) {
                    send_error(
                        &writer,
                        &shared,
                        req_id,
                        NOT_SUBSCRIBED,
                        "Requested market data is not subscribed.",
                    )?;
                    continue;
                }
                send(
                    &writer,
                    MARKET_DATA_TYPE,
                    &wire::MarketDataType {
                        req_id: Some(req_id),
                        market_data_type: Some(if delayed { 3 } else { 1 }),
                    },
                )?;
                // The program says so in words first, which refuses nothing.
                if delayed {
                    send_error(
                        &writer,
                        &shared,
                        req_id,
                        DELAYED_INSTEAD,
                        "Requested market data is not subscribed. Displaying delayed market data.",
                    )?;
                }
                if contract.sec_type.as_deref() == Some("OPT") {
                    let local = contract.local_symbol.clone().unwrap_or_default();
                    if options.untraded_options {
                        send_no_quote(&writer, req_id, delayed)?;
                    } else {
                        send_ticks(&writer, req_id, stock, delayed, shared.now())?;
                        send_option_ticks(&writer, req_id, stock, &local, delayed)?;
                    }
                } else {
                    send_ticks(&writer, req_id, stock, delayed, shared.now())?;
                }
                // Nothing moves for a contract nobody quotes.
                if options.untraded_options && contract.sec_type.as_deref() == Some("OPT") {
                    continue;
                }
                subs.lock().unwrap().insert(
                    req_id,
                    Sub::Ticks {
                        stock: stock.clone(),
                        delayed,
                    },
                );
            }
            CANCEL_MARKET_DATA => {
                let request = wire::CancelRequest::decode(payload).unwrap_or_default();
                shared.note(
                    "cancel-market-data",
                    request.req_id.unwrap_or(0).to_string(),
                );
                subs.lock().unwrap().remove(&request.req_id.unwrap_or(0));
            }
            other => shared.note("other", other.to_string()),
        }
    }
}

fn send_ticks(
    writer: &Writer,
    req_id: i32,
    stock: &Stock,
    delayed: bool,
    now: i64,
) -> std::io::Result<()> {
    // A future trades beside and outside the shares' hours, on its own.
    let future = stock.sec_type == "FUT";
    let seen = if future { now } else { traded_until(now) };
    let (last, close, size) = if delayed { (68, 75, 71) } else { (4, 9, 5) };
    // The close of the session before the one `seen` is in.
    let mut day = local_days(seen - 1) - 1;
    while !is_session_day(day) {
        day -= 1;
    }
    let close_at = if future {
        hours_of(stock, day).1
    } else {
        close_of(day)
    };
    let previous = price_at(stock.base, close_at as f64);
    send(
        writer,
        TICK_PRICE,
        &wire::TickPrice {
            req_id: Some(req_id),
            tick_type: Some(close),
            price: Some(previous),
            size: None,
            attr_mask: Some(0),
        },
    )?;
    send(
        writer,
        TICK_PRICE,
        &wire::TickPrice {
            req_id: Some(req_id),
            tick_type: Some(last),
            price: Some(price_at(stock.base, seen as f64)),
            size: Some("100".to_owned()),
            attr_mask: Some(0),
        },
    )?;
    send(
        writer,
        TICK_SIZE,
        &wire::TickSize {
            req_id: Some(req_id),
            tick_type: Some(size),
            size: Some("100".to_owned()),
        },
    )
}

/// What only a contract's stream carries: its bid and ask, volume and open interest.
fn send_option_ticks(
    writer: &Writer,
    req_id: i32,
    stock: &Stock,
    local_symbol: &str,
    delayed: bool,
) -> std::io::Result<()> {
    let (bid, ask, volume) = if delayed { (66, 67, 74) } else { (1, 2, 8) };
    for (tick_type, price) in [(bid, stock.base - 0.05), (ask, stock.base + 0.05)] {
        send(
            writer,
            TICK_PRICE,
            &wire::TickPrice {
                req_id: Some(req_id),
                tick_type: Some(tick_type),
                price: Some(price),
                size: None,
                attr_mask: Some(0),
            },
        )?;
    }
    // The open interest comes on the tick for the contract's right; the other is zero.
    let call = local_symbol.as_bytes().get(12) == Some(&b'C');
    for (tick_type, size) in [
        (volume, "25"),
        (27, if call { "300" } else { "0" }),
        (28, if call { "0" } else { "200" }),
    ] {
        send(
            writer,
            TICK_SIZE,
            &wire::TickSize {
                req_id: Some(req_id),
                tick_type: Some(tick_type),
                size: Some(size.to_owned()),
            },
        )?;
    }
    Ok(())
}

/// A contract with no quote on either side: a price of `-1` with no size.
fn send_no_quote(writer: &Writer, req_id: i32, delayed: bool) -> std::io::Result<()> {
    let sides = if delayed { [66, 67] } else { [1, 2] };
    for tick_type in sides {
        send(
            writer,
            TICK_PRICE,
            &wire::TickPrice {
                req_id: Some(req_id),
                tick_type: Some(tick_type),
                price: Some(-1.0),
                size: Some("0".to_owned()),
                attr_mask: Some(0),
            },
        )?;
    }
    Ok(())
}

/// Pushes what changes: the bar being formed of each live history request, the last price of each
/// price stream.
fn ticker(
    writer: Writer,
    subs: Arc<Mutex<HashMap<i32, Sub>>>,
    closed: Arc<AtomicBool>,
    shared: Arc<Shared>,
) {
    while !closed.load(Ordering::Relaxed) && !shared.stop.load(Ordering::Relaxed) {
        let every = shared.options.lock().unwrap().update_every;
        std::thread::sleep(every);
        let now = shared.now();
        let silent = shared.options.lock().unwrap().silent_updates;
        let mut subs = subs.lock().unwrap();
        for (req_id, sub) in subs.iter_mut() {
            let result = match sub {
                Sub::Bars { stock, size, sent } => {
                    let days = local_days(now);
                    let (open, close) = hours_of(stock, days);
                    if silent || !is_session_day(days) || !(open..close).contains(&now) {
                        continue;
                    }
                    let (daily, size) = if *size == 0 {
                        (Some(days), close - open)
                    } else {
                        (None, *size)
                    };
                    let start = open + (now - open).div_euclid(size) * size;
                    let mut result = Ok(());
                    // A bar that has just ended is sent whole before the next begins.
                    if *sent != 0
                        && *sent < start
                        && let Some(done) = bar_of(stock, *sent, size, close, now)
                    {
                        result = send(
                            &writer,
                            HISTORICAL_DATA_UPDATE,
                            &wire::HistoricalDataUpdate {
                                req_id: Some(*req_id),
                                historical_data_bar: Some(bar_message(daily, done)),
                            },
                        );
                    }
                    *sent = start;
                    if let Some(current) = bar_of(stock, start, size, close, now) {
                        result = result.and_then(|()| {
                            send(
                                &writer,
                                HISTORICAL_DATA_UPDATE,
                                &wire::HistoricalDataUpdate {
                                    req_id: Some(*req_id),
                                    historical_data_bar: Some(bar_message(daily, current)),
                                },
                            )
                        });
                    }
                    result
                }
                Sub::Ticks { stock, delayed } => send_ticks(&writer, *req_id, stock, *delayed, now),
            };
            if result.is_err() {
                closed.store(true, Ordering::Relaxed);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_five_minute_bar_is_the_five_one_minute_bars_it_holds() {
        let stock = &STOCKS[0];
        let day = days_from_civil(2026, 12, 16);
        let end = close_of(day);
        let ones = history(stock, 60, end, Window::Days(1), end + 3600);
        let fives = history(stock, 300, end, Window::Days(1), end + 3600);
        assert_eq!(ones.len() as i64, SESSION_MINUTES);
        assert_eq!(fives.len() as i64, SESSION_MINUTES / 5);
        for (index, (_, five)) in fives.iter().enumerate() {
            let held = &ones[index * 5..index * 5 + 5];
            assert_eq!(five.open, held[0].1.open);
            assert_eq!(five.close, held[4].1.close);
            assert_eq!(
                five.volume,
                held.iter().map(|(_, one)| one.volume).sum::<i64>()
            );
            assert_eq!(
                five.high,
                held.iter()
                    .map(|(_, one)| one.high)
                    .fold(f64::MIN, f64::max)
            );
        }
    }

    #[test]
    fn the_session_follows_new_yorks_clock_and_holidays() {
        // Winter: 09:30 EST is 14:30 UTC. Summer: 09:30 EDT is 13:30 UTC.
        assert_eq!(
            open_of(days_from_civil(2026, 12, 16)) % 86_400,
            14 * 3600 + 1800
        );
        assert_eq!(
            open_of(days_from_civil(2026, 7, 15)) % 86_400,
            13 * 3600 + 1800
        );
        // Thanksgiving, Christmas (a Friday in 2026), Good Friday 2026 (April 3), a Saturday.
        for (y, m, d) in [(2026, 11, 26), (2026, 12, 25), (2026, 4, 3), (2026, 12, 19)] {
            assert!(!is_session_day(days_from_civil(y, m, d)), "{y}-{m}-{d}");
        }
        assert!(is_session_day(days_from_civil(2026, 12, 16)));
    }
}
