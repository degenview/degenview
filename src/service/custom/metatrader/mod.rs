//! Reading a MetaTrader 5 terminal on this computer into a source's series, which only Windows
//! can ([`connect`]). [`Session`] does the reading through [`Terminal`], so its rules are tested
//! without one. [`degenview_data::metatrader`] says what the terminal's clock, names and bars
//! mean. Nothing here trades, signs in or starts a program. docs/custom-data.md.

#[cfg(windows)]
mod terminal;
#[cfg(test)]
mod tests;

#[cfg(windows)]
pub use terminal::connect;

use super::import::{Gate, ImportError, Imported, Writer};
use degenview_data::metatrader::{
    MetaTraderSettings, Survey, TerminalBar, TerminalError, TerminalSymbol,
};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{DataKind, Observation, ObservationStore, SymbolCode, SymbolDefinition};
use std::time::{Duration, Instant};

/// Bars asked for at a time while history is read.
const PAGE: u32 = 50_000;
/// Bars looked at to tell whether a symbol has traded volume.
const TRADED_SAMPLE: u32 = 10_000;
/// Bars written at a time, so that a stop is not kept waiting for a whole page.
const WRITE: usize = 10_000;
/// Read again behind the newest bar held, so a bar that was still forming is finished.
const OVERLAP_SECS: i64 = 3 * 60;
/// Past the furthest a server clock is ahead of this computer's.
const PAST_NOW_SECS: i64 = 2 * 24 * 60 * 60;
/// What a terminal that is still downloading a symbol's history is given to answer.
const HISTORY_WAIT: Duration = Duration::from_secs(20);
/// What it is given to answer with older bars at once.
const OLDER_WAIT: Duration = Duration::from_secs(2);
/// How long after it gave none it is asked again. It downloads from the broker at the broker's
/// pace, so "none yet" looks like "none at all": history asked for is never given up on.
const OLDER_AGAIN: Duration = Duration::from_secs(30);
const ASK_AGAIN: Duration = Duration::from_millis(500);
/// What "Max bars in chart: Unlimited" reads as.
const UNLIMITED_BARS: u32 = 100_000_000;

/// How the terminal stands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalState {
    /// Logged in and connected to its broker.
    pub connected: bool,
    /// The most bars it keeps of a chart.
    pub max_bars: u32,
}

/// What is read from a terminal. Times are the broker's server seconds.
pub trait Terminal {
    fn state(&mut self) -> Result<TerminalState, TerminalError>;
    /// Every symbol there is, to choose from.
    fn symbols(&mut self) -> Result<Vec<TerminalSymbol>, TerminalError>;
    /// Puts a symbol in Market Watch, without which it has no data; `false` when there is no such
    /// symbol.
    fn select(&mut self, name: &str) -> Result<bool, TerminalError>;
    fn last_tick(&mut self, name: &str) -> Result<Option<i64>, TerminalError>;
    /// The newest `count` minute bars, oldest first.
    fn newest(&mut self, name: &str, count: u32) -> Result<Vec<TerminalBar>, TerminalError>;
    /// The newest `count` minute bars opening before `time`, oldest first.
    fn before(
        &mut self,
        name: &str,
        time: i64,
        count: u32,
    ) -> Result<Vec<TerminalBar>, TerminalError>;
    /// The minute bars opening from `from` to `until`, oldest first.
    fn between(
        &mut self,
        name: &str,
        from: i64,
        until: i64,
    ) -> Result<Vec<TerminalBar>, TerminalError>;
}

#[cfg(not(windows))]
pub fn connect(_path: &str) -> Result<Box<dyn Terminal>, TerminalError> {
    Err(TerminalError::Unsupported)
}

/// Symbols whose newest tick is looked at to tell the server clock.
const TICKS_ASKED: usize = 10;

pub fn survey(path: &str) -> Result<Survey, TerminalError> {
    survey_of(connect(path)?.as_mut(), crate::clock::now_ms() / 1_000)
}

