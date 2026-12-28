//! Pine chart output types: the data structs `PineRuntimeState` holds and the view renders,
//! ported from `Pine/Model/*.swift`.

pub mod drawings;
pub mod fill_gaps;
pub mod rebase;
pub mod style_overrides;
pub mod visuals;

use std::sync::Arc;

// `display.*`: where a plot is shown, as a bit mask.
pub const DISPLAY_PANE: u32 = 1;
pub const DISPLAY_DATA_WINDOW: u32 = 2;
pub const DISPLAY_PRICE_SCALE: u32 = 4;
pub const DISPLAY_STATUS_LINE: u32 = 8;
pub const DISPLAY_ALL: u32 =
    DISPLAY_PANE | DISPLAY_DATA_WINDOW | DISPLAY_PRICE_SCALE | DISPLAY_STATUS_LINE;

/// Drawings can be made with `na` coordinates and given real ones later. A missing x (bar index or
/// time) is `MISSING_INDEX`, a missing price NaN.
pub const MISSING_INDEX: i64 = i64::MIN;

pub fn index_is_known(index: i64) -> bool {
    index != MISSING_INDEX
}

pub fn price_is_known(price: f64) -> bool {
    price.is_finite()
}

/// Per-bar series are right-aligned with the candles: the last value belongs to the last candle.
/// The index into a series of `series_len` for the visible candle `candle_index`.
pub fn series_index(series_len: usize, candle_count: usize, candle_index: usize) -> Option<usize> {
    let index = series_len as isize - candle_count as isize + candle_index as isize;
    (index >= 0 && (index as usize) < series_len).then_some(index as usize)
}

/// The value of a per-bar series on a bar numbered from the first candle in view, as
/// [`series_index`] places it: `None` before the series starts and past its end, and where it has
/// no value. `bar` may be negative (before the view) or `candle_count` and up (past it).
pub fn series_value<T: Copy>(series: &[Option<T>], candle_count: usize, bar: isize) -> Option<T> {
    let index = series.len() as isize - candle_count as isize + bar;
    usize::try_from(index)
        .ok()
        .and_then(|index| series.get(index).copied().flatten())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlotStyle {
    Line,
    Stepline,
    Histogram,
    Columns,
    Area,
    Circles,
    Cross,
    /// A step line with a diamond wherever the value changes.
    SteplineDiamond,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Size {
    Auto,
    Tiny,
    Small,
    Normal,
    Large,
    Huge,
    /// A text size given as a number: TradingView's point size, where `size.normal` is 14.
    Points(u16),
}

/// `font.family_*`: the face a label's, box's or table cell's text is drawn in.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FontFamily {
    #[default]
    Default,
    Monospace,
}

impl Size {
    /// The sizes `size.*` names.
    pub const NAMED: [Size; 6] = [
        Self::Auto,
        Self::Tiny,
        Self::Small,
        Self::Normal,
        Self::Large,
        Self::Huge,
    ];

    /// The `size.*` constant, or None for a size given as a number.
    pub fn pine_name(self) -> Option<&'static str> {
        Some(match self {
            Self::Auto => "size.auto",
            Self::Tiny => "size.tiny",
            Self::Small => "size.small",
            Self::Normal => "size.normal",
            Self::Large => "size.large",
            Self::Huge => "size.huge",
            Self::Points(_) => return None,
        })
    }
}

/// `text.align_*`: how a label's lines, or a box's text, are placed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
    Top,
    Bottom,
}

impl TextAlign {}

/// `yloc.*`: where a label's y comes from. `price` is its own `y`; above or below the bar it sits at
/// the bar's high or low and `y` is ignored.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum YLocation {
    #[default]
    Price,
    AboveBar,
    BelowBar,
}

impl YLocation {}

/// `extend.*`: how far a line or box runs on.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LineExtend {
    #[default]
    None,
    Left,
    Right,
    Both,
}

impl LineExtend {
    pub fn pine_name(self) -> &'static str {
        match self {
            Self::None => "extend.none",
            Self::Left => "extend.left",
            Self::Right => "extend.right",
            Self::Both => "extend.both",
        }
    }

    pub fn extends_left(self) -> bool {
        matches!(self, Self::Left | Self::Both)
    }

    pub fn extends_right(self) -> bool {
        matches!(self, Self::Right | Self::Both)
    }

    /// The same extension with the two sides swapped.
    pub fn mirrored(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            other => other,
        }
    }

    /// The sides both extend: how far the fill between two lines runs on.
    pub fn shared(self, other: Self) -> Self {
        match (
            self.extends_left() && other.extends_left(),
            self.extends_right() && other.extends_right(),
        ) {
            (true, true) => Self::Both,
            (true, false) => Self::Left,
            (false, true) => Self::Right,
            (false, false) => Self::None,
        }
    }
}

