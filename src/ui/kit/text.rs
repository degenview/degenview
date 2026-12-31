//! The macOS type scale with real SF weights, and the galleys every kit widget sets its words in:
//! one line cut with an ellipsis, figures, and wrapped paragraphs.

use eframe::egui::{self, Color32, FontId, Galley, Painter, RichText, Ui, text::LayoutJob};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation as _;

/// SF Pro weights on its `wght` axis.
pub const REGULAR: f32 = 400.0;
pub const MEDIUM: f32 = 510.0;
pub const SEMIBOLD: f32 = 590.0;
pub const BOLD: f32 = 700.0;

/// The macOS text styles, in points.
pub mod size {
    pub const TITLE2: f32 = 17.0;
    pub const HEADLINE: f32 = 13.0;
    pub const BODY: f32 = 13.0;
    pub const CALLOUT: f32 = 12.0;
    pub const SUBHEADLINE: f32 = 11.0;
    pub const CAPTION: f32 = 10.0;
}

pub fn text(value: impl Into<String>, size: f32, weight: f32, color: Color32) -> RichText {
    RichText::new(value)
        .size(size)
        .variation("wght", weight)
        .color(color)
}

/// A one-line galley at `weight`, cut with an ellipsis past `max_width`.
pub fn galley(
    ui: &Ui,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    galley_on(ui.painter(), value, size, weight, color, max_width)
}

/// `value` as it reads when cut to `max_width` with an ellipsis: for a name that goes into a sentence,
/// which must keep its own words. Text that fits is returned as it is.
pub fn elided(ui: &Ui, value: &str, size: f32, weight: f32, max_width: f32) -> String {
    let fits = |text: &str| !galley(ui, text, size, weight, Color32::PLACEHOLDER, max_width).elided;
    if fits(value) {
        return value.to_owned();
    }
    let cut = |end: usize| format!("{}…", value[..end].trim_end());
    // Cut between whole characters as a person sees them, never inside an emoji or a syllable. Only
    // what fits is walked: a name can be thousands of characters long.
    let end = value
        .grapheme_indices(true)
        .map(|(at, _)| at)
        .take_while(|&end| fits(&cut(end)))
        .last();
    cut(end.unwrap_or(0))
}

/// A one-line galley at `size`, or at the smaller size that makes all of it fit `max_width`: for a
/// miniature of something, which shows every word of it and has no room to wrap or to cut.
pub fn galley_fitted(
    ui: &Ui,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    // Laid out as wide as it likes, to learn how wide it wants to be.
    let natural = paragraph(ui, value, size, weight, color, 100_000.0);
    let width = natural.size().x;
    if width <= max_width {
        return natural;
    }
    galley(
        ui,
        value,
        size * max_width / width,
        weight,
        color,
        max_width,
    )
}

/// [`galley`] for code that paints on a bare [`Painter`], such as a picture of a chart.
pub fn galley_on(
    painter: &Painter,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    galley_font(
        painter,
        value,
        FontId::proportional(size),
        weight,
        color,
        max_width,
    )
}

/// [`galley`] cut at a word instead of mid-word: the last word that fits, then the ellipsis.
pub fn galley_words(
    ui: &Ui,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    galley_rows(ui, value, size, weight, color, max_width, 1)
}

/// Text at `weight` that wraps at words onto up to `max_rows` lines, the last cut with an ellipsis.
pub fn galley_rows(
    ui: &Ui,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    max_width: f32,
    max_rows: usize,
) -> Arc<Galley> {
    let job = rows_job(value, size, weight, color, max_width, max_rows);
    ui.painter().layout_job(job)
}

/// [`galley_rows`] with each line centred on the x the galley is painted at.
pub fn galley_centred(
    ui: &Ui,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    max_width: f32,
    max_rows: usize,
) -> Arc<Galley> {
    let mut job = rows_job(value, size, weight, color, max_width, max_rows);
    job.halign = egui::Align::Center;
    ui.painter().layout_job(job)
}

fn rows_job(
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    max_width: f32,
    max_rows: usize,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(
        value,
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(size),
            color,
            coords: egui::epaint::text::VariationCoords::new([("wght", weight)]),
            ..Default::default()
        },
    );
    job.wrap.max_width = max_width.max(1.0);
    job.wrap.max_rows = max_rows;
    job.wrap.overflow_character = Some('…');
    job
}

/// A price or time. SF's tabular figures are not reachable from egui, and the monospaced face
/// reads heavier than Swift's `.monospacedDigit()`; these columns are right-aligned, so the
/// proportional face is what matches.
pub fn digits(
    ui: &Ui,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    galley_font(
        ui.painter(),
        value,
        FontId::proportional(size),
        weight,
        color,
        max_width,
    )
}

/// Text at `weight` that wraps at words inside `width` and shows every line.
pub fn paragraph(
    ui: &Ui,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    aligned_paragraph(ui, value, size, weight, color, width, egui::Align::Min)
}

/// [`paragraph`] with every line centred on the point the galley is painted at.
pub fn centered_paragraph(
    ui: &Ui,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    aligned_paragraph(ui, value, size, weight, color, width, egui::Align::Center)
}

pub(super) fn aligned_paragraph(
    ui: &Ui,
    value: &str,
    size: f32,
    weight: f32,
    color: Color32,
    width: f32,
    align: egui::Align,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(
        value,
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(size),
            color,
            coords: egui::epaint::text::VariationCoords::new([("wght", weight)]),
            ..Default::default()
        },
    );
    job.wrap.max_width = width.max(1.0);
    job.halign = align;
    ui.painter().layout_job(job)
}

fn galley_font(
    painter: &Painter,
    value: &str,
    font_id: FontId,
    weight: f32,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(
        value,
        0.0,
        egui::TextFormat {
            font_id,
            color,
            coords: egui::epaint::text::VariationCoords::new([("wght", weight)]),
            ..Default::default()
        },
    );
    job.wrap.max_width = max_width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    painter.layout_job(job)
}
