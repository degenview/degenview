//! The MetaTrader 5 terminal on this computer, which only Windows can read, as the market
//! engine's [`Terminal`]: its symbol list, its broker's server clock, and its bars moved to UTC.
//! Nothing here trades, signs in or starts a program. docs/metatrader.md.

pub mod history;
pub mod pending;
pub mod positions;
mod shelf;
#[cfg(windows)]
mod terminal;
#[cfg(test)]
mod tests;
pub mod trading;

pub use crate::model::metatrader::Settings;

use crate::service::LiveCandles;
use crate::service::cache::disk::{self, DiskCache};
use degenview_data::metatrader::{ServerClock, detect};
use degenview_market::error::ProviderError;
use degenview_market::ports::cache::CacheStore;
use degenview_market::ports::terminal::{Error, Terminal, TerminalSymbol, Tick};
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::metatrader::{self, Kind, TerminalMarket};
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

/// Why the terminal is not being read.
#[derive(Clone, Debug, Eq, PartialEq)]
// Only Windows reads a terminal; elsewhere only the tests make most of these.
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Fault {
    /// This computer cannot run it.
    #[cfg_attr(windows, allow(dead_code))]
    Unsupported,
    NotRunning,
    /// Running, but still loading.
    NotReady,
    /// Running, but not signed in to its broker or cut off from it: it answers from what it holds,
    /// which does not move.
    Offline,
    /// No answer in time: it is downloading history, and answers nothing else until it is done.
    Busy,
    /// Several are running and none is chosen: their paths.
    Several(Vec<String>),
    /// The pipe broke or the terminal refused, in words of its own.
    Failed(String),
}

/// How things stand, for Settings.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Status {
    /// Why the last attempt to read failed; `None` while it works.
    pub fault: Option<Fault>,
    /// A terminal has answered in this run.
    pub connected: bool,
    /// Whether that terminal is signed in and connected to its broker.
    pub online: bool,
    pub symbols: usize,
    /// The broker clock in use.
    pub clock: Option<ServerClock>,
    /// The clock was chosen, or the terminal's own data agrees with it.
    pub checked: bool,
}

/// One of the terminal's symbols, as it says it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct RawSymbol {
    pub name: String,
    pub description: String,
    pub path: String,
    pub base: String,
    pub currency: String,
    pub digits: u32,
    pub tick_size: f64,
    #[serde(default)]
    pub point: f64,
    /// In Market Watch.
    pub visible: bool,
}

/// One bar as the terminal gives it: the open time in server seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RawBar {
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub tick_volume: u64,
    pub real_volume: u64,
}

/// The last price, its time in server seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RawTick {
    pub time: i64,
    pub price: f64,
    pub bid: f64,
    pub ask: f64,
}

/// What is read from a terminal. Times are the broker's server seconds.
pub trait Raw: Send {
    fn check_pending(&mut self, _: &pending::Change) -> Result<pending::Terms, trading::Failure> {
        Err(trading::Failure::Unavailable)
    }

    fn send_pending(
        &mut self,
        _: &pending::Change,
        _: pending::Terms,
        _: &dyn Fn() -> bool,
    ) -> Result<(), trading::Failure> {
        Err(trading::Failure::Unavailable)
    }
    fn positions(&mut self) -> Result<positions::Positions, trading::Failure> {
        Err(trading::Failure::Unavailable)
    }

    fn estimate_position_profit(
        &mut self,
        _: &positions::Account,
        _: &crate::model::metatrader::Position,
        _: degenview_brokers::Decimal,
    ) -> Result<Option<degenview_brokers::Decimal>, trading::Failure> {
        Ok(None)
    }

    fn check_position_change(
        &mut self,
        _: &positions::PositionChange,
    ) -> Result<positions::Checked, trading::Failure> {
        Err(trading::Failure::Unavailable)
    }

    fn send_position_change(
        &mut self,
        _: &positions::PositionChange,
        _: positions::Checked,
        _: &dyn Fn() -> bool,
    ) -> Result<positions::Execution, trading::Failure> {
        Err(trading::Failure::Unavailable)
    }
    fn deals(&mut self, _: i64, _: i64) -> Result<history::DealBook, trading::Failure> {
        Err(trading::Failure::Unavailable)
    }
    fn check_trade(&mut self, _: &trading::Order) -> Result<trading::Preview, trading::Failure> {
        Err(trading::Failure::Unavailable)
    }