/// `line.style_*` / `label.style_*` drawing style.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LineStyle {
    #[default]
    Solid,
    Dotted,
    Dashed,
    ArrowLeft,
    ArrowRight,
    ArrowBoth,
}

impl LineStyle {
    pub fn pine_name(self) -> &'static str {
        match self {
            Self::Solid => "line.style_solid",
            Self::Dotted => "line.style_dotted",
            Self::Dashed => "line.style_dashed",
            Self::ArrowLeft => "line.style_arrow_left",
            Self::ArrowRight => "line.style_arrow_right",
            Self::ArrowBoth => "line.style_arrow_both",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkerKind {
    Shape,
    Character,
}

/// `plot.linestyle_*`: the dash style of a `plot()` line. The line, step line and area styles
/// honour it; histogram, columns, circles and cross have no line.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PlotLineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

/// `shape.*`: the marker glyph.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkerShape {
    Xcross,
    Cross,
    Circle,
    TriangleUp,
    TriangleDown,
    Flag,
    ArrowUp,
    ArrowDown,
    LabelUp,
    LabelDown,
    Square,
    Diamond,
}

impl MarkerShape {
    pub fn pine_name(self) -> &'static str {
        match self {
            Self::Xcross => "shape.xcross",
            Self::Cross => "shape.cross",
            Self::Circle => "shape.circle",
            Self::TriangleUp => "shape.triangleup",
            Self::TriangleDown => "shape.triangledown",
            Self::Flag => "shape.flag",
            Self::ArrowUp => "shape.arrowup",
            Self::ArrowDown => "shape.arrowdown",
            Self::LabelUp => "shape.labelup",
            Self::LabelDown => "shape.labeldown",
            Self::Square => "shape.square",
            Self::Diamond => "shape.diamond",
        }
    }

    pub fn points_down(self) -> bool {
        matches!(self, Self::TriangleDown | Self::ArrowDown | Self::LabelDown)
    }
}

/// `location.*`: where a marker sits relative to its bar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkerLocation {
    AboveBar,
    BelowBar,
    Top,
    Bottom,
    Absolute,
}

impl MarkerLocation {
    pub fn pine_name(self) -> &'static str {
        match self {
            Self::AboveBar => "location.abovebar",
            Self::BelowBar => "location.belowbar",
            Self::Top => "location.top",
            Self::Bottom => "location.bottom",
            Self::Absolute => "location.absolute",
        }
    }

    /// Whether the marker stands at the low side: under its bar or on the pane's bottom edge.
    pub fn is_below(self) -> bool {
        matches!(self, Self::BelowBar | Self::Bottom)
    }

    /// Whether the marker stands off its bar's high or low, not off an edge of the pane or at a
    /// price.
    pub fn hangs_off_bar(self) -> bool {
        matches!(self, Self::AboveBar | Self::BelowBar)
    }

    /// Whether a marker's `text` goes under its shape: past it, away from the bar, under a bar, and
    /// towards the inside of the pane at an edge. Above it otherwise.
    pub fn text_below(self) -> bool {
        matches!(self, Self::BelowBar | Self::Top)
    }
}

/// `label.style_*`: how a label's text and marker are drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LabelStyle {
    None,
    LabelDown,
    LabelUp,
    LabelLeft,
    LabelRight,
    LabelCenter,
    LabelLowerLeft,
    LabelLowerRight,
    LabelUpperLeft,
    LabelUpperRight,
    Circle,
    Square,
    Diamond,
    Cross,
    Xcross,
    Flag,
    TriangleUp,
    TriangleDown,
    ArrowUp,
    ArrowDown,
    TextOutline,
}

impl LabelStyle {}