fn survey_of(terminal: &mut dyn Terminal, now_s: i64) -> Result<Survey, TerminalError> {
    if !terminal.state()?.connected {
        return Err(TerminalError::NotConnected);
    }
    let symbols = terminal.symbols()?;
    let mut ticks = Vec::new();
    for symbol in symbols
        .iter()
        .filter(|symbol| symbol.in_market_watch)
        .take(TICKS_ASKED)
    {
        ticks.extend(terminal.last_tick(&symbol.name)?);
    }
    Ok(Survey {
        clocks: degenview_data::metatrader::detect(&ticks, now_s),
        symbols,
    })
}

/// What is left of a series' history, older than what is held.
#[derive(Clone, Copy, Debug)]
struct Older {
    before: i64,
    /// Bars that may still be read, where the source limits them.
    room: Option<u64>,
    /// When to ask again, after an ask that gave nothing.
    again: Option<Instant>,
}

struct Feed {
    code: SymbolCode,
    /// The broker's name.
    name: String,
    /// Bars older than this are not kept.
    cutoff_ms: Option<i64>,
    started: bool,
    /// Asked for its history once and got none.
    waited: bool,
    missing: bool,
    /// Whether the symbol has traded volume, asked where the source wants it.
    traded: bool,
    older: Option<Older>,
    last: Option<TerminalBar>,
}

/// One connection's worth of reading.
#[derive(Debug)]
pub struct Step {
    /// Everything read since the session began.
    pub imported: Imported,
    /// History is still to be read: there is no reason to wait before the next step.
    pub backfilling: bool,
}

/// Brings a source's series up to date and keeps them there, one [`Session::step`] at a time.
/// History is read a page a step, newest first, so charts have their newest bars at once, what is
/// held stays one piece, and a run cut short is carried on from there.
pub struct Session<'a> {
    settings: MetaTraderSettings,
    definitions: &'a [SymbolDefinition],
    observations: &'a dyn ObservationStore,
    gate: &'a Gate,
    pause: &'a dyn Fn(Duration),
    feeds: Vec<Feed>,
    /// Where the next page of history comes from.
    next: usize,
    /// [`OLDER_AGAIN`].
    older_again: Duration,
    total: Imported,
}

impl<'a> Session<'a> {
    pub fn new(
        source: &SourceDefinition,
        definitions: &'a [SymbolDefinition],
        observations: &'a dyn ObservationStore,
        gate: &'a Gate,
        pause: &'a dyn Fn(Duration),
    ) -> Result<Self, ImportError> {
        let Connector::MetaTrader { terminal: settings } = &source.connector else {
            return Err(ImportError::NotAFile);
        };
        let now = crate::clock::now_ms();
        let feeds = definitions
            .iter()
            .map(|definition| Feed {
                code: definition.code.clone(),
                name: source
                    .aliases
                    .iter()
                    .find(|(_, code)| **code == definition.code)
                    .map_or_else(|| definition.code.to_string(), |(name, _)| name.clone()),
                cutoff_ms: definition
                    .retention_days
                    .map(|days| now.saturating_sub(i64::from(days) * 86_400_000)),
                started: false,
                waited: false,
                missing: false,
                traded: false,
                older: None,
                last: None,
            })
            .collect();
        Ok(Self {
            settings: settings.clone(),
            definitions,
            observations,
            gate,
            pause,
            feeds,
            next: 0,
            older_again: OLDER_AGAIN,
            total: Imported::default(),
        })
    }

    /// Where the terminal keeps fewer bars than the source asks for: how many.
    pub fn limited_to(&self, state: TerminalState) -> Option<u32> {
        let cut = state.max_bars < UNLIMITED_BARS
            && self
                .settings
                .history_bars
                .is_none_or(|asked| asked > state.max_bars);
        cut.then_some(state.max_bars)
    }

    /// Forgets how far each series was brought, after a lost connection: what was missed is read
    /// from what is held.
    pub fn reset(&mut self) {
        for feed in &mut self.feeds {
            feed.started = false;
            feed.missing = false;
            feed.older = None;
            feed.last = None;
        }
    }

