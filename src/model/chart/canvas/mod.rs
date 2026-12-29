//! The chart canvas: everything about how a chart looks that is not its data or its bars —
//! background, grid, pane separators, crosshair and its values box, watermark, scale text and
//! lines, the on-chart buttons and the margins around the price range. It rides inside
//! [`ChartAppearance`](super::ChartAppearance), so it is saved with the chart, the saved layouts
//! and the layout fingerprint, and travels with chart templates, without a second persistence
//! path.
//!
//! The canvas is presentation only: nothing here reaches the market data, the constructed bars,
//! the indicators or Pine, and a change to it never reruns any of them.
//!
//! A colour that is `None` follows the app theme, so a chart that was never customised changes
//! with the theme while an explicit colour survives a theme switch. Colours are straight
//! `[r, g, b, a]` bytes ([`Rgba`]); their alpha is the opacity the settings sheet offers.
//!
//! Pure: no egui types. The geometry the renderer shares with the settings (tick positions, the
//! visible window, the margin transform, the pane split) lives here so it is tested without a
//! window.

use crate::i18n::{tr, tr_c};
use crate::model::chart::events::EventMarkers;
use crate::model::chart::kind::{LineDash, Rgba};
use crate::model::chart::viewport::BarWidths;
use crate::model::pine::instance::PaneLayout;
use serde::de::Visitor;
use serde::{Deserialize, Serialize};
use std::fmt;

// MARK: Background

/// Whether the chart is one colour or a vertical gradient.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundMode {
    #[default]
    Solid,
    Gradient,
}

impl BackgroundMode {
    pub const ALL: [Self; 2] = [Self::Solid, Self::Gradient];

    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => tr_c!("background", "Solid"),
            Self::Gradient => tr!("Gradient"),
        }
    }
}

/// The colours behind the whole chart: the plot, its scales and every pane share one background.
/// Each colour is kept while the other mode is selected, so switching back finds it as it was.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct BackgroundAppearance {
    pub mode: BackgroundMode,
    /// The solid colour; `None` follows the theme's chart surface.
    pub solid: Option<Rgba>,
    /// The gradient's top; `None` follows the theme's chart surface.
    pub top: Option<Rgba>,
    /// The gradient's bottom; `None` is the chart surface leaning towards the accent colour.
    pub bottom: Option<Rgba>,
}

// MARK: Lines

/// One kind of line on the canvas. Each setting exposes only the properties that mean something
/// for it (a grid line is always one point wide, a crosshair has a width).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct LineAppearance {
    pub visible: bool,
    /// `None` follows the theme.
    pub color: Option<Rgba>,
    pub dash: LineDash,
    /// In points, [`LINE_WIDTHS`].
    pub width: u8,
}

impl<'de> Deserialize<'de> for LineAppearance {
    /// Accepts either a boolean (legacy: `true`/`false` for on/off) or a mapping of fields, so
    /// saved layouts from before `last_price_line` became a struct still load.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct LineAppearanceVisitor;
        impl<'de> Visitor<'de> for LineAppearanceVisitor {
            type Value = LineAppearance;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a boolean or a line appearance mapping")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(LineAppearance {
                    visible: v,
                    color: None,
                    dash: LineDash::Dotted,
                    width: 1,
                })
            }
            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut visible = None;
                let mut color = None;
                let mut dash = None;
                let mut width = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "visible" => visible = Some(map.next_value()?),
                        "color" => color = map.next_value()?,
                        "dash" => dash = Some(map.next_value()?),
                        "width" => width = Some(map.next_value()?),
                        _ => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(LineAppearance {
                    visible: visible.unwrap_or(true),
                    color,
                    dash: dash.unwrap_or(LineDash::default()),
                    width: width.unwrap_or(1),
                })
            }
        }
        deserializer.deserialize_any(LineAppearanceVisitor)
    }
}

pub const LINE_WIDTHS: std::ops::RangeInclusive<u8> = 1..=4;

