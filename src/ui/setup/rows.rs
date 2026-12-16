//! The card of steps the welcome and finish pages list: a logo or icon, the step's name and what it
//! is for, and a chip or badge at the trailing edge. A row that can be opened shows a chevron and a
//! hover plate inset from the card's corners, like the update sheet's folding rows.

use super::words;
use crate::model::setup::StepKey;
use crate::ui::accessibility;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{
    self, CARD_RADIUS, MEDIUM, REGULAR, Tone, focus, paint_status_badge, size, status_badge_size,
};
use crate::ui::theme;
use eframe::egui::{self, CursorIcon, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

/// The least a row takes.
const ROW_HEIGHT: f32 = 44.0;
/// Between the card's edge and a row's first and last thing.
const EDGE: f32 = 14.0;
/// The box of a logo or an icon, and the room between it and the words.
const MARK: f32 = 24.0;
const MARK_GAP: f32 = 12.0;
/// A provider's line mark inside its square.
const MARK_ICON: f32 = 16.0;
/// Between the words and what trails them.
const TRAILING_GAP: f32 = 12.0;
const CHEVRON: f32 = 12.0;
const PLATE_INSET: egui::Vec2 = vec2(6.0, 3.0);
const PLATE_RADIUS: f32 = 6.0;
/// Above and below the words of a row that has grown past its least height.
const TALL_PADDING: f32 = 8.0;
/// Between a name and what the step is for.
const LINE_GAP: f32 = 2.0;

/// One row of the card.
pub struct Row {
    pub step: StepKey,
    /// What trails the words: a cost chip, or what became of the step.
    pub label: &'static str,
    pub tone: Tone,
    /// Whether a click opens the step.
    pub opens: bool,
}

/// Draws the card and returns the step that was clicked. `ring` is whether the keyboard has been
/// used, so the focus ring shows only to someone using it.
pub fn list(ui: &mut Ui, id: Id, rows: &[Row], ring: bool) -> Option<StepKey> {
    let width = ui.available_width();
    let layouts: Vec<_> = rows.iter().map(|row| layout(ui, row, width)).collect();
    let heights: Vec<f32> = layouts.iter().map(|layout| layout.height).collect();
    let total = heights.iter().sum::<f32>() + rows.len().saturating_sub(1) as f32;
    let (card, _) = ui.allocate_exact_size(vec2(width, total), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(card, CARD_RADIUS, theme::card_fill(false));
    painter.rect_stroke(
        card,
        CARD_RADIUS,
        Stroke::new(1.0, theme::card_border(false)),
        StrokeKind::Inside,
    );
    let mut opened = None;
    let mut top = card.top();
    for (index, (row, layout)) in rows.iter().zip(layouts).enumerate() {
        let rect = Rect::from_min_size(pos2(card.left(), top), vec2(width, layout.height));
        if index > 0 {
            ui.painter().hline(
                (card.left() + EDGE)..=(card.right() - EDGE),
                top - 0.5,
                Stroke::new(1.0, theme::card_border(false)),
            );
        }
        if paint_row(ui, id, rect, row, layout, ring) {
            opened = Some(row.step);
        }
        top += rect.height() + 1.0;
    }
    opened
}

/// What a row's words come to at the width it has.
struct Layout {
    height: f32,
    title: std::sync::Arc<egui::Galley>,
    detail: std::sync::Arc<egui::Galley>,
}

/// What trails the words: the badge, and the chevron's column, which every row keeps whether it
/// opens or not so all the badges end at one edge.
fn trailing_width(ui: &Ui, row: &Row) -> f32 {
    status_badge_size(ui, row.label).x + TRAILING_GAP + CHEVRON
}

fn layout(ui: &Ui, row: &Row, width: f32) -> Layout {
    let room =
        (width - EDGE - MARK - MARK_GAP - TRAILING_GAP - trailing_width(ui, row) - EDGE).max(60.0);
    let title = kit::paragraph(
        ui,
        words::title(row.step),
        size::BODY,
        MEDIUM,
        theme::text_primary(),
        room,
    );
    let detail = kit::paragraph(
        ui,
        words::subtitle(row.step),
        size::CAPTION + 0.5,
        REGULAR,
        theme::text_secondary(),
        room,
    );
    let words = title.size().y + LINE_GAP + detail.size().y;
    Layout {
        height: ROW_HEIGHT.max(words + 2.0 * TALL_PADDING),
        title,
        detail,
    }
}

/// Draws one row; whether it was clicked.
fn paint_row(ui: &mut Ui, id: Id, rect: Rect, row: &Row, layout: Layout, ring: bool) -> bool {
    let sense = if row.opens {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id.with(row.step.key()), sense);
    let response = accessibility::label(response, words::title(row.step));
    let response = if row.opens {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };
    let plate = rect.shrink2(PLATE_INSET);
    let focused = response.has_focus();
    if row.opens && (response.hovered() || focused) {
        ui.painter().rect_filled(plate, PLATE_RADIUS, theme::ink(9));
    }
    if ring && focused {
        focus::paint_ring(ui.painter(), plate.shrink(2.0), PLATE_RADIUS);
    }

    let centre = rect.center().y;
    mark(
        ui,
        Rect::from_center_size(
            pos2(rect.left() + EDGE + MARK / 2.0, centre),
            vec2(MARK, MARK),
        ),
        row.step,
    );
    let left = rect.left() + EDGE + MARK + MARK_GAP;
    let words_height = layout.title.size().y + LINE_GAP + layout.detail.size().y;
    let top = centre - words_height / 2.0;
    let title_height = layout.title.size().y;
    ui.painter()
        .galley(pos2(left, top), layout.title, theme::text_primary());
    ui.painter().galley(
        pos2(left, top + title_height + LINE_GAP),
        layout.detail,
        theme::text_secondary(),
    );

    // The chevron's column is there on every row, drawn only where a click opens something.
    let mut right = rect.right() - EDGE;
    if row.opens {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(right - CHEVRON / 2.0, centre), vec2(CHEVRON, CHEVRON)),
            Icon::ChevronRight,
            theme::text_tertiary(),
        );
    }
    right -= CHEVRON + TRAILING_GAP;
    paint_status_badge(ui, right, centre, row.label, row.tone);
    row.opens && response.clicked()
}

/// The provider's line mark in a hairline square, or the step's icon bare.
fn mark(ui: &Ui, rect: Rect, step: StepKey) {
    if let Some(logo) = words::mark(step) {
        ui.painter().rect_stroke(
            rect,
            MARK * 0.26,
            Stroke::new(1.0, theme::card_border(false)),
            StrokeKind::Inside,
        );
        icons::paint(
            ui.painter(),
            Rect::from_center_size(rect.center(), vec2(MARK_ICON, MARK_ICON)),
            logo,
            theme::text_primary(),
        );
    } else {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(rect.center(), vec2(18.0, 18.0)),
            words::icon(step),
            theme::text_secondary(),
        );
    }
}
