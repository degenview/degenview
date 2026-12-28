//! The tags on the price axis other than the last price's: the extended-hours price, compared
//! lines, a price-based chart's own close and the drawings' lines. They are placed together, so
//! none covers another or the last price's tag.

use super::overlays::OverlayFrame;
use super::{ChartCard, View};
use crate::model::overlay::scale::Mapping;
use crate::ui::chart::canvas::CanvasStyle;
use crate::ui::chart::price_text;
use eframe::egui::{Align2, Color32, Painter, Pos2, Rect, Stroke, StrokeKind, vec2};

/// Where the last price's tag stands on the axis, top to bottom (one row of the price, or two
/// with the countdown under it) and how far left it reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TagBand {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    /// The height of the last price's line: a tag above it stays above the band, one below
    /// it below, wherever the band itself has had to move.
    pub line: f32,
}

impl TagBand {
    fn moved(self, by: f32) -> Self {
        Self {
            top: self.top + by,
            bottom: self.bottom + by,
            ..self
        }
    }
}

/// The last price's tag, laid out but not yet painted: it gives way when one side of it has more
/// tags than room.
pub(super) struct LastPriceTag {
    pub band: TagBand,
    pub area: Rect,
    pub color: Color32,
    /// Where the rows' text starts.
    pub text_left: f32,
    /// Each row's text and the height it is centred on.
    pub rows: Vec<(price_text::PriceText, f32)>,
}

impl LastPriceTag {
    fn paint(&self, painter: &Painter, moved: f32) {
        painter.rect_filled(self.area.translate(vec2(0.0, moved)), 3.0, self.color);
        for (text, y) in &self.rows {
            let at = Pos2::new(self.text_left, y + moved);
            text.paint(painter, Align2::LEFT_CENTER, at);
        }
    }
}

/// One tag on the axis.
pub(super) struct AxisTag {
    pub color: Color32,
    pub text: String,
    /// A word that stands beside the tag, wherever it is placed: the extended-hours session.
    pub name: Option<&'static str>,
    /// Drawn as a frame in `color`, not filled with it.
    pub outlined: bool,
}

impl AxisTag {
    pub(super) fn filled(color: Color32, text: String) -> Self {
        Self {
            color,
            text,
            name: None,
            outlined: false,
        }
    }

    fn paint(&self, painter: &Painter, axis: (f32, f32), y: f32, style: &CanvasStyle) {
        let half = style.tag_half_height();
        let tag = price_text::axis_tag(
            painter,
            axis,
            (y - half, y + half),
            &[&self.text],
            &style.price_font(),
        );
        let ink = if self.outlined {
            painter.rect_stroke(tag, 3.0, Stroke::new(1.0, self.color), StrokeKind::Inside);
            self.color
        } else {
            painter.rect_filled(tag, 3.0, self.color);
            price_text::on_color(self.color)
        };
        price_text::paint(
            painter,
            tag.center(),
            Align2::CENTER_CENTER,
            &self.text,
            style.price_font(),
            ink,
        );
        if let Some(name) = self.name {
            let name = painter.layout_no_wrap(name.to_owned(), style.price_font(), ink);
            let chip = Rect::from_min_max(
                Pos2::new(tag.left() - name.size().x - 10.0, y - half),
                Pos2::new(tag.left() - 2.0, y + half),
            );
            painter.rect_filled(chip, 3.0, self.color);
            painter.galley(chip.center() - name.size() / 2.0, name, ink);
        }
    }
}

impl ChartCard {
    /// Paints `axis` (the tags the chart and its drawings want on the price axis) together with
    /// the last value of each compared line: on the axis for a main-scale line (it reads as the
    /// axis does), in the plot's right edge for one on a scale of its own (it has no axis).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_axis_tags(
        &self,
        axis_painter: &Painter,
        plot_painter: &Painter,
        plot: Rect,
        rect: Rect,
        frame: &OverlayFrame,
        view: &View,
        style: &CanvasStyle,
        last_price: Option<LastPriceTag>,
        delayed: bool,
        mut axis: Vec<(f32, AxisTag)>,
    ) {
        let half = style.tag_half_height();
        let format = self.appearance.price_format();
        let mode = view.scale.mode;
        let mut inside: Vec<(f32, AxisTag)> = Vec::new();
        for line in frame
            .lines
            .iter()
            .filter(|line| line.drawn() && line.overlay.show_label)
        {
            let Some((_, value)) = line.last() else {
                continue;
            };
            let Some(y) = line.y(value, &view.scale) else {
                continue;
            };
            if !plot.y_range().contains(y) {
                continue;
            }
            let tag = AxisTag::filled(line.color(), line.text(value, mode, format));
            match line.mapping {
                Mapping::Main { .. } => axis.push((y, tag)),
                _ => inside.push((y, tag)),
            }
        }
        let band = last_price.as_ref().map(|last| last.band);
        // A late market's "D" stands inside the plot, where the tags of other scales are, and so
        // does a last price's tag too long for the axis.
        let reaches_in = band.is_some_and(|band| delayed || band.left < plot.right());
        let moved = band.map_or(0.0, |band| {
            let sharing: &[_] = if reaches_in { &inside } else { &[] };
            let (above, below) = sides(&axis, band.line);
            let (inner_above, inner_below) = sides(sharing, band.line);
            let needed = (above.max(inner_above), below.max(inner_below));
            make_room(band, needed, half, plot) - band.top
        });
        let band = band.map(|band| band.moved(moved));
        if let (Some(last), Some(band)) = (&last_price, band) {
            last.paint(axis_painter, moved);
            if delayed {
                Self::paint_delay_chip(axis_painter, band, band.line + moved, style);
            }
        }
        for (y, tag) in spread(axis, half, plot, band) {
            tag.paint(axis_painter, (plot.right(), rect.right()), y, style);
        }
        for (y, tag) in spread(inside, half, plot, band.filter(|_| reaches_in)) {
            let galley = plot_painter.layout_no_wrap(
                tag.text.clone(),
                style.price_font(),
                Color32::PLACEHOLDER,
            );
            let width = galley.size().x + 10.0;
            let area = Rect::from_min_max(
                Pos2::new(plot.right() - 4.0 - width, y - half),
                Pos2::new(plot.right() - 4.0, y + half),
            );
            plot_painter.rect_filled(area, 3.0, tag.color);
            price_text::paint(
                plot_painter,
                area.center(),
                Align2::CENTER_CENTER,
                &tag.text,
                style.price_font(),
                price_text::on_color(tag.color),
            );
        }
    }
}

