//! The terminal over its own MCP server, for macOS and Linux, where the Windows pipe cannot be
//! reached. It is spoken to on this computer only, and only the tools of [`Tool`] can be named: the
//! server's key also lets its holder trade and write files, none of which is asked for
//! (`layout_tests.rs` holds this file to that). docs/metatrader.md.

use super::{Fault, Raw, RawBar, RawSymbol, RawTick};
use crate::service::net::agent;
use degenview_market_core::{TimeUnit, Timeframe};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Where the terminal's server listens, as it does unless the user moved it.
pub const URL: &str = "http://127.0.0.1:22346/mcp";
/// The longest an answer is waited for: the terminal downloads history before it answers.
const ANSWER_WITHIN: Duration = Duration::from_secs(180);
const CONNECT_WITHIN: Duration = Duration::from_secs(3);
/// A catalog is a few megabytes and 100,000 bars some fourteen.
const ANSWER_LIMIT: u64 = 64 * 1024 * 1024;
/// The most bars or symbols the server answers.
const MOST_BARS: usize = 100_000;
const DAY_S: i64 = 86_400;
/// Later than any bar, so that the forming one is inside the range.
const FAR_FUTURE_S: i64 = 4_102_444_800;

/// Where the key typed in Settings is kept, and the only server it is given out for.
pub const SECRET: &str = "metatrader";

/// The only things ever asked of the terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tool {
    TerminalInfo,
    Account,
    Symbols,
    Watch,
    History,
}

impl Tool {
    /// The names it goes by: they differ between builds of the terminal.
    fn names(self) -> &'static [&'static str] {
        match self {
            Self::TerminalInfo => &["get_terminal_info", "terminal_get_info"],
            Self::Account => &["get_trading_account_info"],
            Self::Symbols => &["get_marketwatch_symbols"],
            Self::Watch => &["add_marketwatch_symbol"],
            Self::History => &["get_chart_history"],
        }
    }
}

/// Asks the server one tool, by the name it lists, and gives its answer's text.
pub trait Call: Send {
    fn names(&mut self) -> Result<Vec<String>, Fault>;
    fn call(&mut self, tool: &str, arguments: Value) -> Result<String, Fault>;
}

/// The bars of a range and the oldest time there is history from.
type Range = (Vec<RawBar>, Option<i64>);

/// How long between two looks at a history that is downloading.
const DOWNLOAD_PAUSE: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 1_000 });
/// Looks in a row that brought nothing before the download is taken to be over.
const MOST_STALLS: u32 = 4;
/// Looks in all, so a long download answers with what it has.
const MOST_WAITS: u32 = 20;

pub struct Mcp {
    /// Histories that stopped growing before their first day, by symbol, period and oldest bar:
    /// the newest bars and each older page stop on their own.
    settled: HashSet<(String, String, i64)>,
    wire: Box<dyn Call>,
    named: HashMap<&'static str, String>,
    listed: Vec<String>,
}

#[derive(Deserialize)]
struct Terminal {
    #[serde(default)]
    mcp_trade_allowed: bool,
    connection: Connection,
}

