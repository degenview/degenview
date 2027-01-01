//! One drawing: its geometry with everything that is not geometry beside it.

use super::filing::Filing;
use super::style::{DrawingStyle, Visibility};
use super::tool::{Caps, Tool};
use super::{Anchor, Geometry, MAX_POINTS, MAX_TEXT_CHARS};
use crate::model::annotation::image_content::{Content, ImageData};
#[cfg(test)]
use crate::model::annotation::link_card::LinkCard;
#[cfg(test)]
use crate::model::pattern::bars::BarsPattern;
use degenview_market_core::Timeframe;
use serde::{Deserialize, Serialize};

/// A drawing on a chart, keyed by a stable id.
///
/// The brush and the ruler have variants of their own; every other tool, the trend
/// line included, is one [`Drawing::Shape`] whose geometry says which.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Drawing {
    Brush {
        id: u64,
        points: Vec<Anchor>,
        width: f32,
        locked: bool,
        #[serde(default = "brush_style")]
        style: DrawingStyle,
        #[serde(default)]
        hidden: bool,
        #[serde(default)]
        visibility: Visibility,
        #[serde(default, skip_serializing_if = "Filing::is_empty")]
        filing: Filing,
        /// A stroke sampled on bars and drawn along TradingView's curve. Strokes saved before
        /// have thinned samples that curve would pull out of shape, and keep their own rounding.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        smooth: bool,
    },
    Ruler {
        id: u64,
        a: Anchor,
        b: Anchor,
        /// The script pane it measures in, as [`Filing::pane`]; `None` on the price plot.
        #[serde(default)]
        pane: Option<u64>,
    },
    /// Every other tool.
    Shape {
        id: u64,
        geometry: Geometry,
        #[serde(default)]
        style: DrawingStyle,
        #[serde(default)]
        text: String,
        #[serde(default)]
        locked: bool,
        #[serde(default)]
        hidden: bool,
        #[serde(default)]
        visibility: Visibility,
        #[serde(default, skip_serializing_if = "Filing::is_empty")]
        filing: Filing,
    },
    /// A stored drawing this version cannot decode (a newer tool, or damage). It is kept and
    /// written back byte for byte, never drawn, edited or counted, so nothing a newer build
    /// saved is lost by opening the chart here.
    #[serde(skip)]
    Unreadable(serde_json::Value),
}

fn brush_style() -> DrawingStyle {
    Tool::Brush.default_style()
}

/// What a drawing carries beside its points, whether it is a stroke of the brush or a shape.
struct Common<'a> {
    style: &'a DrawingStyle,
    locked: bool,
    hidden: bool,
    visibility: Visibility,
    filing: &'a Filing,
}

/// [`Common`] to change.
struct CommonMut<'a> {
    style: &'a mut DrawingStyle,
    locked: &'a mut bool,
    hidden: &'a mut bool,
    visibility: &'a mut Visibility,
    filing: &'a mut Filing,
}

impl Drawing {
    pub fn id(&self) -> u64 {
        match self {
            Self::Brush { id, .. } | Self::Ruler { id, .. } | Self::Shape { id, .. } => *id,
            Self::Unreadable(_) => 0,
        }
    }

    /// The id a row was saved with, even one this version cannot read, so a new drawing never
    /// takes an id a newer version stored.
    pub fn stored_id(&self) -> u64 {
        match self {
            Self::Unreadable(raw) => raw
                .as_object()
                .and_then(|variants| variants.values().next())
                .and_then(|body| body.get("id"))
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
            other => other.id(),
        }
    }

