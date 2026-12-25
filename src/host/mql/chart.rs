//! MQL5 indicator runs on a chart, in the background beside the Pine runner. An MQL instance's
//! source is compiled once per run, driven through `OnInit`/`OnCalculate` on each changed series
//! and mapped into the same neutral `VisualOutput` the chart renderer draws.

use super::inputs;
use crate::host::pine::chart::{ChartFrame, InstanceStatus, PineLogs, Series};
use crate::model::pine::instance::{PineInstance, StoredInput, VisualOrder};
use crate::model::pine::script::ScriptLanguage;
use crate::ui::kit::loading::SHOWN_AFTER;
use degenview_market::error::ProviderError;
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use degenview_mql::indicator::{IndicatorMetadata, PlotSpec};
use degenview_mql::runtime::IndicatorResult;
use degenview_mql::runtime::{Bar, ChartObject, Host};
use degenview_mql::{
    Diagnostic as MqlDiagnostic, Interpreter, Limits, LoweredProgram, ParseOptions, RuntimeOutput,
    Severity, SourceMap, lower, parse,
};
use degenview_pine::compiler::program::{ChartTheme, InputValue, SymbolInfo, VisualOutput};
use degenview_pine::logs::{LogBatch, LogEvent, LogHistory, LogLevel};
use degenview_pine::outputs::rebase::BarMap;
use degenview_pine::outputs::style_overrides::{StyleOverrides, StyleRow, style_rows};
use degenview_pine::outputs::{
    BoxOutput, CandleBar, CandleOutput, DISPLAY_ALL, DISPLAY_DATA_WINDOW, FillAnchors, FillOutput,
    HorizontalLine, LabelOutput, LabelStyle, LineExtend, LineOutput, LineStyle, MarkerKind,
    MarkerLocation, MarkerOutput, MarkerShape, PlotOutput, PlotStyle, PolylineOutput,
    PolylinePoint, Size, TextAlign, YLocation,
};
#[cfg(test)]
use degenview_pine::syntax::token::SourcePosition;
use degenview_pine::syntax::token::{Diagnostic, SourceRange};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
};
use std::time::{Duration, Instant};

/// Bars handed to MQL scripts. The chart can warm ten thousand bars, but interpreting long
/// histories on every live tick is slow; outputs are rebased onto the chart's bars by `BarMap`.
const MQL_HISTORY_BARS: usize = 1_000;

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

fn is_slow(since: Option<Instant>, now: Instant) -> bool {
    since.is_some_and(|since| now.saturating_duration_since(since) >= SHOWN_AFTER)
}

