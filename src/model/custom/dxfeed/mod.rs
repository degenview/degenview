//! The dxFeed preset: what a person types to chart dxFeed's candles (a few symbols, how long a
//! candle is, how far back) and the stream source and series it comes to. Pure: the host stores it.
//!
//! dxFeed's dxLink protocol is JSON over a WebSocket. A client says what it speaks, may sign in,
//! opens a feed channel, asks for objects not arrays, subscribes to candles from a time, and has to
//! say something at least every minute or the server closes it (the stream's heartbeat).

use super::Secret;
use degenview_data::decode::Format;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::rest::{Auth, RestError};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data::stream::{Heartbeat, Reply, SECRET, StreamSettings};
use degenview_data::time::TimeFormat;
use degenview_data_core::{DataKind, SessionCalendar, SymbolCode, SymbolDefinition};
use degenview_market_core::Timeframe;
use serde_json::json;
use std::collections::BTreeMap;

/// dxFeed's public demo: US stocks and ETFs, about fifteen minutes late, no sign-in.
pub const DEMO_ADDRESS: &str = "wss://demo.dxfeed.com/market-data/dxlink-ws";

/// The name of the source. dxFeed's own: not interface text.
pub const NAME: &str = "dxFeed";

/// Put before a symbol to make a series code: `SPY` is `DX_SPY`, so that it never takes the name of
/// a series from another source.
const PREFIX: &str = "DX_";

/// The most symbols one source asks for.
pub const MAX_SYMBOLS: usize = 50;

/// The most days of history a form may ask for.
pub const MAX_DAYS: u32 = 3650;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// How long dxFeed may collect events into one message, in seconds. Its own default of a second makes
/// a live candle trail the market by that much.
const AGGREGATION_SECS: f64 = 0.1;

/// How often the heartbeat goes: well inside the minute dxLink allows.
const HEARTBEAT_SECS: u64 = 20;

/// How long a candle is. The ones a chart can be built up from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Length {
    Minute,
    Minutes5,
    Minutes15,
    Hour,
    Day,
}

impl Length {
    pub const ALL: [Length; 5] = [
        Length::Minute,
        Length::Minutes5,
        Length::Minutes15,
        Length::Hour,
        Length::Day,
    ];

    /// The period as dxFeed spells it in `SPY{=5m}`, which is also how it writes it back.
    fn period(self) -> &'static str {
        match self {
            Length::Minute => "m",
            Length::Minutes5 => "5m",
            Length::Minutes15 => "15m",
            Length::Hour => "h",
            Length::Day => "d",
        }
    }

    pub fn timeframe(self) -> Timeframe {
        match self {
            Length::Minute => Timeframe::MINUTE_1,
            Length::Minutes5 => Timeframe::MINUTE_5,
            Length::Minutes15 => Timeframe::MINUTE_15,
            Length::Hour => Timeframe::HOUR_1,
            Length::Day => Timeframe::DAY_1,
        }
    }

    /// How far back to start where the person has not said: a short candle needs less to fill a chart.
    pub fn default_days(self) -> u32 {
        match self {
            Length::Minute => 3,
            Length::Minutes5 | Length::Minutes15 => 7,
            Length::Hour => 60,
            Length::Day => 730,
        }
    }
}

/// What the symbols trade like, which says where a day starts and ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Market {
    UsStocks,
    Forex,
    Futures,
    AroundTheClock,
}

impl Market {
    pub const ALL: [Market; 4] = [
        Market::UsStocks,
        Market::Forex,
        Market::Futures,
        Market::AroundTheClock,
    ];

    fn calendar(self) -> SessionCalendar {
        match self {
            Market::UsStocks => SessionCalendar::UsEquities,
            Market::Forex => SessionCalendar::Forex,
            Market::Futures => SessionCalendar::Futures,
            Market::AroundTheClock => SessionCalendar::Continuous,
        }
    }

    fn time_zone(self) -> &'static str {
        match self {
            Market::UsStocks => "America/New_York",
            Market::Forex | Market::Futures | Market::AroundTheClock => "UTC",
        }
    }
}

/// Why a form cannot be made into a source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DxFeedProblem {
    NoSymbols,
    TooManySymbols,
    /// A symbol that cannot be sent as written, or whose series code would be too long.
    Symbol(String),
    /// Two symbols that would be one series.
    Twice(String),
    Days,
    /// What the address or the settings refuse.
    Request(RestError),
    NoToken,
}

/// What is typed in the sheet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DxFeedForm {
    /// Signing in to a dxFeed account, not the public demo.
    pub account: bool,
    /// The account's WebSocket address, from its welcome letter.
    pub address: String,
    pub token: Secret,
    /// Separated by commas, spaces or lines.
    pub symbols: String,
    pub length: Length,
    pub market: Market,
    /// Days of history, as typed; empty for the length's own.
    pub days: String,
}

impl Default for DxFeedForm {
    fn default() -> Self {
        Self {
            account: false,
            address: String::new(),
            token: Secret::default(),
            symbols: String::new(),
            length: Length::Minutes5,
            market: Market::UsStocks,
            days: String::new(),
        }
    }
}

/// Whether `source` is a dxFeed feed, however it has been renamed or changed since it was added:
/// it subscribes to a dxLink feed.
pub fn is_dxfeed(source: &SourceDefinition) -> bool {
    let Connector::Stream { stream, .. } = &source.connector else {
        return false;
    };
    stream
        .send
        .iter()
        .chain(&stream.then)
        .any(|message| message.contains("FEED_SUBSCRIPTION"))
}