#[derive(Deserialize)]
struct Connection {
    state: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Symbol {
    symbol: String,
    description: String,
    sector: String,
    calculation_mode: String,
    currency_base: String,
    currency_profit: String,
    digits: u32,
    point: f64,
    tick_size: f64,
    selected: bool,
    bid: f64,
    last: f64,
    update_time: String,
}

#[derive(Deserialize)]
struct Symbols {
    #[serde(default)]
    symbols: Vec<Symbol>,
}

#[derive(Deserialize)]
struct History {
    #[serde(default)]
    ok: bool,
    data_available_from: Option<String>,
    #[serde(default)]
    history: Vec<Bar>,
}

#[derive(Deserialize)]
struct Bar {
    time: String,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    #[serde(default)]
    tick_volume: u64,
    #[serde(default)]
    volume: u64,
}

/// Server seconds of a time the terminal writes, which names no zone.
fn seconds(text: &str) -> Option<i64> {
    let at: jiff::Timestamp = format!("{text}Z").parse().ok()?;
    Some(at.as_second())
}

fn written(seconds: i64) -> String {
    let at = jiff::Timestamp::from_second(seconds.clamp(0, FAR_FUTURE_S)).unwrap_or_default();
    at.to_string().trim_end_matches('Z').to_owned()
}

fn period(length: Timeframe) -> Result<(String, i64), Fault> {
    let count = length.count();
    Ok(match length.unit() {
        TimeUnit::Minute if [1, 2, 3, 4, 5, 6, 10, 12, 15, 20, 30].contains(&count) => {
            (format!("M{count}"), 60 * i64::from(count))
        }
        TimeUnit::Hour if [1, 2, 3, 4, 6, 8, 12].contains(&count) => {
            (format!("H{count}"), 3_600 * i64::from(count))
        }
        TimeUnit::Day if count == 1 => ("D1".to_owned(), DAY_S),
        TimeUnit::Week if count == 1 => ("W1".to_owned(), 7 * DAY_S),
        TimeUnit::Month if count == 1 => ("MN1".to_owned(), 31 * DAY_S),
        _ => return Err(Fault::Failed(format!("MetaTrader has no {length} bars"))),
    })
}

/// The server says neither where a symbol sits in the terminal's tree nor what `Kind::of_path`
/// reads there, so the top of a path is made from what it does say.
fn path(symbol: &Symbol) -> String {
    let top = match symbol.sector.as_str() {
        "Commodities" => "Commodities",
        "Indexes" | "Indices" => "Indices",
        _ if symbol.calculation_mode.starts_with("forex") => "Forex",
        _ if symbol.calculation_mode.contains("stocks") => "Stocks",
        _ if symbol.calculation_mode.contains("futures") => "Futures",
        "Currency" => "Forex",
        _ => "",
    };
    format!("{top}\\{}", symbol.symbol)
}

impl Mcp {
    pub fn new(wire: Box<dyn Call>) -> Result<Self, Fault> {
        let mut mcp = Self {
            wire,
            named: HashMap::new(),
            listed: Vec::new(),
            settled: HashSet::new(),
        };
        mcp.listed = mcp.wire.names()?;
        Ok(mcp)
    }

    fn ask(&mut self, tool: Tool, arguments: Value) -> Result<String, Fault> {
        let key = tool.names()[0];
        let name = match self.named.get(key) {
            Some(name) => name.clone(),
            None => {
                let name = tool
                    .names()
                    .iter()
                    .find(|name| self.listed.iter().any(|listed| listed == *name))
                    .ok_or_else(|| Fault::Failed(format!("MetaTrader 5 offers no {key}")))?
                    .to_string();
                self.named.insert(key, name.clone());
                name
            }
        };
        self.wire.call(&name, arguments)
    }

    fn answer<T: for<'de> Deserialize<'de>>(
        &mut self,
        tool: Tool,
        arguments: Value,
    ) -> Result<T, Fault> {
        let text = self.ask(tool, arguments)?;
        serde_json::from_str(&text).map_err(|_| Fault::Failed(text.chars().take(200).collect()))
    }

    fn terminal(&mut self) -> Result<Terminal, Fault> {
        #[derive(Deserialize)]
        struct Answer {
            terminal: Terminal,
        }
        Ok(self
            .answer::<Answer>(Tool::TerminalInfo, json!({}))?
            .terminal)
    }

    /// The bars opening in `from..to`, the newest of them where there are too many. `None` while
    /// the terminal is still downloading them. No `limit` is sent: with one, the server leaves the
    /// forming bar out.
    fn range(
        &mut self,
        name: &str,
        period: &str,
        from: i64,
        to: i64,
    ) -> Result<Option<Range>, Fault> {
        let text = self.ask(
            Tool::History,
            json!({
                "symbol": name,
                "period": period,
                "datetime_from": written(from),
                "datetime_to": written(to),
            }),
        )?;
        let Ok(answer) = serde_json::from_str::<History>(&text) else {
            // A refusal in words: a symbol it does not list.
            return Ok(Some((Vec::new(), None)));
        };
        let first = answer.data_available_from.as_deref().and_then(seconds);
        if !answer.ok && answer.history.is_empty() {
            return Ok(first
                .filter(|first| to <= *first)
                .map(|_| (Vec::new(), first)));
        }
        let bars = answer
            .history
            .iter()
            .filter_map(|bar| {
                Some(RawBar {
                    time: seconds(&bar.time)?,
                    open: bar.open,
                    high: bar.high,
                    low: bar.low,
                    close: bar.close,
                    tick_volume: bar.tick_volume,
                    real_volume: bar.volume,
                })
            })
            .collect();
        Ok(Some((bars, first)))
    }

