//! The compiled program and the script's declaration, inputs, bar events, symbol facts, theme
//! and visual output, ported from `Pine/Model/*` + `PineCompiledProgram`.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::builtins::alert::call::{AlertCapabilities, call_sites};
use crate::outputs::{
    ArrowOutput, BoxOutput, CandleOutput, ColorOutput, DISPLAY_PANE, FillAnchors, FillOutput,
    HorizontalLine, LabelOutput, LineOutput, LinefillOutput, MarkerOutput, PlotOutput,
    PolylineOutput, TableOutput,
};
use crate::runtime::state::AlertEvent;
use crate::strategy::{StrategyReport, StrategySettings};
use crate::syntax::ast::{Expression, Statement};
use crate::{Diagnostic, ValueType};
use degenview_alert_core::PineAlertSignalKind;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Calendar;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ScriptType {
    #[default]
    Indicator,
    Strategy,
    Library,
}

impl ScriptType {}

#[derive(Clone, Debug, PartialEq)]
pub enum InputValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Color(u32),
    Source(String),
}

impl InputValue {
    /// The value as an input of type `kind` holds it: a whole number written for a float input
    /// (`input.price(100)`) is a float.
    pub fn typed(self, kind: ValueType) -> Self {
        match (self, kind) {
            (Self::Int(value), ValueType::Float) => Self::Float(value as f64),
            (value, _) => value,
        }
    }
}

/// What an input is edited with, beyond what its value says: the string inputs of `input.symbol`,
/// `input.timeframe`, `input.session` and `input.text_area` and the float of `input.price` hold the
/// same kinds of value as `input.string` and `input.float` but are not typed the same way.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InputControl {
    #[default]
    Standard,
    Price,
    Symbol,
    Timeframe,
    Session,
    TextArea,
}

/// Why an input cannot hold a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputRefusal {
    WrongType,
    BelowMinimum(f64),
    AboveMaximum(f64),
    NotAnOption,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputDefinition {
    pub id: String,
    pub kind: ValueType,
    pub control: InputControl,
    pub default_value: InputValue,
    pub title: Option<String>,
    pub tooltip: Option<String>,
    pub group: Option<String>,
    pub inline: Option<String>,
    pub confirm: bool,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub step: Option<f64>,
    pub options: Option<Vec<InputValue>>,
    /// What to show for each of `options`, when it differs from the value.
    pub option_titles: Option<Vec<String>>,
    /// `display`: where the value is listed, a `display.*` mask. Unset, it is everywhere, except
    /// a bool and a colour, which are nowhere.
    pub display: u32,
    /// `active`: the condition, on other inputs, under which the user can change this input. None
    /// when it can always be changed.
    pub active: Option<Expression>,
}

impl InputDefinition {
    /// Why the input, as the script declares it now, cannot hold `value`; `None` when it can. A
    /// user's value outlives the code it was chosen for, so a new type, limit or list of options
    /// can rule it out.
    pub fn refusal(&self, value: &InputValue) -> Option<InputRefusal> {
        let value = value.clone().typed(self.kind);
        if std::mem::discriminant(&value) != std::mem::discriminant(&self.default_value) {
            return Some(InputRefusal::WrongType);
        }
        let number = match value {
            InputValue::Int(value) => Some(value as f64),
            InputValue::Float(value) => Some(value),
            _ => None,
        };
        if let Some(number) = number {
            if let Some(min) = self.min_value.filter(|min| number < *min) {
                return Some(InputRefusal::BelowMinimum(min));
            }
            if let Some(max) = self.max_value.filter(|max| number > *max) {
                return Some(InputRefusal::AboveMaximum(max));
            }
        }
        match &self.options {
            Some(options) if !options.contains(&value) => Some(InputRefusal::NotAnOption),
            _ => None,
        }
    }

    /// `value` as the input holds it, or `None` where the input no longer takes it.
    pub fn accept(&self, value: &InputValue) -> Option<InputValue> {
        self.refusal(value)
            .is_none()
            .then(|| value.clone().typed(self.kind))
    }

    /// What the input holds when the user gave it `given`: that value while the input takes it,
    /// else the declared default.
    pub fn held(&self, given: Option<&InputValue>) -> InputValue {
        given
            .and_then(|value| self.accept(value))
            .unwrap_or_else(|| self.default_value.clone().typed(self.kind))
    }

