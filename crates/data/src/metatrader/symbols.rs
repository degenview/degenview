//! A terminal's symbols: how they are grouped for choosing and what series they become.

use degenview_data_core::{
    Classification, DataKind, SessionCalendar, SymbolCode, SymbolDefinition,
};
use degenview_market_core::Timeframe;

/// Put before every code, so a terminal's `EURUSD` and another source's stay apart. It is also
/// what the MetaTrader 5 bridge sends, so charts saved with its series find these.
const PREFIX: &str = "MT5_";

/// What the terminal says about a symbol.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalSymbol {
    /// The broker's name, `EURUSD.r`.
    pub name: String,
    pub description: String,
    /// Where it sits in the terminal's tree, `Forex\Majors\EURUSD`.
    pub path: String,
    pub digits: u32,
    /// The smallest price step; zero when unknown.
    pub tick_size: f64,
    pub currency: String,
    /// Whether it is in Market Watch.
    pub in_market_watch: bool,
}

/// The kind of instrument, from the top of a symbol's path. Brokers name theirs differently, so
/// several spellings fold into one. In the order they are listed.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Group {
    Forex,
    Commodities,
    Crypto,
    Indices,
    Stocks,
    Etf,
    Futures,
    Bonds,
    Other,
    /// A group of the broker's own, by its name.
    Named(String),
}

pub fn group_of(path: &str) -> Group {
    let top = path.split(['\\', '/']).next().unwrap_or_default().trim();
    match top.to_ascii_lowercase().as_str() {
        "" => Group::Other,
        "forex" | "fx" | "currencies" => Group::Forex,
        "metals" | "metal" | "commodities" | "commodity" | "energy" | "oil" => Group::Commodities,
        "crypto" | "cryptocurrency" | "cryptocurrencies" => Group::Crypto,
        "indices" | "index" => Group::Indices,
        "stocks" | "stock" | "shares" | "equities" | "equity" => Group::Stocks,
        "etf" | "etfs" => Group::Etf,
        "futures" | "future" => Group::Futures,
        "bonds" | "bond" => Group::Bonds,
        _ => Group::Named(top.to_owned()),
    }
}

/// The code of a broker's symbol: `EURUSD.r` is `MT5_EURUSD_R`, `#AAPL` is `MT5_AAPL`. `None`
/// when the name has nothing a code can hold, or too much of it. A code is identity, so a name
/// always gives the same one.
pub fn code_for(name: &str) -> Option<SymbolCode> {
    let parts: Vec<&str> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    SymbolCode::parse(&format!("{PREFIX}{}", parts.join("_"))).ok()
}

/// The longest display name a series is given.
const NAME_LENGTH: usize = 80;

/// The series a symbol becomes: minute candles. `description` is the host's sentence about it.
pub fn definition(
    code: SymbolCode,
    source: &str,
    symbol: &TerminalSymbol,
    description: String,
) -> SymbolDefinition {
    let mut definition = SymbolDefinition::new(code, source, DataKind::Candles);
    let name = if symbol.description.trim().is_empty() {
        &symbol.name
    } else {
        &symbol.description
    };
    definition.name = name.chars().take(NAME_LENGTH).collect();
    definition.description = description;
    definition.class = Classification::Price;
    definition.calendar = if group_of(&symbol.path) == Group::Forex {
        SessionCalendar::Forex
    } else {
        SessionCalendar::Continuous
    };
    definition.resolution = Some(Timeframe::MINUTE_1);
    definition.decimals = u8::try_from(symbol.digits)
        .ok()
        .filter(|digits| *digits <= 12);
    definition.min_tick = Some(symbol.tick_size).filter(|tick| tick.is_finite() && *tick > 0.0);
    definition.currency = Some(symbol.currency.trim().to_owned()).filter(|c| !c.is_empty());
    definition.has_volume = true;
    definition
}