impl LineAppearance {
    pub const fn new(dash: LineDash) -> Self {
        Self {
            visible: true,
            color: None,
            dash,
            width: 1,
        }
    }

    /// The width forced into [`LINE_WIDTHS`], for a row a hand-edited value reached.
    pub fn sanitized(mut self) -> Self {
        self.width = self.width.clamp(*LINE_WIDTHS.start(), *LINE_WIDTHS.end());
        self
    }
}

impl Default for LineAppearance {
    fn default() -> Self {
        Self::new(LineDash::Solid)
    }
}

// MARK: Watermark

/// What the watermark says.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WatermarkMode {
    #[default]
    Hidden,
    /// The market and the chart's timeframe, always.
    Symbol,
    /// The same, only while a replay is running. With no replay the watermark is hidden.
    Replay,
}

impl WatermarkMode {
    pub const ALL: [Self; 3] = [Self::Hidden, Self::Symbol, Self::Replay];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hidden => tr!("Hidden"),
            Self::Symbol => tr!("Symbol"),
            Self::Replay => tr!("Replay mode"),
        }
    }

    /// Whether the watermark is drawn while a replay is (or is not) running.
    pub const fn shows(self, replaying: bool) -> bool {
        match self {
            Self::Hidden => false,
            Self::Symbol => true,
            Self::Replay => replaying,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct WatermarkAppearance {
    pub mode: WatermarkMode,
    /// `None` is the theme's ink at a faint opacity.
    pub color: Option<Rgba>,
}

// MARK: Scales

/// The text sizes the scales offer, in points.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScaleTextSize {
    Pt10,
    Pt11,
    /// The default: the app's font is proportional, and set smaller than this it is crowded on a
    /// display of one pixel per point.
    #[default]
    Pt12,
    Pt13,
    Pt14,
    Pt16,
    Pt18,
}

impl ScaleTextSize {
    pub const ALL: [Self; 7] = [
        Self::Pt10,
        Self::Pt11,
        Self::Pt12,
        Self::Pt13,
        Self::Pt14,
        Self::Pt16,
        Self::Pt18,
    ];

    pub const fn points(self) -> f32 {
        match self {
            Self::Pt10 => 10.0,
            Self::Pt11 => 11.0,
            Self::Pt12 => 12.0,
            Self::Pt13 => 13.0,
            Self::Pt14 => 14.0,
            Self::Pt16 => 16.0,
            Self::Pt18 => 18.0,
        }
    }

    pub fn label(self) -> String {
        format!("{} pt", self.points())
    }

    /// The time axis reads one point smaller than the price axis, as the chart always drew it.
    pub const fn time_points(self) -> f32 {
        self.points() - 1.0
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ScaleAppearance {
    /// `None` is the theme's secondary text.
    pub text_color: Option<Rgba>,
    pub text_size: ScaleTextSize,
    /// The lines that bound the scales; `None` is the theme's border.
    pub line_color: Option<Rgba>,
}

// MARK: Buttons

/// When an on-chart button group is drawn. Hiding a group hides only the buttons: the keyboard,
/// the wheel and the trackpad keep working.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonVisibility {
    Always,
    OnHover,
    Never,
}

impl ButtonVisibility {
    pub const ALL: [Self; 3] = [Self::Always, Self::OnHover, Self::Never];

    pub fn label(self) -> &'static str {
        match self {
            Self::Always => tr!("Always visible"),
            Self::OnHover => tr!("Visible on mouse over"),
            Self::Never => tr!("Never visible"),
        }
    }

    /// Whether the buttons are wanted given whether the pointer is over the chart.
    pub const fn wanted(self, hovered: bool) -> bool {
        match self {
            Self::Always => true,
            Self::OnHover => hovered,
            Self::Never => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ChartButtons {
    /// Zoom, scroll and reset, at the foot of the plot.
    pub navigation: ButtonVisibility,
    /// Move, collapse, maximize and remove, on each script pane.
    pub pane: ButtonVisibility,
}

impl Default for ChartButtons {
    fn default() -> Self {
        Self {
            navigation: ButtonVisibility::OnHover,
            pane: ButtonVisibility::OnHover,
        }
    }
}

// MARK: Margins

/// The room around the price range, as TradingView's Margins section has it: the top and bottom
/// are a share of the plot's height, the right a number of bars.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ChartMargins {
    pub top: u8,
    pub bottom: u8,
    pub right: u16,
}

impl ChartMargins {
    /// A margin is at most this share of the plot's height…
    pub const MAX_VERTICAL: u8 = 45;
    /// …and both together leave at least a fifth of it for the price.
    pub const MAX_COMBINED: u8 = 80;
    pub const MAX_RIGHT: u16 = 200;

    /// The margins forced into range: each within its bounds, the vertical pair leaving room.
    pub fn sanitized(mut self) -> Self {
        self.top = self.top.min(Self::MAX_VERTICAL);
        self.bottom = self.bottom.min(Self::MAX_VERTICAL);
        self.right = self.right.min(Self::MAX_RIGHT);
        let combined = self.top + self.bottom;
        if combined > Self::MAX_COMBINED {
            // Both are ≤ 45, so the excess is ≤ 10: take it off the larger first.
            let excess = combined - Self::MAX_COMBINED;
            if self.top >= self.bottom {
                self.top -= excess;
            } else {
                self.bottom -= excess;
            }
        }
        self
    }
}

impl Default for ChartMargins {
    fn default() -> Self {
        Self {
            top: 10,
            bottom: 8,
            right: 10,
        }
    }
}

// MARK: The canvas

/// Every canvas setting of one chart.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ChartCanvas {
    pub background: BackgroundAppearance,
    pub vertical_grid: LineAppearance,
    pub horizontal_grid: LineAppearance,
    pub pane_separator: LineAppearance,
    pub crosshair: LineAppearance,
    pub watermark: WatermarkAppearance,
    pub scales: ScaleAppearance,
    pub buttons: ChartButtons,
    pub margins: ChartMargins,
    /// Whether the box of values (open, high, low, close, volume…) under the crosshair is shown.
    /// The crosshair itself is drawn either way.
    pub ohlc_readout: bool,
    /// Whether the last price's tag on the axis also tells how long the forming bar has left.
    /// A row with the setting on is written without the key, so a build that predates it
    /// reads and writes the same row back.
    #[serde(skip_serializing_if = "is_on")]
    pub bar_countdown: bool,
    /// Whether the last price is written on the price axis; the countdown is its own switch. Written
    /// only when off, for the same reason.
    #[serde(skip_serializing_if = "is_on")]
    pub last_price_label: bool,
    /// Whether the last price has its line across the plot, and its style. Written only when off.
    #[serde(skip_serializing_if = "is_line_on")]
    pub last_price_line: LineAppearance,
    /// Whether the highest price in view is written on the price axis, with its line across the
    /// plot. Written only when on.
    #[serde(skip_serializing_if = "is_off")]
    pub max_price_label: bool,
    /// The highest price's line across the plot. Written only when on.
    #[serde(skip_serializing_if = "line_off")]
    pub max_price_line: LineAppearance,
    /// Whether the lowest price in view is written on the price axis, with its line across the
    /// plot. Written only when on.
    #[serde(skip_serializing_if = "is_off")]
    pub min_price_label: bool,
    /// The lowest price's line across the plot. Written only when on.
    #[serde(skip_serializing_if = "line_off")]
    pub min_price_line: LineAppearance,
    /// TradingView's "Scale price chart only": the automatic price range fits the main series
    /// (and the markets compared with it) and no indicator or script, which are drawn off the
    /// scale where they fall outside it. Written only when set, so a build that predates it
    /// reads and writes the same row back.
    #[serde(skip_serializing_if = "is_off")]
    pub scale_chart_only: bool,
    /// Which corporate events are marked on a stock's chart. Written only when changed, for the
    /// same reason.
    #[serde(skip_serializing_if = "is_default_events")]
    pub events: EventMarkers,
    /// What the status line and the indicator legend write. Written only when changed.
    #[serde(skip_serializing_if = "StatusLine::is_default")]
    pub status_line: StatusLine,
}

/// TradingView's status-line switches, beside "Chart values" (`ohlc_readout`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct StatusLine {
    /// The bar's change beside the chart's title.
    pub bar_change: bool,
    /// The indicators' names in the legend, and with them their inputs ([`StatusItem::parent`]).
    pub titles: bool,
    pub inputs: bool,
    pub values: bool,
}

impl Default for StatusLine {
    fn default() -> Self {
        Self {
            bar_change: true,
            titles: true,
            inputs: true,
            values: true,
        }
    }
}

impl StatusLine {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// One status-line switch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StatusItem {
    ChartValues,
    BarChange,
    Titles,
    Inputs,
    Values,
}

impl StatusItem {
    /// The switch this one is nested under: as on TradingView, inputs go with the names.
    pub fn parent(self) -> Option<StatusItem> {
        match self {
            StatusItem::Inputs => Some(StatusItem::Titles),
            StatusItem::ChartValues
            | StatusItem::BarChange
            | StatusItem::Titles
            | StatusItem::Values => None,
        }
    }
}

impl ChartCanvas {
    /// Whether `item` can have an effect: a nested switch needs the one above it on.
    pub fn applies(&self, item: StatusItem) -> bool {
        item.parent().is_none_or(|parent| self.writes(parent))
    }

    /// Whether the legend writes `item`: its switch is on and it applies.
    pub fn writes(&self, item: StatusItem) -> bool {
        self.shows(item) && self.applies(item)
    }

    /// Whether `item` is on.
    pub fn shows(&self, item: StatusItem) -> bool {
        match item {
            StatusItem::ChartValues => self.ohlc_readout,
            StatusItem::BarChange => self.status_line.bar_change,
            StatusItem::Titles => self.status_line.titles,
            StatusItem::Inputs => self.status_line.inputs,
            StatusItem::Values => self.status_line.values,
        }
    }

    pub fn toggle(&mut self, item: StatusItem) {
        let switch = match item {
            StatusItem::ChartValues => &mut self.ohlc_readout,
            StatusItem::BarChange => &mut self.status_line.bar_change,
            StatusItem::Titles => &mut self.status_line.titles,
            StatusItem::Inputs => &mut self.status_line.inputs,
            StatusItem::Values => &mut self.status_line.values,
        };
        *switch = !*switch;
    }
}

fn is_default_events(events: &EventMarkers) -> bool {
    *events == EventMarkers::default()
}

fn is_off(on: &bool) -> bool {
    !*on
}

/// Whether a line appearance is switched off: its `visible` flag is false.
fn line_off(app: &LineAppearance) -> bool {
    !app.visible
}

/// For a line that is on by default: skip serializing while visible (on), so only an explicit
/// opt-out is written, mirroring the old `last_price_line: bool` behaviour.
fn is_line_on(app: &LineAppearance) -> bool {
    app.visible
}

/// For a switch that is on unless turned off.
fn is_on(on: &bool) -> bool {
    *on
}

impl Default for ChartCanvas {
    fn default() -> Self {
        Self {
            background: BackgroundAppearance::default(),
            vertical_grid: LineAppearance::default(),
            horizontal_grid: LineAppearance::default(),
            pane_separator: LineAppearance::default(),
            // TradingView draws its crosshair dashed.
            crosshair: LineAppearance::new(LineDash::Dashed),
            watermark: WatermarkAppearance::default(),
            scales: ScaleAppearance::default(),
            buttons: ChartButtons::default(),
            margins: ChartMargins::default(),
            ohlc_readout: true,
            bar_countdown: true,
            last_price_label: true,
            last_price_line: LineAppearance::new(LineDash::Dotted),
            max_price_label: false,
            max_price_line: LineAppearance {
                visible: false,
                color: None,
                dash: LineDash::Dotted,
                width: 1,
            },
            min_price_label: false,
            min_price_line: LineAppearance {
                visible: false,
                color: None,
                dash: LineDash::Dotted,
                width: 1,
            },
            scale_chart_only: false,
            events: EventMarkers::default(),
            status_line: StatusLine::default(),
        }
    }
}

impl ChartCanvas {
    /// Values a hand-edited or stale row may hold, forced into what the renderer accepts.
    pub fn sanitized(mut self) -> Self {
        self.vertical_grid = self.vertical_grid.sanitized();
        self.horizontal_grid = self.horizontal_grid.sanitized();
        self.pane_separator = self.pane_separator.sanitized();
        self.crosshair = self.crosshair.sanitized();
        self.last_price_line = self.last_price_line.sanitized();
        self.margins = self.margins.sanitized();
        self
    }
}

// MARK: Price axis width

/// Room the price axis keeps around its widest label: the label's right inset plus the margin a
/// price tag needs on both sides.
const AXIS_PADDING: f32 = 17.0;
/// The axis grows in steps of this many points, so a label gaining a pixel does not resize the plot.
const AXIS_STEP: f32 = 4.0;

/// The width of the price axis that holds `widest_label` points of text: never under `floor`, never
/// over `ceiling`, and rounded up to a whole step.
pub fn axis_width(widest_label: f32, floor: f32, ceiling: f32) -> f32 {
    let wanted = if widest_label.is_finite() {
        widest_label.max(0.0) + AXIS_PADDING
    } else {
        0.0
    };
    let stepped = (wanted / AXIS_STEP).ceil() * AXIS_STEP;
    stepped.clamp(floor, ceiling.max(floor))
}

// MARK: Price range

/// The most of the height left between the margins that room for markers takes: measured on
/// TradingView, which keeps the values about a quarter of a short pane.
pub const MARKER_ROOM_SHARE: f64 = 0.705;

/// The prices the scale spans for data from `low` to `high`, leaving `margins.top` and
/// `margins.bottom` percent of the plot's height above and below it. Margins change where the
/// data sits in the plot, never the prices themselves. A logarithmic scale leaves them in log
/// space, so they are the same share of the height at every price.
///
/// `room` is kept free beyond the margins: shares of the plot's height over the data and under
/// it, which a script's markers ask for. Room that does not fit gives way, keeping its two sides
/// in proportion, to [`MARKER_ROOM_SHARE`] of what the margins leave.
pub fn price_range(
    low: f64,
    high: f64,
    margins: ChartMargins,
    room: (f64, f64),
    logarithmic: bool,
) -> (f64, f64) {
    if !(low.is_finite() && high.is_finite()) {
        return (0.0, 1.0);
    }
    let (low, high) = if low <= high {
        (low, high)
    } else {
        (high, low)
    };
    let margins = margins.sanitized();
    let top = f64::from(margins.top) / 100.0;
    let bottom = f64::from(margins.bottom) / 100.0;
    let (above, below) = (room.0.max(0.0), room.1.max(0.0));
    let spare = MARKER_ROOM_SHARE * (1.0 - top - bottom).max(0.0);
    let fit = if above + below > spare {
        spare / (above + below)
    } else {
        1.0
    };
    let (top, bottom) = (top + above * fit, bottom + below * fit);
    let usable = 1.0 - top - bottom;
    if logarithmic && low > 0.0 {
        let (low, high) = (low.ln(), high.ln());
        let (minimum, maximum) = spread(low, high, top, bottom, usable);
        let (minimum, maximum) = (minimum.exp(), maximum.exp());
        if minimum.is_finite() && maximum.is_finite() && minimum > 0.0 && minimum < maximum {
            return (minimum, maximum);
        }
        return (low.exp(), high.exp());
    }
    let (minimum, maximum) = spread(low, high, top, bottom, usable);
    if minimum.is_finite() && maximum.is_finite() && minimum < maximum {
        (minimum, maximum)
    } else {
        (low - 1.0, high + 1.0)
    }
}

fn spread(low: f64, high: f64, top: f64, bottom: f64, usable: f64) -> (f64, f64) {
    let middle = (low + high) / 2.0;
    // A flat series still needs a span, or it would have no scale at all. The span is a share of
    // the series' own level: a fixed one would draw a price of 1e-11 as a flat line. Only a series
    // of zeros has no level to take it from.
    let level = low.abs().max(high.abs());
    let floor = if level > 0.0 { level * 1e-4 } else { 1e-9 };
    let span = (high - low).max(floor);
    // Positive: sanitized margins leave a fifth, and marker room takes only a share of that.
    let total = span / usable;
    let centred = if high - low < floor {
        // Centre the flat series on its margins' weight rather than on one edge.
        middle - span / 2.0
    } else {
        low
    };
    (centred - total * bottom, centred + span + total * top)
}

// MARK: Visible window

/// Which bars the plot shows and where they sit in its slots.
///
/// The plot always has `visible + reserved` equally wide slots. `reserved` are the empty slots
/// the right margin (or an overlay script) keeps past the newest bar; scrolled back by
/// `right_offset` bars they fill with the bars that follow, so the bar spacing never changes as
/// the chart scrolls. The offset is continuous: between two whole bars the first and last shown
/// bar are cut by the plot's edge (the painter clips them) and `lead` carries the fraction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    /// The first shown bar and one past the last, as indices into the series.
    pub start: usize,
    pub end: usize,
    /// Slots between the plot's left edge and the first shown bar's own slot: positive for the
    /// empty slots before a series shorter than the window, negative when the first bar is cut
    /// by the edge.
    pub lead: f32,
    /// All the slots of the plot.
    pub slots: usize,
    /// Empty slots past the newest bar that reach into the plot, a partly shown one included.
    pub ahead: usize,
}

