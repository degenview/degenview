//! A price label with its zero count drawn as a real subscript.
//!
//! `PriceFormat` writes a tiny price as `0.0₅278` (Unicode subscript digits), which is what every
//! plain string and the clipboard get. The glyphs of that block are small and sit on the baseline,
//! so on the chart the count is laid out here instead: the same digits, larger, and lowered so
//! they hang a little under the line. A label without a count is one ordinary galley.

use crate::ui::theme;
use eframe::egui::{Align2, Color32, FontId, Galley, Painter, Pos2, Rect, Vec2};
use std::sync::Arc;

/// How far into the price axis its labels start.
const LABEL_INSET: f32 = 11.0;
/// The room a tag on the price axis leaves at the axis's two edges.
const TAG_MARGIN: f32 = 3.0;
/// The least room left and right of the text of a tag on the price axis.
const TAG_PADDING: f32 = 4.0;

/// Where a line `width` wide starts on the price axis, which runs from `axis.0` to `axis.1`: every
/// label and the text of every tag at one left edge, as on TradingView, and only what the axis
/// cannot hold there further left.
pub fn label_left(axis: (f32, f32), width: f32) -> f32 {
    (axis.0 + LABEL_INSET).min(axis.1 - TAG_MARGIN - TAG_PADDING - width)
}

/// A tag on the price axis: its plate, and where its lines start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tag {
    pub rect: Rect,
    text_left: f32,
}

impl Tag {
    /// Writes one of the tag's lines, centred on the height `y`.
    pub fn write(&self, painter: &Painter, y: f32, text: &str, font: FontId, ink: Color32) {
        let at = Pos2::new(self.text_left, y);
        paint(painter, at, Align2::LEFT_CENTER, text, font, ink);
    }
}

/// Where a tag on the price axis stands: across the axis, which runs from `axis.0` to `axis.1`,
/// between the heights `ends`. The axis is sized by its labels and the prices that stay on it, so a
/// longer line (a countdown of hours, the crosshair's price past a decade) takes the tag left over
/// the plot instead. `lines` are measured by their shapes, so the edge holds still as digits change.
pub fn axis_tag(
    painter: &Painter,
    axis: (f32, f32),
    ends: (f32, f32),
    lines: &[&str],
    font: &FontId,
) -> Tag {
    let widest = lines.iter().fold(0.0f32, |widest, line| {
        let shape = widest_digits(painter, line, font);
        let text = PriceText::new(painter, &shape, font.clone(), Color32::PLACEHOLDER);
        widest.max(text.size().x)
    });
    let text_left = label_left(axis, widest);
    let left = (axis.0 + TAG_MARGIN).min(text_left - TAG_PADDING);
    let right = axis.1 - TAG_MARGIN;
    Tag {
        rect: Rect::from_min_max(Pos2::new(left, ends.0), Pos2::new(right, ends.1)),
        text_left,
    }
}