    fn send_trade(
        &mut self,
        _: &trading::Preview,
        _: &dyn Fn() -> bool,
    ) -> Result<trading::Receipt, trading::Failure> {
        Err(trading::Failure::Unavailable)
    }
    /// Whether it is signed in and connected to its broker.
    fn online(&mut self) -> Result<bool, Fault>;
    /// The broker's server the account is on: symbol names repeat between brokers, prices do not.
    fn server(&mut self) -> Result<String, Fault>;
    fn symbols(&mut self) -> Result<Vec<RawSymbol>, Fault>;
    /// Puts a symbol in Market Watch, without which it has no data; `false` when there is no such
    /// symbol.
    fn select(&mut self, name: &str) -> Result<bool, Fault>;
    fn tick(&mut self, name: &str) -> Result<Option<RawTick>, Fault>;
    /// The newest `count` bars of `period`, oldest first.
    fn newest(&mut self, name: &str, period: Timeframe, count: usize)
    -> Result<Vec<RawBar>, Fault>;
    /// The newest `count` bars of `period` opening at `time` or before it, oldest first.
    fn up_to(
        &mut self,
        name: &str,
        period: Timeframe,
        time: i64,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault>;
}

/// What a chart was given when it is not yet its whole history.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Opening {
    /// Candles from an earlier run: how the market stands now is not in them.
    Kept,
    /// The newest few, as the terminal has them now.
    Newest,
}

/// Connects to the terminal at the path, or to the only one running when it is empty.
pub type Connect = fn(&str) -> Result<Box<dyn Raw>, Fault>;

/// How long after a failed connect it is not tried again.
const RETRY_CONNECT: Duration = Duration::from_secs(3);
/// One-hour bars the broker's clock is told from: over a year of weeks.
const CLOCK_BARS: usize = 9_000;
/// How long a broker's clock is believed before its history is read for it again.
const CLOCK_HOLDS_MS: i64 = 7 * 24 * 60 * 60 * 1_000;
/// How long a question is out before a chart waiting for candles says why.
const SLOW: Duration = Duration::from_secs(3);
/// The candles a chart shows while the rest of its history loads.
const FIRST_LOOK: u32 = 500;
/// How often a chart's kept candles are written again while it refreshes.
const KEEP_EVERY: Duration = Duration::from_secs(60);
/// How long a symbol's newest candles may be answered empty before the broker is taken to have none.
const NO_HISTORY_AFTER: Duration = Duration::from_secs(30);
/// How long a terminal found connected to its broker is taken to still be: asking costs more than
/// reading the bars, and charts read every second. A terminal found cut off is asked every time.
const ONLINE_HOLDS: Duration = Duration::from_secs(5);
/// How many of a read's newest bars tell whether a symbol has traded volume.
const TRADED_LOOK: usize = 100;
/// The fewest bars a read needs to settle it.
const TRADED_SETTLES: usize = 20;
/// Where the symbol list and the clock found are kept between launches.
const CACHE: &str = "metatrader";
const CACHE_KEY: &str = "terminal";

/// What was last learned of a terminal.
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Known {
    symbols: Vec<RawSymbol>,
    clock: Option<ServerClock>,
    /// The broker's server they were read from, and when its clock was.
    server: String,
    clock_read_ms: i64,
}