    pub fn step(&mut self, terminal: &mut dyn Terminal) -> Result<Step, ImportError> {
        let mut writer = Writer::new(self.definitions, self.observations, self.gate);
        for index in 0..self.feeds.len() {
            self.stopped()?;
            if self.feeds[index].missing {
                continue;
            }
            if self.feeds[index].started {
                self.poll(index, terminal, &mut writer)?;
            } else {
                self.start(index, terminal, &mut writer)?;
            }
        }
        if self.feeds.iter().all(|feed| feed.missing) && !self.feeds.is_empty() {
            let names = self.feeds.iter().map(|feed| feed.name.clone()).collect();
            return Err(TerminalError::NoSymbols(names).into());
        }
        if let Some(index) = self.next_older() {
            self.page(index, terminal, &mut writer)?;
        }
        let written = writer.imported(&self.total.report);
        self.total.inserted += written.inserted;
        self.total.replaced += written.replaced;
        Ok(Step {
            imported: self.total.clone(),
            // History being asked for again is no reason to hurry.
            backfilling: self
                .feeds
                .iter()
                .any(|feed| feed.older.is_some_and(|older| older.again.is_none())),
        })
    }

    /// The series whose older history is read next: one not yet asked in vain, else one that is
    /// due to be asked again.
    fn next_older(&self) -> Option<usize> {
        let count = self.feeds.len();
        let now = Instant::now();
        let in_turn = || (0..count).map(|offset| (self.next + offset) % count);
        let older = |index: usize| self.feeds[index].older;
        in_turn()
            .find(|index| older(*index).is_some_and(|older| older.again.is_none()))
            .or_else(|| {
                in_turn().find(|index| {
                    older(*index).is_some_and(|older| older.again.is_some_and(|at| now >= at))
                })
            })
    }

    fn stopped(&self) -> Result<(), ImportError> {
        if self.gate.is_closed() {
            return Err(ImportError::Stopped);
        }
        Ok(())
    }

    /// What `fetch` gives, asked again for `wait` while the terminal has nothing yet: it downloads
    /// a symbol's history when first asked for it.
    fn waiting(
        &self,
        wait: Duration,
        mut fetch: impl FnMut() -> Result<Vec<TerminalBar>, TerminalError>,
    ) -> Result<Vec<TerminalBar>, ImportError> {
        let mut left = wait.as_millis() / ASK_AGAIN.as_millis();
        loop {
            self.stopped()?;
            match fetch() {
                Ok(bars) if !bars.is_empty() => return Ok(bars),
                Ok(_) | Err(TerminalError::Refused(_)) if left > 0 => {}
                Ok(_) | Err(TerminalError::Refused(_)) => return Ok(Vec::new()),
                Err(error) => return Err(error.into()),
            }
            left -= 1;
            (self.pause)(ASK_AGAIN);
        }
    }

    /// What is new since the newest bar held, or the newest page where nothing is.
    fn start(
        &mut self,
        index: usize,
        terminal: &mut dyn Terminal,
        writer: &mut Writer<'_>,
    ) -> Result<(), ImportError> {
        let feed = &self.feeds[index];
        let (code, name, waited) = (feed.code.clone(), feed.name.clone(), feed.waited);
        if !terminal.select(&name)? {
            self.feeds[index].missing = true;
            return Ok(());
        }
        let held = self.observations.coverage(&code)?;
        let room = self
            .settings
            .history_bars
            .map(|most| u64::from(most).saturating_sub(held.as_ref().map_or(0, |held| held.count)));
        let clock = self.settings.clock;
        let (bars, older) = match held {
            Some(held) => {
                let from = clock.to_server(held.last_event_ms / 1_000) - OVERLAP_SECS;
                let until = crate::clock::now_ms() / 1_000 + PAST_NOW_SECS;
                let bars = self.waiting(OLDER_WAIT, || terminal.between(&name, from, until))?;
                let older = Older {
                    before: clock.to_server(held.first_event_ms / 1_000),
                    room,
                    again: None,
                };
                (bars, Some(older))
            }
            None => {
                let count = room.map_or(PAGE, |room| room.min(u64::from(PAGE)) as u32);
                // Once a symbol has had its wait, the others are not held up for it again.
                let wait = if waited { Duration::ZERO } else { HISTORY_WAIT };
                let bars = self.waiting(wait, || terminal.newest(&name, count))?;
                let Some(oldest) = bars.first() else {
                    self.feeds[index].waited = true;
                    return Ok(());
                };
                let older = Older {
                    before: oldest.time,
                    room: room.map(|room| room.saturating_sub(bars.len() as u64)),
                    again: None,
                };
                (bars, Some(older))
            }
        };
        // Looked at further back than what was just read, which may be a bar at a quiet hour.
        let traded = self.settings.real_volume
            && terminal
                .newest(&name, TRADED_SAMPLE)?
                .iter()
                .any(|bar| bar.real_volume > 0);
        self.feeds[index].traded = traded;
        self.write(&code, traded, &bars, writer)?;
        let feed = &mut self.feeds[index];
        feed.started = true;
        feed.last = bars.last().copied();
        feed.older = older.filter(|older| older.room != Some(0));
        Ok(())
    }

