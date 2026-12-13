//! The picker's header (what it is, and the button that opens the sidebar) and its footer (the
//! keys that work).

use crate::i18n::tr;
use crate::ui::icons::Icon;
use crate::ui::kit::hints::{Hint, hint_row, hints_width};
use crate::ui::kit::{self, HEADING_INSET, REGULAR, SEMIBOLD, galley, size};
use crate::ui::theme;
use eframe::egui::{self, Sense, Ui, pos2, vec2};

const HEADER_HEIGHT: f32 = 52.0;
const FOOTER_HEIGHT: f32 = 32.0;
const FOOTER_TEXT: f32 = size::SUBHEADLINE;

/// Whether the Customize button was clicked.
pub(super) fn header(ui: &mut Ui, customize: bool) -> bool {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEADER_HEIGHT), Sense::hover());
    let row = rect.shrink2(vec2(HEADING_INSET, 0.0));
    let mut buttons = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let (icon, label) = if customize {
        (Icon::Check, tr!("Done"))
    } else {
        (Icon::Pencil, tr!("Customize"))
    };
    let button = kit::push_button(&mut buttons, Some(icon), label, true);
    let width = button.rect.left() - row.left() - 12.0;
    let title = galley(
        ui,
        tr!("Timeframes"),
        size::HEADLINE,
        SEMIBOLD,
        theme::text_primary(),
        width,
    );
    let hint = galley(
        ui,
        tr!("Star one to put it on the toolbar"),
        size::CAPTION,
        REGULAR,
        theme::text_secondary(),
        width,
    );
    let top = rect.center().y - (title.size().y + 2.0 + hint.size().y) / 2.0;
    let below = top + title.size().y + 2.0;
    ui.painter()
        .galley(pos2(row.left(), top), title, theme::text_primary());
    ui.painter()
        .galley(pos2(row.left(), below), hint, theme::text_secondary());
    button.clicked()
}

fn hints() -> Vec<Hint<'static>> {
    vec![
        Hint::new(&["\u{21b5}"], tr!("chart it")),
        Hint::new(&["\u{21e7}", "\u{21b5}"], tr!("chart and add")),
        Hint::new(&["\u{2191}", "\u{2193}"], tr!("move")),
    ]
}

/// What the footer's key hints need.
pub(super) fn footer_width(ui: &Ui) -> f32 {
    2.0 * HEADING_INSET + hints_width(ui, &hints(), FOOTER_TEXT)
}

/// The keys that work, `width` wide: the footer keeps its place when the sidebar opens beside it.
pub(super) fn footer(ui: &mut Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, FOOTER_HEIGHT), Sense::hover());
    let row = rect.with_min_x(rect.left() + HEADING_INSET);
    hint_row(ui, row, hints(), FOOTER_TEXT, &[tr!("move")]);
}

/// A hairline across the picker, as far in as the chips are.
pub(super) fn separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    ui.painter().hline(
        rect.shrink2(vec2(HEADING_INSET, 0.0)).x_range(),
        rect.center().y,
        egui::Stroke::new(1.0, kit::hairline()),
    );
}
