//! A card that folds: a header with a mark, a name, a line about it, how it is doing and a
//! chevron, and under it what the header unfolds. The Brokers and Market Data pages are rows of
//! these.

use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::Tone;
use crate::ui::settings::brokers::fitted;
use crate::ui::{kit, theme};
use eframe::egui::{self, vec2};

/// The height of a card's header row.
const HEADER_HEIGHT: f32 = 36.0;
/// Under this much room beside the title, the header shows the state as a dot instead of a badge.
const COMPACT_ROOM: f32 = 240.0;

/// What a card's header says.
pub(in crate::ui) struct Header<'a> {
    pub name: &'a str,
    /// The line under the name.
    pub summary: &'a str,
    /// Marks beside the name.
    pub chips: &'a [&'a str],
    /// How it is doing, where there is something to say.
    pub badge: Option<(&'a str, Tone)>,
}

/// A brand's own mark in `tile`, with a hairline around it.
pub(in crate::ui) fn brand_mark(
    ui: &egui::Ui,
    source: degenview_market_core::DataSource,
    tile: egui::Rect,
) {
    kit::source_logo::paint(ui, source, tile);
    ui.painter().rect_stroke(
        tile,
        tile.width() * 0.22,
        egui::Stroke::new(1.0, theme::ink(14)),
        egui::StrokeKind::Inside,
    );
}

/// Draws the card: `mark` paints what is left of the name, and `body` is drawn under the header
/// while `open`. Returns the header's response, so a click on it can fold or unfold, and the
/// card's rectangle.
pub(in crate::ui) fn show(
    ui: &mut egui::Ui,
    head: &Header<'_>,
    open: bool,
    mark: impl FnOnce(&egui::Ui, egui::Rect),
    body: impl FnOnce(&mut egui::Ui),
) -> (egui::Response, egui::Rect) {
    let width = ui.available_width();
    let mut prepared = kit::card_frame(false).begin(ui);
    let inner = &mut prepared.content_ui;
    inner.set_width(width - 28.0 - 2.0);
    let response = header(inner, head, open, mark);
    if open {
        inner.add_space(12.0);
        kit::divider(inner);
        inner.add_space(14.0);
        body(inner);
    }
    prepared.frame = kit::card_frame(response.hovered());
    let card = prepared.end(ui).rect;
    (response, card)
}

/// The row that stays when the card is folded.
fn header(
    ui: &mut egui::Ui,
    head: &Header<'_>,
    open: bool,
    mark: impl FnOnce(&egui::Ui, egui::Rect),
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), HEADER_HEIGHT),
        egui::Sense::click(),
    );
    let response = crate::ui::accessibility::label(
        response,
        if open {
            tr!("{name}, expanded", name = head.name)
        } else {
            tr!("{name}, collapsed", name = head.name)
        },
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand);

    let tile = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - 15.0),
        vec2(30.0, 30.0),
    );
    mark(ui, tile);
    let chevron = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 8.0, rect.center().y),
        vec2(16.0, 16.0),
    );
    icons::paint(
        ui.painter(),
        chevron,
        if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        theme::text_secondary(),
    );

    let left = tile.right() + 12.0;
    let right = chevron.left() - 10.0;
    // A narrow page gives the words the room and leaves the state to a dot.
    let compact = right - left < COMPACT_ROOM;
    let state_left = match head.badge {
        Some((_, tone)) if compact => {
            let dot = egui::pos2(right - 4.0, rect.center().y);
            ui.painter().circle_filled(dot, 4.0, tone.dot());
            right - 8.0
        }
        Some((label, tone)) => {
            kit::paint_status_badge(ui, right, rect.center().y, label, tone).left()
        }
        None => right,
    };
    let chips: Vec<_> = head
        .chips
        .iter()
        .map(|text| {
            kit::galley(
                ui,
                text,
                kit::size::CAPTION,
                kit::SEMIBOLD,
                theme::text_secondary(),
                f32::INFINITY,
            )
        })
        .collect();
    let chip_room: f32 = chips.iter().map(|chip| chip.size().x + 14.0 + 8.0).sum();
    let room = state_left - 12.0 - left;
    let name = fitted(
        ui,
        head.name,
        kit::size::HEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
        room - chip_room,
    );
    let summary = fitted(
        ui,
        head.summary,
        kit::size::SUBHEADLINE,
        kit::REGULAR,
        theme::text_secondary(),
        room,
    );
    let top = rect.center().y - (name.size().y + 2.0 + summary.size().y) / 2.0;
    let name_height = name.size().y;
    let name_width = name.size().x;
    ui.painter()
        .galley(egui::pos2(left, top), name, theme::text_primary());
    let mut chip_left = left + name_width + 8.0;
    for chip in chips {
        let pill = egui::Rect::from_min_size(
            egui::pos2(chip_left, top + name_height / 2.0 - 8.0),
            vec2(chip.size().x + 14.0, 16.0),
        );
        chip_left = pill.right() + 8.0;
        ui.painter().rect_filled(pill, 8.0, theme::ink(10));
        ui.painter().galley(
            egui::pos2(pill.left() + 7.0, pill.center().y - chip.size().y / 2.0),
            chip,
            theme::text_secondary(),
        );
    }
    ui.painter().galley(
        egui::pos2(left, top + name_height + 2.0),
        summary,
        theme::text_secondary(),
    );
    response
}