    /// What the settings call the input: its title, or the variable it is declared as.
    pub fn label(&self) -> &str {
        self.title
            .as_deref()
            .unwrap_or_else(|| crate::syntax::rename::display_name(&self.id))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputSchema {
    pub inputs: Vec<InputDefinition>,
}

impl InputSchema {
    /// What input `id` holds while the inputs hold `values`.
    pub fn held(&self, id: &str, values: &HashMap<String, InputValue>) -> Option<InputValue> {
        let input = self.inputs.iter().find(|input| input.id == id)?;
        Some(input.held(values.get(id)))
    }

    /// Whether the user can change `input` while the inputs hold `values` (an input with no entry
    /// holds its default). A greyed-out input still holds its value, and the script reads it.
    pub fn is_active(&self, input: &InputDefinition, values: &HashMap<String, InputValue>) -> bool {
        input
            .active
            .as_ref()
            .is_none_or(|condition| crate::inputs::activity::holds(condition, &self.inputs, values))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeclarationMetadata {
    pub script_type: ScriptType,
    pub pine_version: Option<i64>,
    pub title: String,
    pub short_title: Option<String>,
    pub overlay: bool,
    pub format: Option<String>,
    pub precision: Option<i64>,
    pub max_bars_back: Option<i64>,
    pub max_lines_count: Option<i64>,
    pub max_labels_count: Option<i64>,
    pub max_boxes_count: Option<i64>,
    pub max_polylines_count: Option<i64>,
    /// `behind_chart`: an overlay script's plots and drawings sit behind the candles.
    pub behind_chart: Option<bool>,
    /// `scale = scale.none`: the script's values are fitted to a hidden scale of their own and
    /// leave the price axis alone. Only an overlay has a price axis to leave alone.
    pub scale_none: bool,
    /// Present for `strategy()` scripts.
    pub strategy: Option<StrategySettings>,
}

impl Default for DeclarationMetadata {
    fn default() -> Self {
        Self {
            script_type: ScriptType::Indicator,
            pine_version: None,
            title: String::new(),
            short_title: None,
            overlay: false,
            format: None,
            precision: None,
            max_bars_back: None,
            max_lines_count: None,
            max_labels_count: None,
            max_boxes_count: None,
            max_polylines_count: None,
            behind_chart: None,
            scale_none: false,
            strategy: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BarEvent {
    pub candle: Kline,
    pub phase: BarPhase,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BarPhase {
    Historical,
    RealtimeTick { is_new: bool },
    RealtimeClose { is_new: bool },
}

impl BarPhase {
    /// Whether the bar's values are final.
    pub fn is_confirmed(self) -> bool {
        !matches!(self, Self::RealtimeTick { .. })
    }

    pub fn is_realtime(self) -> bool {
        !matches!(self, Self::Historical)
    }
}

/// Symbol facts a script can read through `syminfo.*`.
#[derive(Clone, Debug, PartialEq)]
pub struct SymbolInfo {
    pub ticker: String,
    pub ticker_id: String,
    pub currency: String,
    pub kind: String,
    /// The asset a pair is priced in terms of (`BTC` of `BTCUSDT`); None when not a pair.
    pub base_currency: Option<String>,
    /// How the chart the script runs on is drawn: `chart.is_*` reads this, and a script on a
    /// price-based chart is fed that chart's constructed bars.
    pub chart: degenview_bars::ChartKind,
    /// Where the market cuts its buckets: a stock's intraday candles follow its session, so a
    /// higher timeframe of it closes where the session does.
    pub grid: degenview_market_core::market::bucket::Grid,
    /// How late the market's prices are published, 0 where they are current: the newest bar is
    /// still filling this long after the clock passed its close.
    pub data_delay_ms: i64,
    /// The smallest step between two prices, where the market says one (`syminfo.mintick`).
    pub min_tick: Option<f64>,
    /// What one point of the price is worth on one unit, in `currency` (`syminfo.pointvalue`).
    pub point_value: f64,
    /// The smallest quantity an order can be for (`syminfo.mincontract`), where it is known.
    pub min_contract: Option<f64>,
    /// Whether a strategy may simulate orders on it.
    pub simulates_orders: bool,
    /// Whether its values can have been published after the times they describe.
    pub point_in_time: bool,
    /// The trading hours are the grid's alone, whatever the kind says: a user's own series.
    pub hours_follow_grid: bool,
}

impl SymbolInfo {
    /// The facts of `symbol` at `source` over the hours of `session`, on a chart of plain candles.
    pub fn of_market(
        source: degenview_market_core::DataSource,
        symbol: &str,
        session: degenview_market_core::market::session::SessionMode,
    ) -> Self {
        Self {
            ticker: symbol.to_owned(),
            ticker_id: format!("{}:{}", source.watchlist_slug(), symbol),
            currency: source.price_currency(symbol),
            kind: source.syminfo_kind(symbol).to_owned(),
            grid: source.session_grid(symbol, session),
            data_delay_ms: source
                .bars_delay(symbol, session)
                .map_or(0, |delay| delay.as_millis() as i64),
            min_tick: source.min_tick(symbol),
            point_value: source.point_value(symbol),
            min_contract: source.min_contract(symbol),
            simulates_orders: source.simulates_orders(symbol),
            point_in_time: source.is_point_in_time(symbol),
            hours_follow_grid: source == degenview_market_core::DataSource::Custom,
            ..Self::default()
        }
    }

    /// Where the market cuts the chart's bars; `None` for a price-based chart.
    pub fn bar_grid(&self) -> Option<degenview_market_core::market::bucket::Grid> {
        // A price-based chart's bars are not the market's: its calendar says nothing of them.
        (!self.chart.is_price_based()).then_some(self.grid)
    }

    /// The market time the data arriving at `now_ms` has reached: what "has this bar closed?" is
    /// asked of. `timenow` and log times stay the clock's.
    pub fn market_time_ms(&self, now_ms: i64) -> i64 {
        now_ms.saturating_sub(self.data_delay_ms)
    }
}

impl Default for SymbolInfo {
    fn default() -> Self {
        Self {
            ticker: String::new(),
            ticker_id: String::new(),
            currency: "USD".to_owned(),
            kind: "crypto".to_owned(),
            base_currency: None,
            chart: degenview_bars::ChartKind::Standard,
            grid: degenview_market_core::market::bucket::Grid::Utc,
            data_delay_ms: 0,
            min_tick: None,
            point_value: 1.0,
            min_contract: None,
            simulates_orders: true,
            point_in_time: false,
            hours_follow_grid: false,
        }
    }
}

/// `chart.fg_color` / `chart.bg_color`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ChartTheme {
    pub foreground: u32,
    pub background: u32,
}

impl ChartTheme {
    pub const DARK: Self = Self {
        foreground: 0xd1d4_dcff,
        background: 0x1317_22ff,
    };
    pub const LIGHT: Self = Self {
        foreground: 0x1317_22ff,
        background: 0xffff_ffff,
    };
}

impl Default for ChartTheme {
    fn default() -> Self {
        Self::DARK
    }
}

/// The rendered output of one full script run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VisualOutput {
    pub overlay: bool,
    /// Number of bars the script ran over.
    pub bar_count: usize,
    /// The calendar those bars follow, by which a time in the output is shown; `None` on a
    /// price-based chart.
    pub calendar: Option<Calendar>,
    pub plots: Vec<PlotOutput>,
    pub hlines: Vec<HorizontalLine>,
    pub markers: Vec<MarkerOutput>,
    pub arrows: Vec<ArrowOutput>,
    pub backgrounds: Vec<ColorOutput>,
    pub bar_colors: Vec<ColorOutput>,
    pub fills: Vec<FillOutput>,
    pub lines: Vec<LineOutput>,
    pub labels: Vec<LabelOutput>,
    pub boxes: Vec<BoxOutput>,
    pub linefills: Vec<LinefillOutput>,
    pub polylines: Vec<PolylineOutput>,
    pub tables: Vec<TableOutput>,
    pub candles: Vec<CandleOutput>,
    pub alerts: Vec<AlertEvent>,
    pub strategy: Option<StrategyReport>,
    /// `behind_chart` of an overlay script.
    pub behind_chart: bool,
    /// `scale = scale.none` of an overlay script: its values have a hidden scale of their own and
    /// are no part of the price axis.
    pub scale_none: bool,
    /// `format` and `precision` of the declaration: how the script's pane and legend write its
    /// numbers.
    pub format: Option<String>,
    pub precision: Option<i64>,
}

impl VisualOutput {
    /// Indexes what lies past the view of each `fillgaps` fill (see
    /// [`fill_gaps`](crate::outputs::fill_gaps)), so drawing it does not look through the
    /// bars again on every frame. Done on the output as it is drawn: after the style choices
    /// and the chart's bars have been laid on it.
    pub fn index_fill_gaps(mut self) -> Self {
        let plots = &self.plots;
        for fill in self.fills.iter_mut().filter(|fill| fill.fill_gaps) {
            let FillAnchors::Plots(a, b) = fill.anchors else {
                continue;
            };
            let plot = |id| plots.iter().find(|plot| plot.id == id);
            if let (Some(a), Some(b)) = (plot(a), plot(b)) {
                fill.gap_index = Some(std::sync::Arc::new(fill.index_gaps(&a.values, &b.values)));
            }
        }
        self
    }

    /// Where the script draws (its own pane or the main chart, behind the candles or over them)
    /// and nothing it drew: what stands in for its output while a run over other bars is going.
    pub fn placement(&self) -> Self {
        Self {
            overlay: self.overlay,
            behind_chart: self.behind_chart,
            scale_none: self.scale_none,
            format: self.format.clone(),
            precision: self.precision,
            ..Self::default()
        }
    }

    /// Whether the script's values are prices on the chart's own scale: an overlay, and not one
    /// on a hidden scale (`scale.none`). `force_overlay` sends values there from anywhere else.
    pub fn on_price_scale(&self) -> bool {
        self.overlay && !self.scale_none
    }

    /// Whether a script with a scale of its own (its pane, or `scale.none`) asked
    /// (`force_overlay`) for some of its plots, markers, candles or drawings to be drawn on the
    /// main chart's price scale.
    pub fn has_forced_overlay(&self) -> bool {
        self.plots.iter().any(|plot| plot.force_overlay)
            || self.markers.iter().any(|marker| marker.force_overlay)
            || self.arrows.iter().any(|arrow| arrow.force_overlay)
            || self.candles.iter().any(|candle| candle.force_overlay)
            || self.lines.iter().any(|line| line.force_overlay)
            || self.labels.iter().any(|label| label.force_overlay)
            || self.boxes.iter().any(|boxed| boxed.force_overlay)
            || self.tables.iter().any(|table| table.force_overlay)
            || self.polylines.iter().any(|polyline| polyline.force_overlay)
    }

    /// Splits a pane script's output in two: what stays in its pane, and what it forced onto the
    /// main chart. A forced plot stays in the pane output with its display cleared, so a
    /// `fill()` between a forced plot and a pane plot still finds it; a `fill()` between two
    /// forced plots goes to the main chart with them, where their prices are on scale. Forced
    /// lines, labels, boxes, tables and polylines move to the main chart and leave the pane (a
    /// drawing has no display bit, and one left behind would stretch the pane's scale and catch
    /// its hover); a linefill goes with its lines when both are forced, else it stays in the pane,
    /// where it is not drawn because one of its lines is gone. Each side keeps the script's own
    /// identities, so style overrides and rows still match.
    pub fn split_forced_overlay(&self) -> (Self, Self) {
        let mut pane = self.clone();
        let mut forced = Self {
            overlay: true,
            bar_count: self.bar_count,
            behind_chart: self.behind_chart,
            ..Self::default()
        };
        for plot in &mut pane.plots {
            if plot.force_overlay {
                forced.plots.push(plot.clone());
                // Left only as a `fill()` anchor: shown nowhere, the data window included.
                plot.display = 0;
            }
        }
        for marker in &mut pane.markers {
            if marker.force_overlay {
                forced.markers.push(marker.clone());
                marker.display &= !DISPLAY_PANE;
            }
        }
        for arrow in &mut pane.arrows {
            if arrow.force_overlay {
                forced.arrows.push(arrow.clone());
                arrow.display &= !DISPLAY_PANE;
            }
        }
        for candle in &mut pane.candles {
            if candle.force_overlay {
                forced.candles.push(candle.clone());
                candle.display &= !DISPLAY_PANE;
            }
        }
        let is_forced = |id: usize| forced.plots.iter().any(|plot| plot.id == id);
        let (on_chart, in_pane) = pane.fills.into_iter().partition(|fill| match fill.anchors {
            FillAnchors::Plots(a, b) => is_forced(a) && is_forced(b),
            // `hline` has no `force_overlay`: its fill stays with it.
            FillAnchors::Hlines(..) => false,
        });
        pane.fills = in_pane;
        forced.fills = on_chart;
        (forced.lines, pane.lines) = pane.lines.into_iter().partition(|line| line.force_overlay);
        (forced.labels, pane.labels) = pane
            .labels
            .into_iter()
            .partition(|label| label.force_overlay);
        (forced.boxes, pane.boxes) = pane
            .boxes
            .into_iter()
            .partition(|boxed| boxed.force_overlay);
        (forced.tables, pane.tables) = pane
            .tables
            .into_iter()
            .partition(|table| table.force_overlay);
        (forced.polylines, pane.polylines) = pane
            .polylines
            .into_iter()
            .partition(|polyline| polyline.force_overlay);
        let line_is_forced = |id: usize| forced.lines.iter().any(|line| line.id == id);
        (forced.linefills, pane.linefills) = pane
            .linefills
            .into_iter()
            .partition(|fill| line_is_forced(fill.line1) && line_is_forced(fill.line2));
        (pane, forced)
    }
}

#[derive(Clone, Debug)]
pub struct Import {
    pub path: String,
    pub alias: String,
    pub library: Option<Box<CompiledProgram>>,
}

/// Where a statement ends. Statement ranges are anchored at their first token, so a block's extent
/// is only known from here. Keyed by the UTF-16 offset the statement starts at.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StatementEnd {
    pub offset: usize,
    pub end: crate::SourcePosition,
}

/// What a call of a builtin function's name that is not (only) the builtin's may run.
#[derive(Clone, Debug, PartialEq)]
pub struct Overload {
    /// The declarations the type checker found the call can mean, each by the source offset where
    /// it starts: the ones above the call, in the program that holds it.
    pub declarations: Vec<usize>,
    /// Whether the builtin takes the call when the values fit none of them.
    pub or_builtin: bool,
}

#[derive(Clone, Debug)]
pub struct CompiledProgram {
    pub source: String,
    pub statements: Vec<Statement>,
    pub declaration: DeclarationMetadata,
    pub input_schema: InputSchema,
    /// The `input.*` calls of the schema: call-site number to the id of the input each declares.
    pub input_sites: HashMap<usize, String>,
    pub diagnostics: Vec<Diagnostic>,
    /// Names declared with `method`, which `value.name(…)` resolves ahead of builtins.
    pub method_names: HashSet<String>,
    /// The function or method each call site was resolved to at compile time: call-site number to
    /// position among the top-level functions. A call the checker could not settle is absent.
    pub resolutions: HashMap<usize, usize>,
    /// The calls that functions of a builtin's name take (`check::builtin_overloads`), by
    /// call-site number. Shared, so that a run can hold one while it changes the session.
    pub overload_calls: HashMap<usize, std::sync::Arc<Overload>>,
    /// The `fill()` call sites whose colours are all `const`.
    pub constant_fills: HashSet<usize>,
    /// The `nz()` call sites that give an int: an `na` has no type at run time, so what they give
    /// where there is nothing to give it from is decided here.
    pub int_nz: HashSet<usize>,
    /// What each `request.security` call of the script gives before its expression has a value, by
    /// call-site number (see [`Blank`](crate::syntax::ast::Blank)).
    pub request_blanks: HashMap<usize, crate::syntax::ast::Blank>,
    /// Names a library declares with `export`.
    pub exported_names: HashSet<String>,
    /// The libraries this script imports, with the compiled program of each that was found.
    pub imports: Vec<Import>,
    /// Where each statement ends, sorted by start offset.
    pub statement_ends: Vec<StatementEnd>,
}

impl CompiledProgram {
    pub fn is_valid(&self) -> bool {
        !self
            .diagnostics
            .iter()
            .any(|d| d.severity == crate::DiagnosticSeverity::Error)
    }

    /// The signals the user can choose after compiling this source with its libraries.
    pub fn alert_capabilities(&self) -> AlertCapabilities {
        if !self.is_valid() {
            return AlertCapabilities::default();
        }
        let sites = call_sites(&self.statements);
        let mut result = AlertCapabilities {
            has_alert_calls: sites
                .iter()
                .any(|site| site.kind() == PineAlertSignalKind::AlertCall),
            has_legacy_signals: !sites.is_empty(),
            strategy_order_fills_unavailable: self.declaration.script_type == ScriptType::Strategy,
            ..AlertCapabilities::default()
        };
        if self.declaration.script_type == ScriptType::Indicator {
            result.conditions = sites
                .into_iter()
                .filter(|site| site.kind() == PineAlertSignalKind::Condition)
                .collect();
        }
        for library in self
            .imports
            .iter()
            .filter_map(|import| import.library.as_deref())
        {
            let library = library.alert_capabilities();
            result.has_alert_calls |= library.has_alert_calls;
            result.has_legacy_signals |= library.has_legacy_signals;
        }
        result
    }

    /// The transitive import sources of this compile, for an independent alert's library resolver.
    pub fn alert_libraries(&self) -> BTreeMap<String, String> {
        fn collect(program: &CompiledProgram, sources: &mut BTreeMap<String, String>) {
            for import in &program.imports {
                if let Some(library) = &import.library
                    && !sources.contains_key(&import.path)
                {
                    sources.insert(import.path.clone(), library.source.clone());
                    collect(library, sources);
                }
            }
        }

        let mut sources = BTreeMap::new();
        collect(self, &mut sources);
        sources
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outputs::{
        BoxOutput, FontFamily, LabelOutput, LabelStyle, LineExtend, LineOutput, LineStyle,
        LinefillOutput, PolylineOutput, Size, TableOutput, TablePosition, TextAlign, YLocation,
    };

    #[test]
    fn named_conditions_use_the_same_source_identity_in_metadata_and_at_runtime() {
        use crate::Limits;
        use crate::compiler::{NoLibraries, compile};
        use crate::runtime::execution::ExecutionController;
        use degenview_alert_core::PineAlertSelector;

        let source = r#"//@version=6
indicator("🔔")
alertcondition(close > 0, "Cross", "first")
alertcondition(close > 0, "Cross", "second: {{close}}")
alert("dynamic", alert.freq_all)"#;
        let program = compile(source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        let caps = program.alert_capabilities();
        assert!(caps.supports(PineAlertSelector::AnyAlertCall));
        assert_eq!(caps.conditions.len(), 2);
        assert_eq!(caps.conditions[0].title, caps.conditions[1].title);
        let selected = PineAlertSelector::Condition(caps.conditions[1].site);
        assert!(caps.supports(selected));

        let mut controller = ExecutionController::new(
            source,
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            None,
            None,
        )
        .unwrap();
        let candle = Kline {
            open_time: 0,
            close_time: 60_000,
            open: 1.0,
            high: 12.0,
            low: 1.0,
            close: 12.0,
            volume: 1.0,
        };
        let update = controller.update(&[candle], None, 10_000);
        assert!(update.error.is_none(), "{:?}", update.error);
        assert_eq!(update.alerts.len(), 3);
        let mut selected_events = update
            .alerts
            .iter()
            .filter(|event| selected.matches(event.kind, event.signal_site));
        let event = selected_events.next().expect("selected condition emitted");
        assert!(selected_events.next().is_none());
        assert_eq!(event.kind, PineAlertSignalKind::Condition);
        assert_eq!(event.message, "second: 12");
        assert_eq!(event.context.as_ref().unwrap().close, Some(12.0));
    }

    /// Libraries by import path, as a saved alert keeps them.
    struct Libraries(BTreeMap<String, String>);

    impl crate::compiler::LibraryResolver for Libraries {
        fn source_for_library(&self, path: &str) -> Option<String> {
            self.0.get(path).cloned()
        }
    }

    #[test]
    fn freezing_a_program_captures_transitive_library_source() {
        use crate::Limits;
        use crate::compiler::{NoLibraries, compile};

        let mut edited = Libraries(BTreeMap::from([
            ("user/Inner/1".into(), "//@version=6\nlibrary(\"Inner\")\nexport value() => 3".into()),
            ("user/Outer/1".into(), "//@version=6\nlibrary(\"Outer\")\nimport user/Inner/1 as inner\nexport value() => inner.value()".into()),
        ]));
        let source = "//@version=6\nindicator(\"T\")\nimport user/Outer/1 as outer\nalert(str.tostring(outer.value()))";
        let program = compile(source, Limits::default(), &edited);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        let frozen = Libraries(program.alert_libraries());
        assert_eq!(frozen.0, edited.0);
        edited.0.clear();
        assert!(!compile(source, Limits::default(), &NoLibraries).is_valid());
        assert!(compile(source, Limits::default(), &frozen).is_valid());
    }

    #[test]
    fn strategies_expose_explicit_calls_but_not_fill_signals() {
        use crate::Limits;
        use crate::compiler::{NoLibraries, compile};

        let source = r#"//@version=6
strategy("S")
alert("message")
alertcondition(close > open, "Indicator condition")
strategy.entry("L", strategy.long)"#;
        let program = compile(source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        let caps = program.alert_capabilities();
        assert!(caps.has_alert_calls);
        assert!(caps.conditions.is_empty());
        assert!(caps.strategy_order_fills_unavailable);
    }

    #[test]
    fn bar_phase_flags() {
        assert!(!BarPhase::Historical.is_realtime());
        assert!(BarPhase::Historical.is_confirmed());
        assert!(BarPhase::RealtimeTick { is_new: false }.is_realtime());
        assert!(!BarPhase::RealtimeTick { is_new: false }.is_confirmed());
        assert!(BarPhase::RealtimeClose { is_new: true }.is_confirmed());
    }

    #[test]
    fn forced_overlay_visuals_split_off_a_pane_script() {
        use crate::outputs::{
            CandleOutput, DISPLAY_ALL, FillAnchors, FillOutput, PlotLineStyle, PlotOutput,
            PlotStyle,
        };
        let plot = |id: usize, force_overlay: bool| PlotOutput {
            ahead: Default::default(),
            id,
            title: None,
            values: vec![Some(1.0)],
            color: 0,
            line_width: 1,
            style: PlotStyle::Line,
            line_style: PlotLineStyle::default(),
            colors: vec![Some(0)],
            display: DISPLAY_ALL,
            hist_base: 0.0,
            offset: 0,
            show_last: None,
            force_overlay,
            editable: true,
            drawn_from: 0,
        };
        let fill = |id: usize, plot_a: usize, plot_b: usize| FillOutput {
            ahead: Default::default(),
            id,
            anchors: FillAnchors::Plots(plot_a, plot_b),
            constant: true,
            colors: vec![Some(0)],
            title: None,
            gradients: Vec::new(),
            fill_gaps: false,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        };
        let candle = CandleOutput {
            id: 2,
            title: None,
            bars: vec![None],
            display: DISPLAY_ALL,
            bar_style: false,
            editable: true,
            show_last: None,
            force_overlay: true,
        };
        let output = VisualOutput {
            overlay: false,
            bar_count: 1,
            plots: vec![plot(0, false), plot(1, true), plot(3, true)],
            fills: vec![fill(10, 1, 3), fill(11, 0, 1)],
            candles: vec![candle],
            ..VisualOutput::default()
        };
        assert!(output.has_forced_overlay());
        let (pane, forced) = output.split_forced_overlay();
        assert!(forced.overlay && !forced.behind_chart);
        assert_eq!(forced.plots.len(), 2);
        assert_eq!(forced.plots[0].id, 1);
        assert_eq!(forced.candles.len(), 1);
        // The pane keeps every plot (a fill may still need the forced one) but no longer draws it.
        assert_eq!(pane.plots.len(), 3);
        // A fill between two forced plots is drawn with them on the main chart; one that reaches
        // into the pane stays there.
        assert_eq!(forced.fills.iter().map(|f| f.id).collect::<Vec<_>>(), [10]);
        assert_eq!(pane.fills.iter().map(|f| f.id).collect::<Vec<_>>(), [11]);
        assert_ne!(pane.plots[0].display & DISPLAY_PANE, 0);
        assert_eq!(pane.plots[1].display & DISPLAY_PANE, 0);
        assert_eq!(pane.candles[0].display & DISPLAY_PANE, 0);
        assert!(!VisualOutput::default().has_forced_overlay());
    }

    fn line(id: usize, force_overlay: bool) -> LineOutput {
        LineOutput {
            id,
            x1: 0,
            y1: 1.0,
            x2: 1,
            y2: 2.0,
            color: 0,
            width: 1,
            style: LineStyle::Solid,
            extend: LineExtend::None,
            time_anchored: false,
            force_overlay,
        }
    }

    fn label(id: usize, force_overlay: bool) -> LabelOutput {
        LabelOutput {
            id,
            x: 0,
            y: 1.0,
            text: String::new(),
            color: None,
            text_color: 0,
            style: LabelStyle::LabelDown,
            size: Size::Normal,
            font_family: FontFamily::Default,
            tooltip: None,
            text_align: TextAlign::Center,
            yloc: YLocation::Price,
            time_anchored: false,
            force_overlay,
        }
    }

    fn boxed(id: usize, force_overlay: bool) -> BoxOutput {
        BoxOutput {
            id,
            left: 0,
            top: 2.0,
            right: 1,
            bottom: 1.0,
            border_color: None,
            border_width: 1,
            background_color: None,
            border_style: LineStyle::Solid,
            extend: LineExtend::None,
            text: String::new(),
            text_color: 0,
            text_size: Size::Normal,
            text_font_family: FontFamily::Default,
            text_horizontal_align: TextAlign::Center,
            text_vertical_align: TextAlign::Center,
            time_anchored: false,
            force_overlay,
        }
    }

    fn table(id: usize, force_overlay: bool) -> TableOutput {
        TableOutput {
            id,
            position: TablePosition::TopRight,
            columns: 1,
            rows: 1,
            background_color: None,
            border_color: None,
            border_width: 0,
            frame_color: None,
            frame_width: 0,
            cells: Vec::new(),
            force_overlay,
        }
    }

    fn polyline(id: usize, force_overlay: bool) -> PolylineOutput {
        PolylineOutput {
            id,
            points: Vec::new(),
            closed: false,
            line_color: None,
            fill_color: None,
            style: LineStyle::Solid,
            width: 1,
            curved: false,
            time_anchored: false,
            force_overlay,
        }
    }

    fn linefill(id: usize, line1: usize, line2: usize) -> LinefillOutput {
        LinefillOutput {
            id,
            line1,
            line2,
            color: 0,
        }
    }

    fn ids<T>(items: &[T], id: impl Fn(&T) -> usize) -> Vec<usize> {
        items.iter().map(id).collect()
    }

    #[test]
    fn forced_drawings_move_to_the_main_chart_and_leave_the_pane() {
        let output = VisualOutput {
            overlay: false,
            bar_count: 1,
            lines: vec![line(0, true), line(1, false)],
            labels: vec![label(2, false), label(3, true)],
            boxes: vec![boxed(4, true), boxed(5, false)],
            tables: vec![table(6, false), table(7, true)],
            polylines: vec![polyline(8, true), polyline(9, false)],
            ..VisualOutput::default()
        };
        assert!(output.has_forced_overlay());
        let (pane, forced) = output.split_forced_overlay();
        assert!(forced.overlay && forced.bar_count == 1);
        assert_eq!(ids(&forced.lines, |l| l.id), [0]);
        assert_eq!(ids(&pane.lines, |l| l.id), [1]);
        assert_eq!(ids(&forced.labels, |l| l.id), [3]);
        assert_eq!(ids(&pane.labels, |l| l.id), [2]);
        assert_eq!(ids(&forced.boxes, |b| b.id), [4]);
        assert_eq!(ids(&pane.boxes, |b| b.id), [5]);
        assert_eq!(ids(&forced.tables, |t| t.id), [7]);
        assert_eq!(ids(&pane.tables, |t| t.id), [6]);
        assert_eq!(ids(&forced.polylines, |p| p.id), [8]);
        assert_eq!(ids(&pane.polylines, |p| p.id), [9]);
    }

    #[test]
    fn a_linefill_follows_its_lines_only_when_both_are_forced() {
        let output = VisualOutput {
            overlay: false,
            lines: vec![line(0, true), line(1, true), line(2, true), line(3, false)],
            linefills: vec![linefill(10, 0, 1), linefill(11, 1, 3), linefill(12, 3, 3)],
            ..VisualOutput::default()
        };
        let (pane, forced) = output.split_forced_overlay();
        assert_eq!(ids(&forced.linefills, |f| f.id), [10]);
        assert_eq!(ids(&pane.linefills, |f| f.id), [11, 12]);
    }

    #[test]
    fn a_forced_table_alone_is_a_forced_overlay() {
        let output = VisualOutput {
            overlay: false,
            tables: vec![table(0, true)],
            ..VisualOutput::default()
        };
        assert!(output.has_forced_overlay());
        let unforced = VisualOutput {
            tables: vec![table(0, false)],
            lines: vec![line(1, false)],
            labels: vec![label(2, false)],
            boxes: vec![boxed(3, false)],
            polylines: vec![polyline(4, false)],
            ..VisualOutput::default()
        };
        assert!(!unforced.has_forced_overlay());
    }
}