    /// A drawing by any tool for a test that goes through every tool: a picture tool gets a
    /// picture to show, the rest are built as usual. Not for the app: a real picture is chosen.
    #[cfg(test)]
    pub fn sample(tool: Tool, id: u64, anchors: &[Anchor], style: DrawingStyle) -> Option<Self> {
        if tool == Tool::BarsPattern {
            // The bars a person would have copied from a chart, set down at the last anchor.
            let at = *anchors.last()?;
            let bars = (0..5)
                .map(|index| {
                    let step = index as f64;
                    [step, step + 2.0, step - 1.0, step + 1.0]
                })
                .collect();
            let pattern = BarsPattern {
                at,
                from_ms: anchors[0].time_ms,
                to_ms: anchors[0].time_ms + 4 * 60_000,
                days: None,
                intraday: true,
                bars,
                mode: Default::default(),
                mirrored: false,
                flipped: false,
            };
            return Self::from_geometry(id, Geometry::Bars(pattern), style);
        }
        if tool == Tool::Post {
            let link = "https://x.com/degenview/status/1750000000000000000";
            let card = LinkCard::new(crate::model::annotation::link_card::Link::parse(link).ok()?);
            Self::build_with(tool, id, anchors, style, &Content::Link(card))
        } else if tool.caps().has(Caps::CONTENT) {
            let picture =
                Content::Image(crate::model::annotation::image_content::ImageContent::new(
                    "a".repeat(64),
                    "sample.png",
                    [200, 100],
                ));
            Self::build_with(tool, id, anchors, style, &picture)
        } else {
            Self::build(tool, id, anchors, style)
        }
    }

    /// A new shape with nothing but its look set, which is brought in range.
    fn shape(id: u64, geometry: Geometry, style: DrawingStyle) -> Self {
        Self::Shape {
            id,
            geometry,
            style: style.sanitized(),
            text: String::new(),
            locked: false,
            hidden: false,
            visibility: Visibility::ALL,
            filing: Filing::default(),
        }
    }

    /// A new drawing of what was chosen (a picture) through `anchors`. `None` when they do not
    /// make it.
    pub fn build_with(
        tool: Tool,
        id: u64,
        anchors: &[Anchor],
        style: DrawingStyle,
        content: &Content,
    ) -> Option<Self> {
        let geometry = match (tool, anchors, content) {
            (Tool::Image, [at], Content::Image(picture)) => {
                let image = ImageData::new(*at, picture);
                image.is_valid().then_some(Geometry::Image(image))?
            }
            (Tool::Post, [at], Content::Link(card)) => {
                let card = card.clone().sanitized();
                card.is_valid()
                    .then_some(Geometry::Card { anchor: *at, card })?
            }
            _ => return None,
        };
        Some(Self::shape(id, geometry, style))
    }

    /// A new drawing of a geometry made by something other than its anchors alone (a bars
    /// pattern, which copies the chart's bars), in `style`. `None` when the geometry is not valid.
    pub fn from_geometry(id: u64, geometry: Geometry, style: DrawingStyle) -> Option<Self> {
        geometry
            .is_valid()
            .then(|| Self::shape(id, geometry, style))
    }

    /// A new drawing by `tool` through `anchors`, in `style`. `None` when the anchors do not
    /// make that shape; the caller commits nothing then.
    pub fn build(tool: Tool, id: u64, anchors: &[Anchor], style: DrawingStyle) -> Option<Self> {
        let at = |index: usize| anchors.get(index).copied();
        Some(match tool {
            Tool::Cursor => return None,
            Tool::Ruler => Self::Ruler {
                id,
                a: at(0)?,
                b: at(1)?,
                pane: None,
            },
            Tool::Brush => {
                if anchors.is_empty()
                    || anchors.len() > MAX_POINTS
                    || !anchors.iter().all(Anchor::is_finite)
                {
                    return None;
                }
                let style = style.sanitized();
                Self::Brush {
                    id,
                    points: anchors.to_vec(),
                    width: style.stroke.width,
                    locked: false,
                    style,
                    hidden: false,
                    visibility: Visibility::ALL,
                    filing: Filing::default(),
                    smooth: false,
                }
            }
            tool => Self::shape(id, Geometry::from_anchors(tool, anchors)?, style),
        })
    }

    /// Draws a freehand stroke's samples along TradingView's curve. Nothing for other drawings.
    pub fn smooth_stroke(&mut self) {
        if let Self::Brush { smooth, .. }
        | Self::Shape {
            geometry: Geometry::Highlighter { smooth, .. },
            ..
        } = self
        {
            *smooth = true;
        }
    }

    /// [`Geometry::stands_on_bars`] for any drawing.
    pub fn stands_on_bars(&self) -> bool {
        match self {
            Self::Brush { smooth, .. } => *smooth,
            _ => self.geometry().is_none_or(Geometry::stands_on_bars),
        }
    }

    /// The ruler is a transient measurement: never saved, never in undo history.
    pub fn is_ruler(&self) -> bool {
        matches!(self, Self::Ruler { .. })
    }