impl Window {
    /// How many bars are shown.
    pub fn count(&self) -> usize {
        self.end - self.start
    }
}

/// An offset a float sum left a hair off a whole bar is that whole bar.
fn snapped(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

/// [`visible_window_of`] over even slots.
#[cfg(test)]
pub fn visible_window(len: usize, visible: usize, right_offset: f64, reserved: usize) -> Window {
    visible_window_of(len, visible, right_offset, reserved, None)
}

/// The bars a plot of `visible + reserved` slots shows, scrolled `right_offset` back. Over slots
/// that may be uneven the plot holds that many units, however many bars that is. `lead` stays in
/// slot coordinates, so `start - lead` is the coordinate on the plot's left edge either way.
pub fn visible_window_of(
    len: usize,
    visible: usize,
    right_offset: f64,
    reserved: usize,
    widths: Option<&BarWidths>,
) -> Window {
    let slots = visible.saturating_add(reserved).max(1);
    window_for_span(len, slots as f64, right_offset, reserved, widths)
}

/// A live zoom can span a fraction of a slot. Round only the indices used to slice the series.
pub fn window_for_span(
    len: usize,
    span: f64,
    right_offset: f64,
    reserved: usize,
    widths: Option<&BarWidths>,
) -> Window {
    let offset = if right_offset.is_finite() {
        right_offset
    } else {
        0.0
    };
    // The slot edge the plot's right side lies on, in bars from the first.
    let edge = snapped((len as f64) + reserved as f64 - offset).max(0.0);
    let first = match widths {
        None => snapped(edge - span),
        Some(widths) => snapped(widths.slot_at(widths.units_at(edge) - span)),
    };
    let start = (first.floor().max(0.0) as usize).min(len);
    let end = (edge.ceil() as usize).min(len).max(start);
    Window {
        start,
        end,
        lead: (start as f64 - first) as f32,
        slots: span.ceil() as usize,
        // A sliver of a slot (float noise from the offset) is not a slot.
        ahead: (edge - len as f64 - 1e-3).ceil().max(0.0) as usize,
    }
}

// MARK: Panes

/// Height of a collapsed pane: its title strip.
pub const COLLAPSED_PANE_HEIGHT: f32 = 24.0;
/// The share of the chart the expanded panes take by default: a pane nobody dragged has this share
/// divided by the number of expanded panes.
pub const PANE_SHARE: f32 = 0.3;
/// The least the main chart keeps while panes share the rest.
const MIN_MAIN_HEIGHT: f32 = 90.0;
/// The least an expanded pane keeps when the chart has room: its title strip and a few rows. A
/// chart too short for that gives its panes less, never under [`COLLAPSED_PANE_HEIGHT`], the height
/// their buttons need.
pub const MIN_PANE_HEIGHT: f32 = 48.0;
/// The smallest a maximized pane is worth drawing.
const MIN_MAXIMIZED_HEIGHT: f32 = 60.0;

/// What the layout needs to know of one script pane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneSpec {
    pub id: u64,
    pub collapsed: bool,
    /// The height the user dragged the pane to, as a fraction of the chart's height. `None` is the
    /// default: [`PANE_SHARE`] of the chart split equally between the expanded panes.
    pub share: Option<f32>,
    /// How far the pane's value scale is stretched; `1.0` is none.
    pub zoom: f64,
}