fn last_candle_is_closed(candles: &[Kline], now_ms: i64) -> bool {
    candles.last().is_some_and(|bar| bar.close_time <= now_ms)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RunRevision {
    candles: u64,
    last_is_closed: bool,
}

impl RunRevision {
    fn of(candles: &[Kline], now_ms: i64) -> Self {
        Self {
            candles: crate::host::pine::chart::candles_fingerprint(candles),
            last_is_closed: last_candle_is_closed(candles, now_ms),
        }
    }
}

/// An output with the bars it was computed over.
#[derive(Clone)]
struct Computed {
    output: Arc<VisualOutput>,
    bars: Arc<Vec<Kline>>,
}

struct HandedBars {
    /// All chart bars, used to place script output back onto the chart.
    bars: Arc<Vec<Kline>>,
    /// The newest bars handed to MQL scripts.
    script: Arc<Vec<Kline>>,
}

struct Styling {
    overrides: HashMap<String, String>,
    bars: Arc<Vec<Kline>>,
    map: Option<BarMap>,
}

struct Declared(Arc<VisualOutput>);

impl Declared {
    fn placement(&self) -> Arc<VisualOutput> {
        Arc::new(self.0.placement())
    }

    fn style_rows(&self) -> Vec<StyleRow> {
        style_rows(&self.0)
    }
}

struct Run {
    source: Arc<str>,
    language: ScriptLanguage,
    inputs: HashMap<String, StoredInput>,
    series: Series,
    theme: ChartTheme,
    worker: MqlWorker,
    requested: Option<RunRevision>,
    generation: u64,
    epoch: u64,
    logs: LogHistory,
    declared: Option<Declared>,
    output: Option<Computed>,
    error: Option<Diagnostic>,
    last_valid: Option<Computed>,
    styled: Arc<VisualOutput>,
    styled_with: Option<Styling>,
    busy_since: Option<Instant>,
}

impl Run {
    fn is_of(&self, instance: &PineInstance, series: &Series) -> bool {
        self.source == instance.source
            && self.language == instance.language
            && self.inputs == instance.inputs
            && self.series == *series
    }

    fn status(&self) -> Option<InstanceStatus<'_>> {
        self.output.as_ref().map(|computed| InstanceStatus {
            output: &computed.output,
            error: self.error.as_ref(),
        })
    }

    fn bar_map(&self, bars: &[Kline]) -> Option<BarMap> {
        BarMap::new(&self.output.as_ref()?.bars, bars)
    }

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

    fn styled_as(
        &self,
        overrides: &HashMap<String, String>,
        map: Option<&BarMap>,
    ) -> Option<&Arc<VisualOutput>> {
        let made = self.styled_with.as_ref()?;
        (made.overrides == *overrides && made.map.as_ref() == map).then_some(&self.styled)
    }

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

/// MQL instances on one chart, by instance id.
#[derive(Default)]
pub struct ChartRuns {
    runs: HashMap<u64, Run>,
    epochs: u64,
    logging_paused: HashSet<u64>,
    handed: Option<HandedBars>,
}

impl ChartRuns {
    pub fn read_own_data(&self) -> bool {
        false
    }

    pub fn stop_all(&mut self) {
        self.runs.clear();
    }

    pub fn remove(&mut self, id: u64) {
        self.runs.remove(&id);
        self.logging_paused.remove(&id);
    }

    pub fn style_rows(&self, id: u64) -> Option<Vec<StyleRow>> {
        Some(self.runs.get(&id)?.declared.as_ref()?.style_rows())
    }

    pub fn logs(&self, id: u64) -> Option<PineLogs<'_>> {
        self.runs.get(&id).map(|run| PineLogs {
            epoch: run.epoch,
            history: &run.logs,
        })
    }

    pub fn clear_logs(&mut self, id: u64) {
        if let Some(run) = self.runs.get_mut(&id) {
            run.logs.clear();
        }
    }

    pub fn logging(&self, id: u64) -> bool {
        !self.logging_paused.contains(&id)
    }

    pub fn set_logging(&mut self, id: u64, enabled: bool) {
        if enabled {
            self.logging_paused.remove(&id);
        } else {
            self.logging_paused.insert(id);
        }
    }

    pub fn status(&self, id: u64) -> Option<InstanceStatus<'_>> {
        self.runs.get(&id)?.status()
    }

    pub fn status_of(
        &self,
        instance: &PineInstance,
        series: &Series,
    ) -> Option<InstanceStatus<'_>> {
        self.runs
            .get(&instance.id)
            .filter(|run| run.is_of(instance, series))?
            .status()
    }

    pub fn busy(&self, id: u64, now: Instant) -> bool {
        self.runs
            .get(&id)
            .is_some_and(|run| is_slow(run.busy_since, now))
    }

    pub fn error(&self, id: u64) -> Option<&Diagnostic> {
        self.runs.get(&id)?.error.as_ref()
    }

    pub fn has_valid_output(&self, id: u64) -> bool {
        self.runs
            .get(&id)
            .is_some_and(|run| run.last_valid.is_some())
    }

    pub fn output(&self, id: u64) -> Option<&VisualOutput> {
        self.computed(id).map(|(output, _)| output)
    }

    pub fn computed(&self, id: u64) -> Option<(&VisualOutput, &[Kline])> {
        let run = self.runs.get(&id)?;
        run.declared.as_ref()?;
        let computed = run.output.as_ref()?;
        Some((&computed.output, &computed.bars))
    }

    #[allow(dead_code)]
    pub fn last_outputs(
        &self,
        instances: &[PineInstance],
        series: &Series,
        bars: &[Kline],
    ) -> Vec<(Arc<VisualOutput>, VisualOrder, u64)> {
        instances
            .iter()
            .filter(|instance| instance.visible && instance.language == ScriptLanguage::Mql5)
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

    #[allow(dead_code)]
    pub fn update(
        &mut self,
        repaint: &egui::Context,
        chart: &ChartFrame<'_>,
        instances: &[PineInstance],
    ) -> Vec<(Arc<VisualOutput>, VisualOrder, u64)> {
        self.update_with_sources(repaint, chart, instances, &HashMap::new(), &HashMap::new())
    }

    /// Like [`Self::update`], supplying the saved MQL indicator sources that `iCustom` may run in
    /// a snapshot (keyed by the indicator name MQL5 passes) and saved `.mqh` include files (keyed
    /// by file name).
    pub fn update_with_sources(
        &mut self,
        repaint: &egui::Context,
        chart: &ChartFrame<'_>,
        instances: &[PineInstance],
        custom_sources: &HashMap<String, String>,
        custom_files: &HashMap<String, String>,
    ) -> Vec<(Arc<VisualOutput>, VisualOrder, u64)> {
        let mql: Vec<&PineInstance> = instances
            .iter()
            .filter(|instance| instance.language == ScriptLanguage::Mql5)
            .collect();
        if mql.iter().all(|instance| !instance.visible) {
            self.runs.clear();
            self.handed = None;
            return Vec::new();
        }
        let now_ms = crate::clock::now_ms();
        let handed = self.handed_bars(chart.bars);
        let revision = RunRevision::of(&handed.script, chart.series.symbol.market_time_ms(now_ms));
        let chart_bars = Arc::clone(&handed.bars);
        let script_bars = Arc::clone(&handed.script);
        let visible_ids: HashSet<u64> = mql
            .iter()
            .filter(|instance| instance.visible)
            .map(|instance| instance.id)
            .collect();
        self.runs.retain(|id, _| visible_ids.contains(id));
        let mut outputs = Vec::new();
        for instance in mql.into_iter().filter(|instance| instance.visible) {
            let configured = self
                .runs
                .get(&instance.id)
                .is_some_and(|run| run.is_of(instance, &chart.series) && run.theme == chart.theme);
            if !configured {
                self.start(repaint, chart, instance, custom_sources, custom_files);
            }
            let Some(run) = self.runs.get_mut(&instance.id) else {
                continue;
            };
            while let Ok(result) = run.worker.results.try_recv() {
                let mut batch = result.logs;
                if self.logging_paused.contains(&instance.id) {
                    batch.events.retain(|event| !event.realtime);
                }
                run.logs.apply(batch);
                let current = result.generation == run.generation;
                if current {
                    run.busy_since = None;
                }
                let computed = Computed {
                    output: Arc::new(result.output),
                    bars: result.bars,
                };
                let shown = match (&result.error, run.last_valid.clone()) {
                    (None, _) => {
                        run.last_valid = Some(computed.clone());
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
            if run.requested != Some(revision) {
                run.generation = run.generation.wrapping_add(1);
                run.requested = Some(revision);
                run.worker.request(WorkerRequest {
                    generation: run.generation,
                    bars: Arc::clone(&script_bars),
                    now_ms,
                });
                run.busy_since.get_or_insert_with(Instant::now);
            }
            if let Some(since) = run.busy_since
                && let Some(left) = SHOWN_AFTER.checked_sub(since.elapsed())
            {
                repaint.request_repaint_after(left);
            }
            run.restyle(&instance.style_overrides, &chart_bars);
            if run.declared.is_some() {
                outputs.push((Arc::clone(&run.styled), instance.visual_order, instance.id));
            }
        }
        outputs
    }

    fn start(
        &mut self,
        repaint: &egui::Context,
        chart: &ChartFrame<'_>,
        instance: &PineInstance,
        custom_sources: &HashMap<String, String>,
        custom_files: &HashMap<String, String>,
    ) {
        self.epochs += 1;
        let previous = self.runs.remove(&instance.id);
        let last_valid = previous
            .as_ref()
            .filter(|run| run.series == chart.series)
            .and_then(|run| run.last_valid.clone());
        let declared = previous.and_then(|run| run.declared);
        let worker = MqlWorker::new(
            WorkerConfig {
                source: instance.source.to_string(),
                inputs: instance.input_values(),
                symbol: chart.series.symbol.clone(),
                timeframe: chart.series.timeframe,
                bar_seconds: chart.series.bar_seconds,
                theme: chart.theme,
                custom_sources: Arc::new(custom_sources.clone()),
                custom_files: Arc::new(custom_files.clone()),
            },
            repaint.clone(),
        );
        self.runs.insert(
            instance.id,
            Run {
                source: instance.source.clone(),
                language: instance.language,
                inputs: instance.inputs.clone(),
                series: chart.series.clone(),
                theme: chart.theme,
                worker,
                requested: None,
                generation: 0,
                epoch: self.epochs,
                logs: LogHistory::default(),
                declared,
                output: last_valid.clone(),
                error: None,
                last_valid,
                styled: Arc::default(),
                styled_with: None,
                busy_since: None,
            },
        );
    }

    fn handed_bars(&mut self, bars: &[Kline]) -> &HandedBars {
        if !self
            .handed
            .as_ref()
            .is_some_and(|handed| same_bars(&handed.bars, bars))
        {
            let script = bars[bars.len().saturating_sub(MQL_HISTORY_BARS)..].to_vec();
            self.handed = Some(HandedBars {
                bars: Arc::new(bars.to_vec()),
                script: Arc::new(script),
            });
        }
        self.handed.as_ref().expect("bars were just handed")
    }

    #[cfg(test)]
    pub(crate) fn styled_for_tests(&self, id: u64) -> Option<&VisualOutput> {
        self.runs.get(&id).map(|run| &*run.styled)
    }
}

// MARK: Worker

pub(super) struct WorkerRequest {
    pub(super) generation: u64,
    pub(super) bars: Arc<Vec<Kline>>,
    pub(super) now_ms: i64,
}

struct WorkerResult {
    generation: u64,
    bars: Arc<Vec<Kline>>,
    output: VisualOutput,
    error: Option<Diagnostic>,
    logs: LogBatch,
    placement_known: bool,
}

/// How long another-timeframe bars are reused before a worker asks the provider again.
const OTHER_TIMEFRAMES_REFRESH: Duration = Duration::from_secs(30);

/// The chart timeframe for an MQL5 standard timeframe constant name.
fn timeframe_for_mql_name(name: &str) -> Option<Timeframe> {
    Some(match name {
        "PERIOD_M1" => Timeframe::MINUTE_1,
        "PERIOD_M2" => Timeframe::MINUTE_2,
        "PERIOD_M3" => Timeframe::MINUTE_3,
        "PERIOD_M4" => Timeframe::new(4, TimeUnit::Minute).ok()?,
        "PERIOD_M5" => Timeframe::MINUTE_5,
        "PERIOD_M6" => Timeframe::new(6, TimeUnit::Minute).ok()?,
        "PERIOD_M10" => Timeframe::MINUTE_10,
        "PERIOD_M12" => Timeframe::new(12, TimeUnit::Minute).ok()?,
        "PERIOD_M15" => Timeframe::MINUTE_15,
        "PERIOD_M20" => Timeframe::new(20, TimeUnit::Minute).ok()?,
        "PERIOD_M30" => Timeframe::MINUTE_30,
        "PERIOD_H1" => Timeframe::HOUR_1,
        "PERIOD_H2" => Timeframe::HOUR_2,
        "PERIOD_H3" => Timeframe::HOUR_3,
        "PERIOD_H4" => Timeframe::HOUR_4,
        "PERIOD_H6" => Timeframe::HOUR_6,
        "PERIOD_H8" => Timeframe::HOUR_8,
        "PERIOD_H12" => Timeframe::HOUR_12,
        "PERIOD_D1" => Timeframe::DAY_1,
        "PERIOD_W1" => Timeframe::WEEK_1,
        "PERIOD_MN1" => Timeframe::MONTH_1,
        _ => return None,
    })
}

/// The chart timeframe for an MQL5 timeframe constant value, or none for an unsupported value.
fn timeframe_of_mql_period(period: i32) -> Option<Timeframe> {
    Some(match period {
        1 => Timeframe::MINUTE_1,
        2 => Timeframe::MINUTE_2,
        3 => Timeframe::MINUTE_3,
        4 => Timeframe::new(4, TimeUnit::Minute).ok()?,
        5 => Timeframe::MINUTE_5,
        6 => Timeframe::new(6, TimeUnit::Minute).ok()?,
        10 => Timeframe::MINUTE_10,
        12 => Timeframe::new(12, TimeUnit::Minute).ok()?,
        15 => Timeframe::MINUTE_15,
        20 => Timeframe::new(20, TimeUnit::Minute).ok()?,
        30 => Timeframe::MINUTE_30,
        16385 => Timeframe::HOUR_1,
        16386 => Timeframe::HOUR_2,
        16387 => Timeframe::HOUR_3,
        16388 => Timeframe::HOUR_4,
        16390 => Timeframe::HOUR_6,
        16392 => Timeframe::HOUR_8,
        16396 => Timeframe::HOUR_12,
        16408 => Timeframe::DAY_1,
        32769 => Timeframe::WEEK_1,
        49153 => Timeframe::MONTH_1,
        _ => return None,
    })
}

fn source_of_symbol(info: &SymbolInfo) -> Option<DataSource> {
    let (ticker_id, _) = crate::model::chart::session_choice::split(&info.ticker_id);
    let (slug, _) = ticker_id.split_once(':')?;
    DataSource::from_watchlist_slug(slug)
}

fn collect_timeframes_from_text(text: &str, out: &mut Vec<i32>) {
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        if let Some(timeframe) = timeframe_for_mql_name(token) {
            out.push(mql_period(Some(timeframe), None));
        }
    }
}

fn collect_timeframes_from_source(
    text: &str,
    files: &HashMap<String, String>,
    out: &mut Vec<i32>,
    visited: &mut HashSet<String>,
    depth: usize,
) {
    if depth > 16 {
        return;
    }
    collect_timeframes_from_text(text, out);
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("#include") else {
            continue;
        };
        let rest = rest.trim();
        let name = if let Some(inner) = rest.strip_prefix('"') {
            inner.split('"').next()
        } else if let Some(inner) = rest.strip_prefix('<') {
            inner.split('>').next()
        } else {
            None
        };
        let Some(name) = name else {
            continue;
        };
        if !visited.insert(name.to_ascii_lowercase()) {
            continue;
        }
        if let Some(included) = include_file(files, name) {
            collect_timeframes_from_source(&included, files, out, visited, depth + 1);
        }
    }
}

/// Timeframes another series in the script reads: period constants in the source/includes and
/// stored input overrides that carry a timeframe constant. The chart's own timeframe is omitted.
fn requested_timeframes(config: &WorkerConfig) -> Vec<(i32, Timeframe)> {
    let mut codes = Vec::new();
    let mut visited = HashSet::new();
    collect_timeframes_from_source(
        &config.source,
        &config.custom_files,
        &mut codes,
        &mut visited,
        0,
    );
    for value in config.inputs.values() {
        if let InputValue::Int(code) = value
            && timeframe_of_mql_period(*code as i32).is_some()
        {
            codes.push(*code as i32);
        }
    }
    codes.sort_unstable();
    codes.dedup();
    let current = mql_period(config.timeframe, config.bar_seconds);
    codes
        .into_iter()
        .filter(|code| *code != current)
        .filter_map(|code| timeframe_of_mql_period(code).map(|timeframe| (code, timeframe)))
        .collect()
}

fn engine_bar(bar: &Kline) -> Bar {
    Bar {
        time: bar.open_time / 1000,
        open: bar.open,
        high: bar.high,
        low: bar.low,
        close: bar.close,
        tick_volume: bar.volume.max(0.0) as i64,
        real_volume: 0,
        spread: 0,
    }
}

/// Other-timeframe bars fetched for the script's `iMA`/`iRSI`/... calls on the chart's own market.
struct OtherTimeframes {
    source: Option<DataSource>,
    symbol: String,
    wanted: Vec<(i32, Timeframe)>,
    bars: Arc<HashMap<i32, Vec<Bar>>>,
    refreshed_at: Option<Instant>,
}

impl OtherTimeframes {
    fn new(config: &WorkerConfig) -> Self {
        let source = source_of_symbol(&config.symbol);
        let wanted = if source.is_some() {
            requested_timeframes(config)
        } else {
            Vec::new()
        };
        Self {
            source,
            symbol: config.symbol.ticker.clone(),
            wanted,
            bars: Arc::default(),
            refreshed_at: None,
        }
    }

    fn refresh(&mut self) {
        if self.source.is_none() || self.wanted.is_empty() {
            return;
        }
        if self
            .refreshed_at
            .is_some_and(|at| at.elapsed() < OTHER_TIMEFRAMES_REFRESH)
        {
            return;
        }
        self.refresh_with(|source, symbol, timeframe, limit| {
            crate::service::fetch_klines(source, symbol, timeframe, limit)
        });
    }

    fn refresh_with(
        &mut self,
        mut fetch: impl FnMut(DataSource, &str, Timeframe, u32) -> Result<Vec<Kline>, ProviderError>,
    ) {
        let Some(source) = self.source else {
            return;
        };
        let mut map = (*self.bars).clone();
        let mut fetched_any = false;
        for &(period, timeframe) in &self.wanted {
            if let Ok(klines) = fetch(source, &self.symbol, timeframe, MQL_HISTORY_BARS as u32) {
                let skip = klines.len().saturating_sub(MQL_HISTORY_BARS);
                let bars = klines[skip..].iter().map(engine_bar).collect();
                map.insert(period, bars);
                fetched_any = true;
            }
        }
        if fetched_any || self.refreshed_at.is_none() {
            self.bars = Arc::new(map);
        }
        self.refreshed_at = Some(Instant::now());
    }
}

struct WorkerConfig {
    source: String,
    inputs: HashMap<String, InputValue>,
    symbol: SymbolInfo,
    timeframe: Option<Timeframe>,
    bar_seconds: Option<f64>,
    theme: ChartTheme,
    custom_sources: Arc<HashMap<String, String>>,
    custom_files: Arc<HashMap<String, String>>,
}

struct ReadyEngine {
    interp: Box<Interpreter<'static>>,
    config: WorkerConfig,
    source_map: SourceMap,
    last_return: i64,
    last_len: usize,
    first_open: Option<i64>,
    log_sequence: u64,
    log_sent: u64,
    other_timeframes: OtherTimeframes,
}

enum WorkerEngine {
    Uninitialized(WorkerConfig),
    Ready(ReadyEngine),
    Failed(Diagnostic),
}

/// Latest-wins background runner for one MQL instance. The interpreter uses single-threaded
/// reference-counted state, so it stays on one worker thread; requests and results cross a
/// one-slot mailbox so a newer request replaces one still waiting.
pub(super) struct MqlWorker {
    shared: Arc<(Mutex<WorkerMailbox>, Condvar)>,
    results: Receiver<WorkerResult>,
    cancellation: Arc<AtomicBool>,
}

struct WorkerMailbox {
    pending: Option<WorkerRequest>,
    closed: bool,
}

impl MqlWorker {
    fn new(config: WorkerConfig, repaint: egui::Context) -> Self {
        let (result_sender, results) = mpsc::channel::<WorkerResult>();
        let cancellation = Arc::new(AtomicBool::new(false));
        let shared = Arc::new((
            Mutex::new(WorkerMailbox {
                pending: None,
                closed: false,
            }),
            Condvar::new(),
        ));
        let thread_shared = Arc::clone(&shared);
        let thread_cancel = Arc::clone(&cancellation);
        std::thread::spawn(move || {
            let mut engine = WorkerEngine::Uninitialized(config);
            let (lock, wake) = &*thread_shared;
            loop {
                let request = {
                    let mut guard = lock.lock().unwrap_or_else(|error| error.into_inner());
                    loop {
                        if guard.closed {
                            return;
                        }
                        if let Some(request) = guard.pending.take() {
                            break request;
                        }
                        guard = wake.wait(guard).unwrap_or_else(|error| error.into_inner());
                    }
                };
                let (next, result) = run_one(engine, request, &thread_cancel);
                engine = next;
                if result_sender.send(result).is_err() {
                    break;
                }
                repaint.request_repaint();
            }
        });
        Self {
            shared,
            results,
            cancellation,
        }
    }

    fn request(&self, request: WorkerRequest) {
        let (lock, wake) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|error| error.into_inner());
        if !guard.closed {
            guard.pending = Some(request);
            wake.notify_one();
        }
    }
}

