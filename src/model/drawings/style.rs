//! How a drawing looks: stroke, fill, text, line ends, extension and arrow statistics. Pure, no
//! egui types, and kept apart from the geometry so a style can be saved as a template, copied to
//! another drawing or become a tool's default without carrying any coordinates.
//!
//! Colours are straight `[r, g, b, a]` bytes where the alpha is the opacity (as in the chart
//! canvas), and every struct decodes from an older or partial row through `#[serde(default)]`.

use crate::i18n::{tr, tr_c};
use crate::model::chart::kind::{LineDash, PriceSource, Rgba};
use crate::model::drawings::tool::Caps;
use crate::model::fib::style::FibStyle;
use crate::model::forecast::style::{
    GhostOptions, MeasureOptions, PositionOptions, ProfileOptions, VwapOptions,
};
use crate::model::pattern::elliott::Degree;
use degenview_market_core::{TimeUnit, Timeframe};
use serde::{Deserialize, Serialize};

/// The thickest stroke a drawing may carry, in logical pixels.
pub const MAX_STROKE_WIDTH: f32 = 60.0;
/// The range of a drawing's text size, in points.
pub const TEXT_SIZE_RANGE: (f32, f32) = (8.0, 72.0);

/// The blue the generic style (and the trend line) is drawn in.
pub const BLUE: Rgba = [41, 98, 255, 255];

/// The blue a trend line is drawn in.
pub const TREND_LINE_COLOR: Rgba = [10, 132, 255, 255];
/// The width a trend line is drawn at.
pub const TREND_LINE_WIDTH: f32 = 1.5;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct StrokeStyle {
    pub color: Rgba,
    pub width: f32,
    pub dash: LineDash,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            color: BLUE,
            width: 2.0,
            dash: LineDash::Solid,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct FillStyle {
    pub enabled: bool,
    pub color: Rgba,
}

impl Default for FillStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [BLUE[0], BLUE[1], BLUE[2], 51],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HorizontalAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl HorizontalAlign {
    pub const ALL: [Self; 3] = [Self::Left, Self::Center, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => tr!("Left"),
            Self::Center => tr!("Center"),
            Self::Right => tr!("Right"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerticalAlign {
    Top,
    #[default]
    Middle,
    Bottom,
}

impl VerticalAlign {
    pub const ALL: [Self; 3] = [Self::Top, Self::Middle, Self::Bottom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => tr!("Top"),
            Self::Middle => tr!("Middle"),
            Self::Bottom => tr!("Bottom"),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct TextStyle {
    pub color: Rgba,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub align: HorizontalAlign,
    pub valign: VerticalAlign,
    /// How the text is turned on a line. Only lines read it, and it stays out of every stored
    /// row that keeps the default.
    #[serde(skip_serializing_if = "is_default_orientation")]
    pub orientation: TextOrientation,
    /// A mark's or a wave's text was given a colour of its own, so it no longer follows the
    /// symbol's, even while the two happen to be the same. Set by [`DrawingStyle::recolor`] and
    /// [`DrawingStyle::recolor_text`].
    #[serde(skip_serializing_if = "is_false")]
    pub own_color: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            color: BLUE,
            size: 14.0,
            bold: false,
            italic: false,
            align: HorizontalAlign::Center,
            valign: VerticalAlign::Middle,
            orientation: TextOrientation::Along,
            own_color: false,
        }
    }
}

/// How the text on a line is turned.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TextOrientation {
    /// Turned to follow the line, never upside down.
    #[default]
    Along,
    Horizontal,
    /// Read from the bottom up.
    Vertical,
}

fn is_default_orientation(value: &TextOrientation) -> bool {
    *value == TextOrientation::Along
}

/// What one end of a line looks like.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnd {
    #[default]
    Plain,
    Arrow,
}

impl LineEnd {
    pub const ALL: [Self; 2] = [Self::Plain, Self::Arrow];

    pub fn label(self) -> &'static str {
        match self {
            Self::Plain => tr!("Plain"),
            Self::Arrow => tr!("Arrow"),
        }
    }
}

/// A second line drawn through the middle of a shape (the rectangle's).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct MiddleLine {
    pub enabled: bool,
    pub color: Rgba,
    pub width: f32,
    pub dash: LineDash,
}