/// The symbols as dxFeed knows them (upper case, no repeats) and the series code of each.
fn parse_symbols(text: &str) -> Result<Vec<(String, SymbolCode)>, DxFeedProblem> {
    let mut found: Vec<(String, SymbolCode)> = Vec::new();
    for word in text
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|word| !word.is_empty())
    {
        let symbol = word.to_ascii_uppercase();
        // What dxFeed spells symbols with, and what would break the subscription.
        if symbol.len() > 24
            || !symbol
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/.:^_-$&".contains(c))
        {
            return Err(DxFeedProblem::Symbol(word.to_owned()));
        }
        // `/ES:XCME` is `ES_XCME`, `BRK.B` is `BRK_B`: a code has letters, digits and underscores.
        let tail = symbol
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        let code = SymbolCode::parse(&format!("{PREFIX}{tail}"))
            .map_err(|_| DxFeedProblem::Symbol(word.to_owned()))?;
        if found.iter().any(|(held, _)| *held == symbol) {
            continue;
        }
        if found.iter().any(|(_, held)| *held == code) {
            return Err(DxFeedProblem::Twice(word.to_owned()));
        }
        found.push((symbol, code));
    }
    match found.len() {
        0 => Err(DxFeedProblem::NoSymbols),
        count if count > MAX_SYMBOLS => Err(DxFeedProblem::TooManySymbols),
        _ => Ok(found),
    }
}

impl DxFeedForm {
    /// The days of history: what was typed, or the length's own.
    pub fn days_asked(&self) -> Result<u32, DxFeedProblem> {
        match self.days.trim() {
            "" => Ok(self.length.default_days()),
            text => text
                .parse()
                .ok()
                .filter(|days| (1..=MAX_DAYS).contains(days))
                .ok_or(DxFeedProblem::Days),
        }
    }

    /// The source and series this comes to, for `id`, with history from `now_ms` back.
    ///
    /// The subscription holds the start time, so a connection made again asks for all of it again:
    /// candles are corrected by their time, so nothing is stored twice.
    pub fn build(
        &self,
        id: &str,
        now_ms: i64,
    ) -> Result<(SourceDefinition, Vec<SymbolDefinition>), DxFeedProblem> {
        let symbols = parse_symbols(&self.symbols)?;
        let from = now_ms - i64::from(self.days_asked()?) * DAY_MS;
        let period = self.length.period();
        let asks: Vec<_> = symbols
            .iter()
            .map(|(symbol, _)| {
                json!({"type": "Candle", "symbol": format!("{symbol}{{={period}}}"), "fromTime": from})
            })
            .collect();
        let message = |value: serde_json::Value| value.to_string();
        let mut send = vec![message(json!({
            "channel": 0,
            "type": "SETUP",
            "version": "0.1-degenview",
            "keepaliveTimeout": 60,
            "acceptKeepaliveTimeout": 60,
        }))];
        let auth = if self.account {
            if self.token.0.trim().is_empty() {
                return Err(DxFeedProblem::NoToken);
            }
            send.push(message(
                json!({"channel": 0, "type": "AUTH", "token": SECRET}),
            ));
            Auth::Message
        } else {
            Auth::None
        };
        let feed = [
            message(json!({
                "channel": 1,
                "type": "CHANNEL_REQUEST",
                "service": "FEED",
                "parameters": {"contract": "AUTO"},
            })),
            message(json!({
                "channel": 1,
                "type": "FEED_SETUP",
                "acceptAggregationPeriod": AGGREGATION_SECS,
                "acceptDataFormat": "FULL",
            })),
            message(json!({"channel": 1, "type": "FEED_SUBSCRIPTION", "add": asks})),
        ];
        // An account's server takes no channel before it has accepted the token (Tastytrade's
        // answers "AUTH step missing"), so the feed waits for its word. The public demo needs no
        // sign-in and takes everything at once.
        let (then, after) = if self.account {
            (
                feed.to_vec(),
                Some(Reply {
                    pointer: "/state".to_owned(),
                    equals: "AUTHORIZED".to_owned(),
                }),
            )
        } else {
            send.extend(feed);
            (Vec::new(), None)
        };
        let stream = StreamSettings {
            url: if self.account {
                self.address.trim().to_owned()
            } else {
                DEMO_ADDRESS.to_owned()
            },
            auth,
            send,
            then,
            after,
            rows: "/data".to_owned(),
            heartbeat: Some(Heartbeat {
                message: message(json!({"channel": 0, "type": "KEEPALIVE"})),
                every_secs: HEARTBEAT_SECS,
            }),
            ..StreamSettings::default()
        };
        stream.validate().map_err(DxFeedProblem::Request)?;
        let mut mapping = Mapping::new(
            "time",
            ValueColumns::Candles {
                open: "open".to_owned(),
                high: "high".to_owned(),
                low: "low".to_owned(),
                close: "close".to_owned(),
                volume: Some("volume".to_owned()),
            },
        );
        mapping.time_format = TimeFormat::UnixMillis;
        mapping.symbol = Some("eventSymbol".to_owned());
        let mut aliases = BTreeMap::new();
        let mut series = Vec::new();
        for (symbol, code) in symbols {
            let mut definition = SymbolDefinition::new(code.clone(), id, DataKind::Candles);
            definition.name = symbol.clone();
            definition.resolution = Some(self.length.timeframe());
            definition.has_volume = true;
            definition.calendar = self.market.calendar();
            definition.time_zone = self.market.time_zone().to_owned();
            // How dxFeed writes the series back to the client.
            aliases.insert(format!("{symbol}{{={period}}}"), code);
            series.push(definition);
        }
        let source = SourceDefinition {
            id: id.to_owned(),
            name: NAME.to_owned(),
            enabled: true,
            connector: Connector::Stream {
                stream: Box::new(stream),
                format: Format::Ndjson,
            },
            mapping,
            aliases,
        };
        Ok((source, series))
    }
}

#[cfg(test)]
mod tests;
