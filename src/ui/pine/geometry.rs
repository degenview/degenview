//! Pure geometry for drawing a Pine script's visual output: colours, dash patterns, where a
//! label's text and shape sit, polyline curves, table layout, how per-bar series line up with the
//! candles, and the price range / future bars a script's drawings need. Nothing here paints; the
//! painter (`pine_chart_render`) and the tests share it. A port of `PineDrawingGeometry`,
//! `PineLabelGeometry`, `PineSize+Drawing` and the layout halves of `PineChartLayer`.

use crate::model::chart::canvas::{PaneFit, Window};
use crate::model::chart::viewport::MIN_VISIBLE;
use degenview_market_core::Kline;
use degenview_pine::compiler::program::VisualOutput;
pub use degenview_pine::outputs::series_index;
use degenview_pine::outputs::{
    DISPLAY_PANE, FillAnchors, FontFamily, Horizontal, LabelStyle, LineExtend, LineOutput,
    LineStyle, MarkerLocation, MarkerOutput, MarkerShape, PlotLineStyle, PlotOutput, PlotStyle,
    Size, TableCell, TableOutput, TablePosition, TextAlign, Vertical, YLocation, index_is_known,
};
use eframe::egui::{self, Align2, Color32, Pos2, Rect, Vec2};
use std::cmp::Ordering;

// MARK: Colour and size

/// A Pine colour, `0xRRGGBBAA`, as an egui colour.
pub fn rgba(value: u32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (value >> 24) as u8,
        (value >> 16) as u8,
        (value >> 8) as u8,
        value as u8,
    )
}

/// Whether a Pine colour can be seen at all.
pub fn is_visible(value: u32) -> bool {
    value & 0xFF != 0
}

/// `value` with its opacity scaled by `factor`.
pub fn faded(value: u32, factor: f32) -> Color32 {
    let color = rgba(value);
    Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (f32::from(color.a()) * factor).round() as u8,
    )
}

/// The side of the box a `plotshape` marker is drawn in, the same for every shape. Measured on
/// TradingView (2x screen) for every `size`. `size.auto`, what a script that names none gets,
/// follows `slot`, the points from one bar to the next: measured from 5 to 72.
pub fn marker_size(size: Size, slot: f32) -> f32 {
    match size {
        Size::Tiny => 8.5,
        Size::Small => 16.0,
        Size::Large => 38.5,
        Size::Huge => 51.0,
        Size::Auto => (slot / 2.0 + 1.0).round(),
        // Only `size.*` names size a marker; a number reads as the default.
        Size::Normal | Size::Points(_) => 26.0,
    }
}

/// How far a triangle's centre sits from where the other shapes centre, towards its apex. So a
/// `triangleup` stands further over its bar than under it.
pub fn apex_shift(shape: MarkerShape, size: Size, slot: f32) -> f32 {
    if !matches!(shape, MarkerShape::TriangleUp | MarkerShape::TriangleDown) {
        return 0.0;
    }
    match size {
        Size::Tiny => 1.5,
        Size::Small => 2.0,
        Size::Large => 7.0,
        Size::Huge => 8.0,
        // About this share of the box at every size, 27 of 167 points when auto is largest.
        Size::Auto => 0.16 * marker_size(size, slot),
        Size::Normal | Size::Points(_) => 3.5,
    }
}

/// How far down on screen a shape's centre is from where it stands: [`apex_shift`] as a y offset.
pub fn apex_offset(shape: MarkerShape, size: Size, slot: f32) -> f32 {
    if shape.points_down() {
        apex_shift(shape, size, slot)
    } else {
        -apex_shift(shape, size, slot)
    }
}

/// The largest a `plotchar` glyph is ever set: at 2x its pixels still fit a 2048 texture.
const MAX_CHAR_FONT: f32 = 500.0;

/// A `plotchar` glyph's font size: TradingView's capitals are 0.71 of these. `size.auto` is the
/// bar spacing.
pub fn char_font_size(size: Size, slot: f32) -> f32 {
    match size {
        Size::Tiny => 15.0,
        Size::Small => 30.0,
        Size::Large => 75.0,
        Size::Huge => 100.0,
        // TradingView sets no ceiling. This one is far past any chart a person reads and
        // short of the size no font texture holds.
        Size::Auto => slot.round().clamp(1.0, MAX_CHAR_FONT),
        Size::Normal | Size::Points(_) => 50.0,
    }
}

/// The height of a capital, in font sizes: what a `plotchar` glyph is centred by.
pub const CHAR_CAP_EM: f32 = 0.71;

/// Point size of the text in a table cell or a box. TradingView's named sizes are 8, 10, 14, 20 and
/// 36 pixels: a table of one cell per size on a 2x screen drew digits 12, 14, 20, 28 and 51 pixels
/// tall in rows 27, 34, 47, 67 and 120 pixels high, and a box holding `0123` drew its digits 12,
/// 14, 20, 28 and 52 pixels tall (this font's digits are 0.73 of its size, as the 0.7 of
/// TradingView's, so the sizes carry over as they are).
pub fn block_font_size(size: Size) -> f32 {
    match size {
        Size::Tiny => 8.0,
        Size::Small => 10.0,
        Size::Large => 20.0,
        Size::Huge => 36.0,
        Size::Normal | Size::Auto => 14.0,
        Size::Points(points) => f32::from(points),
    }
}

/// Point size of label text, measured the same way as [`block_font_size`] with labels holding
/// `0123` at every size: digits 10, 14, 17 and 26 pixels tall on a 2x screen for tiny to large, and
/// a bubble 50 pixels high at `size.huge`. Labels are set smaller than the text of a table or a box
/// of the same name.
pub fn label_font_size(size: Size) -> f32 {
    match size {
        Size::Tiny => 7.0,
        Size::Small => 9.0,
        Size::Large => 18.0,
        Size::Huge => 24.0,
        Size::Normal | Size::Auto => 12.0,
        // TradingView's `size.normal` is 14 points and labels draw it at 12.
        Size::Points(points) => f32::from(points) * 12.0 / 14.0,
    }
}

/// What a label adds around its text, as a multiple of the text's size: both sides together, so a
/// bubble is 1.55 font sizes wider and 0.9 taller than its text (the bubble is 2.1 font sizes
/// high at every size, measured on TradingView: 14.4, 18, 25, 37 and 51 points).
const LABEL_PADDING_EM: Vec2 = Vec2::new(1.55, 0.9);

/// A label bubble's pointer, half its base and its length, in font sizes.
const LABEL_POINTER_EM: f32 = 0.5;

/// The padding added to the text of a label set at `font` points.
pub fn label_padding(font: f32) -> Vec2 {
    LABEL_PADDING_EM * font
}

/// The half-base and length of the pointer of a label set at `font` points.
pub fn label_pointer(font: f32) -> f32 {
    LABEL_POINTER_EM * font
}

/// How a `plotshape` label shape (`shape.labelup`, `shape.labeldown`) is built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeLabel {
    /// What the bubble adds around its text, both sides together.
    pub padding: Vec2,
    /// The bubble of a shape without text.
    pub empty: Vec2,
    /// The half-base and length of the pointer.
    pub pointer: f32,
    /// How far the pointer's tip stands from the bar it marks (`location.abovebar` and
    /// `belowbar`).
    pub gap: f32,
}

/// The corner radius of a label shape's bubble.
pub const SHAPE_LABEL_RADIUS: f32 = 1.5;

/// The size of a `plotshape` label shape at `slot` points from bar to bar. Its `size` scales the
/// bubble and its gap to the bar, never the text, which is drawn at [`label_font_size`]'s normal
/// whatever the size. All of it follows from one width, measured on TradingView for every size and
/// for `size.auto` at 6, 12 and 30 points a bar: without text the bubble is that wide and about
/// 1.23 times as high, with text it adds that width around it, and the pointer is half of it. The
/// tip stands 11, 23, 38, 56 and 75 points off the bar.
pub fn shape_label(size: Size, slot: f32) -> ShapeLabel {
    let (width, gap) = match size {
        Size::Tiny => (6.0, 11.0),
        Size::Small => (12.0, 23.0),
        Size::Large => (26.0, 56.0),
        Size::Huge => (34.0, 75.0),
        Size::Auto => {
            // An even width, 0.65 of the side of the other auto shapes and a point and a half:
            // 4, 6, 12 and 110 points beside boxes of 4, 7, 16 and 167.
            let side = marker_size(size, slot);
            let width = 2.0 * ((0.65 * side + 1.5) / 2.0).round();
            (width, 1.5 * side - 1.5)
        }
        Size::Normal | Size::Points(_) => (18.0, 38.0),
    };
    ShapeLabel {
        // A line of this font is 2 points higher than one of TradingView's.
        padding: Vec2::new(width + 1.0, width - 1.0),
        empty: Vec2::new(width, 1.23 * width - 0.3),
        pointer: width / 2.0,
        gap,
    }
}

/// Where a `plotshape` or `plotchar` marker that is not a label shape stands off its bar: how far
/// the centre of its shape (a glyph's capital) and the centre of its `text`'s first line are from
/// the high, low or margin line it hangs off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkerStand {
    pub shape: f32,
    pub text: f32,
}

/// Measured on TradingView at every `size`, with the text drawn at [`label_font_size`]'s normal
/// whatever the size. Every shape centres here, where the tip of a label shape would be, except
/// that a triangle is then moved by its [`apex_shift`].
pub fn marker_stand(size: Size, slot: f32) -> MarkerStand {
    let (shape, text) = match size {
        Size::Tiny => (11.0, 25.5),
        Size::Small => (23.0, 45.5),
        Size::Normal | Size::Points(_) => (38.0, 70.0),
        Size::Large => (56.0, 101.5),
        Size::Huge => (75.0, 131.5),
        Size::Auto => {
            // The line through the named sizes, which the measured auto ones lie on.
            let side = marker_size(size, slot);
            (1.5 * side - 1.0, 2.5 * side + 4.5)
        }
    };
    MarkerStand { shape, text }
}

/// How far from its bar's high or low a `yloc.abovebar` / `yloc.belowbar` label's anchor stands,
/// for text set at `font` points. Measured on TradingView from `size.small` to `size.huge`: a
/// bubble's pointer tip is 2.5 font sizes off the bar and a bare text's middle 8/3 of them, so the
/// text of a `label.style_none` clears a `plotshape` arrow on the same bar. The other styles are
/// inferred to stand like the one of the two they are drawn like.
pub fn label_off_bar(style: LabelStyle, font: f32) -> f32 {
    match style {
        LabelStyle::None | LabelStyle::TextOutline | LabelStyle::LabelCenter => font * 8.0 / 3.0,
        _ => font * 2.5,
    }
}

/// [`marker_stand`] for a `plotchar`, whose glyph and text stand a little further when they hang
/// `below` their point (`location.belowbar` and `top`) than when they stand over it.
pub fn char_stand(size: Size, slot: f32, below: bool) -> MarkerStand {
    let (over, under, text) = match size {
        Size::Tiny => (14.75, 16.25, 36.0),
        Size::Small => (30.75, 34.0, 66.0),
        Size::Normal | Size::Points(_) => (51.5, 56.5, 106.0),
        Size::Large => (77.0, 84.25, 156.0),
        Size::Huge => (103.25, 112.5, 206.0),
        Size::Auto => {
            let font = char_font_size(size, slot);
            (1.03 * font, 1.13 * font, 2.0 * font + 6.0)
        }
    };
    if below {
        MarkerStand {
            shape: under,
            text: text + 2.0,
        }
    } else {
        MarkerStand { shape: over, text }
    }
}

/// How far above its price the capital of a `location.absolute` glyph is centred.
pub fn char_lift(size: Size, slot: f32) -> f32 {
    match size {
        Size::Tiny => 0.25,
        Size::Small => 1.0,
        Size::Normal | Size::Points(_) => 2.5,
        Size::Large => 2.0,
        Size::Huge => 3.25,
        Size::Auto => 0.03 * char_font_size(size, slot),
    }
}

// MARK: Room for markers

/// The points the price axis keeps free, over the highest price in view and under the lowest, so
/// the markers there are not cut off. It is added to the chart's own margins.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScriptRoom {
    pub above: f32,
    pub below: f32,
}

impl ScriptRoom {
    /// The larger of the two on each side.
    pub fn max(self, other: Self) -> Self {
        Self {
            above: self.above.max(other.above),
            below: self.below.max(other.below),
        }
    }
}

/// The room kept past what is drawn.
const ROOM_PAD: f32 = 3.0;
/// How far apart the lines of a marker's text are, at [`label_font_size`]'s normal.
const MARKER_LINE: f32 = 14.5;

/// The marker of one plot that has a bar in view: what its room depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownMarker {
    pub location: MarkerLocation,
    pub shape: MarkerShape,
    pub size: Size,
    /// A `plotchar`.
    pub character: bool,
    /// The most lines of text any of its bars in view holds.
    pub lines: usize,
}

/// A `label.new` in view: what its room depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownLabel {
    pub style: LabelStyle,
    pub size: Size,
    pub yloc: YLocation,
}

/// What one label's bubble keeps free past the values, at `slot` points from bar to bar, as
/// measured on TradingView: its size in points and a twenty-fourth, on the side or sides its style
/// grows to, however many lines or letters it holds. Bare text and the shape styles keep none.
fn label_room_of(label: ShownLabel, slot: f32) -> ScriptRoom {
    use LabelStyle as Style;
    let (above, below) = match label.style {
        Style::LabelDown | Style::LabelLowerLeft | Style::LabelLowerRight => (true, false),
        Style::LabelUp | Style::LabelUpperLeft | Style::LabelUpperRight => (false, true),
        Style::LabelLeft | Style::LabelRight | Style::LabelCenter => (true, true),
        _ => (false, false),
    };
    let points = match label.size {
        Size::Tiny => 8.0,
        Size::Small => 10.0,
        Size::Normal => 12.0,
        Size::Large => 18.0,
        Size::Huge => 24.0,
        Size::Points(points) => f32::from(points),
        Size::Auto => 0.0,
    };
    let reach = match label.size {
        // Measured apart from the sizes: a quarter of the bar spacing.
        Size::Auto => (slot / 4.0).round(),
        _ => (points * 25.0 / 24.0).round(),
    };
    ScriptRoom {
        above: if above { reach } else { 0.0 },
        below: if below { reach } else { 0.0 },
    }
}

/// The room `labels` need together: on each side the largest.
pub fn label_room(labels: impl IntoIterator<Item = ShownLabel>, slot: f32) -> ScriptRoom {
    labels
        .into_iter()
        .map(|label| label_room_of(label, slot))
        .fold(ScriptRoom::default(), ScriptRoom::max)
}

/// The labels of one script on screen, over the bars `visible`: at a price also those in the empty
/// slots past the newest bar; hung off a candle only where there is a candle to hang from.
pub fn shown_labels(pine: &VisualOutput, visible: VisibleBars) -> impl Iterator<Item = ShownLabel> {
    let span = visible.bar_span(pine.bar_count);
    let newest = pine.bar_count as i64 - 1 - visible.tail as i64;
    pine.labels
        .iter()
        .filter(move |label| {
            label.is_complete()
                && span.is_some_and(|(first, last)| {
                    let last = match label.yloc {
                        YLocation::Price => last,
                        YLocation::AboveBar | YLocation::BelowBar => newest,
                    };
                    (first..=last).contains(&label.x)
                })
        })
        .map(|label| ShownLabel {
            style: label.style,
            size: label.size,
            yloc: label.yloc,
        })
}

