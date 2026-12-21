use super::*;
use degenview_data::mapping::Mapping;
use degenview_data::metatrader::{ServerClock, code_for, definition};
use degenview_data_core::{MemoryStore, Range, Values};
use std::cell::Cell;
use std::collections::BTreeMap;

const MINUTE: i64 = 60;

/// A terminal whose clock is UTC, so its times are the stored ones.
#[derive(Default)]
struct Fake {
    disconnected: bool,
    bars: BTreeMap<String, Vec<TerminalBar>>,
    /// How many asks for bars find nothing yet.
    downloading: u32,
    /// How many asks for older bars find only the oldest one already given.
    boundary: u32,
    lost: bool,
    ticks: Vec<i64>,
}

impl Fake {
    fn with(name: &str, count: usize) -> Self {
        let mut fake = Self::default();
        fake.add(name, count);
        fake
    }

    fn add(&mut self, name: &str, count: usize) {
        let first = a_while_ago(count);
        let bars = (0..count)
            .map(|index| bar(first + index as i64 * MINUTE, 1.0))
            .collect();
        self.bars.insert(name.to_owned(), bars);
    }

    fn answer(&mut self, bars: Vec<TerminalBar>) -> Result<Vec<TerminalBar>, TerminalError> {
        if self.lost {
            return Err(TerminalError::Lost("pipe closed".into()));
        }
        if self.downloading > 0 {
            self.downloading -= 1;
            return Ok(Vec::new());
        }
        Ok(bars)
    }

    fn held(&self, name: &str) -> &[TerminalBar] {
        self.bars.get(name).map_or(&[], Vec::as_slice)
    }
}

impl Terminal for Fake {
    fn state(&mut self) -> Result<TerminalState, TerminalError> {
        Ok(TerminalState {
            connected: !self.disconnected,
            max_bars: UNLIMITED_BARS,
        })
    }

    fn symbols(&mut self) -> Result<Vec<TerminalSymbol>, TerminalError> {
        Ok(self.bars.keys().map(|name| symbol(name)).collect())
    }

    fn select(&mut self, name: &str) -> Result<bool, TerminalError> {
        Ok(self.bars.contains_key(name))
    }

    fn last_tick(&mut self, _name: &str) -> Result<Option<i64>, TerminalError> {
        Ok(self.ticks.first().copied())
    }

    fn newest(&mut self, name: &str, count: u32) -> Result<Vec<TerminalBar>, TerminalError> {
        let held = self.held(name);
        let bars = held[held.len().saturating_sub(count as usize)..].to_vec();
        self.answer(bars)
    }

    fn before(
        &mut self,
        name: &str,
        time: i64,
        count: u32,
    ) -> Result<Vec<TerminalBar>, TerminalError> {
        if self.boundary > 0 {
            self.boundary -= 1;
            let held = self.held(name).iter().find(|bar| bar.time >= time);
            return Ok(held.into_iter().copied().collect());
        }
        let held = self.held(name);
        let end = held.partition_point(|bar| bar.time < time);
        let bars = held[end.saturating_sub(count as usize)..end].to_vec();
        self.answer(bars)
    }

    fn between(
        &mut self,
        name: &str,
        from: i64,
        until: i64,
    ) -> Result<Vec<TerminalBar>, TerminalError> {
        let bars = self
            .held(name)
            .iter()
            .filter(|bar| (from..=until).contains(&bar.time))
            .copied()
            .collect();
        self.answer(bars)
    }
}

/// The open of the first of `count` minute bars ending about now.
fn a_while_ago(count: usize) -> i64 {
    let now = crate::clock::now_ms() / 1_000;
    now - now % MINUTE - count as i64 * MINUTE
}

fn bar(time: i64, close: f64) -> TerminalBar {
    TerminalBar {
        time,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close,
        tick_volume: 10,
        real_volume: 0,
    }
}

fn symbol(name: &str) -> TerminalSymbol {
    TerminalSymbol {
        name: name.to_owned(),
        description: String::new(),
        path: format!("Forex\\{name}"),
        digits: 5,
        tick_size: 0.00001,
        currency: "USD".into(),
        in_market_watch: true,
    }
}