impl Default for MiddleLine {
    fn default() -> Self {
        Self {
            enabled: false,
            color: BLUE,
            width: 1.0,
            dash: LineDash::Dashed,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StatsPosition {
    Left,
    #[default]
    Center,
    Right,
}

impl StatsPosition {
    pub const ALL: [Self; 3] = [Self::Left, Self::Center, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => tr!("Left"),
            Self::Center => tr!("Center"),
            Self::Right => tr!("Right"),
        }
    }
}

/// Which measurements an arrow prints beside itself.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct ArrowStats {
    pub price_range: bool,
    pub percent: bool,
    pub bars: bool,
    pub time: bool,
    pub distance: bool,
    pub angle: bool,
    pub position: StatsPosition,
    /// Show them on an unselected arrow too; off prints them only while it is selected.
    pub always_show: bool,
    /// Annualised return of the close sequence between the two anchors (365-day basis).
    pub annualized: bool,
    /// Max drawdown of the close sequence between the two anchors.
    pub max_drawdown: bool,
    /// Sharpe ratio of the close sequence between the two anchors.
    pub sharpe: bool,
    /// Calmar ratio of the close sequence between the two anchors.
    pub calmar: bool,
    /// Annualised volatility of the close sequence between the two anchors.
    pub volatility: bool,
    /// Annualised risk-free rate used by Sharpe, stored as a decimal (0.05 = 5%).
    pub risk_free_rate: f64,
}

impl ArrowStats {
    pub fn any(&self) -> bool {
        self.price_range
            || self.percent
            || self.bars
            || self.time
            || self.distance
            || self.angle
            || self.annualized
            || self.max_drawdown
            || self.sharpe
            || self.calmar
            || self.volatility
    }
}

/// The widest a text box may be told to wrap at, in logical pixels.
pub const MAX_BOX_WIDTH: f32 = 2_000.0;
/// The narrowest, and the width a wrapping box has when its style does not say.
pub const MIN_BOX_WIDTH: f32 = 60.0;
pub const DEFAULT_BOX_WIDTH: f32 = 200.0;

/// The border of a text box (a note, a callout, a table). It is separate from the stroke, which a
/// note's connector and a pin's glyph use, because TradingView colours the two apart.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct BorderStyle {
    pub enabled: bool,
    pub color: Rgba,
    pub width: f32,
    pub dash: LineDash,
}

impl Default for BorderStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            color: BLUE,
            width: 1.0,
            dash: LineDash::Solid,
        }
    }
}

/// The pins a signpost can carry on its marker, the way TradingView offers an emoji there. The
/// app's text renderer cannot draw colour emoji (the colour fonts are bitmaps), so these are
/// monochrome symbols, painted white on the marker's disc. Every one is in the fonts egui bundles,
/// the only fonts every platform has (the macOS system fonts cover more, but a Linux build would draw
/// a box for them), and a test checks each against exactly those. A fixed list, named rather than
/// stored as characters, so a stored row says what it means and cannot hold anything else.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Emoji {
    #[default]
    Star,
    StarOutline,
    Flag,
    WhiteFlag,
    Skull,
    Radiation,
    Scales,
    Crown,
    Dollar,
    Euro,
    Pound,
    Yen,
    Swords,
    Infinity,
    Comet,
    Gear,
    Atom,
    Cycle,
    Pickaxe,
    Umbrella,
    Snowman,
    Clover,
    Peace,
    YinYang,
    Circle,
    Square,
}

impl Emoji {
    pub const ALL: [Self; 26] = [
        Self::Star,
        Self::StarOutline,
        Self::Flag,
        Self::WhiteFlag,
        Self::Skull,
        Self::Radiation,
        Self::Scales,
        Self::Crown,
        Self::Dollar,
        Self::Euro,
        Self::Pound,
        Self::Yen,
        Self::Swords,
        Self::Infinity,
        Self::Comet,
        Self::Gear,
        Self::Atom,
        Self::Cycle,
        Self::Pickaxe,
        Self::Umbrella,
        Self::Snowman,
        Self::Clover,
        Self::Peace,
        Self::YinYang,
        Self::Circle,
        Self::Square,
    ];

    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Star => "\u{2605}",
            Self::StarOutline => "\u{2606}",
            Self::Flag => "\u{2691}",
            Self::WhiteFlag => "\u{2690}",
            Self::Skull => "\u{2620}",
            Self::Radiation => "\u{2622}",
            Self::Scales => "\u{2696}",
            Self::Crown => "\u{265B}",
            Self::Dollar => "\u{0024}",
            Self::Euro => "\u{20AC}",
            Self::Pound => "\u{00A3}",
            Self::Yen => "\u{00A5}",
            Self::Swords => "\u{2694}",
            Self::Infinity => "\u{221E}",
            Self::Comet => "\u{2604}",
            Self::Gear => "\u{2699}",
            Self::Atom => "\u{269B}",
            Self::Cycle => "\u{21BB}",
            Self::Pickaxe => "\u{26CF}",
            Self::Umbrella => "\u{2602}",
            Self::Snowman => "\u{2603}",
            Self::Clover => "\u{2618}",
            Self::Peace => "\u{262E}",
            Self::YinYang => "\u{262F}",
            Self::Circle => "\u{25CB}",
            Self::Square => "\u{25A0}",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Star => tr!("Star"),
            Self::StarOutline => tr!("Outlined star"),
            Self::Flag => tr!("Flag"),
            Self::WhiteFlag => tr!("White flag"),
            Self::Skull => tr!("Skull"),
            Self::Radiation => tr!("Radiation"),
            Self::Scales => tr_c!("icon", "Scales"),
            Self::Crown => tr!("Crown"),
            Self::Dollar => tr!("Dollar"),
            Self::Euro => tr!("Euro"),
            Self::Pound => tr!("Pound"),
            Self::Yen => tr!("Yen"),
            Self::Swords => tr!("Swords"),
            Self::Infinity => tr!("Infinity"),
            Self::Comet => tr!("Comet"),
            Self::Gear => tr!("Gear"),
            Self::Atom => tr!("Atom"),
            Self::Cycle => tr!("Cycle"),
            Self::Pickaxe => tr!("Pickaxe"),
            Self::Umbrella => tr!("Umbrella"),
            Self::Snowman => tr!("Snowman"),
            Self::Clover => tr!("Clover"),
            Self::Peace => tr!("Peace"),
            Self::YinYang => tr!("Yin and yang"),
            Self::Circle => tr!("Circle"),
            Self::Square => tr!("Square"),
        }
    }
}

