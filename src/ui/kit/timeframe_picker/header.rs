//! The picker's header (what it is, and the button that opens the sidebar) and its footer (the
//! current timeframe with its star, and the keys that work).

use super::TimeframePick;
use crate::i18n::tr;
use crate::store::timeframe_picker::TimeframeEdit;
use crate::ui::icons::Icon;
use crate::ui::kit::hints::{Hint, hint_row, hints_width};
use crate::ui::kit::{self, HEADING_INSET, REGULAR, SEMIBOLD, galley, size};
use crate::ui::theme;
use degenview_market_core::Timeframe;
use eframe::egui::{self, Rect, Sense, Ui, Vec2, pos2, vec2};

const HEADER_HEIGHT: f32 = 46.0;
const FOOTER_HEIGHT: f32 = 32.0;
const FOOTER_TEXT: f32 = size::SUBHEADLINE;
const STAR_TARGET: f32 = 22.0;
/// Between the footer's current timeframe and its key hints.
const FOOTER_GAP: f32 = 24.0;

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

fn current_text(current: Timeframe) -> String {
    tr!("Selected: {timeframe}", timeframe = current)
}

/// What the footer needs side by side.
pub(super) fn footer_width(ui: &Ui, current: Timeframe) -> f32 {
    let text = galley(
        ui,
        &current_text(current),
        FOOTER_TEXT,
        SEMIBOLD,
        theme::text_primary(),
        f32::INFINITY,
    );
    2.0 * HEADING_INSET
        + text.size().x
        + STAR_TARGET
        + FOOTER_GAP
        + hints_width(ui, &hints(), FOOTER_TEXT)
}

/// The current timeframe and its star, then the keys at the right.
pub(super) fn footer(ui: &mut Ui, current: Timeframe, favorite: bool) -> Option<TimeframePick> {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), FOOTER_HEIGHT), Sense::hover());
    let text = galley(
        ui,
        &current_text(current),
        FOOTER_TEXT,
        SEMIBOLD,
        theme::text_primary(),
        f32::INFINITY,
    );
    let left = rect.left() + HEADING_INSET;
    let after = left + text.size().x + 4.0;
    ui.painter().galley(
        pos2(left, rect.center().y - text.size().y / 2.0),
        text,
        theme::text_primary(),
    );
    let target = Rect::from_center_size(
        pos2(after + STAR_TARGET / 2.0, rect.center().y),
        Vec2::splat(STAR_TARGET),
    );
    let star = kit::star_button(
        ui,
        target,
        response.id.with("current-star"),
        tr!("current timeframe"),
        favorite,
    );
    kit::paint_star(ui, &star, favorite, true, None, 13.0);
    let keys = hints_width(ui, &hints(), FOOTER_TEXT);
    let row = rect.with_min_x((rect.right() - HEADING_INSET - keys).max(target.right() + 8.0));
    hint_row(ui, row, hints(), FOOTER_TEXT, &[tr!("move")]);
    star.clicked()
        .then_some(TimeframePick::Edit(TimeframeEdit::ToggleFavorite(current)))
}