/// What is held between calls; never locked while the terminal is being asked.
#[derive(Default)]
struct State {
    settings: Settings,
    trading_generation: u64,
    list: Arc<Vec<TerminalSymbol>>,
    symbols: Vec<RawSymbol>,
    /// Names in Market Watch.
    watched: HashSet<String>,
    /// Since when a symbol's newest candles have been answered empty, by symbol and period.
    empty: HashMap<String, Instant>,
    /// Whether a symbol's bars carry traded volume, as its newest bars showed. Some brokers' history
    /// holds a few stray traded counts for a currency, which must not turn the whole symbol over.
    traded: HashMap<String, bool>,
    /// The clock found from the terminal's own data.
    found: Option<ServerClock>,
    /// The broker's server last connected to, and when its clock was found from history.
    server: String,
    clock_read_ms: i64,
    /// When the question now out was asked.
    asking_since: Option<Instant>,
    /// When each series of candles was last written to disk.
    written: HashMap<String, Instant>,
    /// Each symbol's last tick time, to tell a ticking market from a shut one.
    ticked: HashMap<String, i64>,
    trade_quotes: HashMap<String, (Instant, f64, f64)>,
    positions: positions::Cache,
    history: history::Cache,
    status: Status,
    /// When the terminal was last found connected to its broker.
    online_at: Option<Instant>,
    /// When a connect last failed, and why.
    failed: Option<(Instant, Fault)>,
    /// The choice of terminal changed while the connection was in use.
    redial: bool,
}

impl State {
    fn clock(&self) -> ServerClock {
        self.settings
            .clock
            .or(self.found)
            .unwrap_or(ServerClock::NEW_YORK_CLOSE)
    }
}

pub struct Bridge {
    connect: Connect,
    cache: Arc<dyn CacheStore>,
    /// The connection, held while the terminal is asked: one question at a time.
    wire: Mutex<Option<Box<dyn Raw>>>,
    state: Mutex<State>,
    /// Where charts' candles are kept, where the user wants them kept.
    disk: &'static DiskCache,
}

/// Whether a terminal is running on this computer. Looks at the processes only: nothing is
/// connected to.
pub fn found() -> bool {
    #[cfg(windows)]
    return terminal::running();
    #[cfg(not(windows))]
    false
}

/// The app's terminal.
pub fn bridge() -> Arc<Bridge> {
    static BRIDGE: OnceLock<Arc<Bridge>> = OnceLock::new();
    BRIDGE
        .get_or_init(|| {
            #[cfg(windows)]
            let connect: Connect = terminal::connect;
            #[cfg(not(windows))]
            let connect: Connect = |_| Err(Fault::Unsupported);
            Arc::new(Bridge::new(
                connect,
                Arc::new(crate::service::wiring::SharedLookups),
                disk::global(),
            ))
        })
        .clone()
}

impl Bridge {
    pub fn new(connect: Connect, cache: Arc<dyn CacheStore>, disk: &'static DiskCache) -> Self {
        Self {
            connect,
            cache,
            disk,
            wire: Mutex::new(None),
            state: Mutex::new(State::default()),
        }
    }

    /// Takes the user's choices, and at the first of them what was kept of the terminal, so that
    /// saved charts know their markets with it closed.
    pub fn configure(&self, settings: Settings) {
        let kept = self
            .cache
            .get::<Known>(CACHE, CACHE_KEY, Duration::MAX)
            .map(|cached| cached.value);
        let reconnect = {
            let mut state = lock(&self.state);
            let reconnect = state.settings.terminal != settings.terminal
                || state.settings.enabled != settings.enabled;
            if reconnect {
                state.history.reset();
            }
            if reconnect || state.settings.trading != settings.trading {
                state.trading_generation = state.trading_generation.wrapping_add(1);
            }
            state.settings = settings;
            if let Some(known) = kept
                && state.symbols.is_empty()
            {
                state.found = known.clock;
                state.server = known.server;
                state.clock_read_ms = known.clock_read_ms;
                list(&mut state, known.symbols);
            }
            if reconnect {
                state.trade_quotes.clear();
                state.redial = true;
                state.failed = None;
                state.status.connected = false;
                state.status.fault = None;
            }
            self.publish_clock(&mut state);
            reconnect
        };
        // Called from the window: it never waits for an answer the terminal is busy with. A
        // connection in use is dropped by the next question instead.
        if reconnect && let Ok(mut wire) = self.wire.try_lock() {
            *wire = None;
        }
    }

    pub fn settings(&self) -> Settings {
        lock(&self.state).settings.clone()
    }

    pub fn status(&self) -> Status {
        lock(&self.state).status.clone()
    }

    /// Whether the terminal has been a while over a question, as it is when it downloads history.
    pub fn slow(&self) -> bool {
        lock(&self.state)
            .asking_since
            .is_some_and(|at| at.elapsed() >= SLOW)
    }