/// What the markers of one plot need, at `slot` points from bar to bar. TradingView's room is what
/// is drawn and a few points, for every marker on a bar in view, whether or not that bar is the
/// highest or lowest. `location.top` and `bottom` hang inwards off the margin lines and ask for
/// none.
fn room_of(marker: ShownMarker, slot: f32) -> ScriptRoom {
    use MarkerLocation::{AboveBar, Absolute, BelowBar, Bottom, Top};
    let ShownMarker {
        location,
        shape,
        size,
        character,
        lines,
    } = marker;
    let below = location == BelowBar;
    if matches!(location, Top | Bottom) {
        return ScriptRoom::default();
    }
    let one_side = |reach: f32| {
        if below {
            ScriptRoom {
                above: 0.0,
                below: reach,
            }
        } else {
            ScriptRoom {
                above: reach,
                below: 0.0,
            }
        }
    };
    let extra_lines = lines.saturating_sub(1) as f32 * MARKER_LINE;
    if character {
        let font = char_font_size(size, slot);
        let glyph = match location {
            AboveBar => one_side(1.5 * font),
            BelowBar => one_side(font * 5.0 / 3.0),
            _ => ScriptRoom {
                above: font / 2.0,
                below: font / 2.0,
            },
        };
        if lines == 0 {
            return glyph;
        }
        let stand = char_stand(size, slot, below);
        let text = match location {
            Absolute => stand.text - stand.shape,
            _ => stand.text,
        };
        return glyph.max(one_side(text + extra_lines + 8.0));
    }
    if matches!(shape, MarkerShape::LabelUp | MarkerShape::LabelDown) {
        let metrics = shape_label(size, slot);
        let width = 2.0 * metrics.pointer;
        let gap = metrics.gap;
        // How far past its tip a bubble reaches, and the room TradingView keeps from the bar for
        // one with text that grows back towards it.
        let body = if lines == 0 {
            metrics.empty.y + metrics.pointer + 2.5
        } else {
            1.5 * width + 16.0 + extra_lines
        };
        if location == Absolute {
            let (above, below) = if shape.points_down() {
                (body, ROOM_PAD)
            } else {
                (ROOM_PAD, body)
            };
            return ScriptRoom { above, below };
        }
        // Over a bar a `labeldown` grows away from its tip; under one a `labelup` does.
        let outwards = shape.points_down() != below;
        return one_side(match (lines, outwards) {
            (_, true) => gap + body,
            (0, false) => gap + ROOM_PAD,
            (_, false) => gap + width + 16.0 + extra_lines,
        });
    }
    let half = marker_size(size, slot) / 2.0;
    // A flag's pole ends on its box's bottom and its cloth stands over the top.
    let over = if shape == MarkerShape::Flag {
        marker_size(size, slot) * 0.8
    } else {
        half
    };
    let offset = apex_offset(shape, size, slot);
    let (up, down) = (over - offset, half + offset);
    let stand = marker_stand(size, slot);
    if location == Absolute {
        // The text of a shape at its price goes over it, as far past it as over a bar.
        let text = if lines == 0 {
            0.0
        } else {
            stand.text - stand.shape + MARKER_LINE / 2.0 + extra_lines + ROOM_PAD
        };
        return ScriptRoom {
            above: (up + ROOM_PAD).max(text),
            below: down + ROOM_PAD,
        };
    }
    let reach = stand.shape + if below { down } else { up } + ROOM_PAD;
    let drawn = one_side(reach);
    if lines == 0 {
        return drawn;
    }
    drawn.max(one_side(stand.text + extra_lines + 10.5))
}

/// The room these markers need on each side, the largest of them.
pub fn marker_room(markers: impl IntoIterator<Item = ShownMarker>, slot: f32) -> ScriptRoom {
    markers
        .into_iter()
        .map(|marker| room_of(marker, slot))
        .fold(ScriptRoom::default(), ScriptRoom::max)
}

/// Whether the marker on `bar` asks the price axis for room. TradingView gives it to a see-through
/// or `na` colour like any other; only the `plotchar(x, "name", "")` that feeds the data window,
/// with no text either, gets none.
fn asks_for_room(marker: &MarkerOutput, bar: usize) -> bool {
    marker.character.as_deref() != Some("")
        || marker
            .texts
            .get(bar)
            .and_then(Option::as_deref)
            .is_some_and(|text| !text.is_empty())
}

/// The plots of markers of one script with a marker on any of the bars `visible`.
pub fn shown_markers(
    pine: &VisualOutput,
    visible: VisibleBars,
) -> impl Iterator<Item = ShownMarker> {
    pine.markers
        .iter()
        .filter(|m| m.display & DISPLAY_PANE != 0)
        .filter_map(move |marker| {
            let lines_of = |text: Option<&Option<String>>| {
                text.and_then(Option::as_deref)
                    .filter(|text| !text.is_empty())
                    .map_or(0, |text| text.split('\n').count())
            };
            let past = visible
                .ahead(&marker.ahead.values)
                .iter()
                .enumerate()
                .filter(|(_, shown)| **shown)
                .map(|(bar, _)| lines_of(marker.ahead.texts.get(bar)));
            let lines = visible
                .series_range(marker.values.len())
                .filter(|&bar| marker.values[bar] && asks_for_room(marker, bar))
                .map(|bar| lines_of(marker.texts.get(bar)))
                .chain(past)
                .max()?;
            Some(ShownMarker {
                location: marker.location,
                shape: marker.style,
                size: marker.size,
                character: marker.character.is_some(),
                lines,
            })
        })
}

// MARK: Arrows and diamonds

/// Half the width of a `plotarrow()` arrow's head, the longest the head grows, and the shaft's width.
const ARROW_HALF_WIDTH: f32 = 4.5;
const ARROW_HEAD_LENGTH: f32 = 7.0;
const ARROW_SHAFT_WIDTH: f32 = 2.5;

/// The pieces of one `plotarrow()` arrow: a triangular head and, for a long enough arrow, a shaft.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArrowShape {
    pub head: [Pos2; 3],
    pub shaft: Option<Rect>,
}

/// An arrow of length `height` whose tip is at `tip`, pointing up (its tail below the tip on
/// screen) or down. A short arrow is all head.
pub fn arrow_shape(tip: Pos2, up: bool, height: f32) -> ArrowShape {
    // Downwards on screen is +y: an up arrow's tail is below its tip.
    let direction = if up { 1.0 } else { -1.0 };
    let head = ARROW_HEAD_LENGTH.min(height);
    let base = tip.y + direction * head;
    let shaft = (height > head).then(|| {
        let tail = tip.y + direction * height;
        let (top, bottom) = if up { (base, tail) } else { (tail, base) };
        Rect::from_min_max(
            Pos2::new(tip.x - ARROW_SHAFT_WIDTH / 2.0, top),
            Pos2::new(tip.x + ARROW_SHAFT_WIDTH / 2.0, bottom),
        )
    });
    ArrowShape {
        head: [
            tip,
            Pos2::new(tip.x - ARROW_HALF_WIDTH, base),
            Pos2::new(tip.x + ARROW_HALF_WIDTH, base),
        ],
        shaft,
    }
}

/// The corners of a diamond centred on `centre`.
pub fn diamond_points(centre: Pos2, radius: f32) -> [Pos2; 4] {
    [
        Pos2::new(centre.x, centre.y - radius),
        Pos2::new(centre.x + radius, centre.y),
        Pos2::new(centre.x, centre.y + radius),
        Pos2::new(centre.x - radius, centre.y),
    ]
}

/// A marker triangle's height over its half-width: TradingView's are as tall as they are wide
/// (measured 16 by 15 and 32 by 31 pixels), taller than an equilateral triangle's 1.73.
pub const TRIANGLE_HEIGHT: f32 = 1.9;

/// The corners of an isosceles triangle centred on `centre`, its base `2 * radius` wide and its
/// height `TRIANGLE_HEIGHT * radius`; the apex points down when `down`.
pub fn triangle_points(centre: Pos2, radius: f32, down: bool) -> [Pos2; 3] {
    let half_height = radius * TRIANGLE_HEIGHT / 2.0;
    let (apex, base) = if down {
        (centre.y + half_height, centre.y - half_height)
    } else {
        (centre.y - half_height, centre.y + half_height)
    };
    [
        Pos2::new(centre.x, apex),
        Pos2::new(centre.x + radius, base),
        Pos2::new(centre.x - radius, base),
    ]
}

// MARK: Strokes

/// The dash pattern a stroke of this style uses; the arrow styles are solid lines with arrowheads.
pub fn dash_pattern(style: LineStyle) -> &'static [f32] {
    match style {
        LineStyle::Dashed => &[6.0, 4.0],
        LineStyle::Dotted => &[1.0, 3.0],
        _ => &[],
    }
}

/// The dash and gap of a `plot()` line `width` points wide, `None` for a solid one. TradingView's
/// lengths, which grow with the width; its drawings use [`dash_pattern`]'s.
pub fn plot_dashes(style: PlotLineStyle, width: f32) -> Option<(f32, f32)> {
    match style {
        PlotLineStyle::Solid => None,
        PlotLineStyle::Dashed => Some((5.0 * width, 6.0 * width)),
        PlotLineStyle::Dotted => Some((width, 3.0 * width)),
    }
}

/// Whether the style puts an arrowhead at the line's first and second point.
pub fn arrowheads(style: LineStyle) -> (bool, bool) {
    match style {
        LineStyle::ArrowLeft => (true, false),
        LineStyle::ArrowRight => (false, true),
        LineStyle::ArrowBoth => (true, true),
        _ => (false, false),
    }
}

/// The triangle of an arrowhead at `tip` for a line arriving from `origin`.
pub fn arrowhead(tip: Pos2, origin: Pos2, length: f32, half_width: f32) -> Option<[Pos2; 3]> {
    let (dx, dy) = (tip.x - origin.x, tip.y - origin.y);
    let distance = (dx * dx + dy * dy).sqrt();
    if distance <= 0.0 {
        return None;
    }
    let (ux, uy) = (dx / distance, dy / distance);
    let base = Pos2::new(tip.x - ux * length, tip.y - uy * length);
    Some([
        tip,
        Pos2::new(base.x - uy * half_width, base.y + ux * half_width),
        Pos2::new(base.x + uy * half_width, base.y - ux * half_width),
    ])
}

/// A line's two points as drawn: `extend.left` runs it on past its first point and `extend.right`
/// past its second, along the line's own direction, to where it leaves `bounds`. So a line written
/// from right to left swaps the sides, and an upright one runs up or down.
pub fn extended_line(start: Pos2, end: Pos2, extend: LineExtend, bounds: Rect) -> (Pos2, Pos2) {
    let from = if extend.extends_left() {
        run_out(end, start, bounds)
    } else {
        start
    };
    let to = if extend.extends_right() {
        run_out(start, end, bounds)
    } else {
        end
    };
    (from, to)
}

/// `tip` pushed on, away from `tail`, to where it leaves `bounds`, by a side or by the top or
/// bottom. A tip already past that edge stays, as does one on its tail, which has no direction.
fn run_out(tail: Pos2, tip: Pos2, bounds: Rect) -> Pos2 {
    let step = tip - tail;
    let reach = |along: f32, from: f32, low: f32, high: f32| {
        if along > 0.0 {
            (high - from) / along
        } else if along < 0.0 {
            (low - from) / along
        } else {
            f32::INFINITY
        }
    };
    let times = reach(step.x, tail.x, bounds.min.x, bounds.max.x).min(reach(
        step.y,
        tail.y,
        bounds.min.y,
        bounds.max.y,
    ));
    if times.is_finite() {
        tail + step * times.max(1.0)
    } else {
        tip
    }
}

/// The two triangles covering the band between two segments, given as its outline: `a0`, `a1`
/// along one segment, then `b1`, `b0` back along the other. Where the outline crosses itself (the
/// segments cross, or are written in opposite directions) the triangles meet at the crossing.
pub fn band_triangles([a0, a1, b1, b0]: [Pos2; 4]) -> [[Pos2; 3]; 2] {
    if let Some(cross) = crossing(a0, a1, b0, b1) {
        [[a0, cross, b0], [cross, a1, b1]]
    } else if let Some(cross) = crossing(a1, b1, b0, a0) {
        [[a0, a1, cross], [cross, b1, b0]]
    } else if side(a0, b1, a1) * side(a0, b1, b0) < 0.0 {
        [[a0, a1, b1], [a0, b1, b0]]
    } else {
        // A dented outline: only the other diagonal lies inside it.
        [[a1, b1, b0], [a1, b0, a0]]
    }
}

/// Which side of the line through `a` and `b` the point `p` is on, by sign.
fn side(a: Pos2, b: Pos2, p: Pos2) -> f32 {
    let (along, to) = (b - a, p - a);
    along.x * to.y - along.y * to.x
}