/// `position.*`: where a table sits on the plot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TablePosition {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    MiddleCenter,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl TablePosition {
    pub fn pine_name(self) -> &'static str {
        match self {
            Self::TopLeft => "position.top_left",
            Self::TopCenter => "position.top_center",
            Self::TopRight => "position.top_right",
            Self::MiddleLeft => "position.middle_left",
            Self::MiddleCenter => "position.middle_center",
            Self::MiddleRight => "position.middle_right",
            Self::BottomLeft => "position.bottom_left",
            Self::BottomCenter => "position.bottom_center",
            Self::BottomRight => "position.bottom_right",
        }
    }

    pub fn vertical(self) -> Vertical {
        match self {
            Self::TopLeft | Self::TopCenter | Self::TopRight => Vertical::Top,
            Self::MiddleLeft | Self::MiddleCenter | Self::MiddleRight => Vertical::Middle,
            Self::BottomLeft | Self::BottomCenter | Self::BottomRight => Vertical::Bottom,
        }
    }

    pub fn horizontal(self) -> Horizontal {
        match self {
            Self::TopLeft | Self::MiddleLeft | Self::BottomLeft => Horizontal::Left,
            Self::TopCenter | Self::MiddleCenter | Self::BottomCenter => Horizontal::Center,
            Self::TopRight | Self::MiddleRight | Self::BottomRight => Horizontal::Right,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Vertical {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Horizontal {
    Left,
    Center,
    Right,
}

// MARK: Past the last bar

/// How far past the last bar an `offset` is kept, as far as TradingView lets a script draw.
pub const MAXIMUM_AHEAD: i64 = 500;

/// Moves a per-bar series `offset` bars later (earlier when negative). The series keeps its
/// length, one value per bar; what lands past the last bar is returned apart, the first item
/// being the bar after it.
fn displace<T: Clone>(series: &mut Vec<T>, offset: i64, blank: T) -> Vec<T> {
    let length = series.len();
    if offset == 0 || length == 0 {
        return Vec::new();
    }
    let extended = length + offset.clamp(0, MAXIMUM_AHEAD) as usize;
    let mut placed = vec![blank; extended];
    for (index, item) in std::mem::take(series).into_iter().enumerate() {
        let target = usize::try_from((index as i64).saturating_add(offset));
        if let Some(slot) = target.ok().and_then(|target| placed.get_mut(target)) {
            *slot = item;
        }
    }
    let ahead = placed.split_off(length);
    *series = placed;
    ahead
}

/// The per-bar series of a [`PlotOutput`] past the last bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlotAhead {
    pub values: Vec<Option<f64>>,
    pub colors: Vec<Option<u32>>,
}

/// The per-bar series of a [`MarkerOutput`] past the last bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkerAhead {
    pub values: Vec<bool>,
    pub prices: Vec<Option<f64>>,
    pub colors: Vec<Option<u32>>,
    pub texts: Vec<Option<String>>,
    pub text_colors: Vec<Option<u32>>,
}

/// The per-bar series of an [`ArrowOutput`] past the last bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArrowAhead {
    pub values: Vec<Option<f64>>,
    pub up_colors: Vec<Option<u32>>,
    pub down_colors: Vec<Option<u32>>,
}

/// The per-bar series of a [`FillOutput`] past the last bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FillAhead {
    pub colors: Vec<Option<u32>>,
    pub gradients: Vec<Option<FillGradient>>,
}

// MARK: Output structs

#[derive(Clone, Debug, PartialEq)]
pub struct PlotOutput {
    pub id: usize,
    pub title: Option<String>,
    pub values: Vec<Option<f64>>,
    pub color: u32,
    pub line_width: usize,
    pub style: PlotStyle,
    /// `plot.linestyle_*`.
    pub line_style: PlotLineStyle,
    pub colors: Vec<Option<u32>>,
    pub display: u32,
    pub hist_base: f64,
    /// `plot(offset = n)`: bars the plot is shifted by (positive moves it later). Applied when the
    /// run's output is read.
    pub offset: i64,
    /// `show_last`: only the last this many bars the values were computed on are drawn.
    pub show_last: Option<usize>,
    /// The first position, counting `values` and then `ahead`, that `show_last` leaves to be
    /// drawn (see [`Self::draws`]). Set by [`Self::shifted`].
    pub drawn_from: usize,
    /// What `offset` pushed past the last bar.
    pub ahead: PlotAhead,
    /// `force_overlay`: draw on the main chart even when the script has its own pane.
    pub force_overlay: bool,
    /// `editable = false` keeps the output out of the Style settings.
    pub editable: bool,
}

/// A line, label, box or polyline with `time_anchored` has its x in Unix milliseconds while the
/// runtime holds it, and in bar indexes, like any other, in a run's output.
#[derive(Clone, Debug, PartialEq)]
pub struct LineOutput {
    pub id: usize,
    pub x1: i64,
    pub y1: f64,
    pub x2: i64,
    pub y2: f64,
    pub color: u32,
    pub width: usize,
    pub style: LineStyle,
    pub extend: LineExtend,
    pub time_anchored: bool,
    /// `force_overlay`: draw on the main chart even when the script has its own pane.
    pub force_overlay: bool,
}