    /// The candles kept of a chart, oldest first, where the user wants them kept. Nothing is asked
    /// of the terminal.
    pub fn kept_candles(&self, symbol: &str, period: Timeframe) -> Option<Vec<Kline>> {
        let (series, clock) = self.series(symbol, period)?;
        shelf::read(self.disk, &series, clock)
    }

    /// Keeps a chart's candles for the next time it opens, where the user wants them kept.
    pub fn keep_candles(&self, symbol: &str, period: Timeframe, candles: &[Kline]) {
        let Some((series, clock)) = self.series(symbol, period) else {
            return;
        };
        {
            let mut state = lock(&self.state);
            let written = state.written.get(&series);
            if candles.is_empty() || written.is_some_and(|at| at.elapsed() < KEEP_EVERY) {
                return;
            }
            state.written.insert(series.clone(), Instant::now());
        }
        shelf::write(self.disk, &series, clock, candles);
    }

    /// A chart's candles. A chart holding none is shown what was kept of it, else, where the user
    /// wants recent candles first, only its newest few: either way the rest is still to be asked.
    pub fn chart_candles(
        &self,
        market: &VenueSymbol,
        period: Timeframe,
        count: u32,
        holds_none: bool,
        fetch: impl Fn(u32) -> Result<LiveCandles, ProviderError>,
    ) -> Result<(LiveCandles, Option<Opening>), ProviderError> {
        let symbol = market.as_str();
        if holds_none {
            if let Some(kept) = self.kept_candles(symbol, period) {
                return Ok((kept.into(), Some(Opening::Kept)));
            }
            if self.settings().newest_first && count > FIRST_LOOK {
                return Ok((fetch(FIRST_LOOK)?, Some(Opening::Newest)));
            }
        }
        let live = fetch(count)?;
        self.keep_candles(symbol, period, &live.candles);
        Ok((live, None))
    }

    /// The name a chart's candles are kept under, and the clock their times were read with.
    fn series(&self, symbol: &str, period: Timeframe) -> Option<(String, ServerClock)> {
        let state = lock(&self.state);
        let settings = &state.settings;
        (settings.enabled && settings.keep_candles && !state.server.is_empty()).then(|| {
            let volume = if settings.real_volume {
                "traded"
            } else {
                "ticks"
            };
            let series = format!("{}\n{symbol}\n{period}\n{volume}", state.server);
            (series, state.clock())
        })
    }

    /// Connects, if it can, and reads what Settings shows. Blocks.
    pub fn check(&self) -> Status {
        // Asked by hand, so a failure just before does not stand.
        lock(&self.state).failed = None;
        let online = self.ask(|_, raw| raw.online());
        let mut state = lock(&self.state);
        state.status.online = online.unwrap_or(false);
        state.online_at = state.status.online.then(Instant::now);
        state.status.clone()
    }

    fn publish_clock(&self, state: &mut State) {
        let clock = state.clock();
        if state.status.clock != Some(clock) {
            state.history.reset();
        }
        state.status.clock = Some(clock);
        state.status.checked = state.settings.clock.is_some() || state.found.is_some();
        if metatrader::publish_clock(clock.rules()) {
            crate::service::cache::forget_source(DataSource::MetaTrader);
        }
    }

    fn keep(&self) {
        let known = {
            let state = lock(&self.state);
            Known {
                symbols: state.symbols.clone(),
                clock: state.found,
                server: state.server.clone(),
                clock_read_ms: state.clock_read_ms,
            }
        };
        self.cache.put(CACHE, CACHE_KEY, &known);
    }