/// How many extra lines a pitchfork can carry besides its median.
pub const PITCHFORK_LEVELS: usize = 9;
/// How many extra lines a parallel channel can carry besides its two edges and its middle line.
pub const CHANNEL_LEVELS: usize = 4;
/// The most a level may sit from the median or the base, as a ratio.
pub const MAX_LEVEL_RATIO: f32 = 100.0;
/// The most standard deviations a regression band may sit from its base line.
pub const MAX_DEVIATION: f32 = 50.0;

/// One extra line of a channel or a pitchfork: where it sits, as a ratio of the construction's
/// width, and how it is drawn. A pitchfork draws it on both sides of the median.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Level {
    pub ratio: f32,
    pub line: MiddleLine,
}

impl Default for Level {
    fn default() -> Self {
        Self {
            ratio: 1.0,
            line: MiddleLine::default(),
        }
    }
}

fn level(ratio: f32, color: Rgba, enabled: bool) -> Level {
    Level {
        ratio,
        line: MiddleLine {
            enabled,
            color,
            width: 2.0,
            dash: LineDash::Solid,
        },
    }
}

/// The pitchfork's levels as the Charting Library draws a new one: 0.5 and 1 on, the rest
/// off until the user asks for them.
pub fn default_pitchfork_levels() -> [Level; PITCHFORK_LEVELS] {
    [
        level(0.25, [255, 183, 77, 255], false),
        level(0.382, [129, 199, 132, 255], false),
        level(0.5, [8, 153, 129, 255], true),
        level(0.618, [8, 153, 129, 255], false),
        level(0.75, [0, 188, 212, 255], false),
        level(1.0, [41, 98, 255, 255], true),
        level(1.5, [156, 39, 176, 255], false),
        level(1.75, [233, 30, 99, 255], false),
        level(2.0, [247, 124, 128, 255], false),
    ]
}

/// The parallel channel's extra lines: off until asked for (its middle line is `middle_line`).
pub fn default_channel_levels() -> [Level; CHANNEL_LEVELS] {
    let line = |ratio: f32| Level {
        ratio,
        line: MiddleLine {
            enabled: false,
            color: BLUE,
            width: 1.0,
            dash: LineDash::Dashed,
        },
    };
    [line(0.25), line(0.75), line(-0.25), line(1.25)]
}

/// The regression trend's inputs and its three lines.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct RegressionOptions {
    pub source: PriceSource,
    /// Standard deviations above the base line; the band is drawn at `upper_dev * sigma`.
    pub upper_dev: f32,
    /// Standard deviations from the base line, written with the sign it is drawn at (-2 is two
    /// below).
    pub lower_dev: f32,
    /// The least-squares line itself (`enabled` shows it).
    pub base: MiddleLine,
    pub upper: MiddleLine,
    pub lower: MiddleLine,
    /// Print Pearson's R, the correlation of the price with the bar number.
    pub pearson: bool,
}

impl Default for RegressionOptions {
    fn default() -> Self {
        let band = MiddleLine {
            enabled: true,
            color: [41, 98, 255, 77],
            width: 2.0,
            dash: LineDash::Solid,
        };
        Self {
            source: PriceSource::Close,
            upper_dev: 2.0,
            lower_dev: -2.0,
            base: MiddleLine {
                enabled: true,
                color: [242, 54, 69, 77],
                width: 1.0,
                dash: LineDash::Dashed,
            },
            upper: band,
            lower: band,
            pearson: true,
        }
    }
}