    /// The forming bar and any that opened since.
    fn poll(
        &mut self,
        index: usize,
        terminal: &mut dyn Terminal,
        writer: &mut Writer<'_>,
    ) -> Result<(), ImportError> {
        let feed = &self.feeds[index];
        let (code, name, last) = (feed.code.clone(), feed.name.clone(), feed.last);
        let traded = feed.traded;
        let asked = match last {
            Some(last) => {
                let until = crate::clock::now_ms() / 1_000 + PAST_NOW_SECS;
                terminal.between(&name, last.time, until)
            }
            None => terminal.newest(&name, 3),
        };
        let bars = match asked {
            // A refusal of one symbol is not a reason to stop the others.
            Err(TerminalError::Refused(_)) => return Ok(()),
            asked => asked?,
        };
        if bars.is_empty() || (bars.len() == 1 && last == bars.first().copied()) {
            return Ok(());
        }
        self.write(&code, traded, &bars, writer)?;
        self.feeds[index].last = bars.last().copied();
        Ok(())
    }

    fn page(
        &mut self,
        index: usize,
        terminal: &mut dyn Terminal,
        writer: &mut Writer<'_>,
    ) -> Result<(), ImportError> {
        self.next = index + 1;
        let feed = &self.feeds[index];
        let (code, name, cutoff_ms) = (feed.code.clone(), feed.name.clone(), feed.cutoff_ms);
        let traded = feed.traded;
        let Some(older) = feed.older else {
            return Ok(());
        };
        let count = older
            .room
            .map_or(PAGE, |room| room.min(u64::from(PAGE)) as u32);
        // A terminal with nothing older answers with the bar asked before, which is held: that is
        // no answer yet, as it may still be downloading. Asked again, it is not waited for.
        let wait = match older.again {
            Some(_) => Duration::ZERO,
            None => OLDER_WAIT,
        };
        let bars = self.waiting(wait, || {
            let mut bars = terminal.before(&name, older.before, count)?;
            bars.retain(|bar| bar.time < older.before);
            Ok(bars)
        })?;
        if bars.is_empty() {
            self.feeds[index].older = Some(Older {
                again: Some(Instant::now() + self.older_again),
                ..older
            });
            return Ok(());
        }
        // Newest first, so that what is held never has a hole in it.
        for chunk in bars.rchunks(WRITE) {
            self.write(&code, traded, chunk, writer)?;
        }
        let room = older
            .room
            .map(|room| room.saturating_sub(bars.len() as u64));
        let too_old = |bar: &TerminalBar| {
            cutoff_ms.is_some_and(|cutoff| {
                self.settings.clock.to_utc(bar.time).saturating_mul(1_000) < cutoff
            })
        };
        let next = bars
            .first()
            .filter(|oldest| room != Some(0) && !too_old(oldest))
            .map(|oldest| Older {
                before: oldest.time,
                room,
                again: None,
            });
        self.feeds[index].older = next;
        Ok(())
    }

    fn write(
        &mut self,
        code: &SymbolCode,
        traded: bool,
        bars: &[TerminalBar],
        writer: &mut Writer<'_>,
    ) -> Result<(), ImportError> {
        let now = crate::clock::now_ms();
        let batch: Vec<Observation> = bars
            .iter()
            .map(|bar| Observation {
                ingested_ms: now,
                ..self.settings.observation(bar, traded)
            })
            .filter(|observation| observation.values.check(DataKind::Candles).is_ok())
            .collect();
        let report = &mut self.total.report;
        report.rows += bars.len() as u64;
        report.accepted += batch.len() as u64;
        report.rejected += (bars.len() - batch.len()) as u64;
        writer.write(code, &batch)
    }
}