    /// Asks the connected terminal, connecting first if it must. A broken pipe is opened again
    /// once: the terminal may have restarted.
    fn ask<T>(
        &self,
        question: impl Fn(&Self, &mut dyn Raw) -> Result<T, Fault>,
    ) -> Result<T, Error> {
        if !lock(&self.state).settings.enabled {
            return Err(Error::Off);
        }
        let mut wire = lock(&self.wire);
        if std::mem::take(&mut lock(&self.state).redial) {
            *wire = None;
        }
        let _asking = Asking::new(&self.state);
        let mut again = wire.is_some();
        loop {
            let answered = match wire.as_mut() {
                Some(raw) => question(self, raw.as_mut()),
                None => self.open().and_then(|mut raw| {
                    let answered = question(self, raw.as_mut());
                    *wire = Some(raw);
                    answered
                }),
            };
            let fault = match answered {
                Ok(answer) => {
                    let mut state = lock(&self.state);
                    state.status.connected = true;
                    state.status.fault = None;
                    return Ok(answer);
                }
                Err(fault) => fault,
            };
            // An answer that comes too late would be read as the next question's: that pipe is
            // done with too, but asking the same again at once would only wait behind it.
            if matches!(fault, Fault::Failed(_) | Fault::Busy) {
                *wire = None;
            }
            if matches!(fault, Fault::Failed(_)) && std::mem::take(&mut again) {
                continue;
            }
            let mut state = lock(&self.state);
            state.status.connected = false;
            state.status.fault = Some(fault.clone());
            return Err(match fault {
                Fault::Unsupported => Error::Off,
                Fault::NotRunning | Fault::NotReady | Fault::Offline | Fault::Several(_) => {
                    Error::Closed
                }
                Fault::Busy => Error::Busy,
                Fault::Failed(words) => Error::Failed(words),
            });
        }
    }

    /// A new connection, with the symbol list and the clock read from it.
    fn open(&self) -> Result<Box<dyn Raw>, Fault> {
        let path = {
            let state = lock(&self.state);
            if let Some((at, fault)) = &state.failed
                && at.elapsed() < RETRY_CONNECT
            {
                return Err(fault.clone());
            }
            state.settings.terminal.clone()
        };
        let mut raw = (self.connect)(&path).inspect_err(|fault| {
            lock(&self.state).failed = Some((Instant::now(), fault.clone()));
        })?;
        let online = raw.online()?;
        let server = raw.server()?;
        let symbols = raw.symbols()?;
        {
            let mut state = lock(&self.state);
            state.trading_generation = state.trading_generation.wrapping_add(1);
            state.trade_quotes.clear();
            state.history.reset();
            // Another broker: its clock and what it trades are its own.
            if state.server != server {
                state.server = server;
                state.found = None;
                state.traded.clear();
            }
            state.status.online = online;
            state.online_at = online.then(Instant::now);
            state.failed = None;
            // A terminal still loading lists nothing: what was known stands.
            if !symbols.is_empty() {
                list(&mut state, symbols);
            }
        }
        self.find_clock(raw.as_mut())?;
        self.keep();
        Ok(raw)
    }

    /// The broker's clock, from a currency pair's history. Not read again while it is known:
    /// that history can take the terminal minutes, and every new connection would wait for it.
    fn find_clock(&self, raw: &mut dyn Raw) -> Result<(), Fault> {
        let pair = {
            let mut state = lock(&self.state);
            if state.found.is_some()
                && crate::clock::now_ms() - state.clock_read_ms < CLOCK_HOLDS_MS
            {
                self.publish_clock(&mut state);
                return Ok(());
            }
            let forex = |name: &str| {
                state.symbols.iter().find(|symbol| {
                    Kind::of_path(&symbol.path) == Kind::Forex && symbol.name.starts_with(name)
                })
            };
            ["EURUSD", "GBPUSD", "USDJPY", ""]
                .iter()
                .find_map(|name| forex(name))
                .map(|symbol| symbol.name.clone())
        };
        let Some(pair) = pair else {
            return Ok(());
        };
        if !raw.select(&pair)? {
            return Ok(());
        }
        let hours: Vec<i64> = raw
            .newest(&pair, Timeframe::HOUR_1, CLOCK_BARS)?
            .iter()
            .map(|bar| bar.time)
            .collect();
        let mut state = lock(&self.state);
        state.watched.insert(pair);
        if let Some(clock) = ServerClock::from_weeks(&hours) {
            state.found = Some(clock);
            state.clock_read_ms = crate::clock::now_ms();
        }
        self.publish_clock(&mut state);
        Ok(())
    }

