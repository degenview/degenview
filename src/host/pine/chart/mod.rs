//! The Pine scripts applied to one chart, run in the background. The chart hands over its bars,
//! market and look each frame with the instances it carries; every visible instance gets a
//! persistent worker (`worker`) that runs it again only when something it reads changed, and the
//! chart draws the latest output it kept. An intrabar OHLCV change is a realtime tick, a new
//! opening time closes the prior bar, and a stale result never overwrites a newer request's.

pub mod magnifier;
#[cfg(test)]
mod tests;
mod worker;

use super::SeriesHold;
use super::backtest::{RangeFetch, provider_range_fetch};
use super::declaration::ScriptDeclaration;
use crate::host::main_window_notify;
use crate::model::chart::synthetic::Construction;
use crate::model::pine::instance::{PineInstance, StoredInput, VisualOrder};
use crate::model::pine::strategy_properties::StrategyProperties;
use crate::store::scripts::registry::LibraryRegistry;
use crate::ui::kit::loading::SHOWN_AFTER;
use degenview_market_core::{DataSource, Kline, Timeframe};
use degenview_pine::compiler::program::{ChartTheme, SymbolInfo, VisualOutput};
use degenview_pine::logs::LogHistory;
use degenview_pine::outputs::rebase::BarMap;
use degenview_pine::outputs::style_overrides::{StyleOverrides, StyleRow, style_rows};
use degenview_pine::syntax::token::Diagnostic;
use eframe::egui;
use magnifier::{MagnifierNote, Unavailable};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};
use worker::{PineWorker, WorkerConfig, WorkerRequest};

/// Whether a script asks where the chart is scrolled (`chart.left_visible_bar_time` and its
/// right-hand twin), the only thing about the viewport a run can depend on.
pub(crate) fn reads_visible_range(source: &str) -> bool {
    source.contains("visible_bar_time")
}

/// Whether a script may ask what colours the chart is drawn in (`chart.bg_color`,
/// `chart.fg_color`): it names one, or imports a library, whose text is not here to look in.
pub(crate) fn reads_chart_colors(source: &str) -> bool {
    ["bg_color", "fg_color", "import"]
        .iter()
        .any(|name| source.contains(name))
}

/// The library catalog a run of `source` is compiled against, for a script that imports one:
/// when a library is saved it runs again. `None` for every other script.
fn imported_libraries(source: &str) -> Option<u64> {
    source.contains("import").then(LibraryRegistry::revision)
}

/// A hash of every field of every candle: two series with equal fingerprints run a script the same
/// way. The chart's run revision and the Pine Studio's profiler both identify their data by it.
pub(crate) fn candles_fingerprint(candles: &[Kline]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    candles.len().hash(&mut hasher);
    for candle in candles {
        candle.open_time.hash(&mut hasher);
        candle.close_time.hash(&mut hasher);
        candle.open.to_bits().hash(&mut hasher);
        candle.high.to_bits().hash(&mut hasher);
        candle.low.to_bits().hash(&mut hasher);
        candle.close.to_bits().hash(&mut hasher);
        candle.volume.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}

/// Whether the last candle has closed by `now_ms`: a forming candle runs a script as a realtime
/// tick, a closed one as a bar.
pub(crate) fn last_candle_is_closed(candles: &[Kline], now_ms: i64) -> bool {
    candles.last().is_some_and(|bar| bar.close_time <= now_ms)
}

/// What a run over a series of bars depends on besides the script: the bars (by fingerprint), the
/// visible range for a script that reads it, and whether the last bar has closed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RunRevision {
    candles: u64,
    visible_range: Option<(i64, i64)>,
    last_is_closed: bool,
}

impl RunRevision {
    pub(crate) fn of(candles: &[Kline], visible_range: Option<(i64, i64)>, now_ms: i64) -> Self {
        Self {
            candles: candles_fingerprint(candles),
            visible_range,
            last_is_closed: last_candle_is_closed(candles, now_ms),
        }
    }
}

/// Whether two series are the same bars, field for field and bit for bit: what equal
/// [`candles_fingerprint`]s say, without hashing. Newest first, where a live series changes.
fn same_bars(a: &[Kline], b: &[Kline]) -> bool {
    a.len() == b.len()
        && a.iter().rev().zip(b.iter().rev()).all(|(a, b)| {
            a.open_time == b.open_time
                && a.close_time == b.close_time
                && a.open.to_bits() == b.open.to_bits()
                && a.high.to_bits() == b.high.to_bits()
                && a.low.to_bits() == b.low.to_bits()
                && a.close.to_bits() == b.close.to_bits()
                && a.volume.to_bits() == b.volume.to_bits()
        })
}

/// Whether a run requested at `since` is slow enough, at `now`, to show as busy.
fn is_slow(since: Option<Instant>, now: Instant) -> bool {
    since.is_some_and(|since| now.saturating_duration_since(since) >= SHOWN_AFTER)
}

