//! A row that folds and unfolds what lies under it: a chevron, a title, a detail beside it and small
//! notes at the right edge. Flat and gray like every list in the app; the row is one target for the
//! mouse and the keyboard (Tab to reach it, Return or Space to toggle). What it folds is up to the
//! caller, so the same row heads a group in a sheet or a section of a page.

use crate::i18n::tr;
use crate::ui::accessibility;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, focus, size};
use crate::ui::theme;
use eframe::egui::{self, CursorIcon, Id, Rect, Response, Sense, Ui, WidgetType, vec2};

/// How tall a row is.
pub const ROW_HEIGHT: f32 = 40.0;
/// Between the row's edge and its chevron, and between its last note and the edge.
const EDGE: f32 = 14.0;
/// The chevron's box; the title starts one gap after it.
const CHEVRON: f32 = 16.0;
const GAP: f32 = 8.0;
/// Between two notes, and between the title's end and the first thing after it.
const NOTE_GAP: f32 = 12.0;
/// How far the hover plate and the focus ring sit inside the row, so they stay clear of the rounded
/// corners of a card the rows are in.
const PLATE_INSET: egui::Vec2 = vec2(6.0, 3.0);
const PLATE_RADIUS: f32 = 6.0;

/// Where the text of what the row folds should start so it lines up with the row's title.
pub const BODY_INDENT: f32 = EDGE + CHEVRON + GAP;

/// The row, `open` or not: `title`, then `detail` when there is room, and `notes` at the right, the
/// first to go when the row is too narrow. `ring` is whether the keyboard has been used, so the
/// focus ring shows only to someone who is using it. A click, Return or Space on the row is
/// `clicked()` on the response; the caller flips what it keeps.
pub fn row(
    ui: &mut Ui,
    id: Id,
    open: bool,
    title: &str,
    detail: &str,
    notes: &[String],
    ring: bool,
) -> Response {
    let announced = if open {
        tr!("{name}, expanded", name = title)
    } else {
        tr!("{name}, collapsed", name = title)
    };
    paint(
        ui,
        id,
        open,
        title,
        detail,
        notes,
        ring,
        announced,
        WidgetType::CollapsingHeader,
    )
}

/// [`row`] for one that goes somewhere instead of folding: the same chevron, title and detail, and
/// a screen reader is told it is a button, since there is nothing under it to unfold.
pub fn link_row(ui: &mut Ui, id: Id, title: &str, detail: &str, ring: bool) -> Response {
    paint(
        ui,
        id,
        false,
        title,
        detail,
        &[],
        ring,
        title.to_owned(),
        WidgetType::Button,
    )
}

/// The row itself: [`row`] and [`link_row`] differ in the chevron's state and in what a screen
/// reader is told.
#[allow(clippy::too_many_arguments)]
fn paint(
    ui: &mut Ui,
    id: Id,
    open: bool,
    title: &str,
    detail: &str,
    notes: &[String],
    ring: bool,
    announced: String,
    role: WidgetType,
) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    let response = ui.interact(rect, id, Sense::click());
    let response = accessibility::selected_as(response, role, announced, open)
        .on_hover_cursor(CursorIcon::PointingHand);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }

    let plate = rect.shrink2(PLATE_INSET);
    let painter = ui.painter();
    if response.hovered() || response.has_focus() {
        painter.rect_filled(plate, PLATE_RADIUS, theme::ink(9));
    }
    if ring && response.has_focus() {
        focus::paint_ring(painter, plate.shrink(2.0), PLATE_RADIUS);
    }
    icons::paint(
        painter,
        Rect::from_center_size(
            egui::pos2(rect.left() + EDGE + CHEVRON / 2.0, rect.center().y),
            vec2(CHEVRON, CHEVRON),
        ),
        if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        theme::text_secondary(),
    );

    let left = rect.left() + BODY_INDENT;
    let right = rect.right() - EDGE;
    let paint = |at: f32, text: &str, size: f32, weight: f32, color| {
        let galley = kit::galley(ui, text, size, weight, color, f32::INFINITY);
        let width = galley.size().x;
        ui.painter().galley(
            egui::pos2(at, rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        width
    };
    let measure = |text: &str, size: f32, weight: f32| {
        kit::galley(ui, text, size, weight, theme::text_primary(), f32::INFINITY)
            .size()
            .x
    };

    // The notes keep their room before the detail, and give way before the title does.
    let title_width = measure(title, size::BODY, SEMIBOLD);
    let note_widths: Vec<f32> = notes
        .iter()
        .map(|note| measure(note, size::SUBHEADLINE, REGULAR))
        .collect();
    let notes_width =
        note_widths.iter().sum::<f32>() + NOTE_GAP * note_widths.len().saturating_sub(1) as f32;
    let detail_width = measure(detail, size::SUBHEADLINE, REGULAR);
    let room = right - left;
    let show_notes = !notes.is_empty() && title_width + NOTE_GAP + notes_width <= room;
    let after_title = title_width + GAP + detail_width;
    let show_detail = !detail.is_empty()
        && after_title
            + if show_notes {
                NOTE_GAP + notes_width
            } else {
                0.0
            }
            <= room;

    let title_color = theme::text_primary();
    let title_room = if show_notes {
        room - NOTE_GAP - notes_width
    } else {
        room
    };
    let galley = kit::galley(ui, title, size::BODY, SEMIBOLD, title_color, title_room);
    ui.painter().galley(
        egui::pos2(left, rect.center().y - galley.size().y / 2.0),
        galley,
        title_color,
    );
    if show_detail {
        paint(
            left + title_width + GAP,
            detail,
            size::SUBHEADLINE,
            REGULAR,
            theme::text_secondary(),
        );
    }
    if show_notes {
        let mut at = right - notes_width;
        for (note, width) in notes.iter().zip(note_widths) {
            paint(
                at,
                note,
                size::SUBHEADLINE,
                REGULAR,
                theme::text_secondary(),
            );
            at += width + NOTE_GAP;
        }
    }
    response
}