/// Black or white text, whichever reads on `fill`: dark on the greens and lighter colours white
/// text washes out on, white on reds and darker fills.
pub fn on_color(fill: Color32) -> Color32 {
    let luminance =
        0.299 * f32::from(fill.r()) + 0.587 * f32::from(fill.g()) + 0.114 * f32::from(fill.b());
    if luminance > 140.0 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// Spreads tags that sit closer than a tag is tall, top to bottom, inside the plot: pushed down
/// from the top, then back up from the bottom, so a pile at an edge keeps its spacing instead
/// of collapsing onto one height.
pub fn stack<T>(mut tags: Vec<(f32, Color32, T)>, half: f32, plot: Rect) -> Vec<(f32, Color32, T)> {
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

/// The count's digits are this fraction of the label's font size.
const SUBSCRIPT_SCALE: f32 = 0.8;
/// How far the count hangs below the line, as a fraction of the font size.
const SUBSCRIPT_DROP: f32 = 0.24;

/// `text` with its run of subscript digits split out: what comes before, the digits as plain
/// ASCII, and what follows. `None` when the text has no such run.
fn split_count(text: &str) -> Option<(&str, String, &str)> {
    let is_subscript = |c: char| ('₀'..='₉').contains(&c);
    let start = text.find(is_subscript)?;
    let rest = &text[start..];
    let len = rest.find(|c| !is_subscript(c)).unwrap_or(rest.len());
    let digits = rest[..len]
        .chars()
        .filter_map(|c| char::from_digit(c as u32 - '₀' as u32, 10))
        .collect();
    Some((&text[..start], digits, &rest[len..]))
}

/// `text` with every digit written as the widest one of `font`. The app's font has digits of
/// different widths, so room measured for this holds the label whatever its digits are, and
/// does not change as they do.
pub fn widest_digits(painter: &Painter, text: &str, font: &FontId) -> String {
    let widest = painter.ctx().fonts_mut(|fonts| {
        ('0'..='9')
            .map(|digit| (digit, fonts.glyph_width(font, digit)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or('0', |(digit, _)| digit)
    });
    text.chars()
        .map(|c| if c.is_ascii_digit() { widest } else { c })
        .collect()
}

/// The font of an axis label of `font`: its semibold face when `bold` (see [`theme::semibold`]).
/// Measure and paint a label with the same one, since the two faces differ in width.
pub fn label_font(painter: &Painter, font: FontId, bold: bool) -> FontId {
    if bold {
        theme::semibold(painter.ctx(), font.size)
    } else {
        font
    }
}

/// A laid-out label: measure it, then paint it anchored where a `Painter::text` call would.
pub struct PriceText {
    parts: Vec<Part>,
    size: Vec2,
}

struct Part {
    galley: Arc<Galley>,
    /// Left edge and top, from the label's own top-left.
    offset: Vec2,
}

impl PriceText {
    pub fn new(painter: &Painter, text: &str, font: FontId, color: Color32) -> Self {
        let Some((before, count, after)) = split_count(text) else {
            let galley = painter.layout_no_wrap(text.to_owned(), font, color);
            let size = galley.size();
            return Self {
                parts: vec![Part {
                    galley,
                    offset: Vec2::ZERO,
                }],
                size,
            };
        };
        let small = FontId::new(font.size * SUBSCRIPT_SCALE, font.family.clone());
        let lay = |text: &str, font: &FontId| {
            painter.layout_no_wrap(text.to_owned(), font.clone(), color)
        };
        let (before, count, after) = (lay(before, &font), lay(&count, &small), lay(after, &font));
        let height = before.size().y.max(after.size().y);
        let drop = font.size * SUBSCRIPT_DROP;
        let mut x = 0.0;
        let mut parts = Vec::with_capacity(3);
        for (index, galley) in [before, count, after].into_iter().enumerate() {
            // The count's bottom meets the line's, then it drops by `drop`.
            let y = if index == 1 {
                height - galley.size().y + drop
            } else {
                0.0
            };
            let width = galley.size().x;
            parts.push(Part {
                galley,
                offset: Vec2::new(x, y),
            });
            x += width;
        }
        Self {
            parts,
            size: Vec2::new(x, height),
        }
    }

    /// Width and height of the line, not counting what the count hangs below it.
    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// Paints the label as one of the price axis, which runs from `axis.0` to `axis.1`, centred on
    /// the height `y`.
    pub fn paint_on_axis(&self, painter: &Painter, axis: (f32, f32), y: f32) {
        let at = Pos2::new(label_left(axis, self.size.x), y);
        self.paint(painter, Align2::LEFT_CENTER, at);
    }

    /// Paints the label with `anchor` of its box at `pos`, like `Painter::text`.
    pub fn paint(&self, painter: &Painter, anchor: Align2, pos: Pos2) -> Rect {
        let rect = anchor.anchor_size(pos, self.size);
        for part in &self.parts {
            painter.galley(
                rect.min + part.offset,
                Arc::clone(&part.galley),
                Color32::WHITE,
            );
        }
        rect
    }
}

/// Paints `text` the way `Painter::text` would, with a zero count drawn as a subscript.
pub fn paint(
    painter: &Painter,
    pos: Pos2,
    anchor: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    PriceText::new(painter, text, font, color).paint(painter, anchor, pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    #[test]
    fn the_count_is_split_out_of_the_text() {
        assert_eq!(split_count("0.0₅278"), Some(("0.0", "5".to_owned(), "278")));
        assert_eq!(
            split_count("-0.0₁₁₉150"),
            Some(("-0.0", "119".to_owned(), "150"))
        );
        assert_eq!(split_count("67,432.19"), None);
        assert_eq!(split_count(""), None);
    }

    /// Runs `body` with a painter inside a frame, so the fonts exist.
    fn with_painter(body: impl FnOnce(&Painter)) {
        let ctx = egui::Context::default();
        let mut body = Some(body);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            if let Some(body) = body.take() {
                body(ui.painter());
            }
        });
        output.textures_delta.clear();
    }

    /// Bold is a face of its own: the text drawn twice a pixel apart smears on a 1x screen.
    #[test]
    fn a_bold_label_is_drawn_once_in_the_semibold_face() {
        let ctx = egui::Context::default();
        theme::install_offscreen(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            let regular = FontId::proportional(12.0);
            let bold = label_font(painter, regular.clone(), true);
            assert_eq!(label_font(painter, regular.clone(), false), regular);
            assert_ne!(bold.family, regular.family);
            let width = |font: &FontId| {
                PriceText::new(painter, "100,000", font.clone(), Color32::WHITE)
                    .size()
                    .x
            };
            assert!(width(&bold) > width(&regular));
            paint(
                painter,
                Pos2::ZERO,
                Align2::LEFT_TOP,
                "100,000",
                bold,
                Color32::WHITE,
            );
        });
        output.textures_delta.clear();
        let labels = output
            .shapes
            .iter()
            .filter(|clipped| matches!(&clipped.shape, egui::Shape::Text(text) if text.galley.text() == "100,000"))
            .count();
        assert_eq!(labels, 1);
    }

    #[test]
    fn a_label_with_a_count_is_one_line_with_the_count_hanging_below() {
        with_painter(|painter| {
            let font = FontId::monospace(12.0);
            let plain = PriceText::new(painter, "0.0x278", font.clone(), Color32::WHITE);
            let counted = PriceText::new(painter, "0.0₅278", font, Color32::WHITE);
            assert_eq!(counted.parts.len(), 3);
            assert_eq!(plain.parts.len(), 1);
            // The count is smaller than the line but ends lower than the line does.
            let count = &counted.parts[1];
            assert!(count.galley.size().y < counted.size().y);
            assert!(count.offset.y + count.galley.size().y > counted.size().y);
            // The pieces run on without gaps or overlaps.
            let widths: f32 = counted.parts.iter().map(|part| part.galley.size().x).sum();
            assert!((widths - counted.size().x).abs() < 0.01);
        });
    }

    #[test]
    fn room_for_the_widest_digits_holds_every_label_of_that_shape() {
        with_painter(|painter| {
            let font = FontId::proportional(12.0);
            let width = |text: &str| {
                PriceText::new(painter, text, font.clone(), Color32::WHITE)
                    .size()
                    .x
            };
            let room = |text: &str| width(&widest_digits(painter, text, &font));
            assert_eq!(room("11:11"), room("00:00"));
            for digit in '0'..='9' {
                let label = format!("{digit}{digit},{digit}{digit}{digit}.{digit}");
                assert!(width(&label) <= room("11,111.1") + 0.5, "{label}");
            }
        });
    }

    #[test]
    fn a_plain_label_measures_like_the_painter_does() {
        with_painter(|painter| {
            let font = FontId::monospace(12.0);
            let label = PriceText::new(painter, "67,432", font.clone(), Color32::WHITE);
            let galley = painter.layout_no_wrap("67,432".to_owned(), font, Color32::WHITE);
            assert_eq!(label.size(), galley.size());
        });
    }

    #[test]
    fn an_axis_tag_grows_left_only_for_a_line_the_axis_cannot_hold() {
        let ctx = eframe::egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let font = FontId::proportional(10.0);
            let tag =
                |lines: &[&str]| axis_tag(ui.painter(), (100.0, 152.0), (0.0, 18.0), lines, &font);
            let short = tag(&["268.04"]);
            let across = Rect::from_min_max(Pos2::new(103.0, 0.0), Pos2::new(149.0, 18.0));
            assert_eq!(short.rect, across);
            // Whatever the axis holds starts where a label without a tag does.
            assert_eq!(tag(&["2.04"]), short);
            assert_eq!(label_left((100.0, 152.0), 20.0), short.text_left);
            let long = tag(&["268.04", "0.000098000"]);
            assert!(long.rect.left() < across.left(), "{long:?}");
            assert!(long.text_left > long.rect.left());
            assert_eq!(long.rect.right(), across.right());
            // By shape, not digits: the edge does not move as a countdown counts.
            assert_eq!(tag(&["11:11:11.11111"]), tag(&["08:08:08.08888"]));
        });
        output.textures_delta.clear();
    }
}
