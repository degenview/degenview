//! How a venue asks a program the person runs on this computer: Interactive Brokers' Trader
//! Workstation or IB Gateway. There is no web address to ask, and the program holds the person's
//! brokerage session, so the app signs in to nothing: it connects to the port the program listens
//! on, and everything it knows is what that program answers.
//!
//! The port speaks in what a chart needs (bars, listed shares, prices) and not in the program's
//! protocol. The app's side (`service::wiring::gateway`) owns the connection, its reconnecting, the
//! program's request limits and the live feed that keeps the newest bars current; a venue words the
//! question and reads the answer.

use degenview_market_core::Timeframe;

/// The publication lag for delayed US equity data from TWS and IB Gateway.
pub const US_EQUITY_DELAY: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// When a bar opened, as the program states it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stamp {
    /// A bar of minutes: the moment it opened, in milliseconds since 1970.
    Instant(i64),
    /// A bar of a day: the trading date, in days since 1970-01-01.
    Day(i64),
}

/// One bar as the program sends it. The prices are the trades' of the requested session.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub stamp: Stamp,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    /// The shares traded; `None` where the program sends none.
    pub volume: Option<f64>,
}

/// Which bars are asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BarsRequest<'a> {
    /// The share as the program writes it (`AAPL`, `BRK B`).
    pub ticker: &'a str,
    /// A length the program serves itself (`DataSource::natives`).
    pub length: Timeframe,
    /// The selected intraday session for shares, regular for days and options.
    pub session: degenview_market_core::market::session::SessionMode,
    /// Only the bars that opened before this moment (milliseconds), or the newest, which the app
    /// keeps current while a chart asks for them.
    pub before_ms: Option<i64>,
    /// Up to this many, the newest of those that qualify.
    pub count: usize,
}

/// A share or fund the program lists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Share {
    /// As the program writes it (`BRK B`).
    pub ticker: String,
    /// The company or fund.
    pub name: String,
    /// The exchange the share is primarily listed on, as the program names it (`NASDAQ`, `NYSE`).
    pub exchange: String,
    /// What it is priced in (`USD`).
    pub currency: String,
    /// An exchange-traded fund.
    pub fund: bool,
}

/// A share's latest price.
#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    pub ticker: String,
    pub last: f64,
    /// The close of the session before the one the last price is in, where the program says.
    pub previous_close: Option<f64>,
    /// When the last price was made, in milliseconds since 1970.
    pub at_ms: Option<i64>,
    /// Whether the gateway supplied delayed ticks for this share.
    pub delayed: bool,
    /// Whether the exchange is shut.
    pub closed: bool,
}

/// What an option contract last traded and is offered at. A figure the program has none of is
/// `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OptionMark {
    /// The contract as the app names it: `AAPL261218C00200000`.
    pub symbol: String,
    pub last: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    /// Contracts traded in the day.
    pub volume: Option<u64>,
    pub open_interest: Option<u64>,
}

/// Why the program gave no answer, as far as a venue tells the failures apart.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    /// Nothing listens where the program is expected: it is not running, or its API is off, or the
    /// port is not the one it listens on.
    #[error("nothing listens at {0}")]
    NotRunning(String),
    /// The program is running but is not connected to Interactive Brokers (signed out, or the
    /// connection to the farm is down).
    #[error("not connected to Interactive Brokers")]
    Disconnected,
    /// The program refused the request with a code of its own.
    #[error("{message} (code {code})")]
    Refused { code: i32, message: String },
    /// No answer came in time.
    #[error("no answer in time")]
    TimedOut,
    /// An answer that is not what the protocol says.
    #[error("{0}")]
    Malformed(String),
}

impl Error {
    /// The history farm has no rows for the requested period on this exchange.
    pub fn is_no_data(&self) -> bool {
        let Self::Refused { code: 162, message } = self else {
            return false;
        };
        let lower = message.to_ascii_lowercase();
        lower.contains("no data") && !lower.contains("permission") && !lower.contains("pacing")
    }
}

pub trait Gateway: Send + Sync {
    /// Whether the program can be reached: connects if it is not yet.
    fn check(&self) -> Result<(), Error>;

    /// The bars `request` names, oldest first. May answer more than `count`.
    fn bars(&self, request: &BarsRequest<'_>) -> Result<Vec<Bar>, Error>;

    /// The shares and funds whose ticker or name matches `pattern`, as the program lists them.
    fn search(&self, pattern: &str) -> Result<Vec<Share>, Error>;

    /// The latest price of each of `tickers` (a share, or an option contract's symbol). One the
    /// program has no price for is left out.
    fn prices(&self, tickers: &[&str]) -> Result<Vec<Price>, Error>;

    /// The dates options on the share `ticker` expire on, as days since 1970-01-01, soonest
    /// first. Empty for a share with no options.
    fn option_expiries(&self, ticker: &str) -> Result<Vec<i64>, Error>;

    /// The symbols of the contracts on `ticker` that expire on `expiry_day`, calls and puts.
    fn option_contracts(&self, ticker: &str, expiry_day: i64) -> Result<Vec<String>, Error>;

    /// What each of the contracts `symbols` is marked at. One with no figures is left out.
    fn option_marks(&self, symbols: &[&str]) -> Result<Vec<OptionMark>, Error>;
}