/// What the bars a run goes over are: the market, and how the chart draws it. Two runs of one
/// script over equal series differ only by what the script, its inputs or the colours changed, so
/// what the earlier drew still describes the bars and can stay up while the next runs. Another
/// series (a new market, timeframe, chart type or construction) is drawn on other bars: what was
/// computed for the old ones means nothing on them and is never shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    /// The market and the kind of chart: what `syminfo.*` and `chart.is_*` read.
    pub symbol: SymbolInfo,
    /// The timeframe of the market's candles, when the chart knows it.
    pub timeframe: Option<Timeframe>,
    /// How a price-based type builds its bars out of those candles; `None` for a chart drawing
    /// them as they are.
    pub construction: Option<Construction>,
    /// The length of the chart's bars, when their times cannot say (price-based charts).
    pub bar_seconds: Option<f64>,
}

/// What the chart drawing this frame hands its scripts.
pub struct ChartFrame<'a> {
    /// The bars the chart is: the market's candles, or the bars a price-based type built.
    pub bars: &'a [Kline],
    /// What those bars are.
    pub series: Series,
    /// The colours the chart is drawn on: what `chart.bg_color` and `chart.fg_color` read.
    pub theme: ChartTheme,
    /// The open times of the first and last bar on screen, for a script that reads them.
    pub visible_range: Option<(i64, i64)>,
    /// Whether a replay is cutting the bars.
    pub replaying: bool,
    /// The market the candles are of, by source and symbol: where a strategy's bar magnifier
    /// fetches shorter candles of it. `None` where there is no such market to ask.
    pub market: Option<(DataSource, &'a str)>,
}

/// One run's `log.*()` messages. The epoch tells a restarted run from the one before it, which
/// the instance id cannot.
pub struct PineLogs<'a> {
    pub epoch: u64,
    pub history: &'a LogHistory,
}

/// How one instance's run went: what it computed and whether it failed.
pub struct InstanceStatus<'a> {
    pub output: &'a VisualOutput,
    /// The bars `output` was computed over.
    pub bars: &'a [Kline],
    /// What the orders of `output` filled along inside those bars, for a strategy with a bar
    /// magnifier.
    pub magnifier: Option<MagnifierNote>,
    pub error: Option<&'a Diagnostic>,
    /// `output` is what the run before this one drew (other inputs or properties over the same
    /// bars), kept up because this run failed before it computed anything cleanly: something to
    /// draw, never this run's report.
    pub stale: bool,
}

/// An output with the bars it was computed over. Its bar 0 is the first of them, and a script that
/// stopped covers only as many as it got through.
#[derive(Clone)]
struct Computed {
    output: Arc<VisualOutput>,
    bars: Arc<Vec<Kline>>,
    /// See [`InstanceStatus::magnifier`].
    magnifier: Option<MagnifierNote>,
}

/// How an output was last made ready to draw: the style choices, and where the run's bars lie
/// among the chart's.
struct Styling {
    overrides: HashMap<String, String>,
    /// The chart's bars `map` was read from: while they are these, it holds.
    bars: Arc<Vec<Kline>>,
    map: Option<BarMap>,
}

/// What a script has shown of itself, which holds whatever bars it runs over: where it draws and
/// what can be restyled. The output these are read from may be of other bars than the run holding
/// this, so nothing else of it is handed out.
struct Declared(Arc<VisualOutput>);

impl Declared {
    /// An output with nothing drawn that says where the script draws.
    fn placement(&self) -> Arc<VisualOutput> {
        Arc::new(self.0.placement())
    }

    fn style_rows(&self) -> Vec<StyleRow> {
        style_rows(&self.0)
    }
}

/// How long a magnifier that could not be loaded is left before a new run asks for it again.
const MAGNIFIER_RETRY: Duration = Duration::from_secs(30);

/// Which bar magnifier a run fills its orders along.
enum Magnifying {
    /// None was asked for.
    Off,
    /// The candles of this plan, held for the chart in [`ChartRuns`]: the run waits before its
    /// first request until they are in, or found not to be had, and from then on keeps what it
    /// started with.
    Planned(magnifier::Plan),
    /// Asked for on a chart that offers none: the run goes on without.
    Unavailable(Unavailable),
    /// The timeframe chosen does not refine this chart's bars: the run goes on without, never on
    /// another timeframe.
    Mismatch(Timeframe),
}

