//! A drawing projected onto the screen: the polylines to stroke, the polygon to fill, the solid
//! glyphs, the handles and the bounds. It is built once from a drawing and the projection and
//! reused until either changes, so panning the pointer never re-flattens a curve.
//!
//! [`Screen`] holds what any tool may have. What one family of tools has alone is in its [`Own`]
//! parts. [`build`] hands the geometry to its family's module (`*_shapes.rs`), where all of that
//! family's geometry is.

use super::edit::{BoxHandle, Part};
use super::{
    Projection, arrow_shapes, fib_shapes, figure_shapes, forecast_shapes, freehand_shapes,
    gann_shapes, line_shapes, note_shapes, pattern_shapes, table_shapes, volume_shapes,
};
use crate::model::chart::kind::{LineDash, Rgba};
use crate::model::drawings::style::{DrawingStyle, MiddleLine};
use crate::model::{Drawing, Geometry};
use crate::ui::chart::series;
use crate::ui::drawing::geometry as geo;
use eframe::egui::{self, Mesh, Pos2, Rect, Vec2, pos2};
use std::sync::{Arc, OnceLock};

/// A grab point on a shape.
#[derive(Clone, Copy, Debug)]
pub(super) struct HandleSpot {
    pub part: Part,
    pub pos: Pos2,
    /// Drawn as a hollow ring: a control point rather than a vertex.
    pub control: bool,
    /// On the middle of a side, which it moves alone: drawn as a rounded square.
    pub side: bool,
}

impl HandleSpot {
    pub(super) fn new(part: Part, pos: Pos2) -> Self {
        Self {
            part,
            pos,
            control: false,
            side: false,
        }
    }

    /// The handle of the anchor at `index`.
    pub(super) fn anchor(index: usize, pos: Pos2) -> Self {
        Self::new(Part::Anchor(index), pos)
    }

    /// [`Self::anchor`] on the middle of a side.
    pub(super) fn side_anchor(index: usize, pos: Pos2) -> Self {
        Self {
            side: true,
            ..Self::anchor(index, pos)
        }
    }

    /// A control point, drawn hollow.
    pub(super) fn control(part: Part, pos: Pos2) -> Self {
        Self {
            control: true,
            ..Self::new(part, pos)
        }
    }
}

/// Where a shape's text sits.
#[derive(Clone, Copy, Debug)]
pub(super) enum TextPlace {
    /// Aligned within a box made for the text (a note, a table's cell), by the text's own
    /// alignment, and wrapped at the box's width.
    Inside(Rect),
    /// A shape's label, aligned within the shape. The shape is as wide as the zoom makes it, so
    /// the label wraps at its width only between words, and is wider than the shape when a word is.
    Label(Rect),
    /// Centred on a point, above or below it.
    At { point: Pos2, above: bool },
    /// Along the visible piece of a line from `from` to `to`: the text's horizontal alignment
    /// says where along it, its vertical alignment on which side, and it is turned to follow the
    /// line unless its orientation says otherwise.
    Line { from: Pos2, to: Pos2 },
    /// Beside a vertical line at `x` that runs from `top` to `bottom`: the horizontal alignment
    /// says which side of the line, the vertical alignment where along it.
    Column { x: f32, top: f32, bottom: f32 },
}

/// A note that opens from its marker (a pin's): where it sits and its outline. Its background,
/// border and text are shown only while it is open.
#[derive(Clone, Debug)]
pub(super) struct Popup {
    pub rect: Rect,
    pub outline: Vec<Pos2>,
    /// The background; `None` when the drawing has no fill.
    pub mesh: Option<Arc<Mesh>>,
}

/// A picture to paint: which stored picture, where, and how opaque.
#[derive(Clone, Debug)]
pub(super) struct PictureDraw {
    pub rect: Rect,
    pub asset: String,
    pub name: String,
    pub opacity: f32,
}

/// A link card to paint: its rectangle and what it says.
#[derive(Clone, Debug)]
pub(super) struct CardDraw {
    pub rect: Rect,
    pub card: crate::model::annotation::link_card::LinkCard,
}

