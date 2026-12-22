//! The Twelve Data preset: what a person types to chart Twelve Data's candles (an API key, a few
//! symbols, how long a candle is, how far back) and the web API sources and series it comes to.
//! Pure: the host stores it.
//!
//! Twelve Data's `time_series` answers for one symbol at a time, and its rows do not say which, so
//! a symbol is a source of its own: each one asks for its own series, and each shows its own state
//! on the Data Sources page. The request asks for the oldest candles first from the newest one held
//! (`{since_iso}` is inclusive, so the candle still forming is read again), at most 5,000 of them:
//! a longer gap is caught up in as many checks as it takes.

use super::Secret;
use super::market::Market;
use degenview_data::decode::Format;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::rest::{Auth, MIN_EVERY_SECS, Method, Pagination, RestError, RestSettings};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data::time::TimeFormat;
use degenview_data_core::{DataKind, SymbolCode, SymbolDefinition};
use degenview_market_core::Timeframe;
use std::collections::BTreeMap;

/// Where Twelve Data's candles are asked for.
const ENDPOINT: &str = "https://api.twelvedata.com/time_series";

/// The query parameter Twelve Data takes the key in.
const KEY_PARAMETER: &str = "apikey";

/// The start of a source's name. Twelve Data's own: not interface text.
pub const NAME: &str = "Twelve Data";

/// Put before a symbol to make a series code: `AAPL` is `TD_AAPL`, so that it never takes the name
/// of a series from another source.
const PREFIX: &str = "TD_";

/// The most symbols one sheet adds: each is a source that asks on its own.
pub const MAX_SYMBOLS: usize = 20;

/// The most days of history a form may ask for.
pub const MAX_DAYS: u32 = 3650;

/// The longest wait between checks a form may ask for: a day.
pub const MAX_EVERY_SECS: u64 = 24 * 60 * 60;

/// The most candles one answer holds.
const OUTPUT_SIZE: u32 = 5000;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// How long a candle is. The ones a chart can be built up from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Length {
    Minute,
    Minutes5,
    Minutes15,
    Minutes30,
    Hour,
    Day,
}

impl Length {
    pub const ALL: [Length; 6] = [
        Length::Minute,
        Length::Minutes5,
        Length::Minutes15,
        Length::Minutes30,
        Length::Hour,
        Length::Day,
    ];

    /// The interval as Twelve Data spells it.
    fn interval(self) -> &'static str {
        match self {
            Length::Minute => "1min",
            Length::Minutes5 => "5min",
            Length::Minutes15 => "15min",
            Length::Minutes30 => "30min",
            Length::Hour => "1h",
            Length::Day => "1day",
        }
    }

    pub fn timeframe(self) -> Timeframe {
        match self {
            Length::Minute => Timeframe::MINUTE_1,
            Length::Minutes5 => Timeframe::MINUTE_5,
            Length::Minutes15 => Timeframe::MINUTE_15,
            Length::Minutes30 => Timeframe::MINUTE_30,
            Length::Hour => Timeframe::HOUR_1,
            Length::Day => Timeframe::DAY_1,
        }
    }

    fn intraday(self) -> bool {
        self != Length::Day
    }

    /// How far back to start where the person has not said: a short candle needs less to fill a chart.
    pub fn default_days(self) -> u32 {
        match self {
            Length::Minute => 3,
            Length::Minutes5 | Length::Minutes15 => 7,
            Length::Minutes30 => 30,
            Length::Hour => 60,
            Length::Day => 730,
        }
    }

    /// Seconds between checks where the person has not said: about once for each candle, since a
    /// plan allows only so many requests, and no oftener than an hour for a day's.
    pub fn default_every_secs(self) -> u64 {
        match self {
            Length::Minute => 60,
            Length::Minutes5 => 300,
            Length::Minutes15 => 900,
            Length::Minutes30 => 1800,
            Length::Hour | Length::Day => 3600,
        }
    }
}

/// Why a form cannot be made into sources.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TwelveDataProblem {
    NoSymbols,
    TooManySymbols,
    /// A symbol that cannot be sent as written, or whose series code would be too long.
    Symbol(String),
    /// Two symbols that would be one series.
    Twice(String),
    Days,
    Every,
    NoKey,
    /// What the address or the settings refuse.
    Request(RestError),
}

/// What is typed in the sheet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TwelveDataForm {
    /// The account's API key.
    pub key: Secret,
    /// Separated by commas, spaces or lines.
    pub symbols: String,
    pub length: Length,
    pub market: Market,
    /// Days of history, as typed; empty for the length's own.
    pub days: String,
    /// Seconds between checks, as typed; empty for the length's own.
    pub every: String,
}

impl Default for TwelveDataForm {
    fn default() -> Self {
        Self {
            key: Secret::default(),
            symbols: String::new(),
            length: Length::Minutes5,
            market: Market::UsStocks,
            days: String::new(),
            every: String::new(),
        }
    }
}