    /// The tool that draws this, `None` for an unreadable row.
    pub fn tool(&self) -> Option<Tool> {
        match self {
            Self::Brush { .. } => Some(Tool::Brush),
            Self::Ruler { .. } => Some(Tool::Ruler),
            Self::Shape { geometry, .. } => Some(geometry.tool()),
            Self::Unreadable(_) => None,
        }
    }

    /// What the brush and every shape carry; the ruler and an unreadable row have none of it.
    fn common(&self) -> Option<Common<'_>> {
        match self {
            Self::Brush {
                style,
                locked,
                hidden,
                visibility,
                filing,
                ..
            }
            | Self::Shape {
                style,
                locked,
                hidden,
                visibility,
                filing,
                ..
            } => Some(Common {
                style,
                locked: *locked,
                hidden: *hidden,
                visibility: *visibility,
                filing,
            }),
            Self::Ruler { .. } | Self::Unreadable(_) => None,
        }
    }

    fn common_mut(&mut self) -> Option<CommonMut<'_>> {
        match self {
            Self::Brush {
                style,
                locked,
                hidden,
                visibility,
                filing,
                ..
            }
            | Self::Shape {
                style,
                locked,
                hidden,
                visibility,
                filing,
                ..
            } => Some(CommonMut {
                style,
                locked,
                hidden,
                visibility,
                filing,
            }),
            Self::Ruler { .. } | Self::Unreadable(_) => None,
        }
    }

    pub fn locked(&self) -> bool {
        self.common().is_some_and(|common| common.locked)
    }

    pub fn hidden(&self) -> bool {
        self.common().is_some_and(|common| common.hidden)
    }

    pub fn visibility(&self) -> Visibility {
        self.common()
            .map_or(Visibility::ALL, |common| common.visibility)
    }

    /// Whether the drawing is drawn and can be picked: not hidden, shown on `timeframe`, and
    /// readable. The drawing itself is never changed by this; it is a predicate on the view.
    pub fn is_visible(&self, timeframe: Timeframe) -> bool {
        !matches!(self, Self::Unreadable(_)) && !self.hidden() && self.visibility().shows(timeframe)
    }

    pub fn set_locked(&mut self, value: bool) {
        if let Some(common) = self.common_mut() {
            *common.locked = value;
        }
    }

    pub fn set_hidden(&mut self, value: bool) {
        if let Some(common) = self.common_mut() {
            *common.hidden = value;
        }
    }

    pub fn set_visibility(&mut self, value: Visibility) {
        if let Some(common) = self.common_mut() {
            *common.visibility = value;
        }
    }

    /// The name and groups, for the drawings that can be filed (the brush and every shape).
    pub fn filing(&self) -> Option<&Filing> {
        self.common().map(|common| common.filing)
    }

    pub fn filing_mut(&mut self) -> Option<&mut Filing> {
        self.common_mut().map(|common| common.filing)
    }

    /// The script pane the drawing is on, `None` on the price plot (and for a row this build
    /// cannot read, which is never drawn).
    pub fn pane(&self) -> Option<u64> {
        match self {
            Self::Ruler { pane, .. } => *pane,
            _ => self.filing().and_then(|filing| filing.pane),
        }
    }

    /// Puts the drawing on script pane `pane`, or back on the price plot.
    pub fn set_pane(&mut self, value: Option<u64>) {
        if let Self::Ruler { pane, .. } = self {
            *pane = value;
        } else if let Some(filing) = self.filing_mut() {
            filing.pane = value;
        }
    }

    /// The style, for the drawings that carry one (the brush and every shape).
    pub fn style(&self) -> Option<&DrawingStyle> {
        self.common().map(|common| common.style)
    }

    /// Replaces the style (sanitized). The brush's own `width` follows its stroke width.
    pub fn set_style(&mut self, value: DrawingStyle) {
        let value = value.sanitized();
        if let Self::Brush { width, .. } = self {
            *width = value.stroke.width;
        }
        if let Some(common) = self.common_mut() {
            *common.style = value;
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Shape { text, .. } => text,
            _ => "",
        }
    }

    /// The most characters of text this drawing may carry.
    pub fn max_text(&self) -> usize {
        self.tool().map_or(MAX_TEXT_CHARS, Tool::max_text)
    }

    /// Sets the text of a drawing that has any (a shape); the rest ignore it.
    pub fn set_text(&mut self, value: &str) {
        let limit = self.max_text();
        if let Self::Shape { text, .. } = self {
            *text = value.chars().take(limit).collect();
        }
    }

    /// Whether the drawing's text is typed in place on the chart (a line's, a channel's, a
    /// note's): its tool says so with [`Caps::INLINE_TEXT`]. The text of a shape or an arrow is
    /// edited in the dialog, as it always was.
    pub fn edits_text_in_place(&self) -> bool {
        self.tool()
            .is_some_and(|tool| tool.caps().has(Caps::INLINE_TEXT))
    }

    /// Sets one cell of a table drawing. `false` for another drawing or a cell outside the grid.
    pub fn set_table_cell(&mut self, row: usize, column: usize, text: &str) -> bool {
        if let Some(Geometry::Table(table)) = self.geometry_mut() {
            table.set_cell(row, column, text)
        } else {
            false
        }
    }

    /// What to say of a drawing whose words are not its own text (a table's size), for lists.
    pub fn summary(&self) -> Option<String> {
        match self.geometry()? {
            Geometry::Table(table) => Some(table.summary()),
            Geometry::Image(image) => Some(image.name.clone()).filter(|name| !name.is_empty()),
            Geometry::Card { card, .. } => Some(card.summary()),
            Geometry::Bars(pattern) => Some(crate::i18n::tr_n!(
                pattern.bars.len(),
                "{count} bar",
                "{count} bars"
            )),
            _ => None,
        }
    }

    /// Every anchor in placement order.
    pub fn anchors(&self) -> Vec<Anchor> {
        match self {
            Self::Ruler { a, b, .. } => vec![*a, *b],
            Self::Brush { points, .. } => points.clone(),
            Self::Shape { geometry, .. } => geometry.anchors(),
            Self::Unreadable(_) => Vec::new(),
        }
    }

    /// The times and prices its points name, which a selected drawing marks on the axes. A
    /// coordinate its shape does not use is left out, and so is a freehand stroke, which has
    /// no points anyone placed.
    pub fn axis_values(&self) -> (Vec<i64>, Vec<f64>) {
        let anchors = self.anchors();
        let times = || anchors.iter().map(|anchor| anchor.time_ms);
        let prices = || anchors.iter().map(|anchor| anchor.price);
        match self.geometry() {
            _ if matches!(self, Self::Brush { .. }) => (Vec::new(), Vec::new()),
            Some(Geometry::Highlighter { .. }) => (Vec::new(), Vec::new()),
            Some(Geometry::HorizontalLine { .. }) => (Vec::new(), prices().collect()),
            Some(Geometry::VerticalLine { .. }) => (times().collect(), Vec::new()),
            // The level edge's handle stands mid-way along the sloped one.
            Some(Geometry::FlatChannel { .. }) => (times().take(2).collect(), prices().collect()),
            // The third point only says how wide the box is, and no corner stands on it.
            Some(Geometry::RotatedRectangle { .. }) => {
                (times().take(2).collect(), prices().take(2).collect())
            }
            // The plate's height is where it was put to be read.
            Some(Geometry::Signpost { .. }) => {
                (times().take(1).collect(), prices().take(1).collect())
            }
            _ => (times().collect(), prices().collect()),
        }
    }

    /// Mutable access to every anchor in placement order, to move or edit them.
    pub fn anchors_mut(&mut self) -> Vec<&mut Anchor> {
        match self {
            Self::Ruler { a, b, .. } => vec![a, b],
            Self::Brush { points, .. } => points.iter_mut().collect(),
            Self::Shape { geometry, .. } => geometry.anchors_mut(),
            Self::Unreadable(_) => Vec::new(),
        }
    }

    /// Moves anchor `index` to `anchor`, keeping the drawing what its tool can be (see
    /// [`Geometry::constrain`]). An index the drawing does not have changes nothing.
    pub fn set_anchor(&mut self, index: usize, anchor: Anchor) {
        let before = self.geometry().cloned();
        if let Some(slot) = self.anchors_mut().into_iter().nth(index) {
            *slot = anchor;
        }
        if let (Some(geometry), Some(before)) = (self.geometry_mut(), before) {
            geometry.constrain(&before);
        }
    }

    /// The geometry of a shape drawing.
    pub fn geometry(&self) -> Option<&Geometry> {
        match self {
            Self::Shape { geometry, .. } => Some(geometry),
            _ => None,
        }
    }

    pub fn geometry_mut(&mut self) -> Option<&mut Geometry> {
        match self {
            Self::Shape { geometry, .. } => Some(geometry),
            _ => None,
        }
    }

    /// This drawing under a new id (a duplicate).
    pub fn with_id(mut self, new_id: u64) -> Self {
        match &mut self {
            Self::Brush { id, .. } | Self::Ruler { id, .. } | Self::Shape { id, .. } => {
                *id = new_id
            }
            Self::Unreadable(_) => {}
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(time_ms: i64, price: f64) -> Anchor {
        Anchor { time_ms, price }
    }

    #[test]
    fn building_checks_the_anchor_count_and_extent() {
        let a = anchor(0, 1.0);
        let b = anchor(10, 2.0);
        let style = DrawingStyle::default();
        assert!(Drawing::build(Tool::Rectangle, 1, &[a, b], style).is_some());
        assert!(Drawing::build(Tool::Rectangle, 1, &[a], style).is_none());
        assert!(Drawing::build(Tool::Rectangle, 1, &[a, a], style).is_none());
        assert!(Drawing::build(Tool::Triangle, 1, &[a, b, b], style).is_some());
        assert!(Drawing::build(Tool::Triangle, 1, &[a, b], style).is_none());
        assert!(Drawing::build(Tool::DoubleCurve, 1, &[a, b, a, b], style).is_some());
        assert!(Drawing::build(Tool::ArrowMarkUp, 1, &[a], style).is_some());
        assert!(Drawing::build(Tool::ArrowMarkUp, 1, &[a, b], style).is_none());
        assert!(Drawing::build(Tool::Path, 1, &[a], style).is_none());
        assert!(Drawing::build(Tool::Polyline, 1, &[a, b], style).is_some());
        assert!(Drawing::build(Tool::Cursor, 1, &[a, b], style).is_none());
        assert!(Drawing::build(Tool::Brush, 1, &[], style).is_none());
        assert!(Drawing::build(Tool::Brush, 1, &[a], style).is_some());
        let nan = anchor(0, f64::NAN);
        assert!(Drawing::build(Tool::Rectangle, 1, &[a, nan], style).is_none());
        let too_many = vec![a; MAX_POINTS + 1];
        assert!(Drawing::build(Tool::Path, 1, &too_many, style).is_none());
    }

    #[test]
    fn every_grouped_tool_builds_and_reports_itself() {
        let anchors: Vec<Anchor> = (0..7).map(|i| anchor(i * 10, 1.0 + i as f64)).collect();
        for tool in Tool::GROUPED {
            let count = match tool.spec().placement {
                crate::model::drawings::tool::Placement::Points(count) => count as usize,
                crate::model::drawings::tool::Placement::Single => 1,
                _ => 3,
            };
            let drawing = Drawing::sample(tool, 5, &anchors[..count], tool.default_style())
                .unwrap_or_else(|| panic!("{tool:?} did not build"));
            assert_eq!(drawing.tool(), Some(tool));
            // A disjoint channel is placed with three clicks and keeps a fourth anchor, the end
            // of its second edge.
            let kept = match tool {
                Tool::DisjointChannel => 4,
                // A position keeps its entry, target and stop; a bars pattern the one anchor it is
                // set down at.
                Tool::LongPosition | Tool::ShortPosition => 3,
                Tool::BarsPattern => 1,
                _ => count,
            };
            assert_eq!(drawing.anchors().len(), kept.max(1), "{tool:?}");
            assert_eq!(drawing.id(), 5);
        }
    }

    #[test]
    fn building_a_pattern_checks_the_pivot_count_and_that_they_are_not_all_one_point() {
        let a = anchor(0, 1.0);
        let style = DrawingStyle::default();
        let spread: Vec<Anchor> = (0..9).map(|i| anchor(i * 10, i as f64)).collect();
        for tool in Tool::pattern_tools()
            .filter(|tool| tool.spec().group != crate::model::ToolGroup::Cycles)
        {
            let count = match tool.spec().placement {
                crate::model::drawings::tool::Placement::Points(count) => count as usize,
                _ => unreachable!(),
            };
            assert!(
                Drawing::build(tool, 1, &spread[..count], style).is_some(),
                "{tool:?}"
            );
            assert!(
                Drawing::build(tool, 1, &spread[..count - 1], style).is_none(),
                "{tool:?}"
            );
            assert!(
                Drawing::build(tool, 1, &spread[..count + 1], style).is_none(),
                "{tool:?}"
            );
            assert!(
                Drawing::build(tool, 1, &vec![a; count], style).is_none(),
                "{tool:?}"
            );
        }
        // A cycle's two anchors must be at different times.
        assert!(Drawing::build(Tool::CyclicLines, 1, &[a, anchor(0, 9.0)], style).is_none());
        assert!(Drawing::build(Tool::CyclicLines, 1, &[a, anchor(1, 1.0)], style).is_some());
    }

    #[test]
    fn degenerate_placements_make_no_new_shape() {
        let (a, b, c) = (anchor(0, 1.0), anchor(60_000, 2.0), anchor(30_000, 3.0));
        let style = DrawingStyle::default();
        for tool in [
            Tool::Ray,
            Tool::InfoLine,
            Tool::ExtendedLine,
            Tool::TrendAngle,
            Tool::ParallelChannel,
            Tool::FlatChannel,
            Tool::DisjointChannel,
            Tool::Pitchfork,
            Tool::SchiffPitchfork,
            Tool::ModifiedSchiffPitchfork,
            Tool::InsidePitchfork,
        ] {
            let count = match tool.spec().placement {
                crate::model::drawings::tool::Placement::Points(count) => count as usize,
                _ => unreachable!(),
            };
            let same = vec![a; count];
            assert!(Drawing::build(tool, 1, &same, style).is_none(), "{tool:?}");
            let anchors = [a, b, c];
            assert!(Drawing::build(tool, 1, &anchors[..count], style).is_some());
            assert!(Drawing::build(tool, 1, &anchors[..count - 1], style).is_none());
        }
        // A regression through one bar has nothing to fit.
        assert!(Drawing::build(Tool::RegressionTrend, 1, &[a, anchor(0, 9.0)], style).is_none());
        assert!(Drawing::build(Tool::RegressionTrend, 1, &[a, b], style).is_some());
        // A level or a cross needs just its point.
        for tool in [
            Tool::HorizontalLine,
            Tool::HorizontalRay,
            Tool::VerticalLine,
            Tool::Crossline,
        ] {
            assert!(Drawing::build(tool, 1, &[a], style).is_some(), "{tool:?}");
            assert!(
                Drawing::build(tool, 1, &[a, b], style).is_none(),
                "{tool:?}"
            );
        }
    }

    #[test]
    fn visibility_is_a_predicate_and_hidden_hides() {
        let mut drawing = Drawing::build(
            Tool::Rectangle,
            1,
            &[anchor(0, 1.0), anchor(1, 2.0)],
            DrawingStyle::default(),
        )
        .unwrap();
        assert!(drawing.is_visible(Timeframe::HOUR_1));
        drawing.set_visibility(Visibility::ALL.with_row(crate::model::VisibilityRow::Hours, false));
        assert!(!drawing.is_visible(Timeframe::HOUR_1));
        assert!(drawing.is_visible(Timeframe::DAY_1));
        drawing.set_hidden(true);
        assert!(!drawing.is_visible(Timeframe::DAY_1));
        assert!(!Drawing::Unreadable(serde_json::Value::Null).is_visible(Timeframe::DAY_1));
    }

    #[test]
    fn text_is_capped_and_a_brush_width_follows_its_style() {
        let mut drawing = Drawing::build(
            Tool::Ellipse,
            1,
            &[anchor(0, 1.0), anchor(1, 2.0)],
            DrawingStyle::default(),
        )
        .unwrap();
        drawing.set_text(&"x".repeat(MAX_TEXT_CHARS + 50));
        assert_eq!(drawing.text().chars().count(), MAX_TEXT_CHARS);
        let mut brush = Drawing::build(
            Tool::Brush,
            2,
            &[anchor(0, 1.0)],
            Tool::Brush.default_style(),
        )
        .unwrap();
        let mut style = *brush.style().unwrap();
        style.stroke.width = 7.0;
        brush.set_style(style);
        assert!(matches!(brush, Drawing::Brush { width, .. } if width == 7.0));
    }
}