/// Where segments `ab` and `cd` meet, an end resting on the other segment included. Segments
/// along one straight line have no single such point.
fn crossing(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> Option<Pos2> {
    let (at_a, at_b) = (side(c, d, a), side(c, d, b));
    (at_a != at_b && at_a * at_b <= 0.0 && side(a, b, c) * side(a, b, d) <= 0.0)
        .then(|| a + (b - a) * (at_a / (at_a - at_b)))
}

/// A box as drawn: each side it extends runs to the plot's edge, however far from it the box's
/// own coordinates are, and `overshoot` past it so that side's border stays out of sight.
pub fn extended_box(anchored: Rect, extend: LineExtend, plot: Rect, overshoot: f32) -> Rect {
    let mut drawn = anchored;
    if extend.extends_left() {
        drawn.min.x = drawn.min.x.min(plot.min.x - overshoot);
    }
    if extend.extends_right() {
        drawn.max.x = drawn.max.x.max(plot.max.x + overshoot);
    }
    drawn
}

/// The points of a polyline: straight, or with `curved` a Catmull-Rom spline through every point
/// (flattened to short segments). A closed path wraps around, so the curve is smooth at the joint.
pub fn polyline_points(points: &[Pos2], curved: bool, closed: bool) -> Vec<Pos2> {
    if points.is_empty() || !curved || points.len() <= 2 {
        return points.to_vec();
    }
    const SEGMENTS: usize = 12;
    let count = points.len() as isize;
    let point = |index: isize| {
        if closed {
            points[index.rem_euclid(count) as usize]
        } else {
            points[index.clamp(0, count - 1) as usize]
        }
    };
    let spans = if closed { count } else { count - 1 };
    let mut path = vec![points[0]];
    for index in 0..spans {
        let (p0, p1, p2, p3) = (
            point(index - 1),
            point(index),
            point(index + 1),
            point(index + 2),
        );
        let c1 = Pos2::new(p1.x + (p2.x - p0.x) / 6.0, p1.y + (p2.y - p0.y) / 6.0);
        let c2 = Pos2::new(p2.x - (p3.x - p1.x) / 6.0, p2.y - (p3.y - p1.y) / 6.0);
        for step in 1..=SEGMENTS {
            let t = step as f32 / SEGMENTS as f32;
            let u = 1.0 - t;
            path.push(Pos2::new(
                u * u * u * p1.x
                    + 3.0 * u * u * t * c1.x
                    + 3.0 * u * t * t * c2.x
                    + t * t * t * p2.x,
                u * u * u * p1.y
                    + 3.0 * u * u * t * c1.y
                    + 3.0 * u * t * t * c2.y
                    + t * t * t * p2.y,
            ));
        }
    }
    path
}

/// Where a box's text is drawn and which part of the text sits on that point.
pub fn box_text_placement(
    rect: Rect,
    horizontal: TextAlign,
    vertical: TextAlign,
    margin: f32,
) -> (Pos2, Align2) {
    let (x, anchor_x) = match horizontal {
        TextAlign::Left => (rect.min.x + margin, egui::Align::Min),
        TextAlign::Right => (rect.max.x - margin, egui::Align::Max),
        _ => (rect.center().x, egui::Align::Center),
    };
    let (y, anchor_y) = match vertical {
        TextAlign::Top => (rect.min.y + margin, egui::Align::Min),
        TextAlign::Bottom => (rect.max.y - margin, egui::Align::Max),
        _ => (rect.center().y, egui::Align::Center),
    };
    (Pos2::new(x, y), Align2([anchor_x, anchor_y]))
}

// MARK: Labels

/// A glyph drawn at the anchor by the marker label styles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LabelGlyph {
    Cross,
    Xcross,
    TriangleUp,
    TriangleDown,
    ArrowUp,
    ArrowDown,
    Flag,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LabelShape {
    /// A rounded rectangle behind the text, with a pointer (three points ending at the anchor) or
    /// none.
    Bubble {
        pointer: Vec<Pos2>,
    },
    Ellipse,
    Rectangle,
    Diamond,
    /// A glyph in `LabelLayout::glyph`, with the text beside it.
    Marker(LabelGlyph),
    /// Text only: no bubble, no glyph.
    TextOnly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LabelLayout {
    /// The rectangle the text is centred in (and, for bubbles and shapes, the filled area).
    pub body: Rect,
    pub shape: LabelShape,
    pub glyph: Option<Rect>,
}

/// Where a label's text and shape sit relative to its anchor, for each `label.style_*`. `size` is
/// the text plus padding; `pointer` the half-width and length of a bubble's pointer.
pub fn label_layout(style: LabelStyle, anchor: Pos2, size: Vec2, pointer: f32) -> LabelLayout {
    let p = pointer;
    let rect = |x: f32, y: f32| Rect::from_min_size(Pos2::new(x, y), size);
    let vertical = |base_y: f32| LabelShape::Bubble {
        pointer: vec![
            Pos2::new(anchor.x - p, base_y),
            anchor,
            Pos2::new(anchor.x + p, base_y),
        ],
    };
    let horizontal = |base_x: f32| LabelShape::Bubble {
        pointer: vec![
            Pos2::new(base_x, anchor.y - p),
            anchor,
            Pos2::new(base_x, anchor.y + p),
        ],
    };
    let centred = rect(anchor.x - size.x / 2.0, anchor.y - size.y / 2.0);
    let simple = |body: Rect, shape: LabelShape| LabelLayout {
        body,
        shape,
        glyph: None,
    };
    match style {
        LabelStyle::LabelDown => {
            let body = rect(anchor.x - size.x / 2.0, anchor.y - p - size.y);
            simple(body, vertical(body.max.y))
        }
        LabelStyle::LabelUp => {
            let body = rect(anchor.x - size.x / 2.0, anchor.y + p);
            simple(body, vertical(body.min.y))
        }
        LabelStyle::LabelLeft => {
            let body = rect(anchor.x + p, anchor.y - size.y / 2.0);
            simple(body, horizontal(body.min.x))
        }
        LabelStyle::LabelRight => {
            let body = rect(anchor.x - p - size.x, anchor.y - size.y / 2.0);
            simple(body, horizontal(body.max.x))
        }
        LabelStyle::LabelLowerLeft
        | LabelStyle::LabelLowerRight
        | LabelStyle::LabelUpperLeft
        | LabelStyle::LabelUpperRight => corner(style, anchor, size, p),
        LabelStyle::LabelCenter => simple(
            centred,
            LabelShape::Bubble {
                pointer: Vec::new(),
            },
        ),
        LabelStyle::None | LabelStyle::TextOutline => simple(centred, LabelShape::TextOnly),
        LabelStyle::Circle => {
            // A circle that holds the text: its diameter is the text's diagonal.
            let diameter = (size.x * size.x + size.y * size.y).sqrt();
            let body = Rect::from_center_size(centred.center(), Vec2::splat(diameter));
            simple(body, LabelShape::Ellipse)
        }
        LabelStyle::Square => simple(centred, LabelShape::Rectangle),
        LabelStyle::Diamond => {
            // The diamond's corners reach the edges of a rectangle twice as large as the text needs.
            let body = Rect::from_center_size(centred.center(), size * 2.0);
            simple(body, LabelShape::Diamond)
        }
        LabelStyle::Cross
        | LabelStyle::Xcross
        | LabelStyle::Flag
        | LabelStyle::TriangleDown
        | LabelStyle::ArrowDown => marker_layout(style, anchor, size, true),
        LabelStyle::TriangleUp | LabelStyle::ArrowUp => marker_layout(style, anchor, size, false),
    }
}

/// The anchor is a corner of the bubble, with a pointer there.
fn corner(style: LabelStyle, anchor: Pos2, size: Vec2, p: f32) -> LabelLayout {
    let left_edge = matches!(
        style,
        LabelStyle::LabelLowerLeft | LabelStyle::LabelUpperLeft
    );
    let top = matches!(
        style,
        LabelStyle::LabelUpperLeft | LabelStyle::LabelUpperRight
    );
    let origin = Pos2::new(
        if left_edge {
            anchor.x
        } else {
            anchor.x - size.x
        },
        if top { anchor.y } else { anchor.y - size.y },
    );
    let horizontal = Pos2::new(anchor.x + if left_edge { p } else { -p }, anchor.y);
    let vertical = Pos2::new(anchor.x, anchor.y + if top { p } else { -p });
    LabelLayout {
        body: Rect::from_min_size(origin, size),
        shape: LabelShape::Bubble {
            pointer: vec![horizontal, anchor, vertical],
        },
        glyph: None,
    }
}

/// A glyph centred on the anchor, as tall as the text line, with the text above or below it.
fn marker_layout(style: LabelStyle, anchor: Pos2, size: Vec2, text_above: bool) -> LabelLayout {
    let side = size.y;
    let glyph = Rect::from_center_size(anchor, Vec2::splat(side));
    let origin_y = if text_above {
        glyph.min.y - size.y
    } else {
        glyph.max.y
    };
    let body = Rect::from_min_size(Pos2::new(anchor.x - size.x / 2.0, origin_y), size);
    let marker = match style {
        LabelStyle::Cross => LabelGlyph::Cross,
        LabelStyle::Xcross => LabelGlyph::Xcross,
        LabelStyle::Flag => LabelGlyph::Flag,
        LabelStyle::TriangleDown => LabelGlyph::TriangleDown,
        LabelStyle::TriangleUp => LabelGlyph::TriangleUp,
        LabelStyle::ArrowDown => LabelGlyph::ArrowDown,
        _ => LabelGlyph::ArrowUp,
    };
    LabelLayout {
        body,
        shape: LabelShape::Marker(marker),
        glyph: Some(glyph),
    }
}

// MARK: Tables

/// What a table cell adds around its text, as a multiple of the text's size: both sides together.
/// A cell is 1.68 font sizes high (a line of this font is 1.2) and its text is 0.58 sizes from its
/// widest neighbour's edges, measured on TradingView for every size.
const CELL_PADDING_EM: Vec2 = Vec2::new(0.58, 0.48);

/// The gap from a table to the plot's edge.
pub const TABLE_MARGIN: f32 = 10.0;

/// The padding a table cell of text set at `font` points adds around it.
pub fn cell_padding(font: f32) -> Vec2 {
    CELL_PADDING_EM * font
}

/// A table's cells measured, with the column widths and row heights they imply.
#[derive(Clone, Debug, PartialEq)]
pub struct TableLayout {
    pub widths: Vec<f32>,
    pub heights: Vec<f32>,
}

impl TableLayout {
    pub fn size(&self) -> Vec2 {
        Vec2::new(self.widths.iter().sum(), self.heights.iter().sum())
    }

    /// Where `cell` sits, covering every column and row it spans.
    pub fn rect_of(&self, cell: &TableCell, origin: Pos2) -> Rect {
        let last_column = (cell.column + cell.column_span).min(self.widths.len());
        let last_row = (cell.row + cell.row_span).min(self.heights.len());
        let first_column = cell.column.min(self.widths.len());
        let first_row = cell.row.min(self.heights.len());
        Rect::from_min_size(
            Pos2::new(
                origin.x + self.widths[..first_column].iter().sum::<f32>(),
                origin.y + self.heights[..first_row].iter().sum::<f32>(),
            ),
            Vec2::new(
                self.widths[first_column..last_column.max(first_column)]
                    .iter()
                    .sum(),
                self.heights[first_row..last_row.max(first_row)]
                    .iter()
                    .sum(),
            ),
        )
    }
}

/// Sizes the grid to its cell text. `measure(text, font_size, family)` is the text's size; a cell's
/// `width` and `height` are minimums, as a percentage of the plot area.
pub fn measure_table(
    table: &TableOutput,
    area: Vec2,
    measure: &dyn Fn(&str, f32, FontFamily) -> Vec2,
) -> TableLayout {
    let mut layout = TableLayout {
        widths: vec![0.0; table.columns],
        heights: vec![0.0; table.rows],
    };
    for cell in &table.cells {
        if cell.column >= table.columns || cell.row >= table.rows {
            continue;
        }
        let font = block_font_size(cell.text_size);
        let size = measure(&cell.text, font, cell.text_font_family) + cell_padding(font);
        let width = size.x.max(area.x * cell.width as f32 / 100.0);
        let height = size.y.max(area.y * cell.height as f32 / 100.0);
        if cell.column_span == 1 {
            layout.widths[cell.column] = layout.widths[cell.column].max(width);
        }
        if cell.row_span == 1 {
            layout.heights[cell.row] = layout.heights[cell.row].max(height);
        }
    }
    // A merged cell only widens the grid when its text does not fit the columns it spans.
    for cell in &table.cells {
        if (cell.column_span <= 1 && cell.row_span <= 1)
            || cell.column >= table.columns
            || cell.row >= table.rows
        {
            continue;
        }
        let font = block_font_size(cell.text_size);
        let size = measure(&cell.text, font, cell.text_font_family) + cell_padding(font);
        let last = (cell.column + cell.column_span).min(table.columns) - 1;
        let last_row = (cell.row + cell.row_span).min(table.rows) - 1;
        let span_width: f32 = layout.widths[cell.column..=last].iter().sum();
        let span_height: f32 = layout.heights[cell.row..=last_row].iter().sum();
        layout.widths[last] += (size.x - span_width).max(0.0);
        layout.heights[last_row] += (size.y - span_height).max(0.0);
    }
    layout
}

/// Where a table's top-left corner goes for its `position`, inside `area`.
pub fn table_origin(size: Vec2, position: TablePosition, area: Rect) -> Pos2 {
    let x = match position.horizontal() {
        Horizontal::Left => area.min.x,
        Horizontal::Center => area.center().x - size.x / 2.0,
        Horizontal::Right => area.max.x - size.x,
    };
    let y = match position.vertical() {
        Vertical::Top => area.min.y,
        Vertical::Middle => area.center().y - size.y / 2.0,
        Vertical::Bottom => area.max.y - size.y,
    };
    Pos2::new(x, y)
}

/// The internal separators between columns and rows, minus the stretches that run through a
/// merged cell. Each is a segment `[from, to]`.
pub fn grid_lines(table: &TableOutput, layout: &TableLayout, frame: Rect) -> Vec<[Pos2; 2]> {
    let merged: Vec<&TableCell> = table
        .cells
        .iter()
        .filter(|cell| cell.column_span > 1 || cell.row_span > 1)
        .collect();
    let crosses_column = |boundary: usize, row: usize| {
        merged.iter().any(|cell| {
            cell.column < boundary
                && boundary < cell.column + cell.column_span
                && cell.row <= row
                && row < cell.row + cell.row_span
        })
    };
    let crosses_row = |boundary: usize, column: usize| {
        merged.iter().any(|cell| {
            cell.row < boundary
                && boundary < cell.row + cell.row_span
                && cell.column <= column
                && column < cell.column + cell.column_span
        })
    };
    let mut lines = Vec::new();
    let mut x = frame.min.x;
    for boundary in 1..layout.widths.len().max(1) {
        x += layout.widths[boundary - 1];
        let mut y = frame.min.y;
        for (row, height) in layout.heights.iter().enumerate() {
            if !crosses_column(boundary, row) {
                lines.push([Pos2::new(x, y), Pos2::new(x, y + height)]);
            }
            y += height;
        }
    }
    let mut y = frame.min.y;
    for boundary in 1..layout.heights.len().max(1) {
        y += layout.heights[boundary - 1];
        let mut x = frame.min.x;
        for (column, width) in layout.widths.iter().enumerate() {
            if !crosses_row(boundary, column) {
                lines.push([Pos2::new(x, y), Pos2::new(x + width, y)]);
            }
            x += width;
        }
    }
    lines
}

// MARK: Series alignment

/// The visible candle slot of an absolute Pine `bar_index` (drawing-object coordinates); may be
/// negative or past the last candle.
pub fn candle_index_for_bar(bar: i64, bar_count: usize, candle_count: usize) -> i64 {
    bar - (bar_count as i64 - candle_count as i64)
}

/// The bars of a script that the plot shows: `count` of them, with `tail` newer bars off the
/// right edge (the chart is scrolled back), and `future` empty slots past the newest bar that
/// are on screen. Every value range follows these, never the script's newest bars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisibleBars {
    pub count: usize,
    pub tail: usize,
    pub future: usize,
}

impl VisibleBars {
    /// What `window` shows of `bars` bars. The empty slots count only while the newest bar is
    /// on screen: scrolled back, the plot's right edge lies on a bar.
    pub fn from_window(window: Window, bars: usize) -> Self {
        let tail = bars.saturating_sub(window.end);
        let future = if tail == 0 { window.ahead } else { 0 };
        Self {
            count: window.count(),
            tail,
            future,
        }
    }

    /// The part of a per-bar series of `len` values these bars show.
    fn series_range(self, len: usize) -> std::ops::Range<usize> {
        let end = len.saturating_sub(self.tail);
        end.saturating_sub(self.count)..end
    }

    /// The part of what a series holds past the last bar that is on screen.
    fn ahead<T>(self, ahead: &[T]) -> &[T] {
        &ahead[..self.future.min(ahead.len())]
    }

    /// The absolute bar indexes shown, as `(first, last)`; `None` when no bar is.
    fn bar_span(self, bar_count: usize) -> Option<(i64, i64)> {
        (self.count > 0).then(|| {
            let newest = bar_count as i64 - 1 - self.tail as i64;
            (newest + 1 - self.count as i64, newest + self.future as i64)
        })
    }
}

// MARK: Value range

/// Everything per bar that a script's own scale (its pane, or the hidden scale of
/// `scale.none`) has to reach: [`series_values_in_pane`] and the baseline of filled styles.
fn series_values(pine: &VisualOutput, visible: VisibleBars) -> Vec<f64> {
    let mut values = series_values_in_pane(pine, visible);
    values.extend(
        pine.plots
            .iter()
            .filter(|o| o.display & DISPLAY_PANE != 0)
            .filter(|o| {
                matches!(
                    o.style,
                    PlotStyle::Histogram | PlotStyle::Columns | PlotStyle::Area
                )
            })
            .map(|o| o.hist_base),
    );
    values
}

/// Where the `location.absolute` markers shown on the bars `visible` stand.
fn absolute_marker_values(pine: &VisualOutput, visible: VisibleBars) -> Vec<f64> {
    let mut values = Vec::new();
    for marker in pine
        .markers
        .iter()
        .filter(|m| m.display & DISPLAY_PANE != 0 && m.location == MarkerLocation::Absolute)
    {
        values.extend(
            visible
                .series_range(marker.values.len())
                .filter(|&bar| marker.values[bar])
                .filter_map(|bar| marker.prices.get(bar).copied().flatten()),
        );
        values.extend(
            visible
                .ahead(&marker.ahead.values)
                .iter()
                .zip(&marker.ahead.prices)
                .filter_map(|(shown, price)| price.filter(|_| *shown)),
        );
    }
    values
}

/// The values of the hidden plots a `fill()` spans: the area between them is drawn all the same.
/// A `force_overlay` plot split off a script with a scale of its own is not one of them, though
/// it stays behind hidden for a fill to find: its values are prices of the main chart.
fn hidden_fill_values(pine: &VisualOutput, visible: VisibleBars) -> Vec<f64> {
    let mut values = Vec::new();
    for plot in pine.plots.iter().filter(|plot| {
        plot.display & DISPLAY_PANE == 0
            && (pine.on_price_scale() || !plot.force_overlay)
            && pine.fills.iter().any(|fill| fill.anchors.has_plot(plot.id))
    }) {
        values.extend(
            plot.values[visible.series_range(plot.values.len())]
                .iter()
                .chain(visible.ahead(&plot.ahead.values))
                .flatten(),
        );
    }
    values
}

/// What a `fillgaps = true` fill is drawn between on the bars in view: where a plot has no value
/// the fill runs on to the values past the gap, which may be off screen, so the scale has to reach
/// them. A plot that a script scale does not hold (see [`hidden_fill_values`]) does not count.
fn bridged_fill_values(pine: &VisualOutput, visible: VisibleBars) -> Vec<f64> {
    let counts = |plot: &PlotOutput| {
        plot.display & DISPLAY_PANE != 0 || pine.on_price_scale() || !plot.force_overlay
    };
    let mut values = Vec::new();
    for fill in pine.fills.iter().filter(|fill| fill.fill_gaps) {
        let FillAnchors::Plots(a, b) = fill.anchors else {
            continue;
        };
        let plot = |id| pine.plots.iter().find(|plot| plot.id == id);
        let (Some(a), Some(b)) = (plot(a), plot(b)) else {
            continue;
        };
        if !counts(a) || !counts(b) {
            continue;
        }
        // Where the plots run past the last bar, the slots shown there hold their own values,
        // which `series_values_in_pane` takes.
        let bridged = fill.bridged(&a.values, &b.values, visible.count, visible.tail, &|v| v);
        values.extend(
            bridged
                .into_iter()
                .flatten()
                .flat_map(|(top, bottom)| [top, bottom]),
        );
    }
    values
}

/// A line's extension by position on the chart, `left` toward older bars. As written it follows
/// the line's own direction (see [`extended_line`]): a line written from right to left swaps
/// sides, and an upright one runs up or down, over no further bars. A box's sides are already by
/// position.
fn sides_by_position(line: &LineOutput) -> LineExtend {
    match line.x1.cmp(&line.x2) {
        Ordering::Less => line.extend,
        Ordering::Greater => line.extend.mirrored(),
        Ordering::Equal => LineExtend::None,
    }
}

/// The bars a box or line covers: from one anchor to the other, run on without end towards the
/// side `extend`, by position, pushes it to.
fn covered_bars(a: i64, b: i64, extend: LineExtend) -> (i64, i64) {
    (
        if extend.extends_left() {
            i64::MIN
        } else {
            a.min(b)
        },
        if extend.extends_right() {
            i64::MAX
        } else {
            a.max(b)
        },
    )
}

/// Boxes, lines, labels and polylines that overlap the visible bars (and the empty slots on
/// screen past the newest). A box, or a horizontal line, that extends is as long as the plot: it
/// counts when it crosses the bars shown. A sloped line counts by its anchors alone.
pub fn drawing_values(pine: &VisualOutput, visible: VisibleBars) -> Vec<f64> {
    let Some((first, last)) = visible.bar_span(pine.bar_count) else {
        return Vec::new();
    };
    let in_view = |(low, high): (i64, i64)| low <= last && high >= first;
    let mut values = Vec::new();
    for item in pine
        .boxes
        .iter()
        .filter(|b| b.is_complete() && in_view(covered_bars(b.left, b.right, b.extend)))
    {
        values.extend([item.top, item.bottom]);
    }
    for item in pine.lines.iter().filter(|l| l.is_complete()) {
        // TradingView fits the axis to a line's extension only when the line is a level: the
        // price a sloped line reaches far from its anchors does not move the axis.
        let extend = if item.y1 == item.y2 {
            sides_by_position(item)
        } else {
            LineExtend::None
        };
        if in_view(covered_bars(item.x1, item.x2, extend)) {
            values.extend([item.y1, item.y2]);
        }
    }
    for item in pine
        .labels
        .iter()
        .filter(|l| l.is_complete() && l.yloc == YLocation::Price && (first..=last).contains(&l.x))
    {
        values.push(item.y);
    }
    for polyline in &pine.polylines {
        let indexes = polyline.points.iter().map(|point| point.index);
        let (Some(low), Some(high)) = (indexes.clone().min(), indexes.max()) else {
            continue;
        };
        if index_is_known(low) && in_view((low, high)) {
            values.extend(polyline.points.iter().map(|point| point.price));
        }
    }
    values
}

/// The levels a scale has to reach: the drawn ones, and the hidden ones a `fill()` spans.
fn shown_hline_values(pine: &VisualOutput) -> impl Iterator<Item = f64> + '_ {
    pine.hlines
        .iter()
        .filter(|line| {
            line.display & DISPLAY_PANE != 0
                || pine
                    .fills
                    .iter()
                    .any(|fill| fill.anchors.has_hline(line.id))
        })
        .map(|line| line.value)
}