/// What a chart pattern or an Elliott wave prints on itself.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct PatternOptions {
    /// The names of the pivots (X, A, B ..., the waves' labels).
    pub labels: bool,
    /// The Fibonacci ratios between a pattern's legs.
    pub ratios: bool,
    /// Decimal places of a ratio.
    pub precision: u8,
    /// The degree an Elliott wave's labels are written in.
    pub degree: Degree,
}

/// The most places a printed ratio may have.
pub const MAX_RATIO_PRECISION: u8 = 6;

impl Default for PatternOptions {
    fn default() -> Self {
        Self {
            labels: true,
            ratios: true,
            precision: 3,
            degree: Degree::default(),
        }
    }
}

fn is_default_pattern(options: &PatternOptions) -> bool {
    *options == PatternOptions::default()
}

fn is_default_position(options: &PositionOptions) -> bool {
    *options == PositionOptions::default()
}

fn is_default_ghost(options: &GhostOptions) -> bool {
    *options == GhostOptions::default()
}

fn is_default_vwap(options: &VwapOptions) -> bool {
    *options == VwapOptions::default()
}

fn is_default_profile(options: &ProfileOptions) -> bool {
    *options == ProfileOptions::default()
}

fn is_default_measure(options: &MeasureOptions) -> bool {
    *options == MeasureOptions::default()
}

fn is_default_pitchfork_levels(levels: &[Level; PITCHFORK_LEVELS]) -> bool {
    *levels == default_pitchfork_levels()
}

fn is_default_channel_levels(levels: &[Level; CHANNEL_LEVELS]) -> bool {
    *levels == default_channel_levels()
}

fn is_default_regression(options: &RegressionOptions) -> bool {
    *options == RegressionOptions::default()
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_default_border(border: &BorderStyle) -> bool {
    *border == BorderStyle::default()
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

/// The signpost's plate colour, and so the colour its emoji sits on until it is changed.
const SIGNPOST_BLUE: Rgba = [41, 98, 255, 255];

fn default_emoji_fill() -> Rgba {
    SIGNPOST_BLUE
}

fn is_default_emoji_fill(value: &Rgba) -> bool {
    *value == SIGNPOST_BLUE
}

fn is_default_emoji(value: &Emoji) -> bool {
    *value == Emoji::default()
}

/// How a drawing looks. Every field after `stats` belongs to the lines, channels and pitchforks
/// and is left out of a stored drawing while it holds its default, so a rectangle does not carry
/// nine pitchfork levels around in every saved layout and every synced record.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct DrawingStyle {
    pub stroke: StrokeStyle,
    pub fill: FillStyle,
    pub text: TextStyle,
    pub extend_left: bool,
    pub extend_right: bool,
    pub middle_line: MiddleLine,
    pub head_start: LineEnd,
    pub head_end: LineEnd,
    /// A dot at the middle of a line.
    pub middle_point: bool,
    /// The two end prices printed beside an arrow; a horizontal line's price tag on the axis.
    pub price_labels: bool,
    pub stats: ArrowStats,
    /// The pitchfork's extra lines, each drawn on both sides of the median.
    #[serde(skip_serializing_if = "is_default_pitchfork_levels")]
    pub pitchfork_levels: [Level; PITCHFORK_LEVELS],
    /// The parallel channel's extra lines, as ratios of the width from its first edge.
    #[serde(skip_serializing_if = "is_default_channel_levels")]
    pub channel_levels: [Level; CHANNEL_LEVELS],
    #[serde(skip_serializing_if = "is_default_regression")]
    pub regression: RegressionOptions,
    /// What a chart pattern or an Elliott wave prints on itself.
    #[serde(skip_serializing_if = "is_default_pattern")]
    pub pattern: PatternOptions,
    /// A position's account and risk (and a forecast's result colours).
    #[serde(skip_serializing_if = "is_default_position")]
    pub position: PositionOptions,
    #[serde(skip_serializing_if = "is_default_ghost")]
    pub ghost: GhostOptions,
    #[serde(skip_serializing_if = "is_default_vwap")]
    pub vwap: VwapOptions,
    #[serde(skip_serializing_if = "is_default_profile")]
    pub profile: ProfileOptions,
    #[serde(skip_serializing_if = "is_default_measure")]
    pub measure: MeasureOptions,
    /// A Fibonacci or Gann drawing's levels and switches. `None` is the tool's own defaults, which
    /// is what every other drawing carries, so none of them stores it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fib: Option<FibStyle>,
    /// Draw every line of a pitchfork in the median's colour.
    #[serde(skip_serializing_if = "is_false")]
    pub use_one_color: bool,
    /// The time tag a vertical line or a crossline puts on the time axis.
    #[serde(skip_serializing_if = "is_false")]
    pub time_label: bool,
    /// Keep the text but do not draw it.
    #[serde(skip_serializing_if = "is_false")]
    pub hide_text: bool,
    /// The border of a text box. Only the tools with [`Caps::BOX`](super::Caps::BOX) read it.
    #[serde(skip_serializing_if = "is_default_border")]
    pub border: BorderStyle,
    /// A signpost's emoji at its anchor, whether it is shown, and what it sits on.
    #[serde(skip_serializing_if = "is_default_emoji")]
    pub emoji: Emoji,
    #[serde(skip_serializing_if = "is_false")]
    pub emoji_shown: bool,
    #[serde(
        default = "default_emoji_fill",
        skip_serializing_if = "is_default_emoji_fill"
    )]
    pub emoji_fill: Rgba,
    /// Wrap a text box's text at `box_width`.
    #[serde(skip_serializing_if = "is_false")]
    pub wrap: bool,
    /// The width a wrapping text box is laid out at, in logical pixels; `0` is the tool's own.
    #[serde(skip_serializing_if = "is_zero")]
    pub box_width: f32,
}