    /// Fails unless the terminal is connected to its broker. Asked before a read of what the
    /// market does now: a terminal cut off from its broker still answers, from what it held when
    /// it was cut off, and that would be taken for a market that stopped moving.
    fn live(&self, raw: &mut dyn Raw) -> Result<(), Fault> {
        if lock(&self.state)
            .online_at
            .is_some_and(|at| at.elapsed() < ONLINE_HOLDS)
        {
            return Ok(());
        }
        let online = raw.online()?;
        let mut state = lock(&self.state);
        state.status.online = online;
        state.online_at = online.then(Instant::now);
        if online { Ok(()) } else { Err(Fault::Offline) }
    }

    /// The symbol, put in Market Watch so that it has data.
    fn select(&self, raw: &mut dyn Raw, name: &str) -> Result<bool, Fault> {
        if lock(&self.state).watched.contains(name) {
            return Ok(true);
        }
        let known = raw.select(name)?;
        if known {
            lock(&self.state).watched.insert(name.to_owned());
        }
        Ok(known)
    }

    fn bars(
        &self,
        symbol: &str,
        period: Timeframe,
        reads_newest: bool,
        read: impl Fn(&mut dyn Raw, ServerClock) -> Result<Vec<RawBar>, Fault>,
    ) -> Result<Vec<Kline>, Error> {
        let answered = self.ask(|bridge, raw| {
            if !bridge.select(raw, symbol)? {
                return Ok(None);
            }
            if reads_newest {
                bridge.live(raw)?;
            }
            // A statement of its own: the lock must not last as long as the terminal takes.
            let clock = lock(&bridge.state).clock();
            read(raw, clock).map(Some)
        })?;
        let rows = answered.ok_or(Error::UnknownSymbol)?;
        let mut state = lock(&self.state);
        let clock = state.clock();
        // The newest bars say whether a symbol trades with volume: a currency pair keeps its price
        // changes, though its history may hold stray traded counts. A few bars do not settle it, and
        // older pages follow what was settled.
        let looks_traded = {
            let newest = &rows[rows.len().saturating_sub(TRADED_LOOK)..];
            newest.iter().filter(|bar| bar.real_volume > 0).count() * 2 >= newest.len()
                && !newest.is_empty()
        };
        let settled = state.traded.get(symbol).copied();
        let traded = match settled {
            Some(known) if !reads_newest || rows.len() < TRADED_SETTLES => known,
            _ if reads_newest => {
                if rows.len() >= TRADED_SETTLES {
                    state.traded.insert(symbol.to_owned(), looks_traded);
                }
                looks_traded
            }
            _ => false,
        };
        let traded = state.settings.real_volume && traded;
        drop(state);
        let grid = Grid::Zoned(clock.rules());
        Ok(rows
            .into_iter()
            .map(|bar| {
                let open_time = clock.to_utc(bar.time).saturating_mul(1_000);
                Kline {
                    open_time,
                    close_time: grid.next_bucket_start_ms(period, open_time) - 1,
                    open: bar.open,
                    high: bar.high,
                    low: bar.low,
                    close: bar.close,
                    volume: if traded {
                        bar.real_volume
                    } else {
                        bar.tick_volume
                    } as f64,
                }
            })
            .collect())
    }

    /// Where no history told the clock: a market whose ticks move on is open, and its newest one
    /// reads the clock's offset.
    fn confirm_by_tick(&self, name: &str, tick: RawTick) {
        let changed = {
            let mut state = lock(&self.state);
            if state.settings.trading {
                state
                    .trade_quotes
                    .insert(name.to_owned(), (Instant::now(), tick.bid, tick.ask));
            }
            let time = tick.time;
            let before = state.ticked.insert(name.to_owned(), time);
            if state.found.is_some() || before.is_none_or(|before| time <= before) {
                return;
            }
            let Some(clock) = detect(&[time], crate::clock::now_ms() / 1_000)
                .first()
                .copied()
            else {
                return;
            };
            state.found = Some(clock);
            self.publish_clock(&mut state);
            true
        };
        if changed {
            self.keep();
        }
    }
}

/// Marks a question as out for as long as it lives.
struct Asking<'a>(&'a Mutex<State>);

impl<'a> Asking<'a> {
    fn new(state: &'a Mutex<State>) -> Self {
        lock(state).asking_since = Some(Instant::now());
        Self(state)
    }
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        lock(self.0).asking_since = None;
    }
}