/// Every value a script pane's scale has to hold, over the `visible` bars.
fn pane_values(pine: &VisualOutput, visible: VisibleBars) -> Vec<f64> {
    let mut values = series_values(pine, visible);
    values.extend(drawing_values(pine, visible));
    values.extend(shown_hline_values(pine));
    values.retain(|value| value.is_finite());
    values
}

/// The prices of the chart that what a script hangs off its bars stands on, over the bars `shown`
/// (the newest `tail` bars after them): `abovebar` and `belowbar` markers, `yloc` labels and
/// `plotarrow()`. In a script pane TradingView reads those prices on the pane's own scale, which
/// stretches to hold them.
pub fn bar_anchors(pine: &VisualOutput, shown: &[Kline], tail: usize) -> Vec<f64> {
    let total = shown.len() + tail;
    let price = |bar: &Kline, below: bool| if below { bar.low } else { bar.high };
    let mut anchors = Vec::new();
    for marker in pine
        .markers
        .iter()
        .filter(|m| m.display & DISPLAY_PANE != 0 && m.location.hangs_off_bar())
    {
        let below = marker.location == MarkerLocation::BelowBar;
        for (i, bar) in shown.iter().enumerate() {
            if series_index(marker.values.len(), total, i)
                .is_some_and(|k| marker.values[k] && asks_for_room(marker, k))
            {
                anchors.push(price(bar, below));
            }
        }
    }
    for label in pine.labels.iter().filter(|l| l.is_complete()) {
        let below = match label.yloc {
            YLocation::Price => continue,
            YLocation::AboveBar => false,
            YLocation::BelowBar => true,
        };
        let slot = candle_index_for_bar(label.x, pine.bar_count.saturating_sub(tail), shown.len());
        if let Some(bar) = usize::try_from(slot).ok().and_then(|slot| shown.get(slot)) {
            anchors.push(price(bar, below));
        }
    }
    for arrow in pine.arrows.iter().filter(|a| a.display & DISPLAY_PANE != 0) {
        for (i, bar) in shown.iter().enumerate() {
            let value = series_index(arrow.values.len(), total, i).and_then(|k| arrow.values[k]);
            if let Some(value) = value.filter(|value| *value != 0.0) {
                anchors.push(price(bar, value > 0.0));
            }
        }
    }
    anchors.retain(|value| value.is_finite());
    anchors
}

/// Whether the pane's output stands for any value. Without one its scale is a placeholder, and
/// nothing may be read off it.
pub fn pane_has_scale(pine: &VisualOutput, visible: VisibleBars, shown: &[Kline]) -> bool {
    !pane_values(pine, visible).is_empty() || !bar_anchors(pine, shown, visible.tail).is_empty()
}

/// What a script's own values span over the `visible` bars, padded so nothing touches the frame
/// (`padding` is a share of the range): what the hidden scale of a `scale.none` overlay holds.
pub fn pane_value_range(pine: &VisualOutput, visible: VisibleBars, padding: f64) -> (f64, f64) {
    padded_range(&pane_values(pine, visible), padding)
}

/// The values a script plots in view, without the baselines, levels and drawings around them.
fn plotted_values(pine: &VisualOutput, visible: VisibleBars) -> Vec<f64> {
    let mut values = series_values_in_pane(pine, visible);
    values.retain(|value| value.is_finite());
    values
}

/// The fit a pane gets when it asks for `fit`: with nothing plotted in view there is no visible
/// data to fit, so it fits everything.
pub fn usable_fit(pine: &VisualOutput, visible: VisibleBars, fit: PaneFit) -> PaneFit {
    if fit == PaneFit::Visible && plotted_values(pine, visible).is_empty() {
        PaneFit::Everything
    } else {
        fit
    }
}

/// Vertical domain for a script pane. Fitted to everything it is [`pane_value_range`] of every
/// value-anchored output in view (a pane is drawn across the whole plot, so the empty slots on
/// screen count) and of the [`bar_anchors`] of the bars `shown`; fitted to the visible data, the
/// plotted values in view alone, while there are any.
pub fn pane_domain(
    pine: &VisualOutput,
    visible: VisibleBars,
    shown: &[Kline],
    fit: PaneFit,
    padding: f64,
) -> (f64, f64) {
    if usable_fit(pine, visible, fit) == PaneFit::Visible {
        return padded_range(&plotted_values(pine, visible), padding);
    }
    let mut values = pane_values(pine, visible);
    values.extend(bar_anchors(pine, shown, visible.tail));
    padded_range(&values, padding)
}

fn padded_range(values: &[f64], padding: f64) -> (f64, f64) {
    let (Some(low), Some(high)) = (
        values.iter().copied().reduce(f64::min),
        values.iter().copied().reduce(f64::max),
    ) else {
        return (0.0, 1.0);
    };
    if low == high {
        let inset = (low.abs() * 0.01).max(0.01);
        return (low - inset, high + inset);
    }
    let inset = (high - low) * padding;
    (low - inset, high + inset)
}

/// The most slots ever reserved past the last candle: as many as the fewest candles a chart shows,
/// so a far-off drawing never leaves the candles less than half the plot. It does not depend on
/// the zoom: zooming, selecting a rectangle and reframing a picture all count on the reserved
/// slots staying put while the number of candles changes.
pub const MAXIMUM_FUTURE_BARS: usize = MIN_VISIBLE;

/// How far past the last bar a series `ahead` of it has something to show.
fn reach_of<T>(ahead: &[T], shown: impl Fn(&T) -> bool) -> usize {
    ahead.iter().rposition(shown).map_or(0, |last| last + 1)
}

/// How far past the last bar the script's shifted series (`offset`) reach.
fn shifted_reach(pine: &VisualOutput) -> usize {
    let on_pane = |display: u32| display & DISPLAY_PANE != 0;
    let plots = pine
        .plots
        .iter()
        .filter(|o| on_pane(o.display))
        .map(|o| reach_of(&o.ahead.values, Option::is_some));
    let markers = pine
        .markers
        .iter()
        .filter(|o| on_pane(o.display))
        .map(|o| reach_of(&o.ahead.values, |shown| *shown));
    let arrows = pine
        .arrows
        .iter()
        .filter(|o| on_pane(o.display))
        .map(|o| reach_of(&o.ahead.values, Option::is_some));
    let backgrounds = pine
        .backgrounds
        .iter()
        .map(|o| reach_of(&o.ahead, Option::is_some));
    plots
        .chain(markers)
        .chain(arrows)
        .chain(backgrounds)
        .max()
        .unwrap_or(0)
}

/// Slots past the last candle that this script's drawings and shifted series reach, capped. Drawings placed by time
/// (`xloc.bar_time`) are mapped by the renderer and not counted.
pub fn future_bars(pine: &VisualOutput) -> usize {
    let last_bar = pine.bar_count as i64 - 1;
    let mut bars: Vec<i64> = Vec::new();
    for item in pine
        .boxes
        .iter()
        .filter(|b| b.is_complete() && !b.time_anchored)
    {
        bars.extend([item.left, item.right]);
    }
    for item in pine
        .lines
        .iter()
        .filter(|l| l.is_complete() && !l.time_anchored)
    {
        bars.extend([item.x1, item.x2]);
    }
    for item in pine
        .labels
        .iter()
        .filter(|l| l.is_complete() && !l.time_anchored)
    {
        bars.push(item.x);
    }
    let reach = bars
        .into_iter()
        .filter(|bar| index_is_known(*bar))
        .max()
        .unwrap_or(last_bar);
    let drawings = (reach - last_bar).max(0) as usize;
    drawings.max(shifted_reach(pine)).min(MAXIMUM_FUTURE_BARS)
}

/// What overlay scripts add to the chart's own geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverlayExtent {
    pub future_bars: usize,
    pub values: Vec<f64>,
    /// The overlays' markers on screen, which need room past the prices ([`marker_room`]).
    pub markers: Vec<ShownMarker>,
    /// Their `label.new` bubbles on screen, which need it too ([`label_room`]).
    pub labels: Vec<ShownLabel>,
}

/// Slots past the last candle that the scripts in `outputs` ask the chart to keep free: an
/// overlay for its drawings and shifted series, a script in a pane of its own for its shifted
/// series only. TradingView scrolls to show an `offset` plot in either place.
pub fn script_future_bars<'a>(outputs: impl IntoIterator<Item = &'a VisualOutput>) -> usize {
    outputs
        .into_iter()
        .map(|output| {
            if output.overlay {
                future_bars(output)
            } else {
                shifted_reach(output).min(MAXIMUM_FUTURE_BARS)
            }
        })
        .max()
        .unwrap_or(0)
}

/// The extent of every overlay script in `outputs`: the `future_bars` slots the chart keeps free
/// past the last candle (from [`script_future_bars`]), and the prices the vertical scale has to
/// reach for the bars `visible` shows. Scripts in their own pane add nothing — they have a value
/// axis of their own — and neither does an overlay with `scale = scale.none`, whose values are
/// fitted to a hidden scale of their own.
pub fn overlay_extent<'a>(
    outputs: impl IntoIterator<Item = &'a VisualOutput>,
    visible: VisibleBars,
    future_bars: usize,
) -> OverlayExtent {
    let mut extent = OverlayExtent {
        future_bars,
        values: Vec::new(),
        markers: Vec::new(),
        labels: Vec::new(),
    };
    if visible.count == 0 {
        return extent;
    }
    for output in outputs.into_iter().filter(|o| o.overlay) {
        if !output.on_price_scale() {
            // On a scale of its own a script's values stay off the price axis, but what it hangs
            // off the candles is on the chart's, and TradingView keeps room for it.
            extent
                .markers
                .extend(shown_markers(output, visible).filter(|m| m.location.hangs_off_bar()));
            extent.labels.extend(
                shown_labels(output, visible).filter(|label| label.yloc != YLocation::Price),
            );
            continue;
        }
        let mut values = series_values_in_pane(output, visible);
        values.extend(shown_hline_values(output));
        values.extend(drawing_values(output, visible));
        values.retain(|value| value.is_finite());
        extent.values.extend(values);
        extent.markers.extend(shown_markers(output, visible));
        extent.labels.extend(shown_labels(output, visible));
    }
    extent
}