/// A line of a table that is dragged to resize the row or column beside it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Divider {
    pub part: Part,
    pub a: Pos2,
    pub b: Pos2,
}

/// Where a table's cells are: the x of each column's left edge and then the last column's right
/// edge, and the y of each row's top and then the last row's bottom.
#[derive(Clone, Debug)]
pub(super) struct Grid {
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
}

impl Grid {
    /// The cell under `point`, as `(row, column)`.
    pub(super) fn cell_at(&self, point: Pos2) -> Option<(usize, usize)> {
        let find = |edges: &[f32], at: f32| {
            let last = edges.len().checked_sub(2)?;
            (0..=last).find(|index| {
                at >= edges[*index]
                    && (at < edges[index + 1] || *index == last && at <= edges[index + 1])
            })
        };
        Some((find(&self.ys, point.y)?, find(&self.xs, point.x)?))
    }

    pub(super) fn cell_rect(&self, row: usize, column: usize) -> Option<Rect> {
        Some(Rect::from_min_max(
            pos2(*self.xs.get(column)?, *self.ys.get(row)?),
            pos2(*self.xs.get(column + 1)?, *self.ys.get(row + 1)?),
        ))
    }
}

/// A line with a look of its own: a level of a channel or a pitchfork, a regression band.
#[derive(Clone, Debug)]
pub(super) struct Styled {
    pub path: Vec<Pos2>,
    pub color: Rgba,
    pub width: f32,
    pub dash: LineDash,
}

impl Styled {
    pub(super) fn new(path: Vec<Pos2>, line: &MiddleLine) -> Self {
        Self {
            path,
            color: line.color,
            width: line.width,
            dash: line.dash,
        }
    }
}

/// A filled region with its own colour (one band of a pitchfork or a regression), already cut
/// to the plot.
#[derive(Clone, Debug)]
pub(super) struct Band {
    pub polygon: Vec<Pos2>,
    pub color: Rgba,
}

/// A tag the chart puts on an axis: the price of a horizontal line, the time of a vertical
/// one, or a point of the selected drawing. The drawing painter is clipped to the plot, so these are painted by the frame's
/// label pass instead.
#[derive(Clone, Copy, Debug)]
pub(super) enum Tag {
    Price { y: f32, price: f64, color: Rgba },
    Time { x: f32, time_ms: i64, color: Rgba },
}

/// The stretch of each axis between a selected drawing's points, tinted under their tags.
#[derive(Clone, Copy, Debug)]
pub(super) struct AxisBand {
    pub pane: Option<u64>,
    pub times: Option<(f32, f32)>,
    pub prices: Option<(f32, f32)>,
    pub color: Rgba,
}

/// A price printed beside the end of a line, pushed away from it along `outward`.
#[derive(Clone, Copy, Debug)]
pub(super) struct EndLabel {
    pub at: Pos2,
    pub price: f64,
    pub outward: Vec2,
}

/// The angle a trend angle shows: from the horizontal at `origin` to the line towards `toward`.
#[derive(Clone, Copy, Debug)]
pub(super) struct AngleMark {
    pub origin: Pos2,
    pub toward: Pos2,
}

/// How a [`PivotLabel`] is dressed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LabelLook {
    /// On a plate in the drawing's line colour, in the text colour: a chart pattern's.
    Pill,
    /// The text alone, straight on the chart in the text colour: a wave's.
    Plain,
    /// On a plate of the chart's own surface, ringed and written in the drawing's line colour: a
    /// ratio, which must not be mistaken for the name of a pivot (a drive of 2 is not wave 2).
    Ratio,
    /// On a plate of its own colour, in an ink of its own: a position's stats, a measurement.
    Plate { fill: Rgba, ink: Rgba },
    /// The text alone in a colour of its own: a Fibonacci level's ratio, written in the level's
    /// colour.
    Ink(Rgba),
}

/// Where a [`PivotLabel`] sits against its point.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LabelPlace {
    /// Centred on the point.
    On,
    /// Beside the point, pushed away along the label's `push`.
    Beside,
    /// On the point as its `edge` says, then moved as far as it takes to be whole in the plot
    /// below the header and the values line: a note that has to be read wherever its point is. Only pushed while
    /// what it speaks of reaches the plot ([`Screen::shows_on`]).
    Within,
}