impl Default for DrawingStyle {
    fn default() -> Self {
        Self {
            stroke: StrokeStyle::default(),
            fill: FillStyle::default(),
            text: TextStyle::default(),
            extend_left: false,
            extend_right: false,
            middle_line: MiddleLine::default(),
            head_start: LineEnd::Plain,
            head_end: LineEnd::Plain,
            middle_point: false,
            price_labels: false,
            stats: ArrowStats::default(),
            pitchfork_levels: default_pitchfork_levels(),
            channel_levels: default_channel_levels(),
            regression: RegressionOptions::default(),
            pattern: PatternOptions::default(),
            position: PositionOptions::default(),
            ghost: GhostOptions::default(),
            vwap: VwapOptions::default(),
            profile: ProfileOptions::default(),
            measure: MeasureOptions::default(),
            fib: None,
            use_one_color: false,
            time_label: false,
            hide_text: false,
            border: BorderStyle::default(),
            emoji: Emoji::default(),
            emoji_shown: false,
            emoji_fill: SIGNPOST_BLUE,
            wrap: false,
            box_width: 0.0,
        }
    }
}

impl DrawingStyle {
    /// The outer width of a wrapping text box in this style.
    pub fn wrapped_width(&self) -> f32 {
        if self.box_width > 0.0 {
            self.box_width.max(MIN_BOX_WIDTH)
        } else {
            DEFAULT_BOX_WIDTH
        }
    }

    /// A trend line's own look: a solid blue 1.5 px segment, its text in the same blue and
    /// below the line, as TradingView puts it.
    pub fn trend_line() -> Self {
        let mut style = Self::default();
        style.stroke.color = TREND_LINE_COLOR;
        style.stroke.width = TREND_LINE_WIDTH;
        style.text.color = TREND_LINE_COLOR;
        style.text.valign = VerticalAlign::Bottom;
        style
    }

    /// A style with `color` for the stroke, the text and the middle line, and `color` at
    /// `fill_alpha` for the fill.
    pub fn colored(color: Rgba, fill_alpha: u8, fill_enabled: bool) -> Self {
        let mut style = Self::default();
        style.stroke.color = color;
        style.text.color = color;
        style.middle_line.color = color;
        style.fill = FillStyle {
            enabled: fill_enabled,
            color: [color[0], color[1], color[2], fill_alpha],
        };
        style
    }

    /// Gives the drawing's line or symbol `color`. The text of a mark and the labels of a wave are
    /// in that colour too until they are given one of their own.
    pub fn recolor(&mut self, color: Rgba, caps: Caps) {
        if color == self.stroke.color {
            return;
        }
        let one_color = caps.has(Caps::WAVE) || !caps.has(Caps::WIDTH) && !caps.has(Caps::BOX);
        if one_color {
            // A text unlike the symbol has its own colour, whoever gave it: remembered before the
            // symbol can pass through that colour and take the text along.
            self.text.own_color |= self.text.color != self.stroke.color;
            if !self.text.own_color {
                self.text.color = color;
            }
        }
        self.stroke.color = color;
    }

    /// Gives the text a colour picked for it. Picking the symbol's colour ties the two together
    /// again.
    pub fn recolor_text(&mut self, color: Rgba) {
        if color == self.text.color {
            return;
        }
        self.text.color = color;
        self.text.own_color = color != self.stroke.color;
    }

