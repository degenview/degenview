//! One script run over a list of markets, a few at a time.
//!
//! Each market goes through two steps: its newest [`SCAN_BARS`] candles are fetched on the lane
//! of the market's provider, then the script runs on them on the script workers. At most a lane's
//! [`share`](Lane::share) of fetches are in flight at once, and the next market of a lane starts
//! when one of its fetches ends, so a long list never queues in front of a chart's candles and a
//! slow provider (a paced lane) does not hold up the others. Results are handed over as they come.

use super::extract;
use crate::clock::now_ms;
use crate::host::pine::{KlineSecurityDataProvider, SeriesHold};
use crate::model::chart::session_choice;
use crate::model::screener::{Columns, Row, RowError, SCAN_BARS};
use crate::pine::compiler::program::{CompiledProgram, InputValue, SymbolInfo};
use crate::pine::runtime::execution::ExecutionController;
use crate::pine::syntax::token::Limits;
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Lane, SCRIPTS};
use degenview_market::error::ProviderError;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Where a scan's candles come from.
pub trait Candles: Send + Sync + 'static {
    fn newest(
        &self,
        source: DataSource,
        symbol: &str,
        timeframe: Timeframe,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError>;
}

/// The app's providers, without keeping what they bring in the chart cache.
pub struct ProviderCandles;

impl Candles for ProviderCandles {
    fn newest(
        &self,
        source: DataSource,
        symbol: &str,
        timeframe: Timeframe,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError> {
        crate::service::fetch_klines_unkept(source, symbol, timeframe, limit)
    }
}

/// One market of the list.
#[derive(Clone, Debug)]
pub struct Market {
    /// `InstrumentId::key()`.
    pub key: String,
    /// What the watchlist calls it.
    pub label: String,
    pub source: DataSource,
    pub symbol: String,
}

/// Everything a scan needs.
#[derive(Clone)]
pub struct Plan {
    pub program: Arc<CompiledProgram>,
    pub columns: Arc<Columns>,
    pub inputs: HashMap<String, InputValue>,
    pub timeframe: Timeframe,
    pub markets: Vec<Market>,
}

/// One market's answer.
#[derive(Debug)]
pub struct Finished {
    /// Its place in [`Plan::markets`].
    pub index: usize,
    pub row: Row,
}

struct Queues {
    waiting: HashMap<Lane, VecDeque<usize>>,
    active: HashMap<Lane, usize>,
}

struct Shared {
    plan: Plan,
    candles: Box<dyn Candles>,
    /// Held for the whole scan, so markets that read the same `request.security` series fetch it
    /// once.
    hold: SeriesHold,
    cancel: Arc<AtomicBool>,
    sender: Sender<Finished>,
    notify: Option<Notify>,
    queues: Mutex<Queues>,
}

/// A scan in flight. Dropping it stops it.
pub struct Scan {
    receiver: Receiver<Finished>,
    shared: Arc<Shared>,
    received: usize,
}

impl Scan {
    pub fn start(plan: Plan, candles: impl Candles, notify: Option<Notify>) -> Self {
        let (sender, receiver) = channel();
        let mut waiting: HashMap<Lane, VecDeque<usize>> = HashMap::new();
        for (index, market) in plan.markets.iter().enumerate() {
            waiting
                .entry(work_queue::lane_of_market(market.source, &market.symbol))
                .or_default()
                .push_back(index);
        }
        let shared = Arc::new(Shared {
            plan,
            candles: Box::new(candles),
            hold: SeriesHold::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            sender,
            notify,
            queues: Mutex::new(Queues {
                waiting,
                active: HashMap::new(),
            }),
        });
        pump(&shared);
        Self {
            receiver,
            shared,
            received: 0,
        }
    }

    /// What finished since the last call.
    pub fn poll(&mut self) -> Vec<Finished> {
        let finished: Vec<Finished> = self.receiver.try_iter().collect();
        self.received += finished.len();
        finished
    }

    /// How many markets have answered, and how many there are.
    pub fn progress(&self) -> (usize, usize) {
        (self.received, self.shared.plan.markets.len())
    }

    /// Whether markets are still to answer.
    pub fn is_running(&self) -> bool {
        !self.shared.cancel.load(Ordering::Acquire)
            && self.received < self.shared.plan.markets.len()
    }