impl Magnifying {
    /// What a run of `instance`'s properties over `chart` magnifies with.
    fn of(chart: &ChartFrame<'_>, instance: &PineInstance) -> Self {
        let wanted = &instance.properties.magnifier;
        // A script saved as something else since keeps the properties it had as a strategy.
        if !wanted.enabled || !ScriptDeclaration::of(&instance.source).strategy {
            return Self::Off;
        }
        let Some(timeframe) = chart.series.timeframe else {
            return Self::Unavailable(Unavailable::NoShorterTimeframe);
        };
        let Some((source, symbol)) = chart.market else {
            return Self::Unavailable(Unavailable::Source);
        };
        let choices = match magnifier::choices(
            source,
            symbol,
            Some(timeframe),
            chart.series.construction.is_some(),
        ) {
            Ok(choices) => choices,
            Err(why) => return Self::Unavailable(why),
        };
        match magnifier::resolve(wanted, &choices) {
            Some(lower) => Self::Planned(magnifier::Plan {
                source,
                symbol: symbol.to_owned(),
                timeframe,
                lower,
            }),
            None => match wanted.timeframe {
                Some(chosen) => Self::Mismatch(chosen),
                None => Self::Unavailable(Unavailable::NoShorterTimeframe),
            },
        }
    }

    fn plan(&self) -> Option<&magnifier::Plan> {
        match self {
            Self::Planned(plan) => Some(plan),
            _ => None,
        }
    }
}

/// The candles of one magnifier plan on a chart, shared by every strategy that asks for it.
enum Slot {
    Loading(Box<magnifier::Fetching>),
    /// Loaded in full, but bars came after its newest candle: the run that found so fetches those
    /// and carries it on (runs started along it keep it as it was).
    Newer(magnifier::Loaded),
    /// Loaded, or found not to be had (then `at` says when, for a later run to ask again).
    Done(magnifier::Loaded, Instant),
}

impl Slot {
    fn loaded(&self) -> Option<&magnifier::Loaded> {
        match self {
            Self::Done(loaded, _) => Some(loaded),
            Self::Loading(_) | Self::Newer(_) => None,
        }
    }
}

/// One instance's last run, cached so the chart does not recompile every frame.
struct Run {
    source: Arc<str>,
    inputs: HashMap<String, StoredInput>,
    /// The strategy properties the run was started with.
    properties: StrategyProperties,
    /// The bar magnifier a strategy's orders fill along.
    magnifier: Magnifying,
    /// What a planned magnifier came to when the run sent its first request: the candles it
    /// started along, or why it went without. A plan fetched again later (for another run) does
    /// not change it: the worker was handed its magnifier once, before it began.
    started_along: Option<MagnifierNote>,
    /// The series the run was started for: its output is of these bars.
    series: Series,
    /// The chart colours the script ran against; a script that reads them runs again when they
    /// change.
    theme: ChartTheme,
    /// See [`imported_libraries`].
    libraries: Option<u64>,
    worker: PineWorker,
    /// The `request.*` series the worker's run reads, and until it has replayed those of the run
    /// it replaced. Dropped with the run, which releases them.
    held_series: SeriesHold,
    requested: Option<RunRevision>,
    /// The bars of that request: what the next result is computed over.
    requested_bars: Arc<Vec<Kline>>,
    generation: u64,
    /// Which run of this chart this is; a restart (new source, inputs, symbol) is a new epoch.
    epoch: u64,
    /// The `log.*()` messages the run wrote. They belong to the run, not to an output generation:
    /// a result whose output went stale still carries messages nothing else will deliver.
    logs: LogHistory,
    /// Whether the chart was replaying when the run was last handed it.
    replaying: bool,
    /// From the last run that compiled, this one or one it replaced. `None` until one is in: a
    /// script claims no pane before its declaration says which.
    declared: Option<Declared>,
    /// What was computed over `series`: this run's latest result, or until it has one what the run
    /// it replaced last drew cleanly over the same series. `None` while there is neither, and the
    /// run is still to be answered.
    output: Option<Computed>,
    /// The runtime failure that stopped this run early.
    error: Option<Diagnostic>,
    /// A result of this run has arrived.
    answered: bool,
    /// The last run that finished without a runtime failure: what stays on screen while a newer
    /// source fails to run.
    last_valid: Option<Computed>,
    /// Whether `last_valid` is this run's own, not one carried over from the run it replaced.
    own_valid: bool,
    /// What the chart draws: [`Self::drawing`] as last made, and what for (`None` until the first
    /// styling and after a new result).
    styled: Arc<VisualOutput>,
    styled_with: Option<Styling>,
    /// When the run in flight was first requested; `None` while its latest result is in.
    busy_since: Option<Instant>,
}

impl Run {
    /// Whether this run is of `instance` as it is applied now, over the bars of `series`: what it
    /// computed describes them.
    fn is_of(&self, instance: &PineInstance, series: &Series) -> bool {
        self.source == instance.source
            && self.inputs == instance.inputs
            && self.properties == instance.properties
            && self.series == *series
    }