impl Drop for MqlWorker {
    fn drop(&mut self) {
        self.cancellation.store(true, Ordering::Release);
        let (lock, wake) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|error| error.into_inner());
        guard.closed = true;
        guard.pending = None;
        wake.notify_one();
    }
}

fn run_one(
    engine: WorkerEngine,
    request: WorkerRequest,
    cancellation: &Arc<AtomicBool>,
) -> (WorkerEngine, WorkerResult) {
    match engine {
        WorkerEngine::Failed(error) => (
            WorkerEngine::Failed(error.clone()),
            WorkerResult {
                generation: request.generation,
                bars: Arc::clone(&request.bars),
                output: VisualOutput::default(),
                error: Some(error),
                logs: LogBatch::default(),
                placement_known: false,
            },
        ),
        WorkerEngine::Uninitialized(config) => {
            let parsed = {
                let files = |path: &str, _including: &str| include_file(&config.custom_files, path);
                parse(
                    &config.source,
                    &ParseOptions {
                        files: &files,
                        root_name: "indicator.mq5",
                        ..ParseOptions::default()
                    },
                )
            };
            let mut errors: Vec<MqlDiagnostic> = parsed
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.severity == Severity::Error)
                .cloned()
                .collect();
            let checked = parsed.check();
            let source_map = parsed.source_map;
            errors.extend(
                checked
                    .diagnostics
                    .iter()
                    .filter(|diagnostic| diagnostic.severity == Severity::Error)
                    .cloned(),
            );
            if let Some(first) = errors.first() {
                let error = super::compile::map_diagnostic(first, &source_map, &config.source);
                return (
                    WorkerEngine::Failed(error.clone()),
                    WorkerResult {
                        generation: request.generation,
                        bars: Arc::clone(&request.bars),
                        output: VisualOutput::default(),
                        error: Some(error),
                        logs: LogBatch::default(),
                        placement_known: false,
                    },
                );
            }
            let lowered: LoweredProgram = lower(checked.program);
            let metadata = lowered.indicator.clone();
            let mut other_timeframes = OtherTimeframes::new(&config);
            other_timeframes.refresh();
            let host = MqlHost::new(
                &config,
                &request,
                cancellation,
                Arc::clone(&other_timeframes.bars),
            );
            let mut interp = Box::new(Interpreter::new_owned(
                lowered,
                Box::new(host),
                Limits::default(),
            ));
            for (id, value) in inputs::runtime_values(&metadata, &config.inputs) {
                let _ = interp.set_global_by_name(&id, value);
            }
            let mut init_error = None;
            match interp.run_on_init() {
                Ok(0) => {}
                Ok(code) => {
                    init_error = Some(MqlDiagnostic::error(
                        degenview_mql::diagnostic::Code::RuntimeError,
                        degenview_mql::Span::dummy(),
                        format!("OnInit returned {code} instead of INIT_SUCCEEDED"),
                    ));
                }
                Err(error) => init_error = Some(error),
            }
            if let Some(error) = init_error {
                let error = super::compile::map_diagnostic(&error, &source_map, &config.source);
                return (
                    WorkerEngine::Failed(error.clone()),
                    WorkerResult {
                        generation: request.generation,
                        bars: Arc::clone(&request.bars),
                        output: VisualOutput::default(),
                        error: Some(error),
                        logs: LogBatch::default(),
                        placement_known: true,
                    },
                );
            }
            let ready = ReadyEngine {
                interp,
                config,
                source_map,
                last_return: 0,
                last_len: 0,
                first_open: None,
                log_sequence: 0,
                log_sent: 0,
                other_timeframes,
            };
            run_ready(ready, request, cancellation, true)
        }
        WorkerEngine::Ready(ready) => run_ready(ready, request, cancellation, false),
    }
}

fn run_ready(
    mut ready: ReadyEngine,
    request: WorkerRequest,
    cancellation: &Arc<AtomicBool>,
    first_call: bool,
) -> (WorkerEngine, WorkerResult) {
    ready.other_timeframes.refresh();
    let host = MqlHost::new(
        &ready.config,
        &request,
        cancellation,
        Arc::clone(&ready.other_timeframes.bars),
    );
    let _ = ready.interp.set_host(Box::new(host));
    let first_open = request.bars.first().map(|bar| bar.open_time);
    let reset = first_call
        || ready.last_len == 0
        || first_open != ready.first_open
        || request.bars.len() < ready.last_len;
    let prev = if reset { 0 } else { ready.last_return };
    if reset {
        ready.last_return = 0;
    }
    let result = ready.interp.run_on_calculate(prev);
    ready.last_len = request.bars.len();
    ready.first_open = first_open;
    let mut error: Option<MqlDiagnostic> = None;
    let indicator = match result {
        Ok(result) => {
            ready.last_return = result.return_value;
            Some(result)
        }
        Err(diagnostic) => {
            error = Some(diagnostic);
            None
        }
    };
    let from = ready.log_sent;
    let events = collect_logs(&mut ready, request.now_ms, request.bars.as_slice());
    let to = ready.log_sequence;
    ready.log_sent = to;
    let metadata = ready.interp.indicator_metadata().clone();
    let source = ready.config.source.clone();
    let symbol = ready.config.symbol.clone();
    let output = indicator
        .as_ref()
        .map(|result| map_output(&ready.interp, result, &metadata, &request.bars, &symbol))
        .unwrap_or_default();
    let mapped_error = error
        .as_ref()
        .map(|error| super::compile::map_diagnostic(error, &ready.source_map, &source));
    let _ = ready.config.theme;
    (
        WorkerEngine::Ready(ready),
        WorkerResult {
            generation: request.generation,
            bars: Arc::clone(&request.bars),
            output,
            error: mapped_error,
            logs: LogBatch {
                reset: false,
                from,
                to,
                events,
                dropped: 0,
            },
            placement_known: true,
        },
    )
}