/// Text pinned to a point of a shape: the name of a pivot, a Fibonacci ratio on its line. It is
/// laid out when it is painted (only the painter can size text), moving along `push` to keep
/// clear of the labels already placed.
#[derive(Clone, Debug)]
pub(super) struct PivotLabel {
    pub at: Pos2,
    pub text: String,
    pub look: LabelLook,
    pub place: LabelPlace,
    /// A unit vector: the way the label sits from its point (`Beside`) and the way it gives
    /// way to another label.
    pub push: Vec2,
    /// Which edge of the label sits on its point, as -1 (left, top), 0 (centre) or 1 (right,
    /// bottom) on each axis: `(-1, 1)` puts the label's left edge on the point with the label
    /// above it. A level's label hangs off the end of its line this way.
    pub edge: Vec2,
    /// Shown only while the drawing is selected (a position's stats, unless it is set to always
    /// show them).
    pub on_select: bool,
    /// The [`Styled`] lines (by index) this label is set on: they are not stroked behind its
    /// laid-out box. Empty for a label that is not on a line of its own; a label that sits
    /// above, below or beside its line cuts nothing, whatever it lists.
    pub on_lines: std::ops::Range<usize>,
}

impl PivotLabel {
    /// Sets the label on the [`Styled`] line `line`, a level that runs across the plot, when it
    /// sits vertically on it (`edge.y` 0); above or below the line it leaves it whole. Hanging
    /// off either end or centred along it, it is on the line all the same.
    pub fn set_on_row(&mut self, line: usize) {
        if self.edge.y == 0.0 {
            self.on_lines = line..line + 1;
        }
    }

    /// As [`set_on_row`](Self::set_on_row) for a vertical level: on it when centred across it
    /// (`edge.x` 0), left or right of it it leaves it whole.
    pub fn set_on_column(&mut self, line: usize) {
        if self.edge.x == 0.0 {
            self.on_lines = line..line + 1;
        }
    }
}

/// A line of text a shape prints at a point (Pearson's R).
#[derive(Clone, Debug)]
pub(super) struct Readout {
    pub at: Pos2,
    pub text: String,
}

/// A solid rectangle in a colour of its own, painted whether or not the drawing has a fill: a
/// position's zones, the bars of a volume profile. Clicking inside one is clicking the drawing.
#[derive(Clone, Copy, Debug)]
pub(super) struct ColorBox {
    pub rect: Rect,
    pub color: Rgba,
}

/// How a [`Candle`] is drawn.
#[derive(Clone, Copy, Debug)]
pub(super) enum CandleLook {
    /// An open-high-low-close bar: its wick, a tick left for the open and one right for the close.
    Stick { color: Rgba },
    /// A body between the open and the close, a wick through it, and optionally a border.
    Body {
        fill: Rgba,
        border: Option<Rgba>,
        wick: Option<Rgba>,
    },
}

/// One candle or bar of a ghost feed or a bars pattern, in screen coordinates (`y` grows down).
#[derive(Clone, Copy, Debug)]
pub(super) struct Candle {
    pub x: f32,
    pub open: f32,
    pub high: f32,
    pub low: f32,
    pub close: f32,
    /// Half the width of the body, or of the ticks.
    pub half: f32,
    /// The width of the chart's slot it sits in, which the gap between neighbours is kept in.
    pub slot: f32,
    pub look: CandleLook,
}

/// A table's cells.
pub(super) struct TableParts {
    /// The inner grid lines, stroked in the drawing's border.
    pub rules: Vec<[Pos2; 2]>,
    /// The cells with text, each with its text.
    pub cell_texts: Vec<(Rect, String)>,
    /// The borders the rows and columns are resized by.
    pub dividers: Vec<Divider>,
    pub grid: Grid,
}