    /// [`Self::is_of`], once this run has answered. Until then its `output` is what the run it
    /// replaced left up so the chart does not go blank: of other inputs or another source.
    fn answers(&self, instance: &PineInstance, series: &Series) -> bool {
        self.answered && self.is_of(instance, series)
    }

    fn status(&self) -> Option<InstanceStatus<'_>> {
        self.output.as_ref().map(|computed| InstanceStatus {
            output: &computed.output,
            bars: &computed.bars,
            magnifier: computed.magnifier,
            error: self.error.as_ref(),
            stale: self.error.is_some() && !self.own_valid,
        })
    }

    /// What the report says of the bar magnifier this run fills along; `None` when it has none.
    fn magnifier_note(&self) -> Option<MagnifierNote> {
        match &self.magnifier {
            Magnifying::Off => None,
            Magnifying::Unavailable(why) => Some(MagnifierNote::Unavailable(*why)),
            Magnifying::Mismatch(timeframe) => Some(MagnifierNote::Mismatch {
                timeframe: *timeframe,
            }),
            Magnifying::Planned(_) => self.started_along,
        }
    }

    /// Where the output's bars lie among `bars`; `None` while there is no output, or none that
    /// is of these bars.
    fn bar_map(&self, bars: &[Kline]) -> Option<BarMap> {
        BarMap::new(&self.output.as_ref()?.bars, bars)
    }

    /// `output` with the style choices applied and laid on the chart's bars as `map` says, or
    /// only where the script draws without one.
    fn drawing(
        &self,
        overrides: &HashMap<String, String>,
        map: Option<&BarMap>,
    ) -> Arc<VisualOutput> {
        match (&self.output, map) {
            (Some(computed), Some(map)) => Arc::new(
                StyleOverrides::new(overrides.clone())
                    .apply(&computed.output)
                    .on_bars(map)
                    .index_fill_gaps(),
            ),
            _ => self
                .declared
                .as_ref()
                .map_or_else(Arc::default, Declared::placement),
        }
    }

    /// The last drawing made, if it is the one `overrides` and `map` ask for.
    fn styled_as(
        &self,
        overrides: &HashMap<String, String>,
        map: Option<&BarMap>,
    ) -> Option<&Arc<VisualOutput>> {
        let made = self.styled_with.as_ref()?;
        (made.overrides == *overrides && made.map.as_ref() == map).then_some(&self.styled)
    }

    /// Makes `styled` again if the style choices, the output or where its bars lie changed.
    fn restyle(&mut self, overrides: &HashMap<String, String>, bars: &Arc<Vec<Kline>>) {
        if self
            .styled_with
            .as_ref()
            .is_some_and(|made| Arc::ptr_eq(&made.bars, bars) && made.overrides == *overrides)
        {
            return;
        }
        let map = self.bar_map(bars);
        if self.styled_as(overrides, map.as_ref()).is_none() {
            self.styled = self.drawing(overrides, map.as_ref());
        }
        self.styled_with = Some(Styling {
            overrides: overrides.clone(),
            bars: Arc::clone(bars),
            map,
        });
    }
}

/// The bars the runs were last handed, shared by every request made from them, with their
/// fingerprint: worked out again only when the chart's bars differ from these.
struct HandedBars {
    bars: Arc<Vec<Kline>>,
    fingerprint: u64,
}

/// What "Clear logs" forgot for one instance. A later run of the same script goes over the same
/// stretch of time again (another timeframe or market, older history, a new background) and
/// writes its messages anew; those stay forgotten. Editing the script, its inputs or its
/// strategy properties asks for its messages afresh and lifts this.
///
/// It holds for the chart it was made on, live or a replay: a replay writes past bars again for
/// someone watching them a second time, and what is cleared during one ends with it.
struct Cleared {
    source: Arc<str>,
    inputs: HashMap<String, StoredInput>,
    properties: StrategyProperties,
    /// How far into the market's time the chart had got: historical messages of bars that had
    /// opened by then are left out.
    through_ms: i64,
}

impl Cleared {
    fn is_of(&self, instance: &PineInstance) -> bool {
        self.source == instance.source
            && self.inputs == instance.inputs
            && self.properties == instance.properties
    }
}

/// The runs of the scripts on one chart, by instance id.
#[derive(Default)]
pub struct ChartRuns {
    runs: HashMap<u64, Run>,
    /// Counts the runs this chart started, so each gets an epoch of its own: an instance id is
    /// reused once its script is removed, a run is never.
    epochs: u64,
    /// The instances whose realtime messages are not kept (the pane's Disable logging). The script
    /// keeps running; only what it writes from now on is left out.
    logging_paused: HashSet<u64>,
    /// By instance id and whether the chart was replaying.
    cleared: HashMap<(u64, bool), Cleared>,
    handed: Option<HandedBars>,
    /// Where bar magnifiers fetch their candles; the providers' unless a test says otherwise.
    magnifier_fetch: Option<RangeFetch>,
    /// The magnifier candles the chart's strategies fill along, one per plan however many ask;
    /// dropped (and a fetch stopped) once no run asks for it.
    magnifiers: Vec<(magnifier::Plan, Slot)>,
}