impl LineOutput {
    pub fn is_complete(&self) -> bool {
        index_is_known(self.x1)
            && index_is_known(self.x2)
            && price_is_known(self.y1)
            && price_is_known(self.y2)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LabelOutput {
    pub id: usize,
    pub x: i64,
    pub y: f64,
    pub text: String,
    pub color: Option<u32>,
    pub text_color: u32,
    pub style: LabelStyle,
    pub size: Size,
    pub font_family: FontFamily,
    pub tooltip: Option<String>,
    pub text_align: TextAlign,
    pub yloc: YLocation,
    pub time_anchored: bool,
    /// `force_overlay`: draw on the main chart even when the script has its own pane.
    pub force_overlay: bool,
}

impl LabelOutput {
    /// A label placed above or below its bar needs no price.
    pub fn is_complete(&self) -> bool {
        index_is_known(self.x) && (self.yloc != YLocation::Price || price_is_known(self.y))
    }
}

/// Which chart corner a screen-anchored label measures its pixel distances from.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ScreenCorner {
    #[default]
    LeftUpper,
    LeftLower,
    RightLower,
    RightUpper,
}

/// A text label placed in pixels from a chart plot corner (MQL5 `OBJ_LABEL`).
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenLabelOutput {
    pub id: usize,
    pub text: String,
    pub corner: ScreenCorner,
    /// Horizontal pixel distance from the chosen corner.
    pub x: f32,
    /// Vertical pixel distance from the chosen corner.
    pub y: f32,
    /// Which point of the measured text box the distance lands on: 0 left/top, 1 right/bottom.
    pub anchor_x: f32,
    pub anchor_y: f32,
    pub text_color: u32,
    pub size: Size,
    pub font_family: FontFamily,
    pub tooltip: Option<String>,
    /// `force_overlay`: draw on the main chart even when the script has its own pane.
    pub force_overlay: bool,
}

/// An upright line across the whole height of its plot (MQL5 `OBJ_VLINE`). It has no price, so
/// no scale is fitted to it.
#[derive(Clone, Debug, PartialEq)]
pub struct VerticalLineOutput {
    pub id: usize,
    /// The bar it stands on.
    pub x: i64,
    pub color: u32,
    pub width: usize,
    pub style: LineStyle,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoxOutput {
    pub id: usize,
    pub left: i64,
    pub top: f64,
    pub right: i64,
    pub bottom: f64,
    pub border_color: Option<u32>,
    pub border_width: usize,
    pub background_color: Option<u32>,
    pub border_style: LineStyle,
    pub extend: LineExtend,
    pub text: String,
    pub text_color: u32,
    pub text_size: Size,
    pub text_font_family: FontFamily,
    pub text_horizontal_align: TextAlign,
    pub text_vertical_align: TextAlign,
    pub time_anchored: bool,
    /// `force_overlay`: draw on the main chart even when the script has its own pane.
    pub force_overlay: bool,
}

impl BoxOutput {
    pub fn is_complete(&self) -> bool {
        index_is_known(self.left)
            && index_is_known(self.right)
            && price_is_known(self.top)
            && price_is_known(self.bottom)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableOutput {
    pub id: usize,
    pub position: TablePosition,
    pub columns: usize,
    pub rows: usize,
    pub background_color: Option<u32>,
    pub border_color: Option<u32>,
    pub border_width: usize,
    pub frame_color: Option<u32>,
    pub frame_width: usize,
    pub cells: Vec<TableCell>,
    /// `force_overlay`: draw on the main chart even when the script has its own pane.
    pub force_overlay: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableCell {
    pub column: usize,
    pub row: usize,
    pub text: String,
    pub text_color: u32,
    pub background_color: Option<u32>,
    pub text_size: Size,
    pub text_font_family: FontFamily,
    pub column_span: usize,
    pub row_span: usize,
    pub text_horizontal_align: TextAlign,
    pub text_vertical_align: TextAlign,
    pub width: f64,
    pub height: f64,
    /// Shown while the pointer rests on the cell; `None` for an empty or `na` string.
    pub tooltip: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ColorOutput {
    pub id: usize,
    pub title: Option<String>,
    pub colors: Vec<Option<u32>>,
    /// `offset`: bars the colours are shifted by (positive moves them later). Applied when the
    /// run's output is read.
    pub offset: i64,
    /// The colours `offset` pushed past the last bar.
    pub ahead: Vec<Option<u32>>,
    /// `show_last`: only the last this many bars the script ran on keep their colour.
    pub show_last: Option<usize>,
    /// `editable = false` keeps the output out of the Style settings.
    pub editable: bool,
}

impl ColorOutput {
    /// The colours with `show_last` and `offset` applied. A bar left without a colour (`na`)
    /// keeps its default look.
    pub fn finished(mut self) -> Self {
        if let Some(last) = self.show_last.take() {
            let hidden = self.colors.len().saturating_sub(last);
            for color in &mut self.colors[..hidden] {
                *color = None;
            }
        }
        let offset = std::mem::take(&mut self.offset);
        self.ahead = displace(&mut self.colors, offset, None);
        self
    }

    /// `barcolor`'s colours. Unlike every other output, TradingView widens its `show_last` window
    /// by `offset`: the shifted colours show on the last `show_last + offset` bars of the chart
    /// (none when that is not positive).
    pub fn finished_bar_colors(mut self) -> Self {
        let offset = std::mem::take(&mut self.offset);
        self.ahead = displace(&mut self.colors, offset, None);
        if let Some(last) = self.show_last.take() {
            let window = (last as i64).saturating_add(offset).max(0) as usize;
            let hidden = self.colors.len().saturating_sub(window);
            self.colors[..hidden].fill(None);
            if window == 0 {
                self.ahead.clear();
            }
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HorizontalLine {
    pub id: usize,
    pub value: f64,
    pub color: u32,
    pub title: Option<String>,
    /// `hline.style_*`: solid, dotted or dashed (TradingView's default).
    pub style: LineStyle,
    /// `linewidth`, in pixels: at least 1, 1 when the script gives none (TradingView's default).
    pub width: usize,
    /// A hidden level stays in the output, as a hidden plot does: a `fill()` may span it.
    pub display: u32,
    /// `editable = false` keeps the output out of the Style settings.
    pub editable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CandleOutput {
    pub id: usize,
    pub title: Option<String>,
    pub bars: Vec<Option<CandleBar>>,
    pub display: u32,
    /// `plotbar()`: OHLC bars (a stem with open and close ticks) rather than candles.
    pub bar_style: bool,
    /// `editable = false` keeps the output out of the Style settings.
    pub editable: bool,
    /// `show_last`: only the last this many bars are drawn.
    pub show_last: Option<usize>,
    pub force_overlay: bool,
}

impl CandleOutput {
    /// The bars with `show_last` applied.
    pub fn finished(mut self) -> Self {
        if let Some(last) = self.show_last.take() {
            let hidden = self.bars.len().saturating_sub(last);
            for bar in &mut self.bars[..hidden] {
                *bar = None;
            }
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CandleBar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub color: Option<u32>,
    pub wick_color: Option<u32>,
    pub border_color: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinefillOutput {
    pub id: usize,
    pub line1: usize,
    pub line2: usize,
    pub color: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillGradient {
    pub top: f64,
    pub bottom: f64,
    pub top_color: u32,
    pub bottom_color: u32,
}

/// The two outputs a `fill()` spans, by id: two plots or two hlines, never one of each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FillAnchors {
    Plots(usize, usize),
    Hlines(usize, usize),
}

impl FillAnchors {
    pub fn has_plot(self, id: usize) -> bool {
        matches!(self, Self::Plots(a, b) if a == id || b == id)
    }

    pub fn has_hline(self, id: usize) -> bool {
        matches!(self, Self::Hlines(a, b) if a == id || b == id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FillOutput {
    pub id: usize,
    pub anchors: FillAnchors,
    /// Every colour of the call is a `const`: a band between hlines then belongs to no bar and
    /// spans the pane. Set when the run's output is read.
    pub constant: bool,
    pub colors: Vec<Option<u32>>,
    pub title: Option<String>,
    pub gradients: Vec<Option<FillGradient>>,
    /// `fillgaps = true`: a bar where a plot is `na` is filled as if the plot ran straight from
    /// the bar before to the bar after (see [`fill_gaps`]). Otherwise only bars where both plots
    /// have a value are filled.
    pub fill_gaps: bool,
    /// `show_last`: only the last this many of the chart's bars are filled, whatever the plots'
    /// own `show_last` and `offset`.
    pub show_last: Option<usize>,
    /// The first position `show_last` leaves to be filled (see [`Self::draws`]). Set as the
    /// run's output is read.
    pub drawn_from: usize,
    /// What lies past the view of a `fillgaps` fill, indexed once the output is laid on the
    /// chart's bars ([`VisualOutput::index_fill_gaps`]); without it the drawing builds one itself.
    pub gap_index: Option<Arc<fill_gaps::GapIndex>>,
    /// `editable = false` keeps the output out of the Style settings.
    pub editable: bool,
    /// The colours past the last bar, under the parts of shifted plots that reach there.
    pub ahead: FillAhead,
}

impl FillOutput {
    /// Whether the fill is drawn at position `slot` of its plots' bars and what is past them.
    pub fn draws(&self, slot: usize) -> bool {
        slot >= self.drawn_from
    }

    /// The run each bar's segment is in: its colour, or just that it has a gradient.
    fn run_keys(&self) -> Vec<Option<u64>> {
        if self.gradients.is_empty() {
            self.colors
                .iter()
                .map(|color| color.map(u64::from))
                .collect()
        } else {
            self.gradients
                .iter()
                .map(|gradient| gradient.map(|_| 0))
                .collect()
        }
    }

    /// The index of a `fillgaps` fill between plots with these values.
    pub fn index_gaps(&self, top: &[Option<f64>], bottom: &[Option<f64>]) -> fill_gaps::GapIndex {
        fill_gaps::GapIndex::new(top, bottom, &self.run_keys())
    }

    /// The two plots of a `fillgaps = true` fill on each of the `count` bars in view, with `tail`
    /// more bars after them, as [`fill_gaps::bridge`] makes them in the coordinate `axis` gives.
    pub fn bridged(
        &self,
        top: &[Option<f64>],
        bottom: &[Option<f64>],
        count: usize,
        tail: usize,
        axis: &dyn Fn(f64) -> f64,
    ) -> Vec<Option<(f64, f64)>> {
        let built;
        let index = match &self.gap_index {
            Some(index) => index.as_ref(),
            None => {
                built = self.index_gaps(top, bottom);
                &built
            }
        };
        fill_gaps::bridge(&fill_gaps::Fill {
            count,
            span: count + tail,
            top,
            bottom,
            index,
            axis,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarkerOutput {
    pub id: usize,
    pub kind: MarkerKind,
    pub title: Option<String>,
    pub values: Vec<bool>,
    pub character: Option<String>,
    pub color: u32,
    pub location: MarkerLocation,
    pub style: MarkerShape,
    pub prices: Vec<Option<f64>>,
    pub colors: Vec<Option<u32>>,
    pub size: Size,
    /// `text`: what is written beside each marker, per bar (a script may build it from a series).
    pub texts: Vec<Option<String>>,
    /// `textcolor`, per bar.
    pub text_colors: Vec<Option<u32>>,
    /// `offset`: bars the markers are shifted by (positive moves them later). Applied when the
    /// run's output is read.
    pub offset: i64,
    /// The markers `offset` pushed past the last bar.
    pub ahead: MarkerAhead,
    /// Vertical screen-pixel shift (positive moves down): MQL5 `PLOT_ARROW_SHIFT`.
    pub offset_px: f32,
    /// `show_last`: only the last this many bars the script ran on keep their marker.
    pub show_last: Option<usize>,
    pub display: u32,
    pub force_overlay: bool,
    /// `editable = false` keeps the output out of the Style settings.
    pub editable: bool,
}

impl MarkerOutput {
    /// The markers with `show_last` and then `offset` applied.
    pub fn finished(mut self) -> Self {
        let length = self.values.len();
        if let Some(last) = self.show_last.take() {
            let hidden = length.saturating_sub(last);
            for value in self.values.iter_mut().take(hidden) {
                *value = false;
            }
        }
        let offset = std::mem::take(&mut self.offset);
        self.ahead = MarkerAhead {
            values: displace(&mut self.values, offset, false),
            prices: displace(&mut self.prices, offset, None),
            colors: displace(&mut self.colors, offset, None),
            texts: displace(&mut self.texts, offset, None),
            text_colors: displace(&mut self.text_colors, offset, None),
        };
        self
    }
}

/// `plotarrow()`: an up arrow below the bar for each positive value, a down arrow above it for each
/// negative one, longer the larger the value.
#[derive(Clone, Debug, PartialEq)]
pub struct ArrowOutput {
    pub id: usize,
    pub title: Option<String>,
    pub values: Vec<Option<f64>>,
    pub up_colors: Vec<Option<u32>>,
    pub down_colors: Vec<Option<u32>>,
    /// Bars the arrows are shifted by (positive moves them later). Applied when the run's output
    /// is read.
    pub offset: i64,
    /// The arrows `offset` pushed past the last bar.
    pub ahead: ArrowAhead,
    /// `show_last`: only the last this many bars the script ran on keep their arrow.
    pub show_last: Option<usize>,
    /// The shortest and the longest arrow, in pixels.
    pub min_height: f64,
    pub max_height: f64,
    pub display: u32,
    pub force_overlay: bool,
}

impl ArrowOutput {
    /// The arrows with `show_last` and then `offset` applied.
    pub fn finished(mut self) -> Self {
        let length = self.values.len();
        if let Some(last) = self.show_last.take() {
            let hidden = length.saturating_sub(last);
            for value in self.values.iter_mut().take(hidden) {
                *value = None;
            }
        }
        let offset = std::mem::take(&mut self.offset);
        self.ahead = ArrowAhead {
            values: displace(&mut self.values, offset, None),
            up_colors: displace(&mut self.up_colors, offset, None),
            down_colors: displace(&mut self.down_colors, offset, None),
        };
        self
    }

    /// The longest absolute value over the whole series, which `max_height` belongs to.
    pub fn largest(&self) -> f64 {
        self.values
            .iter()
            .chain(&self.ahead.values)
            .flatten()
            .fold(0.0, |largest, value| largest.max(value.abs()))
    }

    /// The arrow's length in pixels for `value`: `min_height` for the smallest, `max_height` at
    /// `largest`, in proportion between.
    pub fn height(&self, value: f64, largest: f64) -> f64 {
        if largest <= 0.0 {
            return self.min_height;
        }
        self.min_height + (self.max_height - self.min_height) * (value.abs() / largest)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PolylineOutput {
    pub id: usize,
    pub points: Vec<PolylinePoint>,
    pub closed: bool,
    pub line_color: Option<u32>,
    pub fill_color: Option<u32>,
    pub style: LineStyle,
    pub width: usize,
    pub curved: bool,
    pub time_anchored: bool,
    /// `force_overlay`: draw on the main chart even when the script has its own pane.
    pub force_overlay: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PolylinePoint {
    pub index: i64,
    pub price: f64,
}

impl PlotOutput {
    /// Whether position `slot` (of `values` and then `ahead`) is drawn. `show_last` hides the
    /// others without removing them: as on TradingView, a `fill()` still spans them and the price
    /// scale still reaches them.
    pub fn draws(&self, slot: usize) -> bool {
        slot >= self.drawn_from
    }

    /// The value in slot `slot` of `values`, unless there is none or `show_last` hides it.
    pub fn drawn_value(&self, slot: usize) -> Option<f64> {
        let value = self.values.get(slot).copied().flatten();
        value.filter(|_| self.draws(slot))
    }

    /// The values of every bar and then those past the last, padded to `ahead` of them.
    pub fn through(&self, ahead: usize) -> Vec<Option<f64>> {
        let mut values = self.values.clone();
        values.extend_from_slice(&self.ahead.values);
        values.resize(self.values.len() + ahead, None);
        values
    }

    /// The plot with `offset` applied: the value of bar `i` shown on bar `i + offset`. `show_last`
    /// counts the bars the values were computed on, so what it leaves moves with them.
    pub fn shifted(mut self) -> Self {
        let offset = std::mem::take(&mut self.offset);
        self.drawn_from = self.show_last.map_or(0, |last| {
            let first = self.values.len().saturating_sub(last) as i64;
            first.saturating_add(offset).max(0) as usize
        });
        self.ahead = PlotAhead {
            values: displace(&mut self.values, offset, None),
            colors: displace(&mut self.colors, offset, None),
        };
        self
    }
}

impl FillOutput {
    /// Shifts the colours along with the plots the fill spans. TradingView moves them by the
    /// smaller of the two plots' offsets.
    pub(crate) fn shifted(mut self, offset: i64) -> Self {
        // Its `show_last` counts chart bars, whatever the colours and the plots are shifted by.
        self.drawn_from = self.show_last.map_or(0, |last| {
            self.colors
                .len()
                .max(self.gradients.len())
                .saturating_sub(last)
        });
        self.ahead = FillAhead {
            colors: displace(&mut self.colors, offset, None),
            gradients: displace(&mut self.gradients, offset, None),
        };
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_and_extend_helpers() {
        assert!(MarkerShape::TriangleDown.points_down());
        assert!(!MarkerShape::Circle.points_down());
        assert!(MarkerLocation::BelowBar.is_below());
        assert!(!MarkerLocation::AboveBar.is_below());
        assert!(MarkerLocation::BelowBar.text_below() && MarkerLocation::Top.text_below());
        assert!(!MarkerLocation::AboveBar.text_below() && !MarkerLocation::Bottom.text_below());
        assert!(!MarkerLocation::Top.hangs_off_bar() && !MarkerLocation::Bottom.hangs_off_bar());
        assert!(LineExtend::Both.extends_left() && LineExtend::Both.extends_right());
        assert!(!LineExtend::Right.extends_left());
        use LineExtend::{Both, Left, None, Right};
        for (a, b, shared) in [
            (Both, Both, Both),
            (Both, Right, Right),
            (Left, Both, Left),
            (Left, Right, None),
            (Right, None, None),
        ] {
            assert_eq!((a.shared(b), b.shared(a)), (shared, shared), "{a:?} {b:?}");
        }
    }

    #[test]
    fn table_position_parts() {
        assert_eq!(TablePosition::TopLeft.vertical(), Vertical::Top);
        assert_eq!(TablePosition::TopLeft.horizontal(), Horizontal::Left);
        assert_eq!(TablePosition::MiddleCenter.vertical(), Vertical::Middle);
        assert_eq!(TablePosition::BottomRight.horizontal(), Horizontal::Right);
    }

    #[test]
    fn drawing_completeness() {
        let line = LineOutput {
            id: 0,
            x1: 1,
            y1: 10.0,
            x2: MISSING_INDEX,
            y2: f64::NAN,
            color: 0,
            width: 1,
            style: LineStyle::Solid,
            extend: LineExtend::None,
            time_anchored: false,
            force_overlay: false,
        };
        assert!(!line.is_complete());
    }

    fn arrows(values: &[Option<f64>]) -> ArrowOutput {
        ArrowOutput {
            ahead: Default::default(),
            id: 0,
            title: None,
            values: values.to_vec(),
            up_colors: vec![Some(1); values.len()],
            down_colors: vec![Some(2); values.len()],
            offset: 0,
            show_last: None,
            min_height: 5.0,
            max_height: 100.0,
            display: DISPLAY_ALL,
            force_overlay: false,
        }
    }

    #[test]
    fn an_arrows_length_is_in_proportion_to_the_largest_value() {
        let output = arrows(&[Some(2.0), Some(-8.0), None, Some(4.0)]);
        let largest = output.largest();
        assert_eq!(largest, 8.0);
        assert_eq!(output.height(8.0, largest), 100.0);
        assert_eq!(
            output.height(-8.0, largest),
            100.0,
            "the sign does not matter"
        );
        assert_eq!(output.height(0.0, largest), 5.0);
        assert_eq!(output.height(4.0, largest), 52.5);
        assert_eq!(
            output.height(1.0, 0.0),
            5.0,
            "no non-zero value: the minimum"
        );
    }

    #[test]
    fn arrows_are_trimmed_to_the_last_bars_and_then_shifted() {
        let mut output = arrows(&[Some(1.0), Some(-2.0), Some(3.0), Some(4.0)]);
        output.up_colors = vec![Some(10), Some(11), Some(12), Some(13)];
        output.offset = 1;
        let shifted = output.clone().finished();
        assert_eq!(shifted.values, [None, Some(1.0), Some(-2.0), Some(3.0)]);
        assert_eq!(shifted.up_colors, [None, Some(10), Some(11), Some(12)]);
        assert_eq!(shifted.offset, 0, "applied once");
        output.offset = -1;
        assert_eq!(
            output.clone().finished().values,
            [Some(-2.0), Some(3.0), Some(4.0), None]
        );
        output.show_last = Some(2);
        assert_eq!(
            output.clone().finished().values,
            [None, Some(3.0), Some(4.0), None],
            "the last two bars' arrows, one bar earlier"
        );
        output.offset = 0;
        assert_eq!(output.finished().values, [None, None, Some(3.0), Some(4.0)]);
    }

    #[test]
    fn markers_are_trimmed_to_the_last_bars_and_then_shifted_with_their_text() {
        let mut output = MarkerOutput {
            ahead: Default::default(),
            id: 0,
            kind: MarkerKind::Shape,
            title: None,
            values: vec![true, false, true, true],
            character: None,
            color: 0,
            location: MarkerLocation::AboveBar,
            style: MarkerShape::TriangleUp,
            prices: vec![Some(1.0), None, Some(3.0), Some(4.0)],
            colors: vec![Some(10), Some(11), Some(12), Some(13)],
            size: Size::Auto,
            texts: ["a", "", "c", "d"]
                .map(|text| (!text.is_empty()).then(|| text.to_owned()))
                .to_vec(),
            text_colors: vec![Some(20), Some(21), Some(22), Some(23)],
            offset: 1,
            offset_px: 0.0,
            show_last: None,
            display: 0,
            force_overlay: false,
            editable: true,
        };
        let shifted = output.clone().finished();
        assert_eq!(shifted.values, [false, true, false, true]);
        assert_eq!(shifted.prices, [None, Some(1.0), None, Some(3.0)]);
        assert_eq!(shifted.colors, [None, Some(10), Some(11), Some(12)]);
        assert_eq!(
            shifted.texts,
            [None, Some("a".to_owned()), None, Some("c".to_owned())]
        );
        assert_eq!(shifted.text_colors, [None, Some(20), Some(21), Some(22)]);
        assert_eq!(shifted.offset, 0, "applied once");
        output.offset = -1;
        assert_eq!(
            output.clone().finished().values,
            [false, true, true, false],
            "pushed past the first bar is gone, and bar 3 slides into 2"
        );
        output.show_last = Some(2);
        assert_eq!(
            output.clone().finished().values,
            [false, true, true, false],
            "the last two bars' markers, one bar earlier"
        );
        output.offset = 0;
        assert_eq!(output.finished().values, [false, false, true, true]);
    }
}
