//! A section's heading, and what stands in an open section that holds nothing.

use crate::i18n::{tr, tr_n};
use crate::model::watchlist::WatchlistSection;
use crate::ui::accessibility;
use crate::ui::theme;
use crate::ui::watchlist::style::{LEADING_INSET, TRAILING_INSET};
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Stroke, Vec2, text::LayoutJob,
};

/// Text clipped to one line with an ellipsis, so a long name gives way to the values.
fn fitted(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap.max_width = max_width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    painter.layout_job(job)
}

/// A section heading: a small-caps title, a hairline to the right, then the count and
/// a fold chevron. Sections are flat: the title starts on the same left edge as every
/// symbol and the chevron ends on the same right edge as every value.
pub fn section_row(
    ui: &mut egui::Ui,
    section: &WatchlistSection,
    count: usize,
    is_first: bool,
    dragged: bool,
) -> Response {
    let top_pad = if is_first { 6.0 } else { 16.0 };
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, top_pad + 14.0 + 4.0),
        Sense::click_and_drag(),
    );
    let painter = ui.painter_at(rect);
    let hovered = response.hovered() && !dragged;
    let title_color = if dragged {
        ui.visuals().weak_text_color().gamma_multiply(0.5)
    } else if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let y = rect.top() + top_pad + 7.0;

    let chevron_x = rect.right() - TRAILING_INSET - 5.0;
    let count_text = count.to_string();
    let count_galley = painter.layout_no_wrap(
        count_text,
        FontId::monospace(10.0),
        ui.visuals().weak_text_color().gamma_multiply(0.7),
    );
    let count_right = chevron_x - 12.0;
    let count_left = count_right - count_galley.size().x;
    painter.galley(
        Pos2::new(count_left, y - count_galley.size().y / 2.0),
        count_galley,
        Color32::PLACEHOLDER,
    );

    let title_left = rect.left() + LEADING_INSET;
    let title = fitted(
        &painter,
        &section.title.to_uppercase(),
        FontId::proportional(10.5),
        title_color,
        (count_left - title_left - 24.0).max(40.0),
    );
    let title_width = title.size().x;
    painter.galley(
        Pos2::new(title_left, y - title.size().y / 2.0),
        title,
        title_color,
    );
    let rule_left = title_left + title_width + 8.0;
    let rule_right = count_left - 8.0;
    if rule_right > rule_left {
        painter.line_segment(
            [Pos2::new(rule_left, y), Pos2::new(rule_right, y)],
            Stroke::new(1.0, theme::border()),
        );
    }

    // Chevron: down when open, right when folded.
    let chevron_color = if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let c = Pos2::new(chevron_x, y);
    let points = if section.is_collapsed {
        [
            c + Vec2::new(-2.0, -3.5),
            c + Vec2::new(2.5, 0.0),
            c + Vec2::new(-2.0, 3.5),
        ]
    } else {
        [
            c + Vec2::new(-3.5, -2.0),
            c + Vec2::new(0.0, 2.5),
            c + Vec2::new(3.5, -2.0),
        ]
    };
    painter.line_segment([points[0], points[1]], Stroke::new(1.6, chevron_color));
    painter.line_segment([points[1], points[2]], Stroke::new(1.6, chevron_color));

    accessibility::label(
        response,
        tr_n!(
            count,
            "{title} section, {count} symbol",
            "{title} section, {count} symbols",
            title = section.title
        ),
    )
    .on_hover_text(if section.is_collapsed {
        tr!("Expand section")
    } else {
        tr!("Collapse section")
    })
}

/// What an open section with no symbols shows: a quiet dashed area on the same edges
/// as every row. Dropping a symbol anywhere under the heading puts it in the section.
pub fn empty_section_row(ui: &mut egui::Ui) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::hover());
    let inner = Rect::from_min_max(
        Pos2::new(rect.left() + LEADING_INSET, rect.top() + 2.0),
        Pos2::new(rect.right() - TRAILING_INSET, rect.bottom() - 2.0),
    );
    let painter = ui.painter_at(rect);
    let color = ui.visuals().weak_text_color().gamma_multiply(0.35);
    let corners = [
        inner.left_top(),
        inner.right_top(),
        inner.right_bottom(),
        inner.left_bottom(),
        inner.left_top(),
    ];
    painter.add(egui::Shape::dashed_line(
        &corners,
        Stroke::new(1.0, color),
        4.0,
        3.0,
    ));
    painter.text(
        inner.center(),
        Align2::CENTER_CENTER,
        tr!("Drag symbols here"),
        FontId::proportional(11.0),
        ui.visuals().weak_text_color().gamma_multiply(0.7),
    );
    response
}