    /// The newest `count` bars opening before `to`. The server is asked by time, and markets shut
    /// for nights and weekends, so the range is widened until it holds enough or reaches the first
    /// bar there is.
    fn last_before(
        &mut self,
        name: &str,
        length: Timeframe,
        to: i64,
        count: usize,
    ) -> Result<Option<Vec<RawBar>>, Fault> {
        let (period, seconds) = period(length)?;
        let count = count.min(MOST_BARS);
        let now = crate::clock::now_ms() / 1_000;
        let until = to.min(now);
        // A market may be shut for this long after its history's first day.
        let gap = seconds.saturating_mul(3).max(14 * DAY_S);
        let mut span = seconds
            .saturating_mul(i64::try_from(count).unwrap_or(i64::MAX))
            .saturating_mul(2)
            .saturating_add(7 * DAY_S);
        let (mut held, mut stalls, mut waits) = (0, 0, 0);
        loop {
            let from = until.saturating_sub(span).max(0);
            let Some((mut bars, first)) = self.range(name, &period, from, to)? else {
                return Ok(None);
            };
            if bars.len() < count && from > first.unwrap_or(0) {
                span = span.saturating_mul(4);
                continue;
            }
            // While the terminal downloads, it answers the bars it has as if they were all.
            let oldest = bars.first().map_or(until, |bar| bar.time);
            let short =
                bars.len() < count && first.is_some_and(|first| oldest > first.saturating_add(gap));
            let series = (name.to_owned(), period.clone(), oldest);
            if short && !self.settled.contains(&series) {
                stalls = if bars.len() > held { 0 } else { stalls + 1 };
                held = bars.len();
                if stalls < MOST_STALLS && waits < MOST_WAITS {
                    waits += 1;
                    std::thread::sleep(DOWNLOAD_PAUSE);
                    continue;
                }
                if stalls >= MOST_STALLS {
                    // Nothing more comes: not waited for again.
                    self.settled.insert(series);
                }
            }
            // Nothing yet is not the end of the history.
            if short && bars.is_empty() {
                return Ok(None);
            }
            bars.drain(..bars.len().saturating_sub(count));
            return Ok(Some(bars));
        }
    }
}

impl Raw for Mcp {
    fn online(&mut self) -> Result<bool, Fault> {
        Ok(self.terminal()?.connection.state != "disconnected")
    }

    fn may_trade(&mut self) -> Result<bool, Fault> {
        Ok(self.terminal()?.mcp_trade_allowed)
    }

    fn server(&mut self) -> Result<String, Fault> {
        // Only the server's name is taken: the account's number, owner and balance are not read
        // out of the answer.
        #[derive(Deserialize)]
        struct Account {
            #[serde(default)]
            server: String,
        }
        #[derive(Deserialize)]
        struct Answer {
            account: Option<Account>,
            #[serde(default)]
            server: String,
        }
        let answer: Answer = self.answer(Tool::Account, json!({}))?;
        Ok(answer
            .account
            .map_or(answer.server, |account| account.server))
    }

    /// The server lists at most 4,096 symbols of the broker's whole tree, so Market Watch is read
    /// too: a symbol the user put there is never missing.
    fn symbols(&mut self) -> Result<Vec<RawSymbol>, Fault> {
        let all: Symbols = self.answer(
            Tool::Symbols,
            json!({"include_hidden": true, "limit": MOST_BARS}),
        )?;
        let watched: Symbols = self.answer(Tool::Symbols, json!({"limit": MOST_BARS}))?;
        let mut symbols: HashMap<String, Symbol> = all
            .symbols
            .into_iter()
            .map(|symbol| (symbol.symbol.clone(), symbol))
            .collect();
        symbols.extend(
            watched
                .symbols
                .into_iter()
                .map(|symbol| (symbol.symbol.clone(), symbol)),
        );
        let mut symbols: Vec<RawSymbol> = symbols
            .into_values()
            .map(|symbol| RawSymbol {
                path: path(&symbol),
                tick_size: if symbol.tick_size > 0.0 {
                    symbol.tick_size
                } else {
                    symbol.point
                },
                name: symbol.symbol,
                description: symbol.description,
                base: symbol.currency_base,
                currency: symbol.currency_profit,
                digits: symbol.digits,
                visible: symbol.selected,
            })
            .collect();
        symbols.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(symbols)
    }

    fn select(&mut self, name: &str) -> Result<bool, Fault> {
        let answer = self.ask(Tool::Watch, json!({"symbol": name}))?;
        Ok(answer.contains("added"))
    }