struct Setup {
    source: SourceDefinition,
    series: Vec<SymbolDefinition>,
    store: MemoryStore,
    gate: Gate,
    pauses: Cell<u32>,
}

impl Setup {
    fn new(names: &[&str], history_bars: Option<u32>) -> Self {
        let mut aliases = BTreeMap::new();
        let series = names
            .iter()
            .map(|name| {
                let code = code_for(name).unwrap();
                aliases.insert((*name).to_owned(), code.clone());
                definition(code, "mt5", &symbol(name), String::new())
            })
            .collect();
        let source = SourceDefinition {
            id: "mt5".into(),
            name: "MetaTrader 5".into(),
            enabled: true,
            connector: Connector::MetaTrader {
                terminal: MetaTraderSettings {
                    clock: ServerClock::UTC,
                    history_bars,
                    real_volume: false,
                    terminal: String::new(),
                },
            },
            mapping: Mapping::unused(),
            aliases,
        };
        Self {
            source,
            series,
            store: MemoryStore::new(),
            gate: Gate::default(),
            pauses: Cell::new(0),
        }
    }

    /// Runs `work` on a session that waits for nothing, counting the waits.
    fn session(&self, work: impl FnOnce(&mut Session<'_>)) {
        let pause = |_: Duration| self.pauses.set(self.pauses.get() + 1);
        let mut session =
            Session::new(&self.source, &self.series, &self.store, &self.gate, &pause).unwrap();
        work(&mut session);
    }

    /// The closes held of the series of `name`, with their times in seconds.
    fn held(&self, name: &str) -> Vec<(i64, f64)> {
        let code = code_for(name).unwrap();
        let mut held: Vec<(i64, f64)> = self
            .store
            .read(&code, Range::default())
            .unwrap()
            .into_iter()
            .map(|observation| match observation.values {
                Values::Bar { close, .. } => (observation.event_ms / 1_000, close),
                other => panic!("{other:?}"),
            })
            .collect();
        held.sort_by_key(|(time, _)| *time);
        held
    }
}

fn times(bars: &[TerminalBar]) -> Vec<i64> {
    bars.iter().map(|bar| bar.time).collect()
}

fn read_all(session: &mut Session<'_>, terminal: &mut Fake) -> Imported {
    loop {
        let step = session.step(terminal).unwrap();
        if !step.backfilling {
            return step.imported;
        }
    }
}

fn held_times(setup: &Setup, name: &str) -> Vec<i64> {
    setup.held(name).into_iter().map(|(time, _)| time).collect()
}

#[test]
fn history_is_read_newest_first_until_there_is_no_more() {
    let setup = Setup::new(&["EURUSD"], None);
    let count = PAGE as usize * 2 + 100;
    let mut terminal = Fake::with("EURUSD", count);
    setup.session(|session| {
        let first = session.step(&mut terminal).unwrap();
        assert!(first.backfilling);
        // The newest page and one older, in one piece.
        let all = times(terminal.held("EURUSD"));
        assert_eq!(
            held_times(&setup, "EURUSD"),
            all[all.len() - PAGE as usize * 2..]
        );
        let imported = read_all(session, &mut terminal);
        assert_eq!(imported.inserted, count as u64);
        assert_eq!(held_times(&setup, "EURUSD"), all);
    });
}

#[test]
fn older_history_still_downloading_is_waited_for() {
    let setup = Setup::new(&["EURUSD"], None);
    let count = PAGE as usize + 100;
    let mut terminal = Fake::with("EURUSD", count);
    terminal.boundary = 2;
    setup.session(|session| {
        read_all(session, &mut terminal);
    });
    assert_eq!(setup.held("EURUSD").len(), count);
}

#[test]
fn older_history_that_arrives_late_is_still_read() {
    let setup = Setup::new(&["EURUSD"], None);
    let mut terminal = Fake::with("EURUSD", 100);
    // Only the newest bars are there yet: the download from the broker is slow.
    let older: Vec<TerminalBar> = terminal
        .bars
        .get_mut("EURUSD")
        .unwrap()
        .drain(..60)
        .collect();
    setup.session(|session| {
        session.older_again = Duration::ZERO;
        read_all(session, &mut terminal);
        assert_eq!(setup.held("EURUSD").len(), 40);
        terminal.bars.get_mut("EURUSD").unwrap().splice(0..0, older);
        session.step(&mut terminal).unwrap();
        read_all(session, &mut terminal);
    });
    assert_eq!(setup.held("EURUSD").len(), 100);
}

#[test]
fn a_terminal_with_nothing_older_is_not_asked_again_at_once() {
    let setup = Setup::new(&["EURUSD"], None);
    let mut terminal = Fake::with("EURUSD", 40);
    setup.session(|session| {
        read_all(session, &mut terminal);
        let waited = setup.pauses.get();
        let step = session.step(&mut terminal).unwrap();
        assert!(!step.backfilling);
        assert_eq!(setup.pauses.get(), waited);
    });
}

#[test]
fn traded_volume_is_used_only_by_a_symbol_that_has_it() {
    let mut setup = Setup::new(&["EURUSD", "MSFT"], None);
    let Connector::MetaTrader { terminal: settings } = &mut setup.source.connector else {
        unreachable!();
    };
    settings.real_volume = true;
    let mut terminal = Fake::with("EURUSD", 3);
    terminal.add("MSFT", 3);
    let traded = terminal.bars.get_mut("MSFT").unwrap();
    traded[0].real_volume = 7;
    setup.session(|session| {
        read_all(session, &mut terminal);
    });
    let volumes = |name: &str| -> Vec<f64> {
        let code = code_for(name).unwrap();
        let held = setup.store.read(&code, Range::default()).unwrap();
        held.into_iter()
            .map(|observation| match observation.values {
                Values::Bar { volume, .. } => volume.unwrap(),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    assert_eq!(volumes("EURUSD"), [10.0, 10.0, 10.0]);
    // A bar nothing traded in is none, not the count of its price changes.
    assert_eq!(volumes("MSFT"), [7.0, 0.0, 0.0]);
}

#[test]
fn a_new_session_carries_on_from_what_is_held() {
    let setup = Setup::new(&["EURUSD"], None);
    let mut terminal = Fake::with("EURUSD", 100);
    let all = times(terminal.held("EURUSD"));
    // Held: what a run cut short left, its newest bar unfinished.
    let older = terminal.bars.get_mut("EURUSD").unwrap().split_off(50);
    let mut unfinished = older.clone();
    unfinished.truncate(10);
    unfinished.last_mut().unwrap().close = 0.75;
    terminal.bars.insert("EURUSD".into(), unfinished.clone());
    setup.session(|session| {
        read_all(session, &mut terminal);
    });
    assert_eq!(held_times(&setup, "EURUSD"), times(&unfinished));

    let mut terminal = Fake::with("EURUSD", 100);
    setup.session(|session| {
        let imported = read_all(session, &mut terminal);
        // The older half and the forty bars since; what was held is only read again around its
        // newest bar, which is corrected.
        assert_eq!(imported.inserted, 90);
        assert_eq!(imported.replaced, 1);
    });
    assert_eq!(held_times(&setup, "EURUSD").len(), all.len());
    assert_eq!(setup.held("EURUSD")[59].1, 1.0);
}

#[test]
fn the_forming_bar_and_new_ones_follow() {
    let setup = Setup::new(&["EURUSD"], None);
    let mut terminal = Fake::with("EURUSD", 10);
    setup.session(|session| {
        read_all(session, &mut terminal);
        let quiet = session.step(&mut terminal).unwrap();
        assert_eq!((quiet.imported.inserted, quiet.imported.replaced), (10, 0));

        let bars = terminal.bars.get_mut("EURUSD").unwrap();
        bars.last_mut().unwrap().close = 1.5;
        let next = bars.last().unwrap().time + MINUTE;
        bars.push(bar(next, 1.25));
        let moved = session.step(&mut terminal).unwrap();
        assert_eq!((moved.imported.inserted, moved.imported.replaced), (11, 1));
    });
    let held = setup.held("EURUSD");
    assert_eq!((held[9].1, held[10].1), (1.5, 1.25));
}

#[test]
fn a_history_limit_keeps_the_newest_bars() {
    let setup = Setup::new(&["EURUSD"], Some(30));
    let mut terminal = Fake::with("EURUSD", 100);
    let all = times(terminal.held("EURUSD"));
    setup.session(|session| {
        read_all(session, &mut terminal);
    });
    assert_eq!(held_times(&setup, "EURUSD"), all[70..]);
    // Reached: a restart asks for nothing older.
    setup.session(|session| {
        read_all(session, &mut terminal);
    });
    assert_eq!(held_times(&setup, "EURUSD"), all[70..]);
}

#[test]
fn a_symbol_the_terminal_has_not_is_left_out_and_all_of_them_is_an_error() {
    let setup = Setup::new(&["EURUSD", "GONE"], None);
    let mut terminal = Fake::with("EURUSD", 5);
    setup.session(|session| {
        read_all(session, &mut terminal);
    });
    assert_eq!(setup.held("EURUSD").len(), 5);

    let setup = Setup::new(&["GONE"], None);
    setup.session(|session| {
        let error = session.step(&mut terminal).unwrap_err();
        assert!(
            matches!(
                &error,
                ImportError::Terminal(TerminalError::NoSymbols(names)) if names == &["GONE"]
            ),
            "{error:?}"
        );
    });
}

#[test]
fn a_download_is_waited_for_and_a_stop_ends_the_wait() {
    let setup = Setup::new(&["EURUSD"], None);
    let mut terminal = Fake::with("EURUSD", 5);
    terminal.downloading = 3;
    setup.session(|session| {
        read_all(session, &mut terminal);
    });
    assert_eq!(setup.held("EURUSD").len(), 5);
    assert!(setup.pauses.get() >= 3);

    let setup = Setup::new(&["EURUSD"], None);
    setup.gate.close();
    setup.session(|session| {
        let error = session.step(&mut terminal).unwrap_err();
        assert!(matches!(error, ImportError::Stopped), "{error:?}");
    });
    assert!(setup.held("EURUSD").is_empty());
}

#[test]
fn what_was_missed_over_a_lost_connection_is_read_from_what_is_held() {
    let setup = Setup::new(&["EURUSD"], None);
    let mut terminal = Fake::with("EURUSD", 20);
    let later = terminal.bars.get_mut("EURUSD").unwrap().split_off(10);
    setup.session(|session| {
        read_all(session, &mut terminal);
        terminal.lost = true;
        let error = session.step(&mut terminal).unwrap_err();
        assert!(
            matches!(error, ImportError::Terminal(TerminalError::Lost(_))),
            "{error:?}"
        );
        terminal.lost = false;
        terminal
            .bars
            .get_mut("EURUSD")
            .unwrap()
            .extend(later.clone());
        session.reset();
        read_all(session, &mut terminal);
    });
    assert_eq!(setup.held("EURUSD").len(), 20);
}

#[test]
fn a_terminal_that_keeps_fewer_bars_than_asked_is_told_of() {
    let state = |max_bars| TerminalState {
        connected: true,
        max_bars,
    };
    Setup::new(&["EURUSD"], None).session(|session| {
        assert_eq!(session.limited_to(state(100_000)), Some(100_000));
        assert_eq!(session.limited_to(state(UNLIMITED_BARS)), None);
    });
    Setup::new(&["EURUSD"], Some(5_000)).session(|session| {
        assert_eq!(session.limited_to(state(100_000)), None);
    });
}

#[test]
fn a_survey_needs_a_broker_and_tells_the_clock_from_a_live_price() {
    let mut terminal = Fake::with("EURUSD", 5);
    let now = 1_700_000_000;
    terminal.ticks = vec![now];
    let survey = survey_of(&mut terminal, now).unwrap();
    assert_eq!(survey.symbols.len(), 1);
    assert!(survey.clocks.contains(&ServerClock::UTC));

    terminal.disconnected = true;
    assert_eq!(
        survey_of(&mut terminal, now),
        Err(TerminalError::NotConnected)
    );
}