/// All a script draws per bar at a value, on whichever scale: plots and plotcandles,
/// `location.absolute` markers and the plots a `fill()` spans (no filled-style baselines on the
/// price axis, as in Swift). TradingView fits its price axis to the markers and the fills too.
fn series_values_in_pane(pine: &VisualOutput, visible: VisibleBars) -> Vec<f64> {
    let mut values = Vec::new();
    for output in pine.plots.iter().filter(|o| o.display & DISPLAY_PANE != 0) {
        values.extend(
            output.values[visible.series_range(output.values.len())]
                .iter()
                .chain(visible.ahead(&output.ahead.values))
                .flatten()
                .copied(),
        );
    }
    for output in pine
        .candles
        .iter()
        .filter(|o| o.display & DISPLAY_PANE != 0)
    {
        for bar in output.bars[visible.series_range(output.bars.len())]
            .iter()
            .flatten()
        {
            let (high, low) =
                crate::model::chart::look::drawn_extremes(bar.open, bar.high, bar.low, bar.close);
            values.extend([high, low]);
        }
    }
    values.extend(absolute_marker_values(pine, visible));
    values.extend(hidden_fill_values(pine, visible));
    values.extend(bridged_fill_values(pine, visible));
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Kline;
    use degenview_pine::outputs::ArrowOutput;
    use degenview_pine::outputs::rebase::BarMap;
    use degenview_pine::outputs::{
        BoxOutput, CandleBar, CandleOutput, FillAnchors, FillOutput, HorizontalLine, LabelOutput,
        MISSING_INDEX, MarkerKind, MarkerOutput, PlotLineStyle, PlotOutput, PolylineOutput,
        PolylinePoint,
    };

    fn plot(values: Vec<Option<f64>>, style: PlotStyle) -> PlotOutput {
        PlotOutput {
            ahead: Default::default(),
            id: 0,
            title: None,
            values,
            color: 0xFF00_00FF,
            line_width: 1,
            style,
            line_style: PlotLineStyle::default(),
            colors: Vec::new(),
            display: DISPLAY_PANE,
            hist_base: 0.0,
            offset: 0,
            show_last: None,
            force_overlay: false,
            editable: true,
            drawn_from: 0,
        }
    }

    fn line(x1: i64, y1: f64, x2: i64, y2: f64) -> LineOutput {
        LineOutput {
            id: 0,
            x1,
            y1,
            x2,
            y2,
            color: 0,
            width: 1,
            style: LineStyle::Solid,
            extend: LineExtend::None,
            time_anchored: false,
            force_overlay: false,
        }
    }

    fn box_between(left: i64, right: i64, top: f64, bottom: f64) -> BoxOutput {
        BoxOutput {
            id: 0,
            left,
            top,
            right,
            bottom,
            border_color: None,
            border_width: 1,
            background_color: None,
            border_style: LineStyle::Solid,
            extend: LineExtend::None,
            text: String::new(),
            text_color: 0,
            text_size: Size::Normal,
            text_horizontal_align: TextAlign::default(),
            text_vertical_align: TextAlign::default(),
            text_font_family: FontFamily::Default,
            time_anchored: false,
            force_overlay: false,
        }
    }

    fn label_at(x: i64, y: f64) -> LabelOutput {
        LabelOutput {
            id: 0,
            x,
            y,
            text: String::new(),
            color: None,
            text_color: 0,
            style: LabelStyle::LabelDown,
            size: Size::Normal,
            tooltip: None,
            text_align: TextAlign::default(),
            yloc: YLocation::Price,
            font_family: FontFamily::Default,
            time_anchored: false,
            force_overlay: false,
        }
    }

    #[test]
    fn colours_unpack_rgba_and_fade() {
        assert_eq!(
            rgba(0xFF80_00FF),
            Color32::from_rgba_unmultiplied(255, 128, 0, 255)
        );
        assert_eq!(
            rgba(0x0000_0000),
            Color32::from_rgba_unmultiplied(0, 0, 0, 0)
        );
        assert!(is_visible(0x1234_5601) && !is_visible(0x1234_5600));
        assert_eq!(faded(0xFF00_00FF, 0.5).a(), 128);
        assert_eq!(block_font_size(Size::Auto), 14.0);
        assert_eq!(block_font_size(Size::Huge), 36.0);
        assert_eq!(block_font_size(Size::Points(14)), 14.0);
        assert_eq!(label_font_size(Size::Auto), 12.0);
        assert_eq!(label_font_size(Size::Huge), 24.0);
        assert_eq!(
            label_font_size(Size::Points(14)),
            12.0,
            "size.normal is 14 points in Pine"
        );
        assert_eq!(label_font_size(Size::Points(28)), 24.0);
        let ladder = [
            Size::Tiny,
            Size::Small,
            Size::Normal,
            Size::Large,
            Size::Huge,
        ];
        assert_eq!(
            ladder.map(|size| marker_size(size, 6.0)),
            [8.5, 16.0, 26.0, 38.5, 51.0]
        );
        assert_eq!(
            ladder.map(|size| char_font_size(size, 6.0)),
            [15.0, 30.0, 50.0, 75.0, 100.0]
        );
    }

    #[test]
    fn an_arrowhead_points_along_the_line() {
        let head = arrowhead(Pos2::new(10.0, 0.0), Pos2::new(0.0, 0.0), 4.0, 2.0).unwrap();
        assert_eq!(head[0], Pos2::new(10.0, 0.0));
        assert_eq!(head[1], Pos2::new(6.0, 2.0));
        assert_eq!(head[2], Pos2::new(6.0, -2.0));
        assert_eq!(arrowhead(Pos2::ZERO, Pos2::ZERO, 4.0, 2.0), None);
    }

    #[test]
    fn extended_boxes_reach_the_plots_edges_from_any_distance() {
        let plot = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0));
        for x in [-10_000.0, -300.0, 40.0, 300.0, 10_000.0] {
            let anchored = Rect::from_min_max(Pos2::new(x, 20.0), Pos2::new(x + 10.0, 30.0));
            let drawn = |extend| extended_box(anchored, extend, plot, 2.0);
            assert_eq!(drawn(LineExtend::None), anchored);
            let right = drawn(LineExtend::Right);
            assert_eq!(right.max.x, anchored.max.x.max(102.0), "from {x}");
            assert_eq!(right.min, anchored.min);
            let left = drawn(LineExtend::Left);
            assert_eq!(left.min.x, anchored.min.x.min(-2.0), "from {x}");
            assert_eq!(left.max, anchored.max);
            let both = drawn(LineExtend::Both);
            assert_eq!((both.min, both.max), (left.min, right.max));
        }
    }

    #[test]
    fn extended_lines_follow_their_slope_to_the_plots_edges() {
        let rect = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0));
        let (a, b) = (Pos2::new(40.0, 40.0), Pos2::new(60.0, 50.0));
        let (west, east) = (Pos2::new(0.0, 20.0), Pos2::new(100.0, 70.0));
        assert_eq!(extended_line(a, b, LineExtend::None, rect), (a, b));
        assert_eq!(extended_line(a, b, LineExtend::Both, rect), (west, east));
        assert_eq!(extended_line(a, b, LineExtend::Right, rect), (a, east));
        assert_eq!(extended_line(a, b, LineExtend::Left, rect), (west, b));
        // Written from right to left, "right" still means past the second point.
        assert_eq!(extended_line(b, a, LineExtend::Right, rect), (b, west));
        assert_eq!(extended_line(b, a, LineExtend::Left, rect), (east, a));
    }

    #[test]
    fn a_steep_line_ends_where_it_first_leaves() {
        let rect = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0));
        let (low, high) = (Pos2::new(40.0, 60.0), Pos2::new(50.0, 30.0));
        // Out by the top and the bottom, well short of the sides.
        assert_eq!(
            extended_line(low, high, LineExtend::Both, rect),
            (Pos2::new(40.0 - 40.0 / 3.0, 100.0), Pos2::new(60.0, 0.0))
        );
    }

    #[test]
    fn upright_lines_extend_up_or_down_and_points_stay_put() {
        let rect = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0));
        let (low, high) = (Pos2::new(5.0, 60.0), Pos2::new(5.0, 40.0));
        let (floor, ceiling) = (Pos2::new(5.0, 100.0), Pos2::new(5.0, 0.0));
        assert_eq!(
            extended_line(low, high, LineExtend::Right, rect),
            (low, ceiling)
        );
        assert_eq!(
            extended_line(low, high, LineExtend::Left, rect),
            (floor, high)
        );
        assert_eq!(extended_line(low, low, LineExtend::Both, rect), (low, low));
        // An end already past the edge it runs to is not pulled back.
        let (near, past) = (Pos2::new(90.0, 5.0), Pos2::new(120.0, 5.0));
        assert_eq!(
            extended_line(near, past, LineExtend::Right, rect),
            (near, past)
        );
    }

    #[test]
    fn a_band_between_two_segments_is_covered_however_they_lie() {
        let at = Pos2::new;
        // Side by side.
        let [a0, a1, b1, b0] = [at(0.0, 0.0), at(10.0, 0.0), at(10.0, 4.0), at(0.0, 4.0)];
        assert_eq!(
            band_triangles([a0, a1, b1, b0]),
            [[a0, a1, b1], [a0, b1, b0]]
        );
        // The segments cross: two triangles meeting where they do.
        let [a0, a1, b1, b0] = [at(0.0, 0.0), at(10.0, 10.0), at(10.0, 0.0), at(0.0, 10.0)];
        let middle = at(5.0, 5.0);
        assert_eq!(
            band_triangles([a0, a1, b1, b0]),
            [[a0, middle, b0], [middle, a1, b1]]
        );
        // The segments run opposite ways: the ends' joins cross instead.
        let [a0, a1, b1, b0] = [at(10.0, 0.0), at(0.0, 0.0), at(10.0, 10.0), at(0.0, 10.0)];
        assert_eq!(
            band_triangles([a0, a1, b1, b0]),
            [[a0, a1, middle], [middle, b1, b0]]
        );
        // An end resting on the other join (`a0` on `a1`..`b1`): split there, not across it.
        let [a0, a1, b1, b0] = [at(5.0, 5.0), at(0.0, 10.0), at(10.0, 0.0), at(10.0, 10.0)];
        assert_eq!(
            band_triangles([a0, a1, b1, b0]),
            [[a0, a1, a0], [a0, b1, b0]]
        );
        // Dented at `b0`: split from there, so nothing is painted outside the outline.
        let [a0, a1, b1, b0] = [at(0.0, 0.0), at(10.0, 5.0), at(0.0, 10.0), at(4.0, 5.0)];
        assert_eq!(
            band_triangles([a0, a1, b1, b0]),
            [[a1, b1, b0], [a1, b0, a0]]
        );
    }

    #[test]
    fn straight_polylines_keep_their_points_and_curves_pass_through_them() {
        let points = [
            Pos2::new(0.0, 0.0),
            Pos2::new(10.0, 10.0),
            Pos2::new(20.0, 0.0),
        ];
        assert_eq!(polyline_points(&points, false, false), points.to_vec());
        assert_eq!(
            polyline_points(&points[..2], true, false),
            points[..2].to_vec()
        );
        let curve = polyline_points(&points, true, false);
        assert_eq!(curve.len(), 1 + 2 * 12);
        assert_eq!(curve[0], points[0]);
        assert_eq!(curve[12], points[1], "the spline passes through each point");
        assert_eq!(curve[24], points[2]);
        let closed = polyline_points(&points, true, true);
        assert_eq!(closed.len(), 1 + 3 * 12);
        assert!(
            (closed.last().unwrap().x - points[0].x).abs() < 1e-4,
            "wraps to the start"
        );
        assert!(polyline_points(&[], true, false).is_empty());
    }

    #[test]
    fn box_text_anchors_to_the_aligned_edge() {
        let rect = Rect::from_min_max(Pos2::new(10.0, 20.0), Pos2::new(110.0, 70.0));
        let (point, anchor) = box_text_placement(rect, TextAlign::Left, TextAlign::Top, 4.0);
        assert_eq!(point, Pos2::new(14.0, 24.0));
        assert_eq!(anchor, Align2::LEFT_TOP);
        let (point, anchor) = box_text_placement(rect, TextAlign::Right, TextAlign::Bottom, 4.0);
        assert_eq!(point, Pos2::new(106.0, 66.0));
        assert_eq!(anchor, Align2::RIGHT_BOTTOM);
        let (point, anchor) = box_text_placement(rect, TextAlign::Center, TextAlign::Center, 4.0);
        assert_eq!(point, rect.center());
        assert_eq!(anchor, Align2::CENTER_CENTER);
    }

    #[test]
    fn an_arrow_runs_from_its_tip_away_from_the_bar() {
        let tip = Pos2::new(50.0, 100.0);
        let up = arrow_shape(tip, true, 30.0);
        assert_eq!(up.head[0], tip);
        assert_eq!(
            up.head[1].y, 107.0,
            "an up arrow's head widens below its tip"
        );
        let shaft = up.shaft.unwrap();
        assert_eq!((shaft.min.y, shaft.max.y), (107.0, 130.0));
        let down = arrow_shape(tip, false, 30.0);
        assert_eq!(down.head[1].y, 93.0);
        let shaft = down.shaft.unwrap();
        assert_eq!((shaft.min.y, shaft.max.y), (70.0, 93.0));
        // A short arrow is only a head, cut down to its length.
        let stub = arrow_shape(tip, true, 5.0);
        assert_eq!(stub.head[1].y, 105.0);
        assert_eq!(stub.shaft, None);
        assert_eq!(
            arrow_shape(tip, true, 7.0).shaft,
            None,
            "exactly the head: no shaft"
        );
    }

    #[test]
    fn a_triangle_marker_points_where_it_is_told() {
        let centre = Pos2::new(10.0, 20.0);
        let up = triangle_points(centre, 5.0, false);
        assert_eq!(up[0], Pos2::new(10.0, 15.25));
        assert_eq!(
            (up[1], up[2]),
            (Pos2::new(15.0, 24.75), Pos2::new(5.0, 24.75))
        );
        let down = triangle_points(centre, 5.0, true);
        assert_eq!(down[0], Pos2::new(10.0, 24.75));
        assert_eq!(
            (down[1], down[2]),
            (Pos2::new(15.0, 15.25), Pos2::new(5.0, 15.25))
        );
    }

    #[test]
    fn label_down_sits_above_its_anchor_with_a_pointer() {
        let anchor = Pos2::new(100.0, 100.0);
        let layout = label_layout(LabelStyle::LabelDown, anchor, Vec2::new(40.0, 20.0), 5.0);
        assert_eq!(layout.body.min, Pos2::new(80.0, 75.0));
        assert_eq!(layout.body.max, Pos2::new(120.0, 95.0));
        assert_eq!(
            layout.shape,
            LabelShape::Bubble {
                pointer: vec![Pos2::new(95.0, 95.0), anchor, Pos2::new(105.0, 95.0)]
            }
        );
        let up = label_layout(LabelStyle::LabelUp, anchor, Vec2::new(40.0, 20.0), 5.0);
        assert_eq!(up.body.min.y, 105.0, "label_up hangs below the anchor");
        let left = label_layout(LabelStyle::LabelLeft, anchor, Vec2::new(40.0, 20.0), 5.0);
        assert_eq!(left.body.min, Pos2::new(105.0, 90.0));
        let right = label_layout(LabelStyle::LabelRight, anchor, Vec2::new(40.0, 20.0), 5.0);
        assert_eq!(right.body.max.x, 95.0);
    }

    #[test]
    fn corner_labels_anchor_a_corner_of_the_bubble() {
        let anchor = Pos2::new(50.0, 50.0);
        let size = Vec2::new(30.0, 10.0);
        let upper_left = label_layout(LabelStyle::LabelUpperLeft, anchor, size, 4.0);
        assert_eq!(upper_left.body.min, anchor);
        assert_eq!(
            upper_left.shape,
            LabelShape::Bubble {
                pointer: vec![Pos2::new(54.0, 50.0), anchor, Pos2::new(50.0, 54.0)]
            }
        );
        let lower_right = label_layout(LabelStyle::LabelLowerRight, anchor, size, 4.0);
        assert_eq!(lower_right.body.max, anchor);
    }

    #[test]
    fn plain_shapes_centre_on_the_anchor() {
        let anchor = Pos2::new(50.0, 50.0);
        let size = Vec2::new(30.0, 40.0);
        let square = label_layout(LabelStyle::Square, anchor, size, 4.0);
        assert_eq!(square.body.center(), anchor);
        assert_eq!(square.shape, LabelShape::Rectangle);
        let circle = label_layout(LabelStyle::Circle, anchor, size, 4.0);
        assert_eq!(
            circle.body.width(),
            50.0,
            "the diameter is the text's diagonal"
        );
        let diamond = label_layout(LabelStyle::Diamond, anchor, size, 4.0);
        assert_eq!(diamond.body.size(), size * 2.0);
        assert_eq!(
            label_layout(LabelStyle::None, anchor, size, 4.0).shape,
            LabelShape::TextOnly
        );
        assert_eq!(
            label_layout(LabelStyle::LabelCenter, anchor, size, 4.0).shape,
            LabelShape::Bubble {
                pointer: Vec::new()
            }
        );
    }

    #[test]
    fn marker_labels_put_a_glyph_on_the_anchor_and_the_text_beside_it() {
        let anchor = Pos2::new(50.0, 50.0);
        let size = Vec2::new(30.0, 12.0);
        let down = label_layout(LabelStyle::TriangleDown, anchor, size, 4.0);
        assert_eq!(down.shape, LabelShape::Marker(LabelGlyph::TriangleDown));
        assert_eq!(
            down.glyph,
            Some(Rect::from_center_size(anchor, Vec2::splat(12.0)))
        );
        assert_eq!(down.body.max.y, 44.0, "text above the glyph");
        let up = label_layout(LabelStyle::ArrowUp, anchor, size, 4.0);
        assert_eq!(up.body.min.y, 56.0, "text below the glyph");
        assert_eq!(up.shape, LabelShape::Marker(LabelGlyph::ArrowUp));
    }

    fn table(columns: usize, rows: usize, cells: Vec<TableCell>) -> TableOutput {
        TableOutput {
            id: 0,
            position: TablePosition::TopRight,
            columns,
            rows,
            background_color: None,
            border_color: None,
            border_width: 0,
            frame_color: None,
            frame_width: 0,
            cells,
            force_overlay: false,
        }
    }

    fn cell(column: usize, row: usize, text: &str) -> TableCell {
        TableCell {
            column,
            row,
            text: text.into(),
            text_color: 0,
            background_color: None,
            text_size: Size::Normal,
            text_font_family: FontFamily::Default,
            column_span: 1,
            row_span: 1,
            text_horizontal_align: TextAlign::Center,
            text_vertical_align: TextAlign::Center,
            width: 0.0,
            height: 0.0,
            tooltip: None,
        }
    }

    fn measure(text: &str, font: f32, _family: FontFamily) -> Vec2 {
        Vec2::new(text.chars().count() as f32 * font / 2.0, font)
    }

    #[test]
    fn a_table_grid_is_as_wide_as_its_widest_cell_in_each_column() {
        let t = table(
            2,
            2,
            vec![
                cell(0, 0, "ab"),
                cell(0, 1, "abcd"),
                cell(1, 0, "x"),
                cell(1, 1, ""),
            ],
        );
        let layout = measure_table(&t, Vec2::new(400.0, 300.0), &measure);
        // The cells are `size.normal`, 14 points: the stand-in measures 7 per character.
        let pad = cell_padding(14.0);
        assert_eq!(layout.widths, [28.0 + pad.x, 7.0 + pad.x]);
        assert_eq!(layout.heights, [14.0 + pad.y, 14.0 + pad.y]);
        assert_eq!(
            layout.size(),
            Vec2::new(35.0 + 2.0 * pad.x, 28.0 + 2.0 * pad.y)
        );
        let wide = TableCell {
            width: 50.0,
            height: 10.0,
            ..cell(0, 0, "a")
        };
        let minimums = measure_table(&table(1, 1, vec![wide]), Vec2::new(400.0, 300.0), &measure);
        assert_eq!(
            (minimums.widths[0], minimums.heights[0]),
            (200.0, 30.0),
            "percent minimums"
        );
    }

    #[test]
    fn a_merged_cell_widens_only_the_last_column_it_spans_and_only_when_needed() {
        let merged = TableCell {
            column_span: 2,
            ..cell(0, 0, "a long merged heading")
        };
        let t = table(2, 1, vec![merged.clone()]);
        let layout = measure_table(&t, Vec2::new(400.0, 300.0), &measure);
        let pad = cell_padding(14.0);
        assert_eq!(layout.widths, [0.0, 21.0 * 7.0 + pad.x]);
        let roomy = table(2, 1, vec![merged, cell(0, 0, "x")]);
        let roomy_layout = measure_table(&roomy, Vec2::new(400.0, 300.0), &|_, _, _| {
            Vec2::new(10.0, 12.0)
        });
        assert_eq!(
            roomy_layout.widths,
            [10.0 + pad.x, 0.0],
            "text already fits: nothing widens"
        );
        let rect = layout.rect_of(&t.cells[0], Pos2::new(5.0, 5.0));
        assert_eq!(rect.width(), layout.widths.iter().sum::<f32>());
    }

    #[test]
    fn tables_pin_to_the_corner_or_edge_they_name() {
        let area = Rect::from_min_max(Pos2::new(8.0, 8.0), Pos2::new(208.0, 108.0));
        let size = Vec2::new(40.0, 20.0);
        assert_eq!(
            table_origin(size, TablePosition::TopLeft, area),
            Pos2::new(8.0, 8.0)
        );
        assert_eq!(
            table_origin(size, TablePosition::TopRight, area),
            Pos2::new(168.0, 8.0)
        );
        assert_eq!(
            table_origin(size, TablePosition::MiddleCenter, area),
            Pos2::new(88.0, 48.0)
        );
        assert_eq!(
            table_origin(size, TablePosition::BottomRight, area),
            Pos2::new(168.0, 88.0)
        );
    }

    #[test]
    fn grid_separators_skip_the_stretches_through_merged_cells() {
        let merged = TableCell {
            column_span: 2,
            ..cell(0, 0, "head")
        };
        let t = table(2, 2, vec![merged, cell(0, 1, "a"), cell(1, 1, "b")]);
        let layout = TableLayout {
            widths: vec![10.0, 10.0],
            heights: vec![5.0, 5.0],
        };
        let frame = Rect::from_min_size(Pos2::new(0.0, 0.0), layout.size());
        let lines = grid_lines(&t, &layout, frame);
        // The column boundary at x = 10 runs only through the second row; the row boundary at
        // y = 5 is complete (nothing merges across rows).
        assert!(lines.contains(&[Pos2::new(10.0, 5.0), Pos2::new(10.0, 10.0)]));
        assert!(!lines.contains(&[Pos2::new(10.0, 0.0), Pos2::new(10.0, 5.0)]));
        assert!(lines.contains(&[Pos2::new(0.0, 5.0), Pos2::new(10.0, 5.0)]));
        assert!(lines.contains(&[Pos2::new(10.0, 5.0), Pos2::new(20.0, 5.0)]));
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn series_line_up_on_the_right_edge_of_the_candles() {
        assert_eq!(series_index(5, 3, 0), Some(2));
        assert_eq!(series_index(5, 3, 2), Some(4));
        assert_eq!(series_index(2, 3, 0), None, "a short series starts later");
        assert_eq!(series_index(2, 3, 1), Some(0));
        assert_eq!(candle_index_for_bar(10, 11, 5), 4);
        assert_eq!(candle_index_for_bar(4, 11, 5), -2, "off the left edge");
        assert_eq!(candle_index_for_bar(12, 11, 5), 6, "past the last candle");
    }

    /// The newest `count` bars, at the right edge with nothing past them.
    fn newest(count: usize) -> VisibleBars {
        VisibleBars {
            count,
            tail: 0,
            future: 0,
        }
    }

    fn scrolled(count: usize, tail: usize) -> VisibleBars {
        VisibleBars {
            count,
            tail,
            future: 0,
        }
    }

    fn visual(bar_count: usize) -> VisualOutput {
        VisualOutput {
            overlay: true,
            bar_count,
            ..VisualOutput::default()
        }
    }

    #[test]
    fn a_pane_ranges_over_what_it_shows_with_padding() {
        let mut output = visual(10);
        output.plots.push(plot(
            vec![Some(10.0), None, Some(20.0), Some(15.0)],
            PlotStyle::Line,
        ));
        output.hlines.push(HorizontalLine {
            id: 0,
            value: 30.0,
            color: 0,
            title: None,
            style: LineStyle::Dashed,
            width: 1,
            display: DISPLAY_PANE,
            editable: true,
        });
        let (low, high) = pane_value_range(&output, newest(3), 0.1);
        // The plot's last three values (nan, 20, 15) plus the hline at 30.
        assert_eq!((low, high), (15.0 - 1.5, 30.0 + 1.5));
        assert_eq!(
            pane_value_range(&visual(3), newest(3), 0.1),
            (0.0, 1.0),
            "nothing to show"
        );
        let mut flat = visual(3);
        flat.plots.push(plot(vec![Some(100.0)], PlotStyle::Line));
        assert_eq!(pane_value_range(&flat, newest(3), 0.1), (99.0, 101.0));
        let mut histogram = visual(3);
        histogram
            .plots
            .push(plot(vec![Some(5.0), Some(8.0)], PlotStyle::Histogram));
        assert_eq!(
            pane_value_range(&histogram, newest(3), 0.0),
            (0.0, 8.0),
            "the baseline counts"
        );
    }

    #[test]
    fn plotcandles_extend_the_range_by_their_wicks() {
        let mut output = visual(3);
        output.candles.push(CandleOutput {
            id: 0,
            title: None,
            bars: vec![Some(CandleBar {
                open: 5.0,
                high: 9.0,
                low: 1.0,
                close: 6.0,
                color: None,
                wick_color: None,
                border_color: None,
            })],
            display: DISPLAY_PANE,
            bar_style: false,
            editable: true,
            show_last: None,
            force_overlay: false,
        });
        assert_eq!(pane_value_range(&output, newest(3), 0.0), (1.0, 9.0));
    }

    #[test]
    fn only_drawings_that_overlap_the_visible_bars_count() {
        let mut output = visual(100);
        output.lines.push(line(95, 10.0, 99, 20.0));
        output.lines.push(line(10, 500.0, 20, 600.0));
        output.lines.push(line(98, 40.0, MISSING_INDEX, f64::NAN));
        let values = drawing_values(&output, newest(10));
        assert_eq!(values, [10.0, 20.0]);
        output.polylines.push(PolylineOutput {
            id: 0,
            points: vec![
                PolylinePoint {
                    index: 96,
                    price: 7.0,
                },
                PolylinePoint {
                    index: 105,
                    price: 8.0,
                },
            ],
            closed: false,
            line_color: None,
            fill_color: None,
            style: LineStyle::Solid,
            width: 1,
            curved: false,
            time_anchored: false,
            force_overlay: false,
        });
        assert_eq!(
            drawing_values(&output, newest(10)),
            [10.0, 20.0, 7.0, 8.0].to_vec()
        );
        output.lines.push(line(104, 70.0, 108, 80.0));
        assert!(!drawing_values(&output, newest(10)).contains(&70.0));
        assert!(
            drawing_values(
                &output,
                VisibleBars {
                    future: 6,
                    ..newest(10)
                }
            )
            .contains(&70.0),
            "future bars widen the window"
        );
        assert!(drawing_values(&output, newest(0)).is_empty());
    }

    #[test]
    fn future_bars_are_capped_at_the_fewest_candles_a_chart_shows() {
        let mut output = visual(100);
        output.lines.push(line(90, 1.0, 104, 2.0));
        assert_eq!(future_bars(&output), 5, "inside the cap");
        output.lines.push(line(90, 1.0, 100_000, 2.0));
        assert_eq!(future_bars(&output), MIN_VISIBLE);
        let mut anchored_by_time = visual(100);
        anchored_by_time.lines.push(LineOutput {
            time_anchored: true,
            ..line(0, 1.0, 400, 2.0)
        });
        assert_eq!(
            future_bars(&anchored_by_time),
            0,
            "time-anchored drawings are mapped later"
        );
        assert_eq!(future_bars(&visual(100)), 0);
        // A plot moved forward with `offset` asks for room as a drawing does.
        let mut shifted = visual(100);
        let mut moved = plot(vec![Some(1.0); 100], PlotStyle::Line);
        moved.offset = 7;
        shifted.plots.push(moved.shifted());
        assert_eq!(future_bars(&shifted), 7);
        // In a pane of its own too.
        shifted.overlay = false;
        assert_eq!(script_future_bars([&shifted]), 7);
    }

    #[test]
    fn visible_bars_follow_the_window_and_count_only_empty_slots_on_screen() {
        use crate::model::chart::canvas::visible_window;
        let at_rest = VisibleBars::from_window(visible_window(500, 100, 0.0, 10), 500);
        assert_eq!(
            at_rest,
            VisibleBars {
                count: 100,
                tail: 0,
                future: 10
            }
        );
        let nudged = VisibleBars::from_window(visible_window(500, 100, 4.0, 10), 500);
        assert_eq!((nudged.tail, nudged.future), (0, 6), "four slots filled");
        let half = VisibleBars::from_window(visible_window(500, 100, 4.5, 10), 500);
        assert_eq!(half.future, 6, "a half-filled slot is still on screen");
        let back = VisibleBars::from_window(visible_window(500, 100, 60.0, 10), 500);
        assert_eq!(
            back,
            VisibleBars {
                count: 110,
                tail: 50,
                future: 0
            },
            "scrolled back, the edge lies on a bar"
        );
        assert_eq!(
            VisibleBars::from_window(visible_window(0, 100, 0.0, 10), 0),
            VisibleBars {
                count: 0,
                tail: 0,
                future: 10
            },
            "no bars, so the margin is all empty"
        );
    }

    #[test]
    fn empty_slots_are_counted_the_same_over_uneven_slots() {
        use crate::model::chart::canvas::visible_window_of;
        use crate::model::chart::viewport::BarWidths;
        // Half the bars are wide: far fewer than the 100 even slots would hold are on screen.
        let volumes = (0..500).map(|index| if index % 2 == 0 { 100.0 } else { 1.0 });
        let widths = BarWidths::by_volume(volumes).expect("volume");
        for (offset, future) in [(0.0, 10), (4.5, 6)] {
            let window = visible_window_of(500, 100, offset, 10, Some(&widths));
            let shown = VisibleBars::from_window(window, 500);
            assert!(shown.count < 100, "{shown:?}");
            assert_eq!((shown.tail, shown.future), (0, future), "{offset}");
        }
    }

    #[test]
    fn series_values_follow_the_bars_on_screen() {
        let mut output = visual(10);
        output.plots.push(plot(
            (1..=10).map(|value| Some(f64::from(value))).collect(),
            PlotStyle::Line,
        ));
        assert_eq!(series_values(&output, newest(3)), [8.0, 9.0, 10.0]);
        assert_eq!(series_values(&output, scrolled(3, 4)), [4.0, 5.0, 6.0]);
        assert_eq!(
            series_values(&output, scrolled(5, 8)),
            [1.0, 2.0],
            "the window may reach before the first value"
        );
        assert!(series_values(&output, scrolled(3, 20)).is_empty());
    }

    #[test]
    fn a_scrolled_pane_ranges_over_the_values_on_screen() {
        let mut output = visual(10);
        output.plots.push(plot(
            vec![
                Some(1.0),
                Some(2.0),
                Some(3.0),
                Some(4.0),
                Some(5.0),
                Some(6.0),
                Some(7.0),
                Some(8.0),
                Some(900.0),
                Some(1_000.0),
            ],
            PlotStyle::Line,
        ));
        assert_eq!(pane_value_range(&output, scrolled(3, 3), 0.0), (5.0, 7.0));
        assert_eq!(
            pane_value_range(&output, newest(3), 0.0),
            (8.0, 1_000.0),
            "at the right edge the newest values count"
        );
        let with_future = VisibleBars {
            future: 8,
            ..newest(3)
        };
        assert_eq!(
            pane_value_range(&output, with_future, 0.0),
            (8.0, 1_000.0),
            "empty slots add no series values"
        );
    }

    #[test]
    fn a_pane_fitted_to_the_visible_data_leaves_levels_and_baselines_out() {
        let level = |value| HorizontalLine {
            id: 0,
            value,
            color: 0,
            title: None,
            style: LineStyle::Dashed,
            width: 1,
            display: DISPLAY_PANE,
            editable: true,
        };
        let domain =
            |output: &VisualOutput, visible, fit| pane_domain(output, visible, &[], fit, 0.0);
        let mut output = visual(6);
        output.hlines.extend([level(20.0), level(70.0)]);
        assert_eq!(
            domain(&output, newest(4), PaneFit::Visible),
            domain(&output, newest(4), PaneFit::Everything),
            "with nothing plotted the levels are all there is"
        );
        output.plots.push(plot(
            vec![
                Some(80.0),
                Some(75.0),
                Some(40.0),
                Some(30.0),
                Some(50.0),
                Some(45.0),
            ],
            PlotStyle::Histogram,
        ));
        assert_eq!(
            domain(&output, newest(4), PaneFit::Everything),
            (0.0, 70.0),
            "the levels and the baseline count"
        );
        assert_eq!(domain(&output, newest(4), PaneFit::Visible), (30.0, 50.0));
        assert_eq!(
            domain(&output, scrolled(2, 4), PaneFit::Visible),
            (75.0, 80.0),
            "scrolled back it follows the bars on screen"
        );
    }

    fn output_with_line(x1: i64, y1: f64, x2: i64, y2: f64, extend: LineExtend) -> VisualOutput {
        let mut output = visual(300);
        output.lines.push(LineOutput {
            extend,
            ..line(x1, y1, x2, y2)
        });
        output
    }

    /// The prices a drawing contributes to the bars 60-99 of 300.
    fn in_window_60_to_99(output: &VisualOutput) -> Vec<f64> {
        let mut values = drawing_values(output, scrolled(40, 200));
        values.sort_by(f64::total_cmp);
        values
    }

    #[test]
    fn a_horizontal_line_extended_into_the_window_counts_its_price() {
        let level = |x1, x2, extend| output_with_line(x1, 10.0, x2, 10.0, extend);
        assert_eq!(
            in_window_60_to_99(&level(250, 260, LineExtend::Left)),
            [10.0, 10.0]
        );
        assert_eq!(
            in_window_60_to_99(&level(250, 260, LineExtend::Both)),
            [10.0, 10.0]
        );
        assert!(in_window_60_to_99(&level(250, 260, LineExtend::None)).is_empty());
        assert!(
            in_window_60_to_99(&level(250, 260, LineExtend::Right)).is_empty(),
            "extending away from the window does not reach it"
        );
        assert_eq!(
            in_window_60_to_99(&level(10, 20, LineExtend::Right)),
            [10.0, 10.0]
        );
        assert_eq!(
            in_window_60_to_99(&level(10, 20, LineExtend::Both)),
            [10.0, 10.0]
        );
        assert!(in_window_60_to_99(&level(10, 20, LineExtend::Left)).is_empty());
    }

    #[test]
    fn a_sloped_line_adds_nothing_to_the_range_by_extending() {
        // TradingView leaves them out: 1% per 100 bars, 1% per 10 bars, 20% per bar.
        for rise in [0.001, 0.01, 2.0] {
            for extend in [LineExtend::Left, LineExtend::Both] {
                let ahead = output_with_line(250, 10.0, 260, 10.0 + rise, extend);
                assert!(
                    in_window_60_to_99(&ahead).is_empty(),
                    "a rise of {rise} extended {extend:?} from the right"
                );
            }
            for extend in [LineExtend::Right, LineExtend::Both] {
                let behind = output_with_line(10, 10.0, 20, 10.0 + rise, extend);
                assert!(
                    in_window_60_to_99(&behind).is_empty(),
                    "a rise of {rise} extended {extend:?} from the left"
                );
            }
        }
    }

    #[test]
    fn a_sloped_line_over_the_window_counts_its_anchors_prices_extended_or_not() {
        for extend in [
            LineExtend::None,
            LineExtend::Left,
            LineExtend::Right,
            LineExtend::Both,
        ] {
            let over = output_with_line(80, 10.0, 90, 20.0, extend);
            assert_eq!(in_window_60_to_99(&over), [10.0, 20.0], "{extend:?}");
        }
    }

    #[test]
    fn a_level_counts_where_it_is_drawn_whichever_way_it_is_written() {
        // Bars 60-99 on screen; x is the bar here, so the drawn ends say what is shown.
        let plot = Rect::from_min_max(Pos2::new(60.0, 0.0), Pos2::new(99.0, 100.0));
        for (x1, x2) in [(10, 20), (20, 10), (250, 260), (260, 250), (250, 250)] {
            for extend in [
                LineExtend::None,
                LineExtend::Left,
                LineExtend::Right,
                LineExtend::Both,
            ] {
                let (from, to) = extended_line(
                    Pos2::new(x1 as f32, 50.0),
                    Pos2::new(x2 as f32, 50.0),
                    extend,
                    plot,
                );
                let drawn = from.x.min(to.x) <= 99.0 && from.x.max(to.x) >= 60.0;
                let counted =
                    !in_window_60_to_99(&output_with_line(x1, 10.0, x2, 10.0, extend)).is_empty();
                assert_eq!(counted, drawn, "{x1} to {x2}, {extend:?}");
            }
        }
    }

    #[test]
    fn a_vertical_line_never_extends() {
        let vertical = output_with_line(250, 10.0, 250, 20.0, LineExtend::Both);
        assert!(in_window_60_to_99(&vertical).is_empty());
    }

    #[test]
    fn a_box_extended_into_the_window_counts() {
        let boxed = |left, right, extend| {
            let mut output = visual(300);
            output.boxes.push(BoxOutput {
                extend,
                ..box_between(left, right, 30.0, 20.0)
            });
            output
        };
        assert_eq!(
            in_window_60_to_99(&boxed(250, 260, LineExtend::Left)),
            [20.0, 30.0]
        );
        assert_eq!(
            in_window_60_to_99(&boxed(10, 20, LineExtend::Right)),
            [20.0, 30.0]
        );
        assert!(in_window_60_to_99(&boxed(250, 260, LineExtend::None)).is_empty());
        assert!(in_window_60_to_99(&boxed(250, 260, LineExtend::Right)).is_empty());
    }

    #[test]
    fn a_pane_counts_a_label_in_the_empty_slots_it_is_drawn_in() {
        let mut output = VisualOutput {
            overlay: false,
            ..visual(300)
        };
        output.labels.push(label_at(300, 99.0));
        let margin = VisibleBars {
            future: 6,
            ..newest(40)
        };
        assert_eq!(
            pane_value_range(&output, margin, 0.1),
            (99.0 - 0.99, 99.0 + 0.99),
            "the label sits in the margin, which the pane draws across"
        );
        assert_eq!(pane_value_range(&output, newest(40), 0.1), (0.0, 1.0));
        assert_eq!(
            pane_value_range(&output, scrolled(40, 20), 0.1),
            (0.0, 1.0),
            "scrolled back there is no margin on screen"
        );
    }

    #[test]
    fn a_scrolled_view_counts_the_drawings_on_screen_and_not_the_newest() {
        let mut output = visual(100);
        output.lines.push(line(20, 11.0, 30, 12.0));
        output.lines.push(line(95, 900.0, 99, 901.0));
        output.boxes.push(box_between(22, 40, 14.0, 13.0));
        output.labels.push(label_at(25, 15.0));
        output.labels.push(label_at(99, 902.0));
        let mut seen = drawing_values(&output, scrolled(20, 60));
        seen.sort_by(f64::total_cmp);
        assert_eq!(seen, [11.0, 12.0, 13.0, 14.0, 15.0]);
        assert_eq!(
            drawing_values(&output, newest(20)),
            [900.0, 901.0, 902.0],
            "at the right edge only the newest drawings count"
        );
        assert_eq!(
            pane_value_range(&output, scrolled(20, 60), 0.0),
            (11.0, 15.0)
        );
    }

    #[test]
    fn a_drawing_just_past_the_edge_counts_only_while_its_slots_are_on_screen() {
        let mut output = visual(100);
        output.lines.push(line(101, 70.0, 104, 80.0));
        let on_screen = VisibleBars {
            future: 6,
            ..newest(10)
        };
        assert!(drawing_values(&output, on_screen).contains(&70.0));
        assert!(!drawing_values(&output, newest(10)).contains(&70.0));
        assert!(
            !drawing_values(
                &output,
                VisibleBars {
                    future: 6,
                    ..scrolled(10, 20)
                }
            )
            .contains(&70.0),
            "scrolled back, the slots past the newest bar are far off screen"
        );
    }

    #[test]
    fn overlay_extent_covers_only_overlay_scripts() {
        let mut overlay = visual(10);
        overlay
            .plots
            .push(plot(vec![Some(50.0), Some(60.0)], PlotStyle::Histogram));
        overlay.lines.push(line(8, 40.0, 12, 70.0));
        let mut pane = VisualOutput {
            overlay: false,
            ..visual(10)
        };
        pane.plots.push(plot(vec![Some(1_000.0)], PlotStyle::Line));
        let outputs = [overlay, pane];
        let future = script_future_bars(&outputs);
        let extent = overlay_extent(&outputs, newest(20), future);
        assert_eq!(extent.future_bars, 3);
        assert!(extent.values.contains(&40.0) && extent.values.contains(&70.0));
        assert!(extent.values.contains(&60.0));
        assert!(
            !extent.values.contains(&1_000.0),
            "a script in its own pane adds nothing"
        );
        assert!(
            !extent.values.contains(&0.0),
            "the histogram baseline is not an overlay value"
        );
        assert_eq!(script_future_bars([]), 0);
        assert_eq!(overlay_extent([], newest(20), 0), OverlayExtent::default());
    }

    /// One marker on the second of three bars.
    fn single(location: MarkerLocation, style: MarkerShape, size: Size) -> MarkerOutput {
        MarkerOutput {
            ahead: Default::default(),
            id: 0,
            kind: MarkerKind::Shape,
            title: None,
            values: vec![false, true, false],
            character: None,
            color: 0xFF00_00FF,
            location,
            style,
            prices: vec![None; 3],
            colors: Vec::new(),
            size,
            texts: Vec::new(),
            text_colors: Vec::new(),
            offset: 0,
            show_last: None,
            display: DISPLAY_PANE,
            force_overlay: false,
            editable: true,
        }
    }

    /// Bar spacing for sizes that do not follow it.
    const SLOT: f32 = 6.0;

    /// The room one script's markers need on the bars `visible`.
    fn room_in(output: &VisualOutput, visible: VisibleBars) -> ScriptRoom {
        marker_room(shown_markers(output, visible), SLOT)
    }

    fn room_for(markers: Vec<MarkerOutput>) -> ScriptRoom {
        let mut output = visual(3);
        output.markers = markers;
        room_in(&output, newest(3))
    }

    /// The points TradingView added to its price scale for these, within a point or two.
    #[test]
    fn the_price_axis_keeps_room_for_markers_as_tradingview_does() {
        use MarkerLocation::{AboveBar, Absolute, BelowBar, Bottom, Top};
        use MarkerShape::{Square, TriangleDown, TriangleUp};
        let close = |got: f32, measured: f32| (got - measured).abs() <= 2.0;
        let sizes = [
            (Size::Tiny, 18.0, 22.0),
            (Size::Small, 34.0, 45.0),
            (Size::Normal, 54.0, 75.0),
            (Size::Large, 78.0, 112.0),
            (Size::Huge, 103.0, 150.0),
        ];
        for (size, shape, glyph) in sizes {
            let room = room_for(vec![single(AboveBar, Square, size)]);
            assert!(close(room.above, shape) && room.below == 0.0, "{room:?}");
            let room = room_for(vec![single(BelowBar, Square, size)]);
            assert!(close(room.below, shape) && room.above == 0.0, "{room:?}");
            let mut character = single(AboveBar, Square, size);
            character.character = Some("H".to_owned());
            let room = room_for(vec![character]);
            assert!(close(room.above, glyph), "{size:?} {room:?}");
        }
        // A triangle pointing away from its bar stands further out than one pointing at it.
        let away = room_for(vec![single(AboveBar, TriangleUp, Size::Huge)]);
        let toward = room_for(vec![single(AboveBar, TriangleDown, Size::Huge)]);
        assert!(close(away.above, 112.0), "{away:?}");
        assert!(close(toward.above, 95.0), "{toward:?}");
        // Margin lines and everything under them need nothing.
        for location in [Top, Bottom] {
            let room = room_for(vec![single(location, Square, Size::Huge)]);
            assert_eq!(room, ScriptRoom::default(), "{location:?}");
        }
        let room = room_for(vec![single(Absolute, Square, Size::Huge)]);
        assert!(
            close(room.above, 28.0) && close(room.below, 28.0),
            "{room:?}"
        );
        // Each side takes the largest of its markers.
        let room = room_for(vec![
            single(AboveBar, Square, Size::Tiny),
            single(AboveBar, Square, Size::Huge),
            single(BelowBar, Square, Size::Small),
        ]);
        assert!(
            close(room.above, 103.0) && close(room.below, 34.0),
            "{room:?}"
        );
    }

    #[test]
    fn a_markers_text_asks_for_room_line_by_line() {
        let with_text = |text: &str| {
            let mut marker = single(MarkerLocation::AboveBar, MarkerShape::Square, Size::Huge);
            marker.texts = vec![None, Some(text.to_owned()), None];
            room_for(vec![marker]).above
        };
        assert!((with_text("A") - 142.0).abs() <= 1.0);
        assert!((with_text("A\nB") - with_text("A") - MARKER_LINE).abs() < 0.01);
    }

    #[test]
    fn only_markers_on_bars_in_view_ask_for_room() {
        let mut output = visual(3);
        output.markers.push(single(
            MarkerLocation::AboveBar,
            MarkerShape::Square,
            Size::Huge,
        ));
        // The marker is on the middle bar, off screen when only the newest shows.
        assert_eq!(room_in(&output, newest(1)), ScriptRoom::default());
        assert!(room_in(&output, newest(2)).above > 0.0);
        // The price axis gets it from an overlay, and not from a script in a pane of its own.
        let room = room_in(&output, newest(3));
        let on_axis = |output: &VisualOutput| {
            marker_room(overlay_extent([output], newest(3), 0).markers, SLOT)
        };
        assert_eq!(on_axis(&output), room);
        // On a scale of its own it still asks for what hangs off the candles.
        output.scale_none = true;
        assert_eq!(on_axis(&output), room);
        output.markers[0].location = MarkerLocation::Absolute;
        assert_eq!(on_axis(&output), ScriptRoom::default());
        output.markers[0].location = MarkerLocation::AboveBar;
        output.scale_none = false;
        output.overlay = false;
        assert_eq!(on_axis(&output), ScriptRoom::default());
        output.markers[0].display = 0;
        assert_eq!(room_in(&output, newest(3)), ScriptRoom::default());
    }

    /// `size.auto` is what a script gets when it names no size: it follows the bar spacing.
    #[test]
    fn auto_sizes_follow_the_bar_spacing_as_measured() {
        // Points from bar to bar, and the side TradingView's auto square then had.
        for (slot, side) in [
            (4.8, 3.0),
            (6.0, 4.0),
            (7.25, 5.0),
            (8.75, 5.0),
            (15.6, 9.0),
            (33.3, 18.0),
            (72.0, 37.0),
        ] {
            assert_eq!(marker_size(Size::Auto, slot), side, "{slot}");
        }
        assert_eq!(char_font_size(Size::Auto, 15.6), 16.0);
        // At 6 points a bar its square stood 5 over the high, and the axis added 10.
        assert_eq!(marker_stand(Size::Auto, 6.0).shape, 5.0);
        let mut marker = single(MarkerLocation::AboveBar, MarkerShape::Square, Size::Auto);
        marker.texts = Vec::new();
        assert_eq!(room_for(vec![marker]).above, 10.0);
    }

    #[test]
    fn a_label_shapes_room_follows_which_way_its_bubble_grows() {
        use MarkerShape::{LabelDown, LabelUp};
        let room = |shape, text: &str| {
            let mut marker = single(MarkerLocation::AboveBar, shape, Size::Huge);
            marker.texts = vec![None, Some(text.to_owned()), None];
            room_for(vec![marker]).above
        };
        // Over a bar a `labeldown` grows away from its tip and a `labelup` back towards the bar.
        for (shape, text, measured) in [
            (LabelDown, "", 136.0),
            (LabelUp, "", 78.0),
            (LabelDown, "A", 142.0),
            (LabelUp, "A", 125.0),
        ] {
            let got = room(shape, text);
            assert!((got - measured).abs() < 0.1, "{shape:?} {text}: {got}");
        }
    }

    /// Without text a label shape is its own small arrow, and `size.auto` follows the zoom.
    #[test]
    fn label_shapes_without_text_and_at_auto_size_are_as_measured() {
        // Width, height with the pointer, and the tip's distance from the bar.
        let measured = |size, slot, width: f32, height: f32, gap: f32| {
            let label = shape_label(size, slot);
            assert_eq!(label.empty.x, width, "{size:?} {slot}");
            assert!(
                // Pixel reads of a bubble this small are out by up to a point and a half pixel.
                (label.empty.y + label.pointer - height).abs() <= 0.75,
                "{size:?} {slot}: {label:?}"
            );
            assert_eq!(label.pointer, width / 2.0);
            assert!((label.gap - gap).abs() <= 0.5, "{size:?} {slot}: {label:?}");
        };
        measured(Size::Tiny, 6.0, 6.0, 10.0, 11.0);
        measured(Size::Small, 6.0, 12.0, 20.5, 23.0);
        measured(Size::Normal, 6.0, 18.0, 31.0, 38.0);
        measured(Size::Large, 6.0, 26.0, 44.5, 56.0);
        measured(Size::Huge, 6.0, 34.0, 58.5, 75.0);
        // `size.auto` at 6, 12 and 30 points a bar.
        measured(Size::Auto, 6.0, 4.0, 6.5, 4.5);
        measured(Size::Auto, 12.0, 6.0, 9.5, 9.0);
        measured(Size::Auto, 30.0, 12.0, 20.5, 22.5);
        // At 6 points a bar the axis added 14 points for a bare one and 27 with `0123`.
        let mut marker = single(MarkerLocation::AboveBar, MarkerShape::LabelDown, Size::Auto);
        assert!((room_for(vec![marker.clone()]).above - 14.0).abs() <= 0.5);
        marker.texts = vec![None, Some("0123".to_owned()), None];
        assert!((room_for(vec![marker]).above - 27.0).abs() <= 0.5);
    }

    #[test]
    fn an_absolute_shapes_text_asks_for_room_over_its_price() {
        let mut marker = single(MarkerLocation::Absolute, MarkerShape::Square, Size::Huge);
        let bare = room_for(vec![marker.clone()]);
        marker.texts = vec![None, Some("A\nB".to_owned()), None];
        let room = room_for(vec![marker]);
        let past = 131.5 - 75.0;
        assert_eq!(room.above, past + 1.5 * MARKER_LINE + ROOM_PAD);
        assert_eq!(room.below, bare.below);
    }

    /// As measured on TradingView, each size's room and the side each style takes it on, whether
    /// the label stands at a price or off its bar and whatever it holds.
    #[test]
    fn a_labels_room_follows_its_size_and_the_way_its_bubble_grows() {
        use LabelStyle as Style;
        let room = |style, size, slot| {
            let label = ShownLabel {
                style,
                size,
                yloc: YLocation::Price,
            };
            let room = label_room([label], slot);
            (room.above, room.below)
        };
        for (size, reach) in [
            (Size::Tiny, 8.0),
            (Size::Small, 10.0),
            (Size::Normal, 13.0),
            (Size::Large, 19.0),
            (Size::Huge, 25.0),
            (Size::Points(24), 25.0),
            (Size::Points(40), 42.0),
            (Size::Points(72), 75.0),
            (Size::Points(100), 104.0),
        ] {
            assert_eq!(room(Style::LabelDown, size, 6.0), (reach, 0.0), "{size:?}");
        }
        for (slot, reach) in [
            (6.0, 2.0),
            (10.625, 3.0),
            (33.3, 8.0),
            (60.0, 15.0),
            (104.7, 26.0),
        ] {
            assert_eq!(
                room(Style::LabelDown, Size::Auto, slot),
                (reach, 0.0),
                "{slot}"
            );
        }
        for (styles, sides) in [
            (
                &[
                    Style::LabelDown,
                    Style::LabelLowerLeft,
                    Style::LabelLowerRight,
                ][..],
                (25.0, 0.0),
            ),
            (
                &[
                    Style::LabelUp,
                    Style::LabelUpperLeft,
                    Style::LabelUpperRight,
                ][..],
                (0.0, 25.0),
            ),
            (
                &[Style::LabelLeft, Style::LabelRight, Style::LabelCenter][..],
                (25.0, 25.0),
            ),
            (
                &[
                    Style::None,
                    Style::TextOutline,
                    Style::Circle,
                    Style::Square,
                    Style::Diamond,
                    Style::Cross,
                    Style::Xcross,
                    Style::Flag,
                    Style::TriangleUp,
                    Style::TriangleDown,
                    Style::ArrowUp,
                    Style::ArrowDown,
                ][..],
                (0.0, 0.0),
            ),
        ] {
            for &style in styles {
                assert_eq!(room(style, Size::Huge, 6.0), sides, "{style:?}");
            }
        }
    }

    /// Only labels on bars in view ask, and from a hidden scale only those hung off a candle ask
    /// the price axis.
    #[test]
    fn labels_in_view_ask_the_price_axis_for_room() {
        let mut overlay = visual(100);
        let mut hung = label_at(99, 1.0);
        hung.yloc = YLocation::AboveBar;
        overlay.labels = vec![label_at(10, 1.0), label_at(98, 1.0), hung];
        let extent = overlay_extent([&overlay], newest(20), 0);
        assert_eq!(extent.labels.len(), 2, "the one on bar 10 is off screen");
        // In the empty slots on screen a label at a price is drawn; one hung off a candle has
        // no candle there.
        let mut ahead = overlay.clone();
        ahead.labels = vec![label_at(101, 1.0)];
        let mut hung_ahead = label_at(101, 1.0);
        hung_ahead.yloc = YLocation::BelowBar;
        ahead.labels.push(hung_ahead);
        let slots = VisibleBars {
            future: 3,
            ..newest(20)
        };
        let asking: Vec<YLocation> = overlay_extent([&ahead], slots, 3)
            .labels
            .iter()
            .map(|label| label.yloc)
            .collect();
        assert_eq!(asking, [YLocation::Price]);
        overlay.scale_none = true;
        let extent = overlay_extent([&overlay], newest(20), 0);
        let hanging: Vec<YLocation> = extent.labels.iter().map(|label| label.yloc).collect();
        assert_eq!(hanging, [YLocation::AboveBar]);
    }

    /// As measured on TradingView: a marker nobody sees still gets its room.
    #[test]
    fn only_an_empty_plotchar_asks_for_no_room() {
        let marker = single(MarkerLocation::AboveBar, MarkerShape::Square, Size::Huge);
        let mut see_through = marker.clone();
        see_through.colors = vec![None, Some(0), None];
        assert_eq!(room_for(vec![see_through]), room_for(vec![marker.clone()]));
        // `plotchar(x, "name", "")`, which only feeds the data window.
        let mut hidden = marker.clone();
        hidden.character = Some(String::new());
        assert_eq!(room_for(vec![hidden.clone()]), ScriptRoom::default());
        hidden.texts = vec![None, Some("A".to_owned()), None];
        assert!(room_for(vec![hidden]).above > 0.0);
    }

    /// TradingView sets no ceiling: zoomed to 332 points a bar its auto square was 167, the
    /// empty bubble 110 wide, the `plotchar` font about the spacing and a triangle's centre 27
    /// towards its apex.
    #[test]
    fn auto_sizes_have_no_ceiling() {
        assert_eq!(marker_size(Size::Auto, 332.0), 167.0);
        assert_eq!(shape_label(Size::Auto, 332.0).empty.x, 110.0);
        assert_eq!(char_font_size(Size::Auto, 332.0), 332.0);
        let apex = apex_shift(MarkerShape::TriangleUp, Size::Auto, 332.0);
        assert!((apex - 27.0).abs() <= 0.5, "{apex}");
        // A font is still a texture: a picture of one bar does not ask for one it cannot hold.
        assert_eq!(char_font_size(Size::Auto, 4_000.0), MAX_CHAR_FONT);
    }

    /// A pane's scale holds the chart prices its script hangs things off.
    #[test]
    fn what_hangs_off_a_bar_in_a_pane_brings_the_bars_price_into_it() {
        let bar = |i: i64, high: f64, low: f64| Kline {
            open_time: i,
            close_time: i,
            open: low,
            high,
            low,
            close: high,
            volume: 1.0,
        };
        let shown = [
            bar(0, 110.0, 90.0),
            bar(1, 120.0, 80.0),
            bar(2, 130.0, 70.0),
        ];
        let visible = VisibleBars {
            count: 3,
            tail: 0,
            future: 0,
        };
        let pine = |location| {
            let mut marker = single(location, MarkerShape::Square, Size::Tiny);
            marker.values = vec![false, true, false];
            VisualOutput {
                bar_count: 3,
                markers: vec![marker],
                ..VisualOutput::default()
            }
        };
        assert_eq!(
            bar_anchors(&pine(MarkerLocation::AboveBar), &shown, 0),
            [120.0]
        );
        assert_eq!(
            bar_anchors(&pine(MarkerLocation::BelowBar), &shown, 0),
            [80.0]
        );
        for location in [MarkerLocation::Top, MarkerLocation::Absolute] {
            assert!(bar_anchors(&pine(location), &shown, 0).is_empty());
        }
        let output = pine(MarkerLocation::AboveBar);
        assert!(pane_has_scale(&output, visible, &shown));
        assert!(!pane_has_scale(&output, visible, &[]));
        let (low, high) = pane_domain(&output, visible, &shown, PaneFit::Everything, 0.0);
        assert!(low < 120.0 && high > 120.0, "{low} {high}");
        // Fitted to the visible data, a plot far from the price is not flattened by it.
        let mut plotted = output.clone();
        plotted.plots.push(plot(
            vec![Some(30.0), Some(50.0), Some(40.0)],
            PlotStyle::Line,
        ));
        assert_eq!(
            pane_domain(&plotted, visible, &shown, PaneFit::Visible, 0.0),
            (30.0, 50.0)
        );
        // The hidden scale of a `scale.none` overlay holds the script's own values only.
        assert_eq!(pane_value_range(&output, visible, 0.0), (0.0, 1.0));
        // An arrow hangs under a bar it rises from and over one it falls from.
        let arrows = VisualOutput {
            bar_count: 3,
            arrows: vec![ArrowOutput {
                ahead: Default::default(),
                id: 0,
                title: None,
                values: vec![Some(1.0), Some(0.0), Some(-1.0)],
                up_colors: Vec::new(),
                down_colors: Vec::new(),
                offset: 0,
                show_last: None,
                min_height: 5.0,
                max_height: 100.0,
                display: DISPLAY_PANE,
                force_overlay: false,
            }],
            ..VisualOutput::default()
        };
        assert_eq!(bar_anchors(&arrows, &shown, 0), [90.0, 130.0]);
    }

    #[test]
    fn triangles_centre_towards_their_apex() {
        use MarkerShape::{Square, TriangleDown, TriangleUp};
        // Up the screen is negative.
        assert_eq!(apex_offset(TriangleUp, Size::Huge, SLOT), -8.0);
        assert_eq!(apex_offset(TriangleDown, Size::Huge, SLOT), 8.0);
        assert_eq!(apex_offset(Square, Size::Huge, SLOT), 0.0);
        // Pointing at its bar a triangle stands where it was measured: 9.5 to 67 points.
        let toward = [
            Size::Tiny,
            Size::Small,
            Size::Normal,
            Size::Large,
            Size::Huge,
        ]
        .map(|size| marker_stand(size, SLOT).shape - apex_shift(TriangleUp, size, SLOT));
        assert_eq!(toward, [9.5, 21.0, 34.5, 49.0, 67.0]);
    }

    #[test]
    fn a_pane_scrolled_into_a_gap_of_a_fillgaps_fill_is_scaled_to_the_bridge() {
        // Both plots are 100 on the first bar and 200 on the last, and `na` between. The two bars
        // in view lie in the gap: the fill on them is 140 and 160, which the scale has to reach.
        let series = vec![Some(100.0), None, None, None, None, Some(200.0)];
        let mut pane = visual(6);
        let mut top = plot(series.clone(), PlotStyle::Line);
        top.id = 1;
        let mut bottom = plot(series, PlotStyle::Line);
        bottom.id = 2;
        pane.plots.extend([top, bottom]);
        pane.fills.push(FillOutput {
            ahead: Default::default(),
            id: 0,
            anchors: FillAnchors::Plots(1, 2),
            constant: false,
            colors: vec![Some(0x00FF_0040); 6],
            title: None,
            gradients: Vec::new(),
            fill_gaps: false,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        });
        let in_gap = scrolled(2, 2);
        assert_eq!(
            pane_value_range(&pane, in_gap, 0.0),
            (0.0, 1.0),
            "no gaps filled"
        );
        pane.fills[0].fill_gaps = true;
        assert_eq!(pane_value_range(&pane, in_gap, 0.0), (140.0, 160.0));
        // Indexed, as the chart's output is, it reaches the same.
        let pane = pane.index_fill_gaps();
        assert!(pane.fills[0].gap_index.is_some());
        assert_eq!(pane_value_range(&pane, in_gap, 0.0), (140.0, 160.0));
    }

    #[test]
    fn the_price_axis_reaches_an_overlays_absolute_markers_and_hidden_fills() {
        let mut overlay = visual(3);
        overlay.markers.push(MarkerOutput {
            ahead: Default::default(),
            id: 0,
            kind: MarkerKind::Shape,
            title: None,
            values: vec![true; 3],
            character: None,
            color: 0xFF00_00FF,
            location: MarkerLocation::Absolute,
            style: MarkerShape::Circle,
            prices: vec![Some(900.0); 3],
            colors: Vec::new(),
            size: Size::Small,
            texts: Vec::new(),
            text_colors: Vec::new(),
            offset: 0,
            show_last: None,
            display: DISPLAY_PANE,
            force_overlay: false,
            editable: true,
        });
        for id in [1, 2] {
            overlay.plots.push(PlotOutput {
                id,
                display: 0,
                ..plot(vec![Some(id as f64 * 100.0); 3], PlotStyle::Line)
            });
        }
        let reach = |output: &VisualOutput| {
            let mut values = overlay_extent([output], newest(3), 0).values;
            values.sort_by(f64::total_cmp);
            values.dedup();
            values
        };
        assert_eq!(reach(&overlay), [900.0], "hidden and spanned by nothing");
        overlay.fills.push(FillOutput {
            ahead: Default::default(),
            id: 0,
            anchors: FillAnchors::Plots(1, 2),
            constant: true,
            colors: Vec::new(),
            title: None,
            gradients: Vec::new(),
            fill_gaps: false,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        });
        assert_eq!(reach(&overlay), [100.0, 200.0, 900.0]);
    }

    #[test]
    fn a_scripts_own_scale_reaches_its_absolute_markers_and_fills() {
        let marker = |location, shown: [bool; 3], display| MarkerOutput {
            ahead: Default::default(),
            id: 0,
            kind: MarkerKind::Shape,
            title: None,
            values: shown.to_vec(),
            character: None,
            color: 0xFF00_00FF,
            location,
            style: MarkerShape::Circle,
            prices: vec![Some(500.0), Some(600.0), Some(700.0)],
            colors: Vec::new(),
            size: Size::Small,
            texts: Vec::new(),
            text_colors: Vec::new(),
            offset: 0,
            show_last: None,
            display,
            force_overlay: false,
            editable: true,
        };
        let range = |output: &VisualOutput| pane_value_range(output, newest(2), 0.0);
        let mut markers = visual(3);
        markers.markers.push(marker(
            MarkerLocation::Absolute,
            [true, true, false],
            DISPLAY_PANE,
        ));
        // Bar 0 is off screen and bar 2 shows no marker.
        assert_eq!(range(&markers), (594.0, 606.0));
        for unseen in [
            marker(MarkerLocation::AboveBar, [true; 3], DISPLAY_PANE),
            marker(MarkerLocation::Absolute, [true; 3], 0),
        ] {
            markers.markers = vec![unseen];
            assert_eq!(range(&markers), (0.0, 1.0));
        }

        let hidden = |id, value, force_overlay| PlotOutput {
            id,
            display: 0,
            force_overlay,
            ..plot(vec![Some(value); 3], PlotStyle::Line)
        };
        let fill = FillOutput {
            ahead: Default::default(),
            id: 0,
            anchors: FillAnchors::Plots(1, 2),
            constant: true,
            colors: Vec::new(),
            title: None,
            gradients: Vec::new(),
            fill_gaps: false,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        };
        let mut pane = VisualOutput {
            overlay: false,
            ..visual(3)
        };
        pane.plots = vec![hidden(1, 30.0, false), hidden(2, 70.0, false)];
        assert_eq!(range(&pane), (0.0, 1.0), "hidden and spanned by nothing");
        pane.fills.push(fill);
        assert_eq!(range(&pane), (30.0, 70.0));
        // The forced plot's price stays out of the pane's scale.
        pane.plots[1] = hidden(2, 60_000.0, true);
        assert_eq!(range(&pane), (29.7, 30.3));
    }

    #[test]
    fn a_run_that_stopped_short_of_the_chart_ranges_by_the_charts_bars() {
        // Ten bars run, chart bars 5..15 of 30: the run starts later and stops early.
        let bars = |times: std::ops::Range<i64>| -> Vec<Kline> {
            times
                .map(|open_time| Kline {
                    open_time,
                    close_time: open_time + 1,
                    open: 1.0,
                    high: 1.0,
                    low: 1.0,
                    close: 1.0,
                    volume: 1.0,
                })
                .collect()
        };
        let map = BarMap::new(&bars(5..15), &bars(0..30)).expect("shared bars");
        let mut run = visual(10);
        run.plots.push(plot(
            (0..10).map(|value| Some(f64::from(value))).collect(),
            PlotStyle::Line,
        ));
        // A level from the run's last bar, 3 bars on.
        run.lines.push(line(9, 50.0, 12, 50.0));
        let output = run.on_bars(&map);
        assert_eq!(output.bar_count, 30);
        assert_eq!(
            pane_value_range(&output, scrolled(5, 20), 0.0),
            (0.0, 4.0),
            "chart bars 5..10 hold the run's first five values"
        );
        assert_eq!(
            pane_value_range(&output, newest(10), 0.0),
            (0.0, 1.0),
            "nothing was computed for the newest bars"
        );
        assert_eq!(
            drawing_values(&output, scrolled(5, 13)),
            [50.0, 50.0],
            "the level lies where it was drawn, bars 14..17"
        );
        assert_eq!(
            future_bars(&output),
            0,
            "a drawing behind the newest bar keeps no slots past it"
        );
    }

    #[test]
    fn a_scale_none_overlay_adds_no_price_but_keeps_its_future_slots() {
        let mut free = visual(10);
        free.plots.push(plot(vec![Some(50.0)], PlotStyle::Line));
        free.lines.push(line(8, 40.0, 12, 70.0));
        free.hlines.push(HorizontalLine {
            id: 0,
            value: 90.0,
            color: 0,
            title: None,
            style: LineStyle::Dashed,
            width: 1,
            display: DISPLAY_PANE,
            editable: true,
        });
        let mut hidden = visual(10);
        hidden.scale_none = true;
        hidden
            .plots
            .push(plot(vec![Some(9_000.0)], PlotStyle::Line));
        hidden.lines.push(line(8, 8_000.0, 14, 9_500.0));
        hidden.hlines.push(HorizontalLine {
            id: 0,
            value: 7_000.0,
            color: 0,
            title: None,
            style: LineStyle::Dashed,
            width: 1,
            display: DISPLAY_PANE,
            editable: true,
        });
        let outputs = [free, hidden];
        let future = script_future_bars(&outputs);
        assert_eq!(future, 5, "its line still asks for room past the last bar");
        let extent = overlay_extent(&outputs, newest(20), future);
        assert_eq!(extent.future_bars, 5);
        assert!(extent.values.contains(&50.0) && extent.values.contains(&90.0));
        assert!(
            extent.values.iter().all(|value| *value < 1_000.0),
            "none of the hidden scale's values reach the price axis: {:?}",
            extent.values
        );
    }

    #[test]
    fn a_scrolled_overlay_extent_reaches_the_prices_on_screen_only() {
        let mut overlay = visual(10);
        overlay.plots.push(plot(
            vec![
                Some(100.0),
                Some(101.0),
                Some(102.0),
                Some(103.0),
                Some(104.0),
                Some(105.0),
                Some(106.0),
                Some(107.0),
                Some(5_000.0),
                Some(6_000.0),
            ],
            PlotStyle::Line,
        ));
        overlay.lines.push(line(9, 7_000.0, 9, 7_100.0));
        overlay.lines.push(line(2, 99.0, 3, 98.0));
        let outputs = [overlay];
        let back = overlay_extent(&outputs, scrolled(4, 4), 0);
        let mut values = back.values.clone();
        values.sort_by(f64::total_cmp);
        assert_eq!(values, [98.0, 99.0, 102.0, 103.0, 104.0, 105.0]);
        let at_rest = overlay_extent(&outputs, newest(4), 0);
        assert!(at_rest.values.contains(&6_000.0) && at_rest.values.contains(&7_100.0));
        assert!(!at_rest.values.contains(&98.0));
        assert_eq!(overlay_extent(&outputs, scrolled(0, 4), 2).future_bars, 2);
        assert!(
            overlay_extent(&outputs, scrolled(0, 4), 2)
                .values
                .is_empty()
        );
    }
    /// What `block_font_size`, `cell_padding`, `label_padding` and `shape_label` were fitted to:
    /// heights read from TradingView's canvas, with this font's line 1.2 sizes high.
    #[test]
    fn cells_bubbles_and_label_shapes_are_as_tall_as_measured_on_tradingview() {
        let line = |font: f32| font * 1.2;
        let near = |got: f32, want: f32, what: &str| {
            assert!((got - want).abs() <= 1.5, "{what}: {got} against {want}");
        };
        // A one-cell table's height in 2x pixels, tiny to huge.
        for (size, measured) in [
            (Size::Tiny, 27.0),
            (Size::Small, 34.0),
            (Size::Normal, 47.0),
            (Size::Large, 67.0),
            (Size::Huge, 120.0),
        ] {
            let font = block_font_size(size);
            near(
                2.0 * (line(font) + cell_padding(font).y),
                measured,
                &format!("a {size:?} table cell"),
            );
        }
        // The digits of a box's text in 2x pixels, which are 0.73 of the font's size.
        for (size, measured) in [
            (Size::Tiny, 12.0),
            (Size::Small, 14.0),
            (Size::Normal, 20.0),
            (Size::Large, 28.0),
            (Size::Huge, 52.0),
        ] {
            near(
                2.0 * 0.73 * block_font_size(size),
                measured,
                &format!("{size:?} box text"),
            );
        }
        // A label's bubble is 2.1 font sizes high at every size.
        for size in [
            Size::Tiny,
            Size::Small,
            Size::Normal,
            Size::Large,
            Size::Huge,
        ] {
            let font = label_font_size(size);
            let height = line(font) + label_padding(font).y;
            assert!((height / font - 2.1).abs() < 1e-4, "{size:?}");
        }
        // A label shape's bubble and pointer in points, and the tip's distance from the bar: the
        // text is always at the normal size, whatever the shape's.
        let text = line(label_font_size(Size::Normal));
        for (size, height, gap) in [
            (Size::Tiny, 22.0, 11.0),
            (Size::Small, 31.0, 23.0),
            (Size::Normal, 40.0, 38.0),
            (Size::Large, 52.0, 56.0),
            (Size::Huge, 64.0, 75.0),
        ] {
            let shape = shape_label(size, 6.0);
            near(
                text + shape.padding.y + shape.pointer,
                height,
                &format!("a {size:?} label shape"),
            );
            assert_eq!(shape.gap, gap, "{size:?}");
        }
    }
}