/// Holds the terminal's symbols and tells the rest of the app what they are.
fn list(state: &mut State, symbols: Vec<RawSymbol>) {
    metatrader::publish_markets(symbols.iter().map(|symbol| {
        let kind = Kind::of_path(&symbol.path);
        let pair = kind.is_pair() && symbol.base != symbol.currency;
        let market = TerminalMarket {
            kind,
            base: if pair {
                symbol.base.clone()
            } else {
                String::new()
            },
            currency: symbol.currency.clone(),
            digits: u8::try_from(symbol.digits.min(12)).unwrap_or_default(),
            tick_size: Some(symbol.tick_size).filter(|tick| tick.is_finite() && *tick > 0.0),
            point: Some(symbol.point).filter(|point| point.is_finite() && *point > 0.0),
        };
        (symbol.name.clone(), market)
    }));
    state.list = Arc::new(
        symbols
            .iter()
            .map(|symbol| TerminalSymbol {
                name: symbol.name.clone(),
                description: symbol.description.clone(),
                path: symbol.path.clone(),
                base: symbol.base.clone(),
                currency: symbol.currency.clone(),
            })
            .collect(),
    );
    state.watched = symbols
        .iter()
        .filter(|symbol| symbol.visible)
        .map(|symbol| symbol.name.clone())
        .collect();
    state.status.symbols = symbols.len();
    state.symbols = symbols;
}

impl Terminal for Bridge {
    fn symbols(&self) -> Result<Arc<Vec<TerminalSymbol>>, Error> {
        // A search never queues behind another question: a terminal downloading history holds
        // one for minutes, and the list known serves.
        if matches!(self.wire.try_lock(), Err(TryLockError::WouldBlock)) {
            let state = lock(&self.state);
            if state.settings.enabled && !state.list.is_empty() {
                return Ok(state.list.clone());
            }
        }
        // Connecting refreshes the list; without a terminal the kept one serves.
        let reached = self.ask(|_, _| Ok(()));
        let list = lock(&self.state).list.clone();
        match reached {
            Err(Error::Off) => Err(Error::Off),
            Err(error) if list.is_empty() => Err(error),
            _ => Ok(list),
        }
    }

    fn newest(&self, symbol: &str, period: Timeframe, count: usize) -> Result<Vec<Kline>, Error> {
        let bars = self.bars(symbol, period, true, |raw, _| {
            raw.newest(symbol, period, count)
        })?;
        let key = format!("{symbol}\n{period}");
        let mut state = lock(&self.state);
        if !bars.is_empty() {
            state.empty.remove(&key);
            return Ok(bars);
        }
        // A history being downloaded holds the terminal until it is here, so an answer that stays
        // empty is a symbol the broker has no candles of.
        let since = *state.empty.entry(key).or_insert_with(Instant::now);
        if since.elapsed() >= NO_HISTORY_AFTER {
            return Err(Error::NoHistory);
        }
        Ok(bars)
    }

    fn before(
        &self,
        symbol: &str,
        period: Timeframe,
        before_ms: i64,
        count: usize,
    ) -> Result<Vec<Kline>, Error> {
        let mut bars = self.bars(symbol, period, false, |raw, clock| {
            let before = clock.to_server(before_ms.div_euclid(1_000));
            raw.up_to(symbol, period, before - 1, count)
        })?;
        // The terminal answers the first bar it has to a time before it.
        bars.retain(|bar| bar.open_time < before_ms);
        Ok(bars)
    }

    fn tick(&self, symbol: &str) -> Result<Option<Tick>, Error> {
        let answered = self.ask(|bridge, raw| {
            if !bridge.select(raw, symbol)? {
                return Ok(None);
            }
            bridge.live(raw)?;
            raw.tick(symbol).map(Some)
        })?;
        let Some(tick) = answered.ok_or(Error::UnknownSymbol)? else {
            return Ok(None);
        };
        self.confirm_by_tick(symbol, tick);
        let clock = lock(&self.state).clock();
        Ok(Some(Tick {
            price: tick.price,
            time_ms: clock.to_utc(tick.time).saturating_mul(1_000),
        }))
    }

    fn watches(&self, symbol: &str) -> bool {
        let state = lock(&self.state);
        state.settings.enabled && state.watched.contains(symbol)
    }
}