    /// The style with every value brought into its valid range: finite, positive widths and
    /// sizes, so a hand-edited or damaged row cannot break the renderer.
    pub fn sanitized(mut self) -> Self {
        let width = |value: f32, fallback: f32| {
            if value.is_finite() {
                value.clamp(0.5, MAX_STROKE_WIDTH)
            } else {
                fallback
            }
        };
        self.stroke.width = width(self.stroke.width, 2.0);
        self.middle_line.width = width(self.middle_line.width, 1.0);
        let ratio = |value: f32, fallback: f32| {
            if value.is_finite() {
                value.clamp(-MAX_LEVEL_RATIO, MAX_LEVEL_RATIO)
            } else {
                fallback
            }
        };
        for (index, level) in self.pitchfork_levels.iter_mut().enumerate() {
            level.ratio = ratio(level.ratio, default_pitchfork_levels()[index].ratio);
            level.line.width = width(level.line.width, 2.0);
        }
        for (index, level) in self.channel_levels.iter_mut().enumerate() {
            level.ratio = ratio(level.ratio, default_channel_levels()[index].ratio);
            level.line.width = width(level.line.width, 1.0);
        }
        let deviation = |value: f32, fallback: f32| {
            if value.is_finite() {
                value.clamp(-MAX_DEVIATION, MAX_DEVIATION)
            } else {
                fallback
            }
        };
        let regression = &mut self.regression;
        regression.upper_dev = deviation(regression.upper_dev, 2.0);
        regression.lower_dev = deviation(regression.lower_dev, -2.0);
        for line in [
            &mut regression.base,
            &mut regression.upper,
            &mut regression.lower,
        ] {
            line.width = width(line.width, 1.0);
        }
        self.border.width = width(self.border.width, 1.0);
        self.pattern.precision = self.pattern.precision.min(MAX_RATIO_PRECISION);
        self.position = self.position.sanitized();
        self.ghost = self.ghost.sanitized();
        self.vwap = self.vwap.sanitized();
        self.profile = self.profile.sanitized();
        self.fib = self.fib.map(FibStyle::sanitized);
        self.box_width = if self.box_width.is_finite() {
            self.box_width.clamp(0.0, MAX_BOX_WIDTH)
        } else {
            0.0
        };
        self.text.size = if self.text.size.is_finite() {
            self.text.size.clamp(TEXT_SIZE_RANGE.0, TEXT_SIZE_RANGE.1)
        } else {
            14.0
        };
        self
    }
}

/// The switches a drawing's visibility has: each is a group of timeframes, so a drawing needs no
/// setting per length. The minutes row holds seconds too (the saved mask has no bit left for a
/// row of their own). A quarter row is 3 to 6 months, a year row 7 to 12.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VisibilityRow {
    Minutes,
    Hours,
    Days,
    Weeks,
    Months,
    Quarters,
    Years,
}

impl VisibilityRow {
    /// In the order the Visibility page lists them.
    pub const ALL: [Self; 7] = [
        Self::Minutes,
        Self::Hours,
        Self::Days,
        Self::Weeks,
        Self::Months,
        Self::Quarters,
        Self::Years,
    ];

    /// The row a timeframe is shown under.
    pub const fn of(timeframe: Timeframe) -> Self {
        match (timeframe.unit(), timeframe.count()) {
            (TimeUnit::Second | TimeUnit::Minute, _) => Self::Minutes,
            (TimeUnit::Hour, _) => Self::Hours,
            (TimeUnit::Day, _) => Self::Days,
            (TimeUnit::Week, _) => Self::Weeks,
            (TimeUnit::Month, 1..=2) => Self::Months,
            (TimeUnit::Month, 3..=6) => Self::Quarters,
            (TimeUnit::Month, _) => Self::Years,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Minutes => tr!("Second and minute candles"),
            Self::Hours => tr!("Hourly candles"),
            Self::Days => tr!("Daily candles"),
            Self::Weeks => tr!("Weekly candles"),
            Self::Months => tr!("Monthly candles"),
            Self::Quarters => tr!("Quarterly candles"),
            Self::Years => tr!("Yearly candles"),
        }
    }

    /// Each row owns one fixed bit, so the saved masks keep their meaning if the list of rows is
    /// ever reordered or extended. Minutes came last, after the first six were saved.
    const fn bit(self) -> u8 {
        match self {
            Self::Hours => 1 << 0,
            Self::Days => 1 << 1,
            Self::Weeks => 1 << 2,
            Self::Months => 1 << 3,
            Self::Quarters => 1 << 4,
            Self::Years => 1 << 5,
            Self::Minutes => MINUTES_BIT,
        }
    }
}

/// The timeframes a drawing shows on: a mask over [`VisibilityRow`]s; the default is every row.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Visibility {
    pub mask: u8,
}

const MINUTES_BIT: u8 = 1 << 6;
/// Set on every mask written with a Minutes bit. A mask without it was saved before minutes were
/// offered, and says nothing about them: they follow the Hours bit, so a drawing that showed on
/// every timeframe still does, and one hidden from hours stays hidden from minutes.
const HAS_MINUTES: u8 = 1 << 7;
const ALL_ROWS: u8 = 0b0111_1111;

impl Default for Visibility {
    fn default() -> Self {
        Self::ALL
    }
}

impl Visibility {
    pub const ALL: Self = Self {
        mask: ALL_ROWS | HAS_MINUTES,
    };