/// What the text and note tools have besides a box of text.
#[derive(Default)]
pub(super) struct NoteParts {
    /// Text the tool writes itself (a price), shown above the drawing's own.
    pub heading: Option<String>,
    /// A note shown only while it is open.
    pub popup: Option<Popup>,
    /// A disc painted white on the shape: the hole of a pin.
    pub stud: Option<(Pos2, f32)>,
    /// An emoji painted at a point, at a size.
    pub glyph: Option<(Pos2, &'static str, f32)>,
}

/// What lines, arrows and channels say about themselves.
#[derive(Default)]
pub(super) struct LineParts {
    /// The two ends of a line with statistics.
    pub ends: Option<(Pos2, Pos2)>,
    /// A dot at the middle of the line.
    pub middle_dot: Option<Pos2>,
    pub angle: Option<AngleMark>,
    pub end_labels: Vec<EndLabel>,
    pub readout: Option<Readout>,
}

/// How a freehand stroke is painted.
pub(super) enum Ink {
    /// As one antialiased mesh.
    Mesh(Arc<Mesh>),
    /// A translucent one: a coverage map painted as one image, whose texture is made the first
    /// time it is painted.
    Mask {
        mask: geo::StrokeMask,
        texture: OnceLock<egui::TextureHandle>,
    },
}

/// The parts of a [`Screen`] that only one family of tools has.
#[derive(Default)]
pub(super) enum Own {
    #[default]
    None,
    Freehand(Ink),
    Picture(PictureDraw),
    Card(CardDraw),
    Table(TableParts),
    Note(NoteParts),
    Line(LineParts),
    Candles(Vec<Candle>),
}

/// The filled parts of a [`Screen`] as meshes, made once when the shape is built.
#[derive(Default)]
pub(super) struct Meshes {
    /// [`Screen::bands`], where the drawing has a fill.
    pub bands: Vec<Arc<Mesh>>,
    pub shades: Vec<Arc<Mesh>>,
    /// The boxes as one mesh. Its edges are not softened: boxes that share an edge would each
    /// fade out along it, and show as a slit or a darker line there.
    pub boxes: Option<Arc<Mesh>>,
    /// [`Screen::fill`] in the drawing's fill colour; `None` when it has no fill.
    pub fill: Option<Arc<Mesh>>,
}

pub(super) struct Screen {
    /// Open polylines to stroke.
    pub lines: Vec<Vec<Pos2>>,
    /// Closed outlines to stroke.
    pub outlines: Vec<Vec<Pos2>>,
    /// Solid polygons painted in the stroke colour: arrowheads, the arrow marker, the marks.
    pub solids: Vec<Vec<Pos2>>,
    /// Lines with a look of their own, drawn under the main ones.
    pub styled: Vec<Styled>,
    /// The containers of text (a note's box, a callout's bubble), stroked in the drawing's
    /// border rather than its stroke. The background is `fill`.
    pub frames: Vec<Vec<Pos2>>,
    /// The region to fill (even-odd); empty for none.
    pub fill: Vec<Pos2>,
    /// Filled regions with their own colour.
    pub bands: Vec<Band>,
    /// Filled regions that are painted whether or not the drawing has a fill (the shade between a
    /// VWAP's bands), already cut to the plot.
    pub shades: Vec<Band>,
    /// Solid rectangles in their own colours (see [`ColorBox`]).
    pub boxes: Vec<ColorBox>,
    /// Solid discs in a colour of their own: the dot where a note's leader meets its anchor, the
    /// round marker of a signpost.
    pub discs: Vec<(Pos2, f32, Rgba)>,
    /// Construction lines shown only while selected (a curve's control arms).
    pub guides: Vec<[Pos2; 2]>,
    /// Regions that are on the shape for a click though nothing is painted there (the inside of
    /// a text box with no background).
    pub hit: Vec<Rect>,
    /// Names and ratios pinned to points of the shape.
    pub labels: Vec<PivotLabel>,
    pub text: Option<TextPlace>,
    /// Axis tags (see [`Tag`]).
    pub tags: Vec<Tag>,
    pub handles: Vec<HandleSpot>,
    /// What only this family of tools has.
    pub own: Own,
    pub meshes: Meshes,
    pub bounds: Rect,
}

impl Screen {
    pub(super) fn empty() -> Self {
        Self {
            lines: Vec::new(),
            outlines: Vec::new(),
            solids: Vec::new(),
            styled: Vec::new(),
            frames: Vec::new(),
            fill: Vec::new(),
            bands: Vec::new(),
            shades: Vec::new(),
            boxes: Vec::new(),
            discs: Vec::new(),
            guides: Vec::new(),
            hit: Vec::new(),
            labels: Vec::new(),
            text: None,
            tags: Vec::new(),
            handles: Vec::new(),
            own: Own::None,
            meshes: Meshes::default(),
            bounds: Rect::NOTHING,
        }
    }