/// The symbols as Twelve Data knows them (upper case, no repeats) and the series code of each.
fn parse_symbols(text: &str) -> Result<Vec<(String, SymbolCode)>, TwelveDataProblem> {
    let mut found: Vec<(String, SymbolCode)> = Vec::new();
    for word in text
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|word| !word.is_empty())
    {
        let symbol = word.to_ascii_uppercase();
        // What Twelve Data spells symbols with (`AAPL`, `EUR/USD`, `AAPL:NASDAQ`), and nothing that
        // would change the request they are written into.
        if symbol.len() > 24
            || !symbol
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/.:-_".contains(c))
        {
            return Err(TwelveDataProblem::Symbol(word.to_owned()));
        }
        // `EUR/USD` is `EUR_USD`, `BRK.B` is `BRK_B`: a code has letters, digits and underscores.
        let tail = symbol
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        let code = SymbolCode::parse(&format!("{PREFIX}{tail}"))
            .map_err(|_| TwelveDataProblem::Symbol(word.to_owned()))?;
        if found.iter().any(|(held, _)| *held == symbol) {
            continue;
        }
        if found.iter().any(|(_, held)| *held == code) {
            return Err(TwelveDataProblem::Twice(word.to_owned()));
        }
        found.push((symbol, code));
    }
    match found.len() {
        0 => Err(TwelveDataProblem::NoSymbols),
        count if count > MAX_SYMBOLS => Err(TwelveDataProblem::TooManySymbols),
        _ => Ok(found),
    }
}

impl TwelveDataForm {
    /// The days of history: what was typed, or the length's own.
    pub fn days_asked(&self) -> Result<u32, TwelveDataProblem> {
        match self.days.trim() {
            "" => Ok(self.length.default_days()),
            text => text
                .parse()
                .ok()
                .filter(|days| (1..=MAX_DAYS).contains(days))
                .ok_or(TwelveDataProblem::Days),
        }
    }

    /// Seconds between checks: what was typed, or the length's own.
    pub fn every_asked(&self) -> Result<u64, TwelveDataProblem> {
        match self.every.trim() {
            "" => Ok(self.length.default_every_secs()),
            text => text
                .parse()
                .ok()
                .filter(|secs| (MIN_EVERY_SECS..=MAX_EVERY_SECS).contains(secs))
                .ok_or(TwelveDataProblem::Every),
        }
    }

    /// The key as it is kept: without the space a paste brings along.
    pub fn secret(&self) -> Secret {
        Secret(self.key.0.trim().to_owned())
    }

    /// Whether Twelve Data gives a traded amount with a candle, as it does for what trades on an
    /// exchange. Currency pairs and coins come without one.
    fn has_volume(&self) -> bool {
        matches!(self.market, Market::UsStocks | Market::Futures)
    }

    /// A source for each symbol, with its series, ids made from `id`, asking for history from
    /// `now_ms` back.
    pub fn build(
        &self,
        id: &str,
        now_ms: i64,
    ) -> Result<Vec<(SourceDefinition, SymbolDefinition)>, TwelveDataProblem> {
        let symbols = parse_symbols(&self.symbols)?;
        let from = now_ms - i64::from(self.days_asked()?) * DAY_MS;
        let every_secs = self.every_asked()?;
        if self.key.0.trim().is_empty() {
            return Err(TwelveDataProblem::NoKey);
        }
        let length = self.length;
        // Intraday candles are asked for in UTC whatever the exchange, so that no clock change
        // makes an hour twice. A day's are dated by the exchange's own calendar, which the answer
        // cannot be asked to change: they are read in the market's zone.
        let (zone, zone_parameter) = if length.intraday() {
            ("UTC", "&timezone=UTC")
        } else {
            (self.market.time_zone(), "")
        };
        let mut built = Vec::new();
        for (index, (symbol, code)) in symbols.into_iter().enumerate() {
            let request = RestSettings {
                url: format!(
                    "{ENDPOINT}?symbol={symbol}&interval={}&order=asc&outputsize={OUTPUT_SIZE}{zone_parameter}&start_date={{since_iso}}",
                    length.interval()
                ),
                method: Method::Get,
                headers: BTreeMap::new(),
                body: String::new(),
                auth: Auth::Query {
                    name: KEY_PARAMETER.to_owned(),
                },
                pagination: Pagination::None,
                oldest_first: false,
                every_secs,
                from_ms: Some(from),
                allow_http: false,
            };
            request.validate().map_err(TwelveDataProblem::Request)?;
            let mut mapping = Mapping::new(
                "datetime",
                ValueColumns::Candles {
                    open: "open".to_owned(),
                    high: "high".to_owned(),
                    low: "low".to_owned(),
                    close: "close".to_owned(),
                    volume: Some("volume".to_owned()),
                },
            );
            mapping.time_format = TimeFormat::Iso8601;
            mapping.time_zone = zone.to_owned();
            let mut series =
                SymbolDefinition::new(code, format!("{id}-{}", index + 1), DataKind::Candles);
            series.name = symbol.clone();
            series.resolution = Some(length.timeframe());
            series.has_volume = self.has_volume();
            series.calendar = self.market.calendar();
            series.time_zone = self.market.time_zone().to_owned();
            let source = SourceDefinition {
                id: series.source.clone(),
                name: format!("{NAME} {symbol}"),
                enabled: true,
                connector: Connector::Rest {
                    request,
                    format: Format::Json {
                        rows: "/values".to_owned(),
                    },
                },
                mapping,
                aliases: BTreeMap::new(),
            };
            built.push((source, series));
        }
        Ok(built)
    }
}

#[cfg(test)]
mod tests;