/// The tags of a script pane's drawings on its own stretch of the axis, spread so none covers
/// another. A pane has no last price to keep clear of.
pub(super) fn paint_pane_tags(
    painter: &Painter,
    pane: Rect,
    axis: (f32, f32),
    tags: impl Iterator<Item = (f32, AxisTag)>,
    style: &CanvasStyle,
) {
    for (y, tag) in spread(tags.collect(), style.tag_half_height(), pane, None) {
        tag.paint(painter, axis, y, style);
    }
}

/// How many of `tags` belong above the line at `line`, and how many below it.
fn sides<T>(tags: &[(f32, T)], line: f32) -> (usize, usize) {
    let above = tags.iter().filter(|tag| tag.0 < line).count();
    (above, tags.len() - above)
}

/// Where the top of the last price's `band` goes so that `(above, below)` tags fit on its two
/// sides: where it is, unless one side is short of room. When the plot cannot hold both sides
/// and the band, the band stays in the plot and each side gets its share of what is left.
pub(super) fn make_room(
    band: TagBand,
    (above, below): (usize, usize),
    half: f32,
    plot: Rect,
) -> f32 {
    let pitch = 2.0 * half + 1.0;
    let height = band.bottom - band.top;
    // A side with no tags asks for nothing: at an edge the tag stays centred on its line.
    let highest = (above > 0).then(|| plot.top() + above as f32 * pitch);
    let lowest = (below > 0).then(|| plot.bottom() - below as f32 * pitch - height);
    let needed = (above + below) as f32 * pitch + height;
    if above + below > 0 && needed > plot.height() {
        let spare = (plot.height() - height).max(0.0);
        return plot.top() + spare * above as f32 / (above + below) as f32;
    }
    let top = lowest.map_or(band.top, |lowest| band.top.min(lowest));
    highest.map_or(top, |highest| top.max(highest))
}

/// Pushes tags apart so neighbours do not stack, keeping them in the plot, top to bottom. With
/// `avoid` (the last price's tag, already given room by [`make_room`]) a tag stays on the side
/// of the price it belongs to, so the tags read in price order.
pub(super) fn spread<T>(
    tags: Vec<(f32, T)>,
    half: f32,
    plot: Rect,
    avoid: Option<TagBand>,
) -> Vec<(f32, T)> {
    let Some(band) = avoid else {
        return stack(tags, half, plot);
    };
    let (upper, lower): (Vec<_>, Vec<_>) = tags.into_iter().partition(|tag| tag.0 < band.line);
    let part = |top: f32, bottom: f32| {
        Rect::from_min_max(
            Pos2::new(plot.left(), top),
            Pos2::new(plot.right(), bottom.max(top)),
        )
    };
    // A side left with less than a tag's height still gets one, over the band but in the plot.
    let tag = 2.0 * half;
    let upper_end = (band.top - 1.0).max(plot.top() + tag);
    let lower_start = (band.bottom + 1.0).min(plot.bottom() - tag);
    let mut placed = stack(upper, half, part(plot.top(), upper_end));
    placed.extend(stack(lower, half, part(lower_start, plot.bottom())));
    placed
}

/// Spreads tags that sit closer than a tag is tall, top to bottom, inside the plot: pushed down
/// from the top, then back up from the bottom, so a pile at an edge keeps its spacing instead
/// of collapsing onto one height.
fn stack<T>(mut tags: Vec<(f32, T)>, half: f32, plot: Rect) -> Vec<(f32, T)> {
    let pitch = 2.0 * half + 1.0;
    let (lowest, highest) = (plot.top() + half, plot.bottom() - half);
    tags.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut floor = lowest;
    for tag in &mut tags {
        tag.0 = tag.0.max(floor);
        floor = tag.0 + pitch;
    }
    let mut ceiling = highest;
    for tag in tags.iter_mut().rev() {
        tag.0 = tag.0.min(ceiling);
        ceiling = tag.0 - pitch;
    }
    // More tags than the plot holds: they overlap, but stay in it.
    for tag in &mut tags {
        tag.0 = tag.0.clamp(lowest, highest.max(lowest));
    }
    tags
}