impl PaneSpec {
    /// The pane of script `id`, laid out as `layout` says.
    pub fn of(id: u64, layout: PaneLayout) -> Self {
        Self {
            id,
            collapsed: layout.collapsed,
            share: layout.share,
            zoom: layout.zoom.unwrap_or(1.0),
        }
    }
}

/// The vertical split of a chart into its main area (plot and time axis) and its script panes.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneHeights {
    pub main: f32,
    /// One height per pane, in order.
    pub panes: Vec<f32>,
    /// A pane is maximized: the main area keeps only what it must (see [`split_panes`]).
    pub main_collapsed: bool,
}

/// Splits `total` points of height. An expanded pane has the height it was dragged to, or its part
/// of [`PANE_SHARE`]; a collapsed pane is its title strip, and a maximized pane takes everything
/// but the strips and `kept`, what the main area holds on to meanwhile: its time axis and, over
/// that, whatever is drawn across the chart's top. The main chart takes what the panes leave, down to its
/// minimum, below which the panes give way (see `pane_limits`). Every height is a difference of
/// rounded edges, so a pane's height only changes when one of its own edges moves.
pub fn split_panes(
    total: f32,
    panes: &[PaneSpec],
    maximized: Option<u64>,
    kept: f32,
) -> PaneHeights {
    let total = if total.is_finite() {
        total.max(0.0)
    } else {
        0.0
    };
    if panes.is_empty() {
        return PaneHeights {
            main: total,
            panes: Vec::new(),
            main_collapsed: false,
        };
    }
    if let Some(id) = maximized
        && panes.iter().any(|pane| pane.id == id)
    {
        let strips = (panes.len() - 1) as f32 * COLLAPSED_PANE_HEIGHT;
        let room = total - kept - strips;
        if room >= MIN_MAXIMIZED_HEIGHT {
            return PaneHeights {
                main: kept,
                panes: panes
                    .iter()
                    .map(|pane| {
                        if pane.id == id {
                            room.round()
                        } else {
                            COLLAPSED_PANE_HEIGHT
                        }
                    })
                    .collect(),
                main_collapsed: true,
            };
        }
    }
    let expanded = panes.iter().filter(|pane| !pane.collapsed).count();
    let strips = (panes.len() - expanded) as f32 * COLLAPSED_PANE_HEIGHT;
    let (floor, budget) = pane_limits(total, expanded, strips);
    let default_height = total * PANE_SHARE / expanded.max(1) as f32;
    // Each expanded pane wants its dragged height or its part of the default, but at least the
    // floor. What the panes want beyond their floors is cut back, in proportion, to what the
    // budget leaves above them; the floors themselves are kept.
    let wanted: Vec<f32> = panes
        .iter()
        .filter(|pane| !pane.collapsed)
        .map(|pane| {
            pane.share
                .map_or(default_height, |share| total * share.clamp(0.0, 1.0))
                .max(floor)
        })
        .collect();
    let extra_wanted: f32 = wanted.iter().map(|height| height - floor).sum();
    let extra_room = (budget - floor * expanded as f32).max(0.0);
    let keep = if extra_wanted > extra_room {
        extra_room / extra_wanted
    } else {
        1.0
    };
    let mut wanted = wanted.into_iter();
    let mut edge = 0.0;
    let mut rounded_edge = 0.0;
    let heights: Vec<f32> = panes
        .iter()
        .map(|pane| {
            edge += if pane.collapsed {
                COLLAPSED_PANE_HEIGHT
            } else {
                floor + (wanted.next().unwrap_or(floor) - floor) * keep
            };
            let height = edge.round() - rounded_edge;
            rounded_edge += height;
            height
        })
        .collect();
    let main = (total - heights.iter().sum::<f32>()).max(0.0);
    PaneHeights {
        main,
        panes: heights,
        main_collapsed: false,
    }
}