    pub(super) fn table(&self) -> Option<&TableParts> {
        match &self.own {
            Own::Table(table) => Some(table),
            _ => None,
        }
    }

    pub(super) fn note(&self) -> Option<&NoteParts> {
        match &self.own {
            Own::Note(note) => Some(note),
            _ => None,
        }
    }

    pub(super) fn line(&self) -> Option<&LineParts> {
        match &self.own {
            Own::Line(line) => Some(line),
            _ => None,
        }
    }

    /// The candles of a ghost feed or a bars pattern; empty for every other tool.
    pub(super) fn candles(&self) -> &[Candle] {
        match &self.own {
            Own::Candles(candles) => candles,
            _ => &[],
        }
    }

    /// The note that opens from its marker.
    pub(super) fn popup(&self) -> Option<&Popup> {
        self.note()?.popup.as_ref()
    }

    /// Computes the bounds from everything the shape touches, grown by `margin`.
    pub(super) fn finish(mut self, margin: f32) -> Option<Self> {
        let mut all: Vec<Pos2> = Vec::new();
        for path in self
            .lines
            .iter()
            .chain(&self.outlines)
            .chain(&self.frames)
            .chain(&self.solids)
        {
            all.extend(path);
        }
        for rect in &self.hit {
            all.extend([rect.left_top(), rect.right_bottom()]);
        }
        for styled in &self.styled {
            all.extend(&styled.path);
        }
        for band in &self.bands {
            all.extend(&band.polygon);
        }
        for guide in &self.guides {
            all.extend(guide);
        }
        all.extend(self.handles.iter().map(|handle| handle.pos));
        all.extend(self.labels.iter().map(|label| label.at));
        for color_box in &self.boxes {
            all.extend([color_box.rect.left_top(), color_box.rect.right_bottom()]);
        }
        for candle in self.candles() {
            all.extend([
                pos2(candle.x - candle.half, candle.high.min(candle.low)),
                pos2(candle.x + candle.half, candle.high.max(candle.low)),
            ]);
        }
        for shade in &self.shades {
            all.extend(&shade.polygon);
        }
        all.extend(self.fill.iter());
        if !geo::all_finite(&all) {
            return None;
        }
        self.bounds = geo::bounds(&all)?.expand(margin);
        Some(self)
    }

    /// Whether any of this is painted on `plot`: the geometry reaches it, or a note moves
    /// into it from wherever the geometry is.
    pub(super) fn shows_on(&self, plot: Rect) -> bool {
        self.bounds.intersects(plot)
            || self
                .labels
                .iter()
                .any(|label| label.place == LabelPlace::Within)
    }

    /// Whether `point` is on the shape's body: near a stroke, on a surface that is the drawing
    /// itself (a text box, a position's zones), or, with `interior`, inside its outline. The
    /// shading between lines is never a target.
    pub(super) fn hits_body(
        &self,
        point: Pos2,
        tolerance: f32,
        interior: bool,
        open: bool,
    ) -> bool {
        let in_popup = open
            && self
                .popup()
                .is_some_and(|popup| popup.rect.expand(tolerance).contains(point));
        if in_popup {
            return true;
        }
        if !self.bounds.expand(tolerance).contains(point) {
            return false;
        }
        let near = |path: &Vec<Pos2>, closed: bool| {
            geo::distance_to_polyline(point, path, closed) <= tolerance
        };
        self.lines.iter().any(|path| near(path, false))
            || self.styled.iter().any(|styled| near(&styled.path, false))
            || self.outlines.iter().any(|path| near(path, true))
            || self.frames.iter().any(|path| near(path, true))
            || self
                .hit
                .iter()
                .any(|rect| rect.expand(tolerance).contains(point))
            || self
                .boxes
                .iter()
                .any(|color_box| color_box.rect.expand(tolerance).contains(point))
            || self
                .solids
                .iter()
                .any(|solid| geo::polygon_contains(solid, point) || near(solid, true))
            || (interior && !self.fill.is_empty() && geo::polygon_contains(&self.fill, point))
    }