    /// Stops the scan: what is running ends, nothing more starts, and no more answers arrive.
    pub fn stop(&self) {
        self.shared.cancel.store(true, Ordering::Release);
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts the markets each lane has room for.
fn pump(shared: &Arc<Shared>) {
    if shared.cancel.load(Ordering::Acquire) {
        return;
    }
    let mut start = Vec::new();
    if let Ok(mut queues) = shared.queues.lock() {
        let Queues { waiting, active } = &mut *queues;
        for (lane, queue) in waiting.iter_mut() {
            let running = active.entry(*lane).or_default();
            while *running < lane.share()
                && let Some(index) = queue.pop_front()
            {
                *running += 1;
                start.push((*lane, index));
            }
        }
    }
    for (lane, index) in start {
        let market = &shared.plan.markets[index];
        let shared = Arc::clone(shared);
        work_queue::submit_for_market(market.source, &market.symbol.clone(), move || {
            fetch(&shared, lane, index);
        });
    }
}

fn fetch(shared: &Arc<Shared>, lane: Lane, index: usize) {
    let market = &shared.plan.markets[index];
    let candles = if shared.cancel.load(Ordering::Acquire) {
        None
    } else {
        Some(
            catch_unwind(AssertUnwindSafe(|| {
                shared.candles.newest(
                    market.source,
                    &market.symbol,
                    shared.plan.timeframe,
                    SCAN_BARS,
                )
            }))
            .unwrap_or_else(|_| Err(ProviderError::interrupted(market.source))),
        )
    };
    // The lane is free again: the next market's fetch starts while this one's script runs.
    if let Ok(mut queues) = shared.queues.lock()
        && let Some(running) = queues.active.get_mut(&lane)
    {
        *running = running.saturating_sub(1);
    }
    pump(shared);
    let Some(candles) = candles else {
        return;
    };
    let shared = Arc::clone(shared);
    SCRIPTS.submit(move || run(&shared, index, candles));
}

fn run(shared: &Arc<Shared>, index: usize, candles: Result<Vec<Kline>, ProviderError>) {
    if shared.cancel.load(Ordering::Acquire) {
        return;
    }
    let market = &shared.plan.markets[index];
    let row = match candles {
        Err(error) => Row::failed(
            &market.key,
            &market.label,
            RowError::Candles(crate::service::provider_message::message(&error)),
        ),
        Ok(bars) if bars.is_empty() => Row::failed(&market.key, &market.label, RowError::NoCandles),
        Ok(bars) => catch_unwind(AssertUnwindSafe(|| execute(shared, market, &bars)))
            .unwrap_or_else(|_| {
                Row::failed(
                    &market.key,
                    &market.label,
                    RowError::Script("the script stopped unexpectedly".to_owned()),
                )
            }),
    };
    // A scan that was stopped while this ran has no use for the answer.
    if shared.cancel.load(Ordering::Acquire) {
        return;
    }
    let _ = shared.sender.send(Finished { index, row });
    if let Some(notify) = &shared.notify {
        notify.notify();
    }
}

fn execute(shared: &Shared, market: &Market, bars: &[Kline]) -> Row {
    let slug_and_symbol = format!("{}:{}", market.source.watchlist_slug(), market.symbol);
    let symbol = SymbolInfo {
        ticker_id: session_choice::encode(&slug_and_symbol, SessionMode::Regular),
        ..SymbolInfo::of_market(market.source, &market.symbol, SessionMode::Regular)
    };
    let mut controller = ExecutionController::from_program(
        (*shared.plan.program).clone(),
        shared.plan.inputs.clone(),
        symbol,
        None,
        Limits::default(),
        Some(Box::new(KlineSecurityDataProvider::holding(
            shared.hold.clone(),
        ))),
        Some(Arc::clone(&shared.cancel)),
    )
    .with_timeframe(shared.plan.timeframe);
    let update = controller.update(bars, None, now_ms());
    extract::row(
        &market.key,
        &market.label,
        &update.output,
        update.error.as_ref().map(|error| error.message.as_str()),
        bars,
        &shared.plan.columns,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::screener::RowState;
    use crate::pine::compiler::{self, NoLibraries};
    use crate::pine::runtime::execution::compile_runnable;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    /// A line of candles closing at `base`, `base + 1`, ...
    fn bars(count: usize, base: f64) -> Vec<Kline> {
        (0..count)
            .map(|index| {
                let price = base + index as f64;
                Kline {
                    open_time: index as i64 * 3_600_000,
                    close_time: (index as i64 + 1) * 3_600_000 - 1,
                    open: price,
                    high: price + 1.0,
                    low: price - 1.0,
                    close: price,
                    volume: 1.0,
                }
            })
            .collect()
    }

    /// Candles whose first close is the number in the symbol (`M7` → 7); `FAIL` errors, `NONE` has
    /// none. Counts how many fetches overlap.
    #[derive(Clone, Default)]
    struct Stub {
        in_flight: Arc<AtomicUsize>,
        most: Arc<AtomicUsize>,
    }

    impl Candles for Stub {
        fn newest(
            &self,
            source: DataSource,
            symbol: &str,
            _: Timeframe,
            limit: u32,
        ) -> Result<Vec<Kline>, ProviderError> {
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(15));
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            match symbol {
                "FAIL" => Err(ProviderError::interrupted(source)),
                "NONE" => Ok(Vec::new()),
                _ => {
                    let base = symbol.trim_start_matches('M').parse().unwrap_or(1.0);
                    Ok(bars(limit as usize, base))
                }
            }
        }
    }

    fn plan(symbols: &[&str]) -> Plan {
        let program = compile_runnable(
            "//@version=6\nindicator(\"t\")\nplot(close, \"C\")\nalertcondition(close > 100, \"Big\")\n",
            Limits::default(),
            &NoLibraries,
        )
        .expect("compiles");
        let columns = Columns::of(&program.output_sites);
        Plan {
            program: Arc::new(program),
            columns: Arc::new(columns),
            inputs: HashMap::new(),
            timeframe: Timeframe::HOUR_1,
            markets: symbols
                .iter()
                .map(|symbol| Market {
                    key: format!("binance:{symbol}"),
                    label: (*symbol).to_owned(),
                    source: DataSource::Binance,
                    symbol: (*symbol).to_owned(),
                })
                .collect(),
        }
    }

    fn collect(scan: &mut Scan, count: usize) -> Vec<Finished> {
        let mut all = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        while all.len() < count && Instant::now() < deadline {
            all.extend(scan.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        all
    }

    #[test]
    fn every_market_gets_its_own_last_value() {
        let symbols = ["M1", "M10", "M100"];
        let mut scan = Scan::start(plan(&symbols), Stub::default(), None);
        let mut done = collect(&mut scan, 3);
        done.sort_by_key(|finished| finished.index);
        assert_eq!(done.len(), 3);
        let site = *done[0].row.cells.keys().next().expect("a plot cell");
        for (finished, base) in done.iter().zip([1.0, 10.0, 100.0]) {
            assert_eq!(finished.row.state, RowState::Ready);
            let cell = finished.row.cells[&site];
            assert_eq!(cell.last, Some(base + 499.0));
            assert_eq!(cell.previous, Some(base + 498.0));
        }
        assert_eq!(scan.progress(), (3, 3));
    }

    #[test]
    fn an_alert_is_on_for_the_markets_it_fires_on() {
        let mut scan = Scan::start(plan(&["M1", "M1000"]), Stub::default(), None);
        let mut done = collect(&mut scan, 2);
        done.sort_by_key(|finished| finished.index);
        // Closes end at 500 and 1499: both above 100.
        assert!(
            done.iter()
                .all(|finished| finished.row.alerts.values().all(|on| *on))
        );
    }

    #[test]
    fn a_failed_fetch_and_an_empty_one_are_rows_of_their_own() {
        let mut scan = Scan::start(plan(&["FAIL", "NONE", "M5"]), Stub::default(), None);
        let mut done = collect(&mut scan, 3);
        done.sort_by_key(|finished| finished.index);
        assert!(matches!(
            done[0].row.state,
            RowState::Failed(RowError::Candles(_))
        ));
        assert_eq!(done[1].row.state, RowState::Failed(RowError::NoCandles));
        assert_eq!(done[2].row.state, RowState::Ready);
    }

    #[test]
    fn only_a_lanes_share_of_fetches_overlap() {
        let symbols: Vec<String> = (0..24).map(|index| format!("M{index}")).collect();
        let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
        let stub = Stub::default();
        let most = stub.most.clone();
        let mut scan = Scan::start(plan(&refs), stub, None);
        assert_eq!(collect(&mut scan, 24).len(), 24);
        let share = work_queue::lane_of_market(DataSource::Binance, "M1").share();
        assert!(
            most.load(Ordering::SeqCst) <= share,
            "{} > {share}",
            most.load(Ordering::SeqCst)
        );
        assert!(most.load(Ordering::SeqCst) >= 1);
    }

    #[test]
    fn a_stopped_scan_answers_no_more() {
        let symbols: Vec<String> = (0..40).map(|index| format!("M{index}")).collect();
        let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
        let mut scan = Scan::start(plan(&refs), Stub::default(), None);
        scan.stop();
        std::thread::sleep(Duration::from_millis(400));
        let before = scan.poll().len();
        std::thread::sleep(Duration::from_millis(400));
        assert!(before < 40);
        assert!(scan.poll().is_empty());
        assert!(!scan.is_running());
    }

    #[test]
    fn a_script_that_fails_makes_error_rows() {
        let program = compiler::compile(
            "//@version=6\nindicator(\"t\")\nplot(array.get(array.new_float(0), 3), \"C\")\n",
            Limits::default(),
            &NoLibraries,
        );
        assert!(program.is_valid());
        let columns = Columns::of(&program.output_sites);
        let mut plan = plan(&["M1"]);
        plan.program = Arc::new(program);
        plan.columns = Arc::new(columns);
        let mut scan = Scan::start(plan, Stub::default(), None);
        let done = collect(&mut scan, 1);
        assert!(matches!(
            done[0].row.state,
            RowState::Failed(RowError::Script(_))
        ));
    }
}