fn collect_logs(ready: &mut ReadyEngine, now_ms: i64, bars: &[Kline]) -> Vec<LogEvent> {
    let outputs = ready.interp.take_outputs();
    let bar_time_ms = bars.last().map_or(0, |bar| bar.open_time);
    let bar_index = bars.len().checked_sub(1).map(|i| i as i64);
    let mut events = Vec::new();
    for output in outputs {
        let (level, message) = match output {
            RuntimeOutput::Print(message) | RuntimeOutput::Comment(message) => {
                (LogLevel::Info, message)
            }
            RuntimeOutput::Alert(message) => (LogLevel::Warning, format!("Alert: {message}")),
            RuntimeOutput::Warning(diagnostic) => (LogLevel::Warning, diagnostic.message.clone()),
            RuntimeOutput::ChartRedraw
            | RuntimeOutput::ChartObjectChanged(_)
            | RuntimeOutput::ChartObjectDeleted(_) => continue,
        };
        let sequence = ready.log_sequence;
        ready.log_sequence = ready.log_sequence.saturating_add(1);
        events.push(LogEvent {
            sequence,
            level,
            message,
            time_ms: now_ms,
            bar_time_ms,
            bar_index,
            realtime: false,
            confirmed: true,
            library: None,
            range: SourceRange::ZERO,
            request: None,
        });
    }
    events
}

// MARK: Host

fn include_file(files: &HashMap<String, String>, path: &str) -> Option<String> {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())?;
    files.get(name).cloned().or_else(|| {
        files
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, source)| source.clone())
    })
}

struct MqlHost {
    bars: Vec<Bar>,
    other_bars: Arc<HashMap<i32, Vec<Bar>>>,
    symbol: String,
    period: i32,
    digits: i32,
    point: f64,
    now_ms: i64,
    cancelled: Arc<AtomicBool>,
    info: SymbolInfo,
    custom_sources: Arc<HashMap<String, String>>,
    custom_files: Arc<HashMap<String, String>>,
}

impl MqlHost {
    fn new(
        config: &WorkerConfig,
        request: &WorkerRequest,
        cancellation: &Arc<AtomicBool>,
        other_bars: Arc<HashMap<i32, Vec<Bar>>>,
    ) -> Self {
        let bars: Vec<Bar> = request.bars.iter().map(engine_bar).collect();
        let point = config
            .symbol
            .min_tick
            .filter(|tick| tick.is_finite() && *tick > 0.0)
            .unwrap_or(0.00001);
        let digits = (-point.log10()).round().clamp(0.0, 12.0) as i32;
        Self {
            bars,
            other_bars,
            symbol: config.symbol.ticker.clone(),
            period: mql_period(config.timeframe, config.bar_seconds),
            digits,
            point,
            now_ms: request.now_ms,
            cancelled: Arc::clone(cancellation),
            info: config.symbol.clone(),
            custom_sources: Arc::clone(&config.custom_sources),
            custom_files: Arc::clone(&config.custom_files),
        }
    }

    fn symbol_matches(&self, symbol: &str) -> bool {
        symbol.is_empty() || symbol == self.symbol
    }
}

pub(super) fn mql_period(timeframe: Option<Timeframe>, bar_seconds: Option<f64>) -> i32 {
    if let Some(timeframe) = timeframe {
        match timeframe.label().as_str() {
            "1m" => return 1,
            "2m" => return 2,
            "3m" => return 3,
            "4m" => return 4,
            "5m" => return 5,
            "6m" => return 6,
            "10m" => return 10,
            "12m" => return 12,
            "15m" => return 15,
            "20m" => return 20,
            "30m" => return 30,
            "1h" => return 16385,
            "2h" => return 16386,
            "3h" => return 16387,
            "4h" => return 16388,
            "6h" => return 16390,
            "8h" => return 16392,
            "12h" => return 16396,
            "1D" | "24h" => return 16408,
            "1W" => return 32769,
            "1M" | "3M" | "1Y" => return 49153,
            _ => {}
        }
    }
    let seconds = bar_seconds.unwrap_or(3600.0);
    match seconds.round() as i64 {
        60 => 1,
        300 => 5,
        900 => 15,
        1800 => 30,
        3600 => 16385,
        14_400 => 16388,
        86_400 => 16408,
        604_800 => 32769,
        2_592_000 => 49153,
        _ => 16385,
    }
}

impl Host for MqlHost {
    fn now_ms(&self) -> i64 {
        self.now_ms
    }

    fn tick_ms(&self) -> i64 {
        self.now_ms
    }