    /// Whether the selection box `area` touches the shape: what picks it with a click
    /// ([`Self::hits_body`]), so neither the shading between lines nor the inside of an outline.
    pub(super) fn touches(&self, area: Rect, open: bool) -> bool {
        let popup = open
            && self
                .popup()
                .is_some_and(|popup| popup.rect.intersects(area));
        let path = |path: &Vec<Pos2>, closed: bool| geo::polyline_meets_rect(path, closed, area);
        popup
            || self.lines.iter().any(|line| path(line, false))
            || self.styled.iter().any(|styled| path(&styled.path, false))
            || self.outlines.iter().any(|outline| path(outline, true))
            || self.frames.iter().any(|frame| path(frame, true))
            || self.hit.iter().any(|rect| rect.intersects(area))
            || self
                .boxes
                .iter()
                .any(|color_box| color_box.rect.intersects(area))
            || self
                .solids
                .iter()
                .any(|solid| path(solid, true) || geo::polygon_contains(solid, area.center()))
    }

    /// The row or column border within `reach` of `point`, the nearest when two meet.
    pub(super) fn divider_at(&self, point: Pos2, reach: f32) -> Option<Part> {
        self.table()?
            .dividers
            .iter()
            .map(|divider| {
                (
                    divider,
                    geo::distance_to_segment(point, divider.a, divider.b),
                )
            })
            .filter(|(_, distance)| *distance <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(divider, _)| divider.part)
    }