    /// The row bits in force: a mask saved before minutes existed gets its Minutes bit from the
    /// hours, and one that names no row (a damaged row) means every one, so a drawing can never be
    /// lost to being shown nowhere.
    fn effective(&self) -> u8 {
        let mut rows = self.mask & ALL_ROWS;
        if self.mask & HAS_MINUTES == 0 && rows & VisibilityRow::Hours.bit() != 0 {
            rows |= MINUTES_BIT;
        }
        match rows {
            0 => ALL_ROWS,
            rows => rows,
        }
    }

    pub fn shows_row(&self, row: VisibilityRow) -> bool {
        self.effective() & row.bit() != 0
    }

    pub fn shows(&self, timeframe: Timeframe) -> bool {
        self.shows_row(VisibilityRow::of(timeframe))
    }

    pub fn is_all(&self) -> bool {
        self.effective() == ALL_ROWS
    }

    /// `self` with `row` shown or hidden. Hiding the last one is refused: a drawing that shows
    /// nowhere could not be found again to change it.
    pub fn with_row(mut self, row: VisibilityRow, shown: bool) -> Self {
        let current = self.effective();
        let next = if shown {
            current | row.bit()
        } else {
            current & !row.bit()
        };
        if next != 0 {
            self.mask = next | HAS_MINUTES;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_row_shows(visibility: Visibility) -> bool {
        VisibilityRow::ALL
            .iter()
            .all(|row| visibility.shows_row(*row))
    }

    #[test]
    fn visibility_defaults_to_every_timeframe_and_decodes_from_nothing() {
        let visibility: Visibility = serde_json::from_str("{}").unwrap();
        assert!(visibility.is_all());
        assert!(every_row_shows(visibility));
        for timeframe in Timeframe::PRESETS {
            assert!(visibility.shows(timeframe));
        }
    }

    #[test]
    fn timeframes_are_shown_under_the_row_of_their_unit() {
        use VisibilityRow::*;
        let tf = |count, unit| Timeframe::new(count, unit).unwrap();
        let cases = [
            (Timeframe::MINUTE_1, Minutes),
            (tf(30, TimeUnit::Second), Minutes),
            (tf(22, TimeUnit::Minute), Minutes),
            (Timeframe::HOUR_1, Hours),
            (tf(24, TimeUnit::Hour), Hours),
            (Timeframe::DAY_1, Days),
            (tf(365, TimeUnit::Day), Days),
            (Timeframe::WEEK_1, Weeks),
            (tf(2, TimeUnit::Month), Months),
            (Timeframe::MONTH_1, Months),
            (Timeframe::MONTH_3, Quarters),
            (tf(6, TimeUnit::Month), Quarters),
            (tf(7, TimeUnit::Month), Years),
            (Timeframe::YEAR_1, Years),
        ];
        for (timeframe, row) in cases {
            assert_eq!(VisibilityRow::of(timeframe), row, "{timeframe}");
        }
    }

    #[test]
    fn a_damaged_visibility_mask_shows_everywhere_and_bits_are_fixed_per_row() {
        for damaged in [Visibility { mask: 0 }, Visibility { mask: HAS_MINUTES }] {
            assert!(damaged.is_all());
            assert!(every_row_shows(damaged));
        }
        // The saved form is stable: Day is bit 1, Week bit 2, Minutes bit 6.
        let weekly_off = Visibility::ALL.with_row(VisibilityRow::Weeks, false);
        assert_eq!(weekly_off.mask, 0b1111_1011);
        assert!(!weekly_off.shows(Timeframe::WEEK_1) && weekly_off.shows(Timeframe::DAY_1));
        let minutes_off = Visibility::ALL.with_row(VisibilityRow::Minutes, false);
        assert_eq!(minutes_off.mask, 0b1011_1111);
        assert!(!minutes_off.shows(Timeframe::MINUTE_1) && minutes_off.shows(Timeframe::HOUR_1));
    }

    #[test]
    fn a_drawing_saved_visible_everywhere_before_minutes_stays_visible_on_minutes() {
        // The old build's "every timeframe": its six bits, no Minutes bit.
        let saved: Visibility = serde_json::from_str(r#"{"mask":63}"#).unwrap();
        assert!(saved.is_all());
        assert!(saved.shows(Timeframe::MINUTE_15) && saved.shows(Timeframe::YEAR_1));
    }

    #[test]
    fn an_older_partial_mask_keeps_minutes_with_the_hours() {
        // Shown on Day and Week only: hidden from hours, so hidden from minutes.
        let daily_weekly: Visibility = serde_json::from_str(r#"{"mask":6}"#).unwrap();
        assert!(daily_weekly.shows(Timeframe::DAY_1) && daily_weekly.shows(Timeframe::WEEK_1));
        assert!(!daily_weekly.shows(Timeframe::HOUR_4) && !daily_weekly.shows(Timeframe::MINUTE_5));
        // Shown on hours and months: shown on minutes too.
        let intraday: Visibility = serde_json::from_str(r#"{"mask":9}"#).unwrap();
        assert!(intraday.shows(Timeframe::HOUR_1) && intraday.shows(Timeframe::MINUTE_30));
        assert!(!intraday.shows(Timeframe::DAY_1));
        // Editing such a mask saves it with its Minutes bit, so the choice is kept as made.
        let edited = daily_weekly.with_row(VisibilityRow::Minutes, true);
        assert!(edited.shows(Timeframe::MINUTE_1) && !edited.shows(Timeframe::HOUR_1));
        let hidden = intraday.with_row(VisibilityRow::Minutes, false);
        assert!(!hidden.shows(Timeframe::MINUTE_1) && hidden.shows(Timeframe::HOUR_1));
    }

    #[test]
    fn visibility_toggles_one_row_and_keeps_at_least_one() {
        let only_day = VisibilityRow::ALL
            .iter()
            .filter(|row| **row != VisibilityRow::Days)
            .fold(Visibility::ALL, |visibility, row| {
                visibility.with_row(*row, false)
            });
        assert!(only_day.shows(Timeframe::DAY_1));
        assert!(!only_day.shows(Timeframe::HOUR_1) && !only_day.shows(Timeframe::MINUTE_1));
        assert!(!only_day.is_all());
        // The last visible row cannot be hidden.
        assert_eq!(only_day.with_row(VisibilityRow::Days, false), only_day);
        assert!(
            only_day
                .with_row(VisibilityRow::Hours, true)
                .shows(Timeframe::HOUR_1)
        );
    }

    #[test]
    fn a_style_decodes_from_a_partial_row() {
        let style: DrawingStyle =
            serde_json::from_str(r#"{"stroke":{"width":5.0},"extend_right":true}"#).unwrap();
        assert_eq!(style.stroke.width, 5.0);
        assert_eq!(style.stroke.color, BLUE);
        assert!(style.extend_right && !style.extend_left);
        assert_eq!(
            serde_json::from_str::<DrawingStyle>("{}").unwrap(),
            DrawingStyle::default()
        );
    }

    #[test]
    fn sanitizing_repairs_a_damaged_style() {
        let mut style = DrawingStyle::default();
        style.stroke.width = f32::NAN;
        style.middle_line.width = -3.0;
        style.text.size = f32::INFINITY;
        let style = style.sanitized();
        assert_eq!(style.stroke.width, 2.0);
        assert_eq!(style.middle_line.width, 0.5);
        assert_eq!(style.text.size, 14.0);
        let mut huge = DrawingStyle::default();
        huge.stroke.width = 1e9;
        huge.text.size = 1.0;
        let huge = huge.sanitized();
        assert_eq!(huge.stroke.width, MAX_STROKE_WIDTH);
        assert_eq!(huge.text.size, TEXT_SIZE_RANGE.0);
    }

    #[test]
    fn a_marks_and_a_waves_text_follow_the_color_until_they_have_their_own() {
        use crate::model::Tool;
        const RED: Rgba = [255, 0, 0, 255];
        const GREEN: Rgba = [0, 255, 0, 255];
        const WHITE: Rgba = [255, 255, 255, 255];
        for (tool, follows) in [
            (Tool::ArrowMarkUp, true),
            (Tool::ArrowMarkDown, true),
            (Tool::ElliottImpulse, true),
            (Tool::TrendLine, false),
            (Tool::PriceNote, false),
        ] {
            let mut style = tool.default_style();
            style.stroke.color = WHITE;
            style.text.color = WHITE;
            style.recolor(RED, tool.caps());
            assert_eq!(style.stroke.color, RED, "{tool:?}");
            assert_eq!(style.text.color == RED, follows, "{tool:?}");
            style.text.color = GREEN;
            style.recolor(WHITE, tool.caps());
            assert_eq!(style.stroke.color, WHITE, "{tool:?}");
            assert_eq!(style.text.color, GREEN, "{tool:?}");
            // A colour of its own stays its own while the symbol passes through it.
            style.recolor(GREEN, tool.caps());
            style.recolor(RED, tool.caps());
            assert_eq!(style.text.color, GREEN, "{tool:?}");
            // The symbol's colour, picked for the text, ties the two together again.
            style.recolor_text(RED);
            style.recolor(WHITE, tool.caps());
            assert_eq!(style.text.color == WHITE, follows, "{tool:?}");
        }
    }

    #[test]
    fn colored_tints_stroke_text_and_fill_together() {
        let style = DrawingStyle::colored([10, 20, 30, 255], 40, true);
        assert_eq!(style.stroke.color, [10, 20, 30, 255]);
        assert_eq!(style.text.color, [10, 20, 30, 255]);
        assert_eq!(style.fill.color, [10, 20, 30, 40]);
        assert!(style.fill.enabled);
    }
}