impl ChartRuns {
    /// Whether a script here reads the user's own data, so that what it drew may carry it.
    pub fn read_own_data(&self) -> bool {
        self.runs
            .values()
            .any(|run| run.held_series.read_own_data())
    }

    /// Stops every run; the next frame starts the visible instances afresh. Logging choices stay.
    pub fn stop_all(&mut self) {
        self.runs.clear();
    }

    /// Stops instance `id`'s run and forgets what was chosen for its messages (the script was
    /// removed).
    pub fn remove(&mut self, id: u64) {
        self.runs.remove(&id);
        self.logging_paused.remove(&id);
        self.cleared.retain(|(of, _), _| *of != id);
    }

    /// What the user can restyle in an instance's output, as the script itself draws it: a matter
    /// of the script, so it stays known while it runs again over other bars. `None` until the
    /// script has run.
    pub fn style_rows(&self, id: u64) -> Option<Vec<StyleRow>> {
        Some(self.runs.get(&id)?.declared.as_ref()?.style_rows())
    }

    /// The messages an instance's script wrote with `log.*()` in its current run.
    pub fn logs(&self, id: u64) -> Option<PineLogs<'_>> {
        self.runs.get(&id).map(|run| PineLogs {
            epoch: run.epoch,
            history: &run.logs,
        })
    }

    /// Forgets the messages an instance's script has written so far, for this run and for those
    /// that replace it (see [`Cleared`]). The run goes on and writes more.
    pub fn clear_logs(&mut self, id: u64) {
        let Some(run) = self.runs.get_mut(&id) else {
            return;
        };
        run.logs.clear();
        let now_ms = run.series.symbol.market_time_ms(crate::clock::now_ms());
        // In a replay the bars end long before the clock does.
        let reached_ms = run
            .requested_bars
            .last()
            .map_or(now_ms, |bar| bar.close_time.min(now_ms));
        let key = (id, run.replaying);
        let through_ms = self
            .cleared
            .get(&key)
            .map_or(reached_ms, |earlier| earlier.through_ms.max(reached_ms));
        self.cleared.insert(
            key,
            Cleared {
                source: run.source.clone(),
                inputs: run.inputs.clone(),
                properties: run.properties.clone(),
                through_ms,
            },
        );
    }

    /// Whether an instance keeps the messages it writes in realtime.
    pub fn logging(&self, id: u64) -> bool {
        !self.logging_paused.contains(&id)
    }

    /// Turns the keeping of an instance's realtime messages on or off. Messages already kept stay.
    pub fn set_logging(&mut self, id: u64, enabled: bool) {
        if enabled {
            self.logging_paused.remove(&id);
        } else {
            self.logging_paused.insert(id);
        }
    }

    /// The instance's output and failure over the series of the run it has, once there is a
    /// result. For a view of the chart that run was started by; see [`Self::status_of`].
    pub fn status(&self, id: u64) -> Option<InstanceStatus<'_>> {
        self.runs.get(&id)?.status()
    }

    /// [`Self::status`] of `instance` as it is applied now over `series`, `None` until a run of
    /// exactly that has answered: what to answer when no frame may have brought the runs up to
    /// date.
    pub fn status_of(
        &self,
        instance: &PineInstance,
        series: &Series,
    ) -> Option<InstanceStatus<'_>> {
        self.runs
            .get(&instance.id)
            .filter(|run| run.answers(instance, series))?
            .status()
    }

    /// What the run of `id` over `series` has up while it is too quick to be shown as busy: on a
    /// run not yet answered, what the one it replaced drew. Not a result of the instance as it is
    /// applied now (see [`Self::status_of`]), only what may stay up, marked as old, so a view does
    /// not blank for a moment.
    pub fn outgoing(&self, id: u64, series: &Series, now: Instant) -> Option<InstanceStatus<'_>> {
        self.runs
            .get(&id)
            .filter(|run| run.series == *series && !is_slow(run.busy_since, now))?
            .status()
    }

    /// Starts fetching `plan`'s candles over `bars` unless they are held or on their way, and
    /// takes in a fetch's answer: the candles once they are in, or found not to be had; `None`
    /// while a run of it must still wait.
    fn advance_magnifier(
        &mut self,
        plan: &magnifier::Plan,
        bars: &Arc<Vec<Kline>>,
        repaint: &egui::Context,
    ) -> Option<magnifier::Loaded> {
        let index = match self.magnifiers.iter().position(|(held, _)| held == plan) {
            Some(index) => index,
            None if bars.is_empty() => return None,
            None => {
                let fetch = self
                    .magnifier_fetch
                    .get_or_insert_with(provider_range_fetch)
                    .clone();
                let fetching = magnifier::Fetching::start(
                    fetch,
                    plan,
                    Arc::clone(bars),
                    Some(main_window_notify(repaint)),
                );
                self.magnifiers
                    .push((plan.clone(), Slot::Loading(Box::new(fetching))));
                self.magnifiers.len() - 1
            }
        };
        let slot = &mut self.magnifiers[index].1;
        if let Slot::Newer(previous) = slot {
            let fetch = self
                .magnifier_fetch
                .get_or_insert_with(provider_range_fetch)
                .clone();
            let previous = previous.clone();
            *slot = Slot::Loading(Box::new(magnifier::Fetching::newer(
                fetch,
                plan,
                Arc::clone(bars),
                previous,
                Some(main_window_notify(repaint)),
            )));
        }
        if let Slot::Loading(fetching) = slot
            && let Some(loaded) = fetching.poll()
        {
            *slot = Slot::Done(loaded, Instant::now());
        }
        slot.loaded().cloned()
    }

    /// Makes bar magnifiers fetch their candles from `fetch`.
    #[cfg(test)]
    pub(crate) fn set_magnifier_fetch(&mut self, fetch: RangeFetch) {
        self.magnifier_fetch = Some(fetch);
    }

    /// Whether the instance's latest run has been going on long enough to show a busy state. A
    /// hidden instance has no run, so it is never busy.
    pub fn busy(&self, id: u64, now: Instant) -> bool {
        self.runs
            .get(&id)
            .is_some_and(|run| is_slow(run.busy_since, now))
    }

    /// The runtime failure that stopped the instance's run early.
    pub fn error(&self, id: u64) -> Option<&Diagnostic> {
        self.runs.get(&id)?.error.as_ref()
    }

    /// Whether a run of the instance has finished cleanly, so a later failure leaves real output
    /// up.
    pub fn has_valid_output(&self, id: u64) -> bool {
        self.runs
            .get(&id)
            .is_some_and(|run| run.last_valid.is_some())
    }

    /// The instance's output as the script made it (strategy report, alerts), on the run's own bar
    /// numbers, once a script that compiled has computed one.
    pub fn output(&self, id: u64) -> Option<&VisualOutput> {
        self.computed(id).map(|(output, _)| output)
    }

    /// [`Self::output`] with the bars it was computed over, which the chart's may have moved on
    /// from. A script that stopped got through only the first of them.
    pub fn computed(&self, id: u64) -> Option<(&VisualOutput, &[Kline])> {
        let run = self.runs.get(&id)?;
        run.declared.as_ref()?;
        let computed = run.output.as_ref()?;
        Some((&computed.output, &computed.bars))
    }

    /// The visible instances' last styled outputs for a chart of `bars` of `series`, in order and
    /// laid on those bars: of a run over another series, only where its script draws. Unlike
    /// [`Self::update`] it starts and requests nothing.
    pub fn last_outputs(
        &self,
        instances: &[PineInstance],
        series: &Series,
        bars: &[Kline],
    ) -> Vec<(Arc<VisualOutput>, VisualOrder, u64)> {
        instances
            .iter()
            .filter(|instance| instance.visible)
            .filter_map(|instance| {
                let run = self.runs.get(&instance.id)?;
                let declared = run.declared.as_ref()?;
                let output = if run.series != *series {
                    declared.placement()
                } else {
                    let overrides = &instance.style_overrides;
                    let map = run.bar_map(bars);
                    run.styled_as(overrides, map.as_ref())
                        .map_or_else(|| run.drawing(overrides, map.as_ref()), Arc::clone)
                };
                Some((output, instance.visual_order, instance.id))
            })
            .collect()
    }

    /// The visible instances' styled outputs in order, laid on the chart's bars, after taking in
    /// what their workers finished and asking for a run of each whose script, inputs, market, look
    /// or bars changed.
    pub fn update(
        &mut self,
        repaint: &egui::Context,
        chart: &ChartFrame<'_>,
        instances: &[PineInstance],
    ) -> Vec<(Arc<VisualOutput>, VisualOrder, u64)> {
        if instances.iter().all(|instance| !instance.visible) {
            self.runs.clear();
            self.handed = None;
            return Vec::new();
        }
        if !chart.replaying {
            self.cleared.retain(|(_, replaying), _| !replaying);
        }
        let now_ms = crate::clock::now_ms();
        let bars = self.handed_bars(chart.bars);
        let revision = RunRevision {
            candles: bars.fingerprint,
            visible_range: chart.visible_range,
            last_is_closed: last_candle_is_closed(
                chart.bars,
                chart.series.symbol.market_time_ms(now_ms),
            ),
        };
        let bars = Arc::clone(&bars.bars);
        let visible_ids: HashSet<u64> = instances
            .iter()
            .filter(|instance| instance.visible)
            .map(|instance| instance.id)
            .collect();
        self.runs.retain(|id, _| visible_ids.contains(id));
        let runs = &self.runs;
        // Candles in are kept while a run is of their plan, for the next run of it to share; a
        // fetch only while a run still waits for it (one that started already never takes them).
        self.magnifiers.retain(|(plan, slot)| {
            runs.values().any(|run| {
                run.magnifier.plan() == Some(plan)
                    && (matches!(slot, Slot::Done(..)) || run.requested.is_none())
            })
        });
        let mut outputs = Vec::new();
        for instance in instances.iter().filter(|i| i.visible) {
            let configured = self.runs.get(&instance.id).is_some_and(|run| {
                run.is_of(instance, &chart.series)
                    // Another background is a reason to run again only for a script that reads it.
                    && (run.theme == chart.theme || !reads_chart_colors(&instance.source))
                    // A series it requested was rewritten: its earlier bars are computed again.
                    && !run.held_series.restated()
                    && run.libraries == imported_libraries(&instance.source)
                    // What was cleared differs between the live chart and a replay, so a script
                    // with cleared messages writes its history again on going between them.
                    && (run.replaying == chart.replaying
                        || !(run.logs.cleared
                            || self.cleared.keys().any(|(id, _)| *id == instance.id)))
            });
            if !configured {
                self.start(repaint, chart, instance);
            }
            let Some(run) = self.runs.get_mut(&instance.id) else {
                continue;
            };
            while let Ok(result) = run.worker.results.try_recv() {
                let mut batch = result.logs;
                if self.logging_paused.contains(&instance.id) {
                    batch.events.retain(|event| !event.realtime);
                }
                if let Some(cleared) = self.cleared.get(&(instance.id, chart.replaying)) {
                    batch
                        .events
                        .retain(|event| event.realtime || event.bar_time_ms > cleared.through_ms);
                }
                run.logs.apply(batch);
                if result.generation != run.generation {
                    continue;
                }
                run.busy_since = None;
                run.answered = true;
                let computed = Computed {
                    output: Arc::new(result.output),
                    bars: Arc::clone(&run.requested_bars),
                    magnifier: run.magnifier_note(),
                };
                let shown = match (&result.error, run.last_valid.clone()) {
                    (None, _) => {
                        run.last_valid = Some(computed.clone());
                        run.own_valid = true;
                        computed
                    }
                    (Some(_), Some(valid)) => valid,
                    (Some(_), None) => computed,
                };
                let compiled = result.placement_known || run.last_valid.is_some();
                run.declared = compiled.then(|| Declared(Arc::clone(&shown.output)));
                run.output = Some(shown);
                run.error = result.error;
                run.styled_with = None;
            }
            run.replaying = chart.replaying;
            // Only a script that reads the visible range depends on where the chart is scrolled:
            // for every other one, panning is not a reason to run it again.
            let (revision, visible_range) = if reads_visible_range(&instance.source) {
                (revision, chart.visible_range)
            } else {
                (
                    RunRevision {
                        visible_range: None,
                        ..revision
                    },
                    None,
                )
            };
            // Only a run yet to send its first request takes a magnifier: one that has started
            // keeps what it started with, and never waits on a fetch another run asked for.
            let plan = run
                .requested
                .is_none()
                .then(|| run.magnifier.plan().cloned())
                .flatten();
            let loaded = plan
                .as_ref()
                .map(|plan| self.advance_magnifier(plan, &bars, repaint));
            let Some(run) = self.runs.get_mut(&instance.id) else {
                continue;
            };
            let waits = matches!(loaded, Some(None));
            if let Some(Some(loaded)) = loaded {
                if matches!(loaded.note, MagnifierNote::Used { .. }) {
                    // Before its first request the run has not started: it starts along these.
                    run.worker.set_magnifier(Arc::clone(&loaded.magnifier));
                }
                run.started_along = Some(loaded.note);
            }
            if waits {
                // Nothing runs before the candles it fills along are in.
                run.busy_since.get_or_insert_with(Instant::now);
            } else if run.requested != Some(revision) {
                run.generation = run.generation.wrapping_add(1);
                run.requested = Some(revision);
                run.requested_bars = Arc::clone(&bars);
                run.worker.request(WorkerRequest {
                    generation: run.generation,
                    bars: Arc::clone(&bars),
                    visible_range,
                    now_ms,
                });
                run.busy_since.get_or_insert_with(Instant::now);
            }
            if let Some(since) = run.busy_since {
                // The chip shows the indicator from the first frame past the threshold.
                if let Some(left) = SHOWN_AFTER.checked_sub(since.elapsed()) {
                    repaint.request_repaint_after(left);
                }
            }
            run.restyle(&instance.style_overrides, &bars);
            if run.declared.is_some() {
                outputs.push((Arc::clone(&run.styled), instance.visual_order, instance.id));
            }
        }
        outputs
    }

    /// Starts a new run of `instance` over the chart's series, in a new epoch. Until it has its
    /// own output, what the run it replaces last drew cleanly stays up if it was of the same
    /// series. What the script declared stays known whatever the bars are, and however many runs
    /// are replaced before one answers, so the chart does not lose and regain panes.
    fn start(&mut self, repaint: &egui::Context, chart: &ChartFrame<'_>, instance: &PineInstance) {
        self.epochs += 1;
        self.cleared
            .retain(|(id, _), cleared| *id != instance.id || cleared.is_of(instance));
        let previous = self.runs.remove(&instance.id);
        let last_valid = previous
            .as_ref()
            .filter(|run| run.series == chart.series)
            .and_then(|run| run.last_valid.clone());
        let held_series = previous
            .as_ref()
            .map(|run| run.held_series.succeeding())
            .unwrap_or_default();
        let magnifier = Magnifying::of(chart, instance);
        if let Some(plan) = magnifier.plan() {
            let now = crate::clock::now_ms();
            // Candles that could not all be had are asked for again by a later run, not every
            // frame; so are candles in full that older bars paged in since go beyond. Bars that
            // came after the newest candle are fetched alone and carried on. Runs that started
            // along the candles keep what they started with.
            self.magnifiers.retain(|(held, slot)| {
                held != plan
                    || !matches!(slot, Slot::Done(loaded, at)
                        if (!loaded.note.complete() && at.elapsed() >= MAGNIFIER_RETRY)
                            || loaded.lack(chart.bars, plan.timeframe, now) == magnifier::Lack::Older)
            });
            for (held, slot) in &mut self.magnifiers {
                if held == plan
                    && let Slot::Done(loaded, _) = slot
                    && loaded.lack(chart.bars, plan.timeframe, now) == magnifier::Lack::Newer
                {
                    *slot = Slot::Newer(loaded.clone());
                }
            }
        }
        let declared = previous.and_then(|run| run.declared);
        let worker = PineWorker::new(
            WorkerConfig {
                theme: chart.theme,
                source: instance.source.to_string(),
                inputs: instance.input_values(),
                symbol: chart.series.symbol.clone(),
                bar_seconds: chart.series.bar_seconds,
                timeframe: chart.series.timeframe,
                series: held_series.clone(),
                overrides: instance.properties.overrides.clone(),
                magnifier: None,
            },
            repaint.clone(),
        );
        let mut logs = LogHistory::default();
        if self.cleared.contains_key(&(instance.id, chart.replaying)) {
            logs.clear();
        }
        self.runs.insert(
            instance.id,
            Run {
                source: instance.source.clone(),
                inputs: instance.inputs.clone(),
                properties: instance.properties.clone(),
                magnifier,
                started_along: None,
                series: chart.series.clone(),
                theme: chart.theme,
                libraries: imported_libraries(&instance.source),
                worker,
                held_series,
                requested: None,
                requested_bars: Arc::default(),
                generation: 0,
                epoch: self.epochs,
                logs,
                replaying: chart.replaying,
                declared,
                styled: Arc::default(),
                styled_with: None,
                output: last_valid.clone(),
                error: None,
                answered: false,
                last_valid,
                own_valid: false,
                busy_since: None,
            },
        );
    }

    /// `bars` as the runs are handed them: the copy made last time while they are the same bars,
    /// else a new copy and fingerprint. Comparing is a cheaper pass over the series than hashing.
    fn handed_bars(&mut self, bars: &[Kline]) -> &HandedBars {
        if !self
            .handed
            .as_ref()
            .is_some_and(|handed| same_bars(&handed.bars, bars))
        {
            self.handed = Some(HandedBars {
                bars: Arc::new(bars.to_vec()),
                fingerprint: candles_fingerprint(bars),
            });
        }
        self.handed.as_ref().expect("bars were just handed")
    }

    /// What keeps the series instance `id`'s run reads.
    #[cfg(test)]
    pub(crate) fn held_series_for_tests(&self, id: u64) -> Option<SeriesHold> {
        self.runs.get(&id).map(|run| run.held_series.clone())
    }

    /// Which request instance `id`'s run is on.
    #[cfg(test)]
    pub(crate) fn generation_for_tests(&self, id: u64) -> Option<u64> {
        self.runs.get(&id).map(|run| run.generation)
    }

    /// What instance `id`'s last run drew, with its style applied.
    #[cfg(test)]
    pub(crate) fn styled_for_tests(&self, id: u64) -> Option<&VisualOutput> {
        self.runs.get(&id).map(|run| &*run.styled)
    }
}