    /// The handle under `point`, the nearest when several overlap.
    pub(super) fn handle_at(&self, point: Pos2, reach: f32) -> Option<Part> {
        self.handles
            .iter()
            .map(|handle| (handle, handle.pos.distance(point)))
            .filter(|(_, distance)| *distance <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(handle, _)| handle.part)
    }
}

pub(super) fn vertex_handles(points: &[Pos2]) -> Vec<HandleSpot> {
    points
        .iter()
        .enumerate()
        .map(|(index, pos)| HandleSpot::anchor(index, *pos))
        .collect()
}

pub(super) fn box_handles(rect: Rect) -> Vec<HandleSpot> {
    BoxHandle::ALL
        .iter()
        .map(|handle| HandleSpot {
            side: matches!(
                handle,
                BoxHandle::Top | BoxHandle::Bottom | BoxHandle::Left | BoxHandle::Right
            ),
            ..HandleSpot::new(Part::Box(*handle), handle.position(rect))
        })
        .collect()
}

/// The shape of a drawing that has its own screen geometry (the brush and every new tool);
/// `None` for the original line drawings (which paint themselves) and for unusable geometry.
pub(super) fn build(drawing: &Drawing, proj: &Projection) -> Option<Screen> {
    match drawing {
        Drawing::Brush {
            points,
            style,
            smooth,
            ..
        } => freehand_shapes::project(points, *smooth, style, proj),
        Drawing::Shape {
            geometry: Geometry::Highlighter { points, smooth },
            style,
            ..
        } => freehand_shapes::project(points, *smooth, style, proj),
        Drawing::Shape {
            geometry: Geometry::Crossline { at },
            style,
            text,
            ..
        } if drawing.pane() != proj.pane => {
            // Seen from another pane, a crossline is its vertical line: the horizontal one has
            // a price that means nothing on this pane's scale.
            let geometry = Geometry::VerticalLine { at: *at };
            Some(with_meshes(shape(&geometry, style, text, proj)?, style))
        }
        Drawing::Shape {
            geometry,
            style,
            text,
            ..
        } => Some(with_meshes(shape(geometry, style, text, proj)?, style)),
        _ => None,
    }
}

/// `screen` with the meshes of its filled parts made.
fn with_meshes(mut screen: Screen, style: &DrawingStyle) -> Screen {
    let regions = |regions: &[Band]| -> Vec<Arc<Mesh>> {
        regions
            .iter()
            .filter(|region| region.polygon.len() >= 3)
            .map(|region| Arc::new(geo::fill_mesh(&region.polygon, series::color(region.color))))
            .collect()
    };
    if style.fill.enabled {
        screen.meshes.fill = (!screen.fill.is_empty()).then(|| {
            Arc::new(geo::fill_mesh(
                &screen.fill,
                series::color(style.fill.color),
            ))
        });
        screen.meshes.bands = regions(&screen.bands);
    }
    screen.meshes.shades = regions(&screen.shades);
    if !screen.boxes.is_empty() {
        let mut mesh = Mesh::default();
        for color_box in &screen.boxes {
            mesh.add_colored_rect(color_box.rect, series::color(color_box.color));
        }
        screen.meshes.boxes = Some(Arc::new(mesh));
    }
    screen
}

/// The geometry of each tool is its family's: every variant is listed, so that a new one has to
/// say whose it is.
fn shape(
    geometry: &Geometry,
    style: &DrawingStyle,
    text: &str,
    proj: &Projection,
) -> Option<Screen> {
    let on_bars = geometry.stands_on_bars();
    let anchors: Vec<Pos2> = geometry
        .anchors()
        .iter()
        .map(|anchor| proj.place(*anchor, on_bars))
        .collect();
    if !geo::all_finite(&anchors) {
        return None;
    }
    match geometry {
        // Built from its samples (see `build`).
        Geometry::Highlighter { .. } => None,
        Geometry::ArrowMarker { .. } | Geometry::Arrow { .. } | Geometry::ArrowMark { .. } => {
            arrow_shapes::project(geometry, style, &anchors)
        }
        Geometry::Rectangle { .. }
        | Geometry::RotatedRectangle { .. }
        | Geometry::Path { .. }
        | Geometry::Polyline { .. }
        | Geometry::Circle { .. }
        | Geometry::Ellipse { .. }
        | Geometry::Triangle { .. }
        | Geometry::Arc { .. }
        | Geometry::Curve { .. }
        | Geometry::DoubleCurve { .. } => figure_shapes::project(geometry, style, proj, &anchors),
        Geometry::TrendLine { .. }
        | Geometry::Ray { .. }
        | Geometry::InfoLine { .. }
        | Geometry::ExtendedLine { .. }
        | Geometry::TrendAngle { .. }
        | Geometry::HorizontalLine { .. }
        | Geometry::HorizontalRay { .. }
        | Geometry::VerticalLine { .. }
        | Geometry::Crossline { .. }
        | Geometry::ParallelChannel { .. }
        | Geometry::Regression { .. }
        | Geometry::FlatChannel { .. }
        | Geometry::DisjointChannel { .. }
        | Geometry::Pitchfork { .. } => line_shapes::project(geometry, style, proj, anchors),
        Geometry::Table(table) => table_shapes::project(table, style, proj),
        Geometry::Image(image) => note_shapes::picture(image, &anchors),
        Geometry::Card { card, .. } => note_shapes::card(card, style, proj, &anchors),
        Geometry::Annotation { .. } | Geometry::Leader { .. } | Geometry::Signpost { .. } => {
            note_shapes::project(geometry, style, text, proj, &anchors)
        }
        Geometry::Fib { .. } => fib_shapes::project(geometry, style, proj, anchors),
        Geometry::Gann { .. } => gann_shapes::project(geometry, style, proj, anchors),
        Geometry::Pattern { .. } | Geometry::Wave { .. } | Geometry::Cycle { .. } => {
            pattern_shapes::project(geometry, style, proj, anchors)
        }
        Geometry::Position { .. }
        | Geometry::Forecast { .. }
        | Geometry::Bars(_)
        | Geometry::Ghost { .. }
        | Geometry::Sector { .. }
        | Geometry::Measure { .. } => forecast_shapes::project(geometry, style, proj, anchors),
        Geometry::Vwap { .. }
        | Geometry::FixedProfile { .. }
        | Geometry::AnchoredProfile { .. } => {
            volume_shapes::project(geometry, style, proj, anchors)
        }
    }
}