    fn is_stopped(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn chart_id(&self) -> i64 {
        0
    }

    fn symbol(&self) -> &str {
        &self.symbol
    }

    fn period(&self) -> i32 {
        self.period
    }

    fn digits(&self) -> i32 {
        self.digits
    }

    fn point(&self) -> f64 {
        self.point
    }

    fn bars(&self, symbol: &str, period: i32) -> Option<&[Bar]> {
        if !self.symbol_matches(symbol) {
            return None;
        }
        if period == self.period || period == 0 {
            Some(&self.bars)
        } else {
            self.other_bars.get(&period).map(Vec::as_slice)
        }
    }

    fn symbol_info_double(&self, symbol: &str, property: i32) -> Option<f64> {
        if !self.symbol_matches(symbol) {
            return None;
        }
        match property {
            16 | 27 => Some(self.info.min_tick.unwrap_or(self.point)),
            17 => Some(f64::from(self.digits)),
            18 => self.bars.last().map(|bar| f64::from(bar.spread)),
            _ => None,
        }
    }

    fn symbol_info_integer(&self, symbol: &str, property: i32) -> Option<i64> {
        if !self.symbol_matches(symbol) {
            return None;
        }
        match property {
            17 => Some(i64::from(self.digits)),
            18 => self.bars.last().map(|bar| i64::from(bar.spread)),
            0 | 76 | 88 => Some(1),
            20 => Some(self.info.ticker.len() as i64),
            _ => None,
        }
    }

    fn custom_indicator_source(&self, name: &str) -> Option<&str> {
        self.custom_sources.get(name).map(String::as_str)
    }

    fn custom_indicator_file(&self, path: &str) -> Option<String> {
        include_file(&self.custom_files, path)
    }

    fn symbol_info_string(&self, symbol: &str, property: i32) -> Option<String> {
        if !self.symbol_matches(symbol) {
            return None;
        }
        match property {
            20 => Some(self.info.ticker.clone()),
            22 => Some(
                self.info
                    .base_currency
                    .clone()
                    .unwrap_or_else(|| self.info.ticker.clone()),
            ),
            23 => Some(self.info.currency.clone()),
            24 => Some(self.info.currency.clone()),
            _ => None,
        }
    }
}

// MARK: Mapping

fn mql_color(color: u32) -> u32 {
    let red = color & 0xFF;
    let green = (color >> 8) & 0xFF;
    let blue = (color >> 16) & 0xFF;
    (red << 24) | (green << 16) | (blue << 8) | 0xFF
}

fn mql_line_style(style: i64) -> LineStyle {
    match style {
        1 | 3 => LineStyle::Dashed,
        2 => LineStyle::Dotted,
        _ => LineStyle::Solid,
    }
}

fn line_style(style: i32) -> LineStyle {
    mql_line_style(i64::from(style))
}

fn bar_index_for_time(bars: &[Kline], seconds: i64) -> i64 {
    if bars.is_empty() {
        return 0;
    }
    let time = seconds.saturating_mul(1000);
    let index = bars.partition_point(|bar| bar.open_time < time);
    let index = index.min(bars.len() - 1);
    i64::try_from(index).unwrap_or(0)
}

fn finite_value(value: f64, empty_value: f64) -> Option<f64> {
    (value.is_finite() && value != empty_value).then_some(value)
}

fn map_output(
    interp: &Interpreter<'_>,
    result: &IndicatorResult,
    metadata: &IndicatorMetadata,
    bars: &[Kline],
    symbol: &SymbolInfo,
) -> VisualOutput {
    let mut output = VisualOutput {
        overlay: metadata.chart_window && !metadata.separate_window,
        bar_count: bars.len(),
        precision: metadata.digits.map(i64::from),
        ..VisualOutput::default()
    };
    if let (Some(min), Some(max)) = (metadata.minimum, metadata.maximum)
        && min.is_finite()
        && max.is_finite()
        && max > min
        && !output.overlay
    {
        output.declared_bounds = Some((min, max));
    }
    if let Some(min) = metadata.minimum
        && min.is_finite()
    {
        output.hlines.push(HorizontalLine {
            id: 90_000,
            value: min,
            color: 0x808080FF,
            title: None,
            style: LineStyle::Dotted,
            width: 1,
            display: DISPLAY_ALL,
        });
    }
    if let Some(max) = metadata.maximum
        && max.is_finite()
    {
        output.hlines.push(HorizontalLine {
            id: 90_001,
            value: max,
            color: 0x808080FF,
            title: None,
            style: LineStyle::Dotted,
            width: 1,
            display: DISPLAY_ALL,
        });
    }
    for level in &metadata.levels {
        if level.value.is_finite() {
            output.hlines.push(HorizontalLine {
                id: output.hlines.len(),
                value: level.value,
                color: mql_color(level.color),
                title: None,
                style: line_style(level.style),
                width: usize::try_from(level.width.max(1)).unwrap_or(1),
                display: DISPLAY_ALL,
            });
        }
    }
    let buffers: HashMap<usize, &degenview_mql::runtime::IndicatorBuffer> = result
        .buffers
        .iter()
        .map(|buffer| (buffer.index, buffer))
        .collect();
    let values_of = |index: usize| -> Vec<f64> {
        buffers
            .get(&index)
            .map(|buffer| buffer.values.clone())
            .unwrap_or_default()
    };
    let plot_color = |plot: &PlotSpec| -> u32 {
        plot.colors
            .first()
            .copied()
            .map(mql_color)
            .unwrap_or(0xFFFFFFFF)
    };
    let colors_of = |plot: &PlotSpec, index: usize| -> Vec<Option<u32>> {
        let fallback = plot_color(plot);
        buffers
            .get(&index)
            .map(|buffer| {
                buffer
                    .values
                    .iter()
                    .map(|value| {
                        if !value.is_finite() {
                            return None;
                        }
                        let palette_index = usize::try_from(*value as i64).ok();
                        Some(
                            palette_index
                                .and_then(|palette_index| plot.colors.get(palette_index))
                                .copied()
                                .map(mql_color)
                                .unwrap_or(fallback),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let title_of = |plot: &PlotSpec| plot.labels.first().cloned();
    let mut cursor = 0usize;
    for (plot_index, plot) in metadata.plots.iter().enumerate() {
        let draw_type = plot.draw_type;
        if draw_type == 0 {
            cursor += 1;
            continue;
        }
        let draw_begin = usize::try_from(plot.draw_begin.max(0)).unwrap_or(0);
        let empty = plot.empty_value;
        let visible = |index: usize, value: f64| -> Option<f64> {
            if index < draw_begin {
                None
            } else {
                finite_value(value, empty)
            }
        };
        match draw_type {
            1 | 2 | 3 | 4 | 10 | 11 | 12 | 13 => {
                let data = values_of(cursor);
                let colored = matches!(draw_type, 10..=13);
                let color_values = if colored {
                    colors_of(plot, cursor + 1)
                } else {
                    Vec::new()
                };
                cursor += if colored { 2 } else { 1 };
                let mut values: Vec<Option<f64>> = (0..bars.len())
                    .map(|index| {
                        data.get(index)
                            .copied()
                            .and_then(|value| visible(index, value))
                    })
                    .collect();
                if matches!(draw_type, 3 | 12) {
                    for value in &mut values {
                        if *value == Some(0.0) {
                            *value = None;
                        }
                    }
                    let marker_size = match plot.width {
                        ..=1 => Size::Tiny,
                        2 => Size::Small,
                        _ => Size::Normal,
                    };
                    let mut marker = MarkerOutput {
                        id: plot_index,
                        kind: MarkerKind::Shape,
                        title: title_of(plot),
                        values: values.iter().map(Option::is_some).collect(),
                        character: None,
                        color: plot_color(plot),
                        location: MarkerLocation::Absolute,
                        style: if mql_arrow_points_up(plot.arrow) {
                            MarkerShape::TriangleUp
                        } else {
                            MarkerShape::TriangleDown
                        },
                        prices: values,
                        colors: if colored {
                            color_values.into_iter().take(bars.len()).collect()
                        } else {
                            Vec::new()
                        },
                        size: marker_size,
                        texts: Vec::new(),
                        text_colors: Vec::new(),
                        offset: i64::from(plot.shift),
                        offset_px: plot.arrow_shift as f32,
                        show_last: None,
                        display: DISPLAY_ALL,
                        force_overlay: false,
                    };
                    if marker.colors.len() < bars.len() {
                        marker.colors = vec![None; bars.len()];
                    }
                    output.markers.push(marker);
                } else {
                    let style = match draw_type {
                        2 | 11 => PlotStyle::Histogram,
                        4 | 13 => PlotStyle::Stepline,
                        _ => PlotStyle::Line,
                    };
                    output.plots.push(PlotOutput {
                        id: plot_index,
                        title: title_of(plot),
                        values,
                        color: plot_color(plot),
                        line_width: usize::try_from(plot.width.max(1)).unwrap_or(1),
                        style,
                        colors: color_values.into_iter().take(bars.len()).collect(),
                        display: if plot.show_data {
                            DISPLAY_ALL
                        } else {
                            DISPLAY_ALL & !DISPLAY_DATA_WINDOW
                        },
                        hist_base: 0.0,
                        offset: i64::from(plot.shift),
                        force_overlay: false,
                    });
                }
            }
            5 | 6 | 7 | 14 | 15 => {
                let first = values_of(cursor);
                let second = values_of(cursor + 1);
                let colored = matches!(draw_type, 14 | 15);
                let color_values = if colored {
                    colors_of(plot, cursor + 2)
                } else {
                    Vec::new()
                };
                cursor += if colored { 3 } else { 2 };
                let first_values: Vec<Option<f64>> = (0..bars.len())
                    .map(|index| {
                        first
                            .get(index)
                            .copied()
                            .and_then(|value| visible(index, value))
                    })
                    .collect();
                let second_values: Vec<Option<f64>> = (0..bars.len())
                    .map(|index| {
                        second
                            .get(index)
                            .copied()
                            .and_then(|value| visible(index, value))
                    })
                    .collect();
                if draw_type == 6 || draw_type == 15 {
                    let combined: Vec<Option<f64>> = (0..bars.len())
                        .map(|index| first_values[index].or(second_values[index]))
                        .collect();
                    output.plots.push(PlotOutput {
                        id: plot_index,
                        title: title_of(plot),
                        values: combined,
                        color: plot_color(plot),
                        line_width: usize::try_from(plot.width.max(1)).unwrap_or(1),
                        style: PlotStyle::Line,
                        colors: Vec::new(),
                        display: DISPLAY_ALL,
                        hist_base: 0.0,
                        offset: i64::from(plot.shift),
                        force_overlay: false,
                    });
                } else {
                    let second_id = 100_000 + plot_index;
                    let display = if draw_type == 7 { 0 } else { DISPLAY_ALL };
                    output.plots.push(PlotOutput {
                        id: plot_index,
                        title: title_of(plot),
                        values: first_values.clone(),
                        color: plot_color(plot),
                        line_width: usize::try_from(plot.width.max(1)).unwrap_or(1),
                        style: PlotStyle::Line,
                        colors: Vec::new(),
                        display,
                        hist_base: 0.0,
                        offset: i64::from(plot.shift),
                        force_overlay: false,
                    });
                    output.plots.push(PlotOutput {
                        id: second_id,
                        title: None,
                        values: second_values.clone(),
                        color: plot_color(plot),
                        line_width: 1,
                        style: PlotStyle::Line,
                        colors: Vec::new(),
                        display,
                        hist_base: 0.0,
                        offset: i64::from(plot.shift),
                        force_overlay: false,
                    });
                    let fill_color = plot_color(plot);
                    let second_fill_color = plot
                        .colors
                        .get(1)
                        .copied()
                        .map(mql_color)
                        .unwrap_or(fill_color);
                    let colors: Vec<Option<u32>> = if colored && !color_values.is_empty() {
                        (0..bars.len())
                            .map(|index| color_values.get(index).copied().flatten())
                            .collect()
                    } else {
                        (0..bars.len())
                            .map(|index| {
                                let first = first_values[index]?;
                                let second = second_values[index]?;
                                Some(if first >= second {
                                    fill_color
                                } else {
                                    second_fill_color
                                })
                            })
                            .collect()
                    };
                    output.fills.push(FillOutput {
                        id: plot_index,
                        anchors: FillAnchors::Plots(plot_index, second_id),
                        constant: true,
                        colors,
                        title: title_of(plot),
                        gradients: Vec::new(),
                        fill_gaps: false,
                        gap_index: None,
                    });
                }
            }
            8 | 9 | 16 | 17 => {
                let opens = values_of(cursor);
                let highs = values_of(cursor + 1);
                let lows = values_of(cursor + 2);
                let closes = values_of(cursor + 3);
                let colored = matches!(draw_type, 16 | 17);
                let color_values = if colored {
                    colors_of(plot, cursor + 4)
                } else {
                    Vec::new()
                };
                cursor += if colored { 5 } else { 4 };
                let default_color = plot_color(plot);
                let bars_out: Vec<Option<CandleBar>> = (0..bars.len())
                    .map(|index| {
                        let open = opens.get(index).copied().and_then(|v| visible(index, v))?;
                        let high = highs.get(index).copied().and_then(|v| visible(index, v))?;
                        let low = lows.get(index).copied().and_then(|v| visible(index, v))?;
                        let close = closes.get(index).copied().and_then(|v| visible(index, v))?;
                        let color = color_values
                            .get(index)
                            .copied()
                            .flatten()
                            .unwrap_or(default_color);
                        Some(CandleBar {
                            open,
                            high,
                            low,
                            close,
                            color: Some(color),
                            wick_color: Some(color),
                            border_color: Some(color),
                        })
                    })
                    .collect();
                output.candles.push(CandleOutput {
                    id: plot_index,
                    title: title_of(plot),
                    bars: bars_out,
                    display: DISPLAY_ALL,
                    bar_style: matches!(draw_type, 8 | 16),
                    editable: true,
                    show_last: None,
                    force_overlay: false,
                });
            }
            _ => {
                cursor += 1;
            }
        }
    }
    map_chart_objects(interp.chart_objects(), bars, &mut output);
    let _ = symbol;
    output
}

/// Wingdings arrow codes used by `PLOT_ARROW`/`OBJPROP_ARROWCODE`. Known down-pointing
/// pairs; anything else falls back to an up arrow as before.
fn mql_arrow_points_up(code: i32) -> bool {
    !matches!(code, 72 | 201 | 218 | 225 | 234 | 242 | 252)
}

fn object_color(object: &ChartObject) -> u32 {
    object
        .integer_property(0, 0)
        .map(|color| mql_color(color as u32))
        .unwrap_or(0xFF0000FF)
}

fn object_width(object: &ChartObject) -> usize {
    usize::try_from(object.integer_property(2, 0).unwrap_or(1).max(1))
        .unwrap_or(1)
        .min(20)
}

fn object_style(object: &ChartObject) -> LineStyle {
    line_style(object.integer_property(1, 0).unwrap_or(0) as i32)
}

fn object_point(object: &ChartObject, index: usize) -> Option<(i64, f64)> {
    object.points.get(index).copied()
}

fn map_chart_objects(objects: &[ChartObject], bars: &[Kline], output: &mut VisualOutput) {
    let min_price = bars.iter().map(|bar| bar.low).fold(f64::INFINITY, f64::min);
    let max_price = bars
        .iter()
        .map(|bar| bar.high)
        .fold(f64::NEG_INFINITY, f64::max);
    let (range_min, range_max) = if min_price.is_finite() && max_price.is_finite() {
        (min_price, max_price)
    } else {
        (0.0, 1.0)
    };
    for object in objects {
        let color = object_color(object);
        let width = object_width(object);
        let style = object_style(object);
        let text = object.string_property(6, 0).unwrap_or("").to_owned();
        match object.object_type {
            0 => {
                let Some((time, _)) = object_point(object, 0) else {
                    continue;
                };
                let x = bar_index_for_time(bars, time);
                let extent = bars.len() as f64 * 0.02;
                let id = output.lines.len();
                output.lines.push(LineOutput {
                    id,
                    x1: x,
                    y1: range_min - extent,
                    x2: x,
                    y2: range_max + extent,
                    color,
                    width,
                    style,
                    extend: LineExtend::None,
                    time_anchored: false,
                    force_overlay: false,
                });
            }
            1 => {
                let Some((_, price)) = object_point(object, 0) else {
                    continue;
                };
                let id = output.hlines.len();
                output.hlines.push(HorizontalLine {
                    id,
                    value: price,
                    color,
                    title: (!text.is_empty()).then_some(text),
                    style,
                    width,
                    display: DISPLAY_ALL,
                });
            }
            2 => {
                let (Some((time1, price1)), Some((time2, price2))) =
                    (object_point(object, 0), object_point(object, 1))
                else {
                    continue;
                };
                let left = object.integer_property(1003, 0).unwrap_or(0) != 0;
                let right = object.integer_property(1004, 0).unwrap_or(0) != 0;
                let extend = match (left, right) {
                    (true, true) => LineExtend::Both,
                    (true, false) => LineExtend::Left,
                    (false, true) => LineExtend::Right,
                    _ => LineExtend::None,
                };
                let id = output.lines.len();
                output.lines.push(LineOutput {
                    id,
                    x1: bar_index_for_time(bars, time1),
                    y1: price1,
                    x2: bar_index_for_time(bars, time2),
                    y2: price2,
                    color,
                    width,
                    style,
                    extend,
                    time_anchored: false,
                    force_overlay: false,
                });
            }
            20 => {
                let (Some((time1, price1)), Some((time2, price2))) =
                    (object_point(object, 0), object_point(object, 1))
                else {
                    continue;
                };
                let (left, right) = (
                    bar_index_for_time(bars, time1).min(bar_index_for_time(bars, time2)),
                    bar_index_for_time(bars, time1).max(bar_index_for_time(bars, time2)),
                );
                let (top, bottom) = if price1 >= price2 {
                    (price1, price2)
                } else {
                    (price2, price1)
                };
                let id = output.boxes.len();
                output.boxes.push(BoxOutput {
                    id,
                    left,
                    top,
                    right,
                    bottom,
                    border_color: Some(color),
                    border_width: width,
                    background_color: None,
                    border_style: style,
                    extend: LineExtend::None,
                    text: String::new(),
                    text_color: color,
                    text_size: Size::Normal,
                    text_font_family: Default::default(),
                    text_horizontal_align: TextAlign::Center,
                    text_vertical_align: TextAlign::Center,
                    time_anchored: false,
                    force_overlay: false,
                });
            }
            101 => {
                let Some((time, price)) = object_point(object, 0) else {
                    continue;
                };
                let id = output.labels.len();
                output.labels.push(LabelOutput {
                    id,
                    x: bar_index_for_time(bars, time),
                    y: price,
                    text,
                    color: None,
                    text_color: color,
                    style: LabelStyle::LabelCenter,
                    size: Size::Normal,
                    font_family: Default::default(),
                    tooltip: object
                        .string_property(206, 0)
                        .filter(|tip| !tip.is_empty())
                        .map(str::to_owned),
                    text_align: TextAlign::Left,
                    yloc: YLocation::Price,
                    time_anchored: false,
                    force_overlay: false,
                });
            }
            102 => {
                // Screen-anchored labels have no bar or price anchor in the neutral Pine output.
                // Hang them above the newest bar; their pixel Y distance is not a price and must
                // not stretch the chart's price scale.
                let x = bars.len().saturating_sub(1) as i64;
                let id = output.labels.len();
                output.labels.push(LabelOutput {
                    id,
                    x,
                    y: 0.0,
                    text,
                    color: None,
                    text_color: color,
                    style: LabelStyle::LabelCenter,
                    size: Size::Normal,
                    font_family: Default::default(),
                    tooltip: None,
                    text_align: TextAlign::Left,
                    yloc: YLocation::AboveBar,
                    time_anchored: false,
                    force_overlay: false,
                });
            }
            25 | 26 | 31 | 32 | 100 => {
                let Some((time, price)) = object_point(object, 0) else {
                    continue;
                };
                let up = match object.object_type {
                    25 | 31 => true,
                    26 | 32 => false,
                    _ => mql_arrow_points_up(object.integer_property(14, 0).unwrap_or(0) as i32),
                };
                let id = output.markers.len();
                output.markers.push(MarkerOutput {
                    id,
                    kind: MarkerKind::Shape,
                    title: None,
                    values: vec![true; bars.len()],
                    character: None,
                    color,
                    location: MarkerLocation::Absolute,
                    style: if up {
                        MarkerShape::ArrowUp
                    } else {
                        MarkerShape::ArrowDown
                    },
                    prices: (0..bars.len())
                        .map(|index| {
                            (index as i64 == bar_index_for_time(bars, time)).then_some(price)
                        })
                        .collect(),
                    colors: Vec::new(),
                    size: Size::Normal,
                    texts: Vec::new(),
                    text_colors: Vec::new(),
                    offset: 0,
                    offset_px: 0.0,
                    show_last: None,
                    display: DISPLAY_ALL,
                    force_overlay: false,
                });
            }
            5 | 12 | 21 | 22 => {
                if object.points.is_empty() {
                    continue;
                }
                let id = output.polylines.len();
                let points: Vec<PolylinePoint> = object
                    .points
                    .iter()
                    .map(|(time, price)| PolylinePoint {
                        index: bar_index_for_time(bars, *time),
                        price: *price,
                    })
                    .collect();
                output.polylines.push(PolylineOutput {
                    id,
                    points,
                    closed: matches!(object.object_type, 21 | 22),
                    line_color: Some(color),
                    fill_color: None,
                    style,
                    width,
                    curved: false,
                    time_anchored: false,
                    force_overlay: false,
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
fn byte_position(source: &str, byte: usize) -> SourcePosition {
    let byte = byte.min(source.len());
    let prefix = source.get(..byte).unwrap_or("");
    let line = 1 + prefix.bytes().filter(|b| *b == b'\n').count();
    let column = prefix
        .rsplit('\n')
        .next()
        .map_or(1, |line| line.chars().count() + 1);
    SourcePosition::new(line, column, prefix.encode_utf16().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mql_colors_convert_to_rgba() {
        assert_eq!(mql_color(0x0000FF), 0xFF0000FF);
        assert_eq!(mql_color(0x00FFFF), 0xFFFF00FF);
        assert_eq!(mql_color(0xFF0000), 0x0000FFFF);
    }

    fn hourly(count: usize) -> Vec<Kline> {
        (0..count)
            .map(|index| {
                let close = 100.0 + index as f64;
                Kline {
                    open_time: index as i64 * 3_600_000,
                    close_time: (index as i64 + 1) * 3_600_000 - 1,
                    open: close - 1.0,
                    high: close + 1.0,
                    low: close - 2.0,
                    close,
                    volume: 10.0,
                }
            })
            .collect()
    }

    const SIMPLE: &str = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
#property indicator_type1 DRAW_LINE
#property indicator_color1 clrRed
input int Period = 3;
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    for(int i = (prev_calculated > 0 ? prev_calculated - 1 : 0); i < rates_total; i++)
        Out[i] = close[i];
    ObjectDelete(0, "Level");
    ObjectCreate(0, "Level", OBJ_HLINE, 0, 0, 105.0);
    Print("bars=", rates_total, " period=", Period);
    return rates_total;
}
"#;

    #[test]
    fn an_mql_indicator_runs_on_bars_and_maps_plots_objects_and_logs() {
        let bars = hourly(30);
        let symbol = SymbolInfo {
            ticker: "TEST".into(),
            min_tick: Some(0.0001),
            ..SymbolInfo::default()
        };
        let series = Series {
            symbol: symbol.clone(),
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let chart = ChartFrame {
            bars: &bars,
            series: series.clone(),
            theme: ChartTheme::DARK,
            visible_range: None,
        };
        let instance =
            PineInstance::new_with_language(1, None, "Simple", SIMPLE, ScriptLanguage::Mql5);
        let mut runs = ChartRuns::default();
        let ctx = egui::Context::default();
        crate::service::work_queue::wait_until("the MQL indicator never drew", || {
            let outputs = runs.update(&ctx, &chart, std::slice::from_ref(&instance));
            if let Some((output, _, _)) = outputs.last()
                && output.plots.len() == 1
                && !output.hlines.is_empty()
            {
                assert_eq!(output.plots[0].values.len(), 30);
                assert_eq!(output.plots[0].values[29], Some(129.0));
                assert!(output.hlines.iter().any(|line| line.value == 105.0));
                assert!(runs.status(1).is_some());
                let logs = runs.logs(1).unwrap();
                let messages: Vec<_> = logs
                    .history
                    .buffer()
                    .iter()
                    .map(|e| e.message.clone())
                    .collect();
                assert!(
                    messages.iter().any(|m| m.contains("bars=30")),
                    "{messages:?}"
                );
                assert!(
                    messages.iter().any(|m| m.contains("period=3")),
                    "{messages:?}"
                );
                return true;
            }
            false
        });
    }

    #[test]
    fn a_live_tick_recomputes_the_last_bar_and_keeps_the_history() {
        let bars = hourly(30);
        let symbol = SymbolInfo {
            ticker: "TEST".into(),
            min_tick: Some(0.0001),
            ..SymbolInfo::default()
        };
        let series = Series {
            symbol: symbol.clone(),
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let instance =
            PineInstance::new_with_language(1, None, "Simple", SIMPLE, ScriptLanguage::Mql5);
        let mut runs = ChartRuns::default();
        let ctx = egui::Context::default();
        let draw = |runs: &mut ChartRuns, bars: &[Kline]| {
            let chart = ChartFrame {
                bars,
                series: series.clone(),
                theme: ChartTheme::DARK,
                visible_range: None,
            };
            runs.update(&ctx, &chart, std::slice::from_ref(&instance))
                .pop()
                .map(|(output, ..)| output)
        };
        crate::service::work_queue::wait_until("first MQL draw", || {
            draw(&mut runs, &bars).is_some_and(|output| {
                output
                    .plots
                    .first()
                    .is_some_and(|p| p.values[29] == Some(129.0))
            })
        });
        let mut changed = bars.clone();
        for tick in 0..25 {
            let price = 140.0 + tick as f64;
            changed[29].close = price;
            changed[29].high = price + 1.0;
            crate::service::work_queue::wait_until("live tick redraw", || {
                draw(&mut runs, &changed).is_some_and(|output| {
                    output
                        .plots
                        .first()
                        .is_some_and(|p| p.values[29] == Some(price))
                })
            });
        }
        let output = draw(&mut runs, &changed).expect("output");
        assert_eq!(output.plots[0].values.len(), 30);
        assert_eq!(output.plots[0].values[0], Some(100.0));
        assert_eq!(output.plots[0].values[28], Some(128.0));
        assert_eq!(output.plots[0].values[29], Some(164.0));
    }

    #[test]
    fn pine_and_mql5_sma_agree_on_five_hundred_bars() {
        use crate::host::pine::chart::ChartRuns as PineChartRuns;

        let bars = hourly(500);
        let series = Series {
            symbol: SymbolInfo {
                ticker: "TEST".into(),
                min_tick: Some(0.0001),
                ..SymbolInfo::default()
            },
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let chart = ChartFrame {
            bars: &bars,
            series,
            theme: ChartTheme::DARK,
            visible_range: None,
        };
        let mql_source = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
input int Period = 14;
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    if(rates_total < Period) return(0);
    int start = prev_calculated > 0 ? prev_calculated - 1 : Period - 1;
    for(int i = start; i < rates_total; i++)
    {
        double sum = 0.0;
        for(int k = 0; k < Period; k++) sum += close[i - k];
        Out[i] = sum / Period;
    }
    return(rates_total);
}
"#;
        let mql_instance =
            PineInstance::new_with_language(1, None, "MQL SMA", mql_source, ScriptLanguage::Mql5);
        let pine_instance = PineInstance::new(
            2,
            None,
            "Pine SMA",
            "//@version=6\nindicator(\"Pine SMA\", overlay=true)\nlength = input.int(14, \"Length\")\nplot(ta.sma(close, length))\n",
        );
        let mut mql = ChartRuns::default();
        let mut pine = PineChartRuns::default();
        let ctx = egui::Context::default();
        crate::service::work_queue::wait_until("Pine and MQL5 parity", || {
            let mql = mql
                .update(&ctx, &chart, std::slice::from_ref(&mql_instance))
                .pop()
                .and_then(|(output, ..)| output.plots.first()?.values.last().copied().flatten());
            let pine = pine
                .update(&ctx, &chart, std::slice::from_ref(&pine_instance))
                .pop()
                .and_then(|(output, ..)| output.plots.first()?.values.last().copied().flatten());
            if let (Some(mql), Some(pine)) = (mql, pine) {
                assert!((mql - pine).abs() < 1e-9, "MQL5 {mql} vs Pine {pine}");
                return true;
            }
            false
        });
    }

    #[test]
    fn instantiating_an_input_overrides_the_declared_default() {
        let mut bars = hourly(10);
        let changed = SIMPLE.replace("input int Period = 3;", "input int Period = 7;");
        let mut instance =
            PineInstance::new_with_language(1, None, "Simple", &changed, ScriptLanguage::Mql5);
        let mut inputs = HashMap::new();
        inputs.insert(
            "Period".to_owned(),
            degenview_pine::compiler::program::InputValue::Int(9),
        );
        instance.set_input_values(&inputs);
        let symbol = SymbolInfo::default();
        let series = Series {
            symbol,
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let chart = ChartFrame {
            bars: &bars,
            series,
            theme: ChartTheme::DARK,
            visible_range: None,
        };
        let mut runs = ChartRuns::default();
        let ctx = egui::Context::default();
        crate::service::work_queue::wait_until("input MQL draw", || {
            runs.update(&ctx, &chart, std::slice::from_ref(&instance))
                .last()
                .is_some()
                && runs.logs(1).is_some_and(|logs| {
                    logs.history
                        .buffer()
                        .iter()
                        .any(|e| e.message.contains("period=9"))
                })
        });
        bars.clear();
    }

    #[test]
    fn plot_styles_and_visibility_override_the_mql_output() {
        let bars = hourly(20);
        let series = Series {
            symbol: SymbolInfo::default(),
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let chart = ChartFrame {
            bars: &bars,
            series,
            theme: ChartTheme::DARK,
            visible_range: None,
        };
        let mut instance =
            PineInstance::new_with_language(1, None, "Simple", SIMPLE, ScriptLanguage::Mql5);
        let mut runs = ChartRuns::default();
        let ctx = egui::Context::default();
        crate::service::work_queue::wait_until("MQL style output", || {
            runs.update(&ctx, &chart, std::slice::from_ref(&instance))
                .last()
                .is_some()
        });
        let rows = runs.style_rows(1).expect("style rows");
        assert!(
            rows.iter().any(|row| {
                row.kind == degenview_pine::outputs::style_overrides::StyleKind::Plot
            })
        );
        instance
            .style_overrides
            .insert("plot.0.color".into(), "FF00FFFF".into());
        instance
            .style_overrides
            .insert("plot.0.visible".into(), "false".into());
        runs.update(&ctx, &chart, std::slice::from_ref(&instance));
        let styled = runs.styled_for_tests(1).expect("styled output");
        assert_eq!(styled.plots[0].color, 0xFF00FFFF);
        assert_eq!(
            styled.plots[0].display & degenview_pine::outputs::DISPLAY_PANE,
            0
        );
    }

    #[test]
    fn icustom_runs_a_saved_indicator_snapshot_supplied_by_the_chart() {
        let helper = r#"
#include "HelperMath.mqh"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    for(int i = 0; i < rates_total; i++) Out[i] = TimesTwo(close[i]);
    return rates_total;
}
"#;
        let helper_math = "double TimesTwo(double value) { return value * 2.0; }\n";
        let main = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    int handle = iCustom("TEST", PERIOD_H1, "Helper");
    if(handle == INVALID_HANDLE) { Out[0] = -1.0; return rates_total; }
    double vals[];
    int n = CopyBuffer(handle, 0, 0, 5, vals);
    Out[0] = n > 0 ? vals[0] : -2.0;
    return rates_total;
}
"#;
        let bars = hourly(10);
        let series = Series {
            symbol: SymbolInfo {
                ticker: "TEST".into(),
                min_tick: Some(0.0001),
                ..SymbolInfo::default()
            },
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let chart = ChartFrame {
            bars: &bars,
            series,
            theme: ChartTheme::DARK,
            visible_range: None,
        };
        let instance =
            PineInstance::new_with_language(1, None, "Custom", main, ScriptLanguage::Mql5);
        let sources = HashMap::from([("Helper".to_owned(), helper.to_owned())]);
        let files = HashMap::from([("HelperMath.mqh".to_owned(), helper_math.to_owned())]);
        let mut runs = ChartRuns::default();
        let ctx = egui::Context::default();
        crate::service::work_queue::wait_until("MQL iCustom run", || {
            let outputs = runs.update_with_sources(
                &ctx,
                &chart,
                std::slice::from_ref(&instance),
                &sources,
                &files,
            );
            outputs.last().is_some_and(|(output, _, _)| {
                output
                    .plots
                    .first()
                    .is_some_and(|plot| plot.values.first().copied().flatten() == Some(2.0 * 105.0))
            })
        });
    }

    #[test]
    fn top_level_includes_resolve_saved_library_files() {
        let source = r#"
#include "ChartMath.mqh"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    for(int i = 0; i < rates_total; i++) Out[i] = TimesThree(close[i]);
    return rates_total;
}
"#;
        let bars = hourly(10);
        let series = Series {
            symbol: SymbolInfo {
                ticker: "TEST".into(),
                min_tick: Some(0.0001),
                ..SymbolInfo::default()
            },
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let chart = ChartFrame {
            bars: &bars,
            series,
            theme: ChartTheme::DARK,
            visible_range: None,
        };
        let instance =
            PineInstance::new_with_language(1, None, "Included", source, ScriptLanguage::Mql5);
        let files = HashMap::from([(
            "ChartMath.mqh".to_owned(),
            "double TimesThree(double value) { return value * 3.0; }\n".to_owned(),
        )]);
        let mut runs = ChartRuns::default();
        let ctx = egui::Context::default();
        crate::service::work_queue::wait_until("MQL include run", || {
            let outputs = runs.update_with_sources(
                &ctx,
                &chart,
                std::slice::from_ref(&instance),
                &HashMap::new(),
                &files,
            );
            outputs.last().is_some_and(|(output, _, _)| {
                let values = &output.plots.first().expect("plot").values;
                values.first().copied().flatten() == Some(300.0)
                    && values.last().copied().flatten() == Some(327.0)
            })
        });
    }

    #[test]
    fn included_runtime_errors_point_at_the_include_line() {
        let source = r#"
#include "Runtime.mqh"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    Out[0] = Faulty(rates_total);
    return rates_total;
}
"#;
        let bars = hourly(10);
        let series = Series {
            symbol: SymbolInfo {
                ticker: "TEST".into(),
                min_tick: Some(0.0001),
                ..SymbolInfo::default()
            },
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let chart = ChartFrame {
            bars: &bars,
            series,
            theme: ChartTheme::DARK,
            visible_range: None,
        };
        let instance =
            PineInstance::new_with_language(1, None, "Broken", source, ScriptLanguage::Mql5);
        let files = HashMap::from([(
            "Runtime.mqh".to_owned(),
            "int Faulty(int value) { return value / 0; }\n".to_owned(),
        )]);
        let mut runs = ChartRuns::default();
        let ctx = egui::Context::default();
        crate::service::work_queue::wait_until("MQL include error", || {
            runs.update_with_sources(
                &ctx,
                &chart,
                std::slice::from_ref(&instance),
                &HashMap::new(),
                &files,
            );
            runs.error(1).is_some()
        });
        let error = runs.error(1).expect("runtime error");
        assert!(
            error.message.starts_with("Runtime.mqh:1:"),
            "{}",
            error.message
        );
        assert_eq!(error.range.start.line, 2);
    }

    #[test]
    fn diagnostic_positions_are_one_based() {
        let position = byte_position("abc\ndef", 5);
        assert_eq!((position.line, position.column), (2, 2));
    }

    fn output_for_test(source: &str, bars: &[Kline]) -> VisualOutput {
        let series = Series {
            symbol: SymbolInfo::default(),
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let chart = ChartFrame {
            bars,
            series,
            theme: ChartTheme::DARK,
            visible_range: None,
        };
        let instance =
            PineInstance::new_with_language(1, None, "Test", source, ScriptLanguage::Mql5);
        let mut runs = ChartRuns::default();
        let ctx = egui::Context::default();
        let mut output = None;
        crate::service::work_queue::wait_until("the MQL test output never arrived", || {
            let produced = runs
                .update(&ctx, &chart, std::slice::from_ref(&instance))
                .pop()
                .map(|(output, ..)| (*output).clone());
            if let Some(produced) = produced
                && runs.status(1).is_some()
            {
                output = Some(produced);
                return true;
            }
            false
        });
        output.expect("an output")
    }

    #[test]
    fn color_index_buffers_select_the_plot_palette() {
        const SOURCE: &str = r#"
#property indicator_chart_window
#property indicator_buffers 2
#property indicator_plots 1
#property indicator_type1 DRAW_COLOR_LINE
#property indicator_color1 clrRed, clrLime
double Line[];
double Color[];
int OnInit() { SetIndexBuffer(0, Line, INDICATOR_DATA); SetIndexBuffer(1, Color, INDICATOR_COLOR_INDEX); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    for(int i = 0; i < rates_total; i++) { Line[i] = close[i]; Color[i] = i % 2; }
    return rates_total;
}
"#;
        let output = output_for_test(SOURCE, &hourly(20));
        let colors = &output.plots[0].colors;
        assert_eq!(colors.len(), 20);
        assert_eq!(colors[0], Some(0xFF0000FF));
        assert_eq!(colors[1], Some(0x00FF00FF));
        assert_eq!(colors[2], Some(0xFF0000FF));
    }

    #[test]
    fn arrow_plot_codes_choose_the_marker_direction() {
        const SOURCE: &str = r#"
#property indicator_chart_window
#property indicator_buffers 2
#property indicator_plots 2
#property indicator_type1 DRAW_ARROW
#property indicator_color1 clrRed
#property indicator_type2 DRAW_ARROW
#property indicator_color2 clrLime
double Up[];
double Down[];
int OnInit()
{
    SetIndexBuffer(0, Up, INDICATOR_DATA);
    SetIndexBuffer(1, Down, INDICATOR_DATA);
    PlotIndexSetInteger(0, PLOT_ARROW, 217);
    PlotIndexSetInteger(0, PLOT_ARROW_SHIFT, -10);
    PlotIndexSetInteger(1, PLOT_ARROW, 218);
    PlotIndexSetInteger(1, PLOT_ARROW_SHIFT, 10);
    return INIT_SUCCEEDED;
}
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    for(int i = 0; i < rates_total; i++) { Up[i] = (i == 0 ? 0.0 : high[i]); Down[i] = (i == 1 ? 0.0 : low[i]); }
    return rates_total;
}
"#;
        let output = output_for_test(SOURCE, &hourly(20));
        assert_eq!(output.markers.len(), 2);
        assert_eq!(output.markers[0].style, MarkerShape::TriangleUp);
        assert_eq!(output.markers[1].style, MarkerShape::TriangleDown);
        assert_eq!(output.markers[0].size, Size::Tiny);
        assert_eq!(output.markers[0].offset_px, -10.0);
        assert_eq!(output.markers[1].offset_px, 10.0);
        assert!(
            !output.markers[0].values[0],
            "0 is an empty DRAW_ARROW value"
        );
        assert!(output.markers[0].values[1]);
        assert!(output.markers[1].values[0]);
        assert!(
            !output.markers[1].values[1],
            "0 is an empty DRAW_ARROW value"
        );
    }

    #[test]
    fn declared_indicator_bounds_stay_on_the_output() {
        const SOURCE: &str = r#"
#property indicator_separate_window
#property indicator_minimum -100
#property indicator_maximum 100
#property indicator_buffers 1
#property indicator_plots 1
#property indicator_type1 DRAW_LINE
#property indicator_color1 clrWhite
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    for(int i = 0; i < rates_total; i++) Out[i] = (i % 2 == 0) ? 60.0 : -60.0;
    return rates_total;
}
"#;
        let output = output_for_test(SOURCE, &hourly(20));
        assert_eq!(output.declared_bounds, Some((-100.0, 100.0)));
    }

    #[test]
    fn mql_history_is_capped_to_the_newest_thousand_bars() {
        const SOURCE: &str = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
#property indicator_type1 DRAW_LINE
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    Print("bars=", rates_total);
    for(int i = 0; i < rates_total; i++) Out[i] = close[i];
    return rates_total;
}
"#;
        let bars = hourly(1500);
        let series = Series {
            symbol: SymbolInfo::default(),
            timeframe: Some(Timeframe::HOUR_1),
            construction: None,
            bar_seconds: None,
        };
        let chart = ChartFrame {
            bars: &bars,
            series,
            theme: ChartTheme::DARK,
            visible_range: None,
        };
        let instance =
            PineInstance::new_with_language(1, None, "Count", SOURCE, ScriptLanguage::Mql5);
        let mut runs = ChartRuns::default();
        let ctx = egui::Context::default();
        crate::service::work_queue::wait_until("the capped MQL run never finished", || {
            runs.update(&ctx, &chart, std::slice::from_ref(&instance));
            runs.logs(1).is_some_and(|logs| {
                logs.history
                    .buffer()
                    .iter()
                    .any(|event| event.message == "bars=1000")
            })
        });
        let (output, _, _) = runs
            .update(&ctx, &chart, std::slice::from_ref(&instance))
            .pop()
            .expect("output");
        assert_eq!(output.bar_count, 1500);
        assert_eq!(output.plots[0].values.len(), 1500);
        assert_eq!(output.plots[0].values[499], None);
        assert_eq!(output.plots[0].values[500], Some(bars[500].close));
        assert_eq!(output.plots[0].values[1499], Some(bars[1499].close));
    }

    #[test]
    fn screen_anchored_label_does_not_stretch_the_price_axis() {
        const SOURCE: &str = r#"
#property indicator_chart_window
#property indicator_plots 0
int OnInit()
{
    ObjectCreate(0, "Spread", OBJ_LABEL, 0, 0, 0);
    ObjectSetInteger(0, "Spread", OBJPROP_YDISTANCE, 130);
    ObjectSetInteger(0, "Spread", OBJPROP_XDISTANCE, 10);
    ObjectSetString(0, "Spread", OBJPROP_TEXT, "Spread: 3 points");
    ObjectSetInteger(0, "Spread", OBJPROP_COLOR, clrRed);
    return INIT_SUCCEEDED;
}
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    return rates_total;
}
"#;
        let output = output_for_test(SOURCE, &hourly(20));
        assert_eq!(output.labels.len(), 1);
        assert_eq!(output.labels[0].text, "Spread: 3 points");
        assert_eq!(output.labels[0].yloc, YLocation::AboveBar);
        assert_eq!(output.labels[0].y, 0.0);
    }

    fn other_timeframe_config() -> WorkerConfig {
        let files = HashMap::from([(
            "Deps.mqh".to_owned(),
            "int h = iMA(_Symbol, PERIOD_H4, 14, 0, MODE_EMA, PRICE_CLOSE);\n".to_owned(),
        )]);
        WorkerConfig {
            source: "#include \"Deps.mqh\"\nint a = iMA(_Symbol, PERIOD_M15, 14, 0, MODE_EMA, PRICE_CLOSE);\nint b = iMA(_Symbol, PERIOD_CURRENT, 14, 0, MODE_EMA, PRICE_CLOSE);\n".to_owned(),
            inputs: HashMap::from([("TF".to_owned(), InputValue::Int(16_388))]),
            symbol: SymbolInfo {
                ticker: "BTCUSDT".into(),
                ticker_id: "BINANCE:BTCUSDT".into(),
                ..SymbolInfo::default()
            },
            timeframe: Some(Timeframe::HOUR_1),
            bar_seconds: None,
            theme: ChartTheme::DARK,
            custom_sources: Arc::default(),
            custom_files: Arc::new(files),
        }
    }

    #[test]
    fn other_timeframes_are_collected_from_source_includes_and_inputs() {
        let config = other_timeframe_config();
        assert_eq!(
            requested_timeframes(&config),
            vec![(15, Timeframe::MINUTE_15), (16_388, Timeframe::HOUR_4)]
        );
        assert_eq!(source_of_symbol(&config.symbol), Some(DataSource::Binance));
    }

    #[test]
    fn other_timeframe_fetch_fills_the_chart_host() {
        let config = other_timeframe_config();
        let mut other = OtherTimeframes::new(&config);
        let mut calls = Vec::new();
        other.refresh_with(|source, symbol, timeframe, limit| {
            calls.push((source, symbol.to_owned(), timeframe, limit));
            Ok(vec![Kline {
                open_time: 0,
                close_time: timeframe.nominal_ms() - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: timeframe.nominal_ms() as f64,
                volume: 1.0,
            }])
        });
        assert_eq!(
            calls,
            vec![
                (
                    DataSource::Binance,
                    "BTCUSDT".to_owned(),
                    Timeframe::MINUTE_15,
                    1_000
                ),
                (
                    DataSource::Binance,
                    "BTCUSDT".to_owned(),
                    Timeframe::HOUR_4,
                    1_000
                ),
            ]
        );
        let request = WorkerRequest {
            generation: 0,
            bars: Arc::new(hourly(2)),
            now_ms: 0,
        };
        let host = MqlHost::new(
            &config,
            &request,
            &Arc::new(AtomicBool::new(false)),
            Arc::clone(&other.bars),
        );
        assert_eq!(
            host.bars("BTCUSDT", 15).map(|bars| bars[0].close),
            Some(Timeframe::MINUTE_15.nominal_ms() as f64)
        );
        assert_eq!(host.bars("BTCUSDT", 16_388).map(<[Bar]>::len), Some(1));
        assert_eq!(host.bars("BTCUSDT", 16_385).map(<[Bar]>::len), Some(2));
        assert!(host.bars("BTCUSDT", 32_769).is_none());
        assert!(host.bars("AAPL", 15).is_none());
    }

    #[test]
    fn filling_plot_uses_both_buffer_colors() {
        const SOURCE: &str = r#"
#property indicator_chart_window
#property indicator_buffers 2
#property indicator_plots 1
#property indicator_type1 DRAW_FILLING
#property indicator_color1 clrRed, clrLime
double A[];
double B[];
int OnInit() { SetIndexBuffer(0, A, INDICATOR_DATA); SetIndexBuffer(1, B, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    for(int i = 0; i < rates_total; i++) { B[i] = 0.0; A[i] = (i % 2 == 0) ? 1.0 : -1.0; }
    return rates_total;
}
"#;
        let output = output_for_test(SOURCE, &hourly(20));
        let colors = &output.fills[0].colors;
        assert_eq!(colors[0], Some(0xFF0000FF));
        assert_eq!(colors[1], Some(0x00FF00FF));
        assert_eq!(colors[2], Some(0xFF0000FF));
    }
}