/// What the main chart keeps of `total` while it has panes under it.
fn main_floor(total: f32) -> f32 {
    MIN_MAIN_HEIGHT.min(total * 0.6)
}

/// The least each of `expanded` panes keeps and the most they take together, on a chart `total`
/// high whose collapsed panes take `strips`. The main chart keeps its minimum and the panes share
/// the rest, down to [`COLLAPSED_PANE_HEIGHT`] each: below that the main chart gives way, down to
/// nothing on a chart too short for its panes' strips. The drag of a line and the split read the
/// same limits, so a pane is never dragged to a height the split would change.
fn pane_limits(total: f32, expanded: usize, strips: f32) -> (f32, f32) {
    if expanded == 0 {
        return (0.0, 0.0);
    }
    let count = expanded as f32;
    let room = (total - main_floor(total) - strips).max(0.0);
    let floor = (room / count).clamp(COLLAPSED_PANE_HEIGHT, MIN_PANE_HEIGHT);
    let budget = room.max(floor * count).min((total - strips).max(0.0));
    (floor.min(budget / count), budget)
}

/// The heights, as fractions of `total`, that dragging the line above pane `index` by `up` points
/// (down when negative) leaves the expanded panes with, measured from the `start` split the drag
/// began on. As in a chart's own panes, the pane below the line takes what the one above it gives
/// up: the nearest expanded pane above, or the main chart when there is none. Neither goes under
/// the floor the split keeps it at. A collapsed pane, a maximized chart, a chart with no height and
/// a `start` that is not the split of `panes` have no line to drag.
pub fn drag_divider(
    total: f32,
    start: &PaneHeights,
    panes: &[PaneSpec],
    index: usize,
    up: f32,
) -> Vec<(u64, f32)> {
    let below = panes.get(index).filter(|pane| !pane.collapsed);
    if start.main_collapsed
        || start.panes.len() != panes.len()
        || !total.is_finite()
        || total <= 0.0
        || !up.is_finite()
    {
        return Vec::new();
    }
    let Some(below) = below else {
        return Vec::new();
    };
    let expanded = panes.iter().filter(|pane| !pane.collapsed).count();
    let strips = (panes.len() - expanded) as f32 * COLLAPSED_PANE_HEIGHT;
    let (floor, _) = pane_limits(total, expanded, strips);
    let above = panes[..index].iter().rposition(|pane| !pane.collapsed);
    let (above_height, above_least) = match above {
        Some(above) => (start.panes[above], floor),
        None => (start.main, main_floor(total)),
    };
    let shrink = (start.panes[index] - floor).max(0.0);
    let grow = (above_height - above_least).max(0.0);
    let moved = up.clamp(-shrink, grow);
    panes
        .iter()
        .enumerate()
        .filter(|(_, pane)| !pane.collapsed)
        .map(|(at, pane)| {
            let height = start.panes[at]
                + if pane.id == below.id {
                    moved
                } else if Some(at) == above {
                    -moved
                } else {
                    0.0
                };
            (pane.id, height / total)
        })
        .collect()
}

#[cfg(test)]
mod tests;