    fn tick(&mut self, name: &str) -> Result<Option<RawTick>, Fault> {
        let answer: Symbols = self.answer(Tool::Symbols, json!({"symbol": name}))?;
        Ok(answer.symbols.into_iter().next().and_then(|symbol| {
            // Exchange instruments have a last trade; currencies only quotes.
            let price = if symbol.last > 0.0 {
                symbol.last
            } else {
                symbol.bid
            };
            let time = seconds(&symbol.update_time)?;
            (price > 0.0).then_some(RawTick { time, price })
        }))
    }

    fn newest(
        &mut self,
        name: &str,
        length: Timeframe,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        // Empty while downloading, as the Windows pipe answers: the service tells a slow download
        // from a symbol with no history.
        Ok(self
            .last_before(name, length, FAR_FUTURE_S, count)?
            .unwrap_or_default())
    }

    fn up_to(
        &mut self,
        name: &str,
        length: Timeframe,
        time: i64,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        // Empty would end the history, so bars still downloading are a busy terminal.
        self.last_before(name, length, time.saturating_add(1), count)?
            .ok_or(Fault::Busy)
    }
}

/// The server over HTTP, on this computer only.
struct Http {
    url: String,
    key: String,
    agent: ureq::Agent,
    session: Option<String>,
    asked: u64,
}

impl Http {
    fn send(&mut self, method: &str, params: Value, answered: bool) -> Result<Value, Fault> {
        self.asked += 1;
        let mut body = json!({"jsonrpc": "2.0", "method": method, "params": params});
        if answered {
            body["id"] = json!(self.asked);
        }
        let mut request = self
            .agent
            .post(&self.url)
            .header("Authorization", &format!("Bearer {}", self.key))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-06-18");
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        let mut response = request
            .send(body.to_string())
            .map_err(|error| match error {
                ureq::Error::Timeout(_) => Fault::Busy,
                ureq::Error::ConnectionFailed => Fault::NotRunning,
                ureq::Error::Io(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                    Fault::NotRunning
                }
                other => Fault::Failed(other.to_string()),
            })?;
        let status = response.status().as_u16();
        if status == 401 || status == 403 {
            return Err(Fault::KeyRefused);
        }
        if !(200..300).contains(&status) {
            // 404: the terminal restarted and forgot the session. Connecting again starts one.
            return Err(Fault::Failed(format!("HTTP {status}")));
        }
        if let Some(session) = response
            .headers()
            .get("Mcp-Session-Id")
            .and_then(|value| value.to_str().ok())
        {
            self.session = Some(session.to_owned());
        }
        if !answered {
            return Ok(Value::Null);
        }
        let text = response
            .body_mut()
            .with_config()
            .limit(ANSWER_LIMIT)
            .read_to_string()
            .map_err(|error| match error {
                ureq::Error::Timeout(_) => Fault::Busy,
                other => Fault::Failed(other.to_string()),
            })?;
        let text = match text
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix("data:"))
        {
            Some(event) if !text.starts_with('{') => event,
            _ => &text,
        };
        let mut answer: Value =
            serde_json::from_str(text).map_err(|error| Fault::Failed(error.to_string()))?;
        if let Some(message) = answer["error"]["message"].as_str() {
            return Err(Fault::Failed(message.to_owned()));
        }
        Ok(answer["result"].take())
    }
}

impl Call for Http {
    fn names(&mut self) -> Result<Vec<String>, Fault> {
        let mut names = Vec::new();
        let mut cursor = None::<String>;
        loop {
            let params = cursor.map_or_else(|| json!({}), |cursor| json!({"cursor": cursor}));
            let page = self.send("tools/list", params, true)?;
            names.extend(
                page["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|tool| tool["name"].as_str().map(str::to_owned)),
            );
            cursor = page["nextCursor"].as_str().map(str::to_owned);
            if cursor.is_none() {
                return Ok(names);
            }
        }
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Result<String, Fault> {
        let result = self.send(
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
            true,
        )?;
        Ok(result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }
}

/// Connects to the terminal's server on this computer.
pub fn connect(key: String) -> Result<Box<dyn Raw>, Fault> {
    let agent = agent::for_url(URL, |config| {
        config
            .timeout_connect(Some(CONNECT_WITHIN))
            .timeout_global(Some(ANSWER_WITHIN))
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
    });
    let mut http = Http {
        url: URL.to_owned(),
        key,
        agent,
        session: None,
        asked: 0,
    };
    http.send(
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "DegenView", "version": env!("CARGO_PKG_VERSION")},
        }),
        true,
    )?;
    http.send("notifications/initialized", json!({}), false)?;
    Ok(Box::new(Mcp::new(Box::new(http))?))
}

#[cfg(test)]
mod tests;
