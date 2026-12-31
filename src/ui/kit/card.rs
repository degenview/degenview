//! Cards: the flat frame, the bare badge, the inset well and the hairline between rows; and a
//! docked panel's header row.

use super::{SEMIBOLD, hairline, size, text};
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use eframe::egui::{
    self, Align, Color32, Id, Layout, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, vec2,
};

/// Corner radius of a settings card.
pub const CARD_RADIUS: f32 = 10.0;

/// The frame of a settings card: flat, a faint fill and a hairline, no highlight or shadow.
/// `hovered` lifts the fill and the hairline.
pub fn card_frame(hovered: bool) -> egui::Frame {
    egui::Frame::new()
        .fill(theme::card_fill(hovered))
        .stroke(Stroke::new(1.0, theme::card_border(hovered)))
        .corner_radius(CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(14, 12))
}

/// The icon at the left of a settings card: plain and neutral, with no tile, disc or circle
/// behind it, so colour is kept for the switch and the selected states.
pub fn paint_card_badge(ui: &Ui, badge: Rect, icon: Icon) {
    icons::paint(
        ui.painter(),
        Rect::from_center_size(badge.center(), Vec2::splat(18.0)),
        icon,
        theme::text_secondary(),
    );
}

/// A card that is one switch: a bare icon, a title and a line of detail, and the switch at the
/// right. A click anywhere on the card flips `is_on`, except on the switch, which handles its own.
/// `highlight` brightens the detail for a choice that is doing something now. The one look of an
/// alert editor's "Sound alert" and its "Send to webhooks".
pub fn toggle_card(
    ui: &mut Ui,
    id: Id,
    icon: Icon,
    title: &str,
    detail: &str,
    highlight: bool,
    is_on: &mut bool,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
    let response = ui
        .interact(rect, id.with("card"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        12.0,
        theme::quaternary(if response.hovered() { 0.45 } else { 0.3 }),
    );
    painter.rect_stroke(rect, 12.0, Stroke::new(1.0, hairline()), StrokeKind::Inside);
    let badge = Rect::from_min_size(
        egui::pos2(rect.left() + 12.0, rect.center().y - 15.0),
        Vec2::splat(30.0),
    );
    // Bare, no tile: an icon stands alone, coloured only to show whether the switch is on.
    icons::paint(
        painter,
        Rect::from_center_size(badge.center(), Vec2::splat(18.0)),
        icon,
        if *is_on {
            theme::text_primary()
        } else {
            theme::text_secondary()
        },
    );
    let left = badge.right() + 12.0;
    let title_galley = super::galley(
        ui,
        title,
        super::size::SUBHEADLINE + 1.0,
        super::SEMIBOLD,
        theme::text_primary(),
        rect.width(),
    );
    let detail_galley = super::galley(
        ui,
        detail,
        super::size::CAPTION + 0.5,
        super::REGULAR,
        if highlight {
            theme::text_primary()
        } else {
            theme::text_secondary()
        },
        rect.right() - 60.0 - left,
    );
    let top = rect.center().y - (title_galley.size().y + 2.0 + detail_galley.size().y) / 2.0;
    let title_height = title_galley.size().y;
    ui.painter()
        .galley(egui::pos2(left, top), title_galley, theme::text_primary());
    ui.painter().galley(
        egui::pos2(left, top + title_height + 2.0),
        detail_galley,
        theme::text_secondary(),
    );
    let switch = Rect::from_min_size(
        egui::pos2(rect.right() - 12.0 - 32.0, rect.center().y - 9.0),
        vec2(32.0, 18.0),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(switch));
    let flipped = super::switch(&mut child, is_on, title).clicked();
    if response.clicked() && !flipped {
        *is_on = !*is_on;
    }
}

/// The header row of a [`folding_toggle_card`]: as tall as a [`toggle_card`], so the two stack.
const FOLDING_HEADER_HEIGHT: f32 = 50.0;
/// Between the edge of a [`folding_toggle_card`] and its icon, its options and its switch.
const FOLDING_EDGE: f32 = 12.0;
/// Above and below the options of a [`folding_toggle_card`], inside the card.
const FOLDING_BODY_PAD: f32 = 14.0;

/// The frame of a [`folding_toggle_card`]: the fill and hairline of a [`toggle_card`], brighter
/// while the header is hovered, so a folding card and a plain one stack as a pair.
fn folding_frame(hovered: bool) -> egui::Frame {
    egui::Frame::new()
        .fill(theme::quaternary(if hovered { 0.45 } else { 0.3 }))
        .stroke(Stroke::new(1.0, hairline()))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::symmetric(FOLDING_EDGE as i8, 0))
}

/// A card with a switch and a body that folds: the header is a [`toggle_card`] (a bare icon, a
/// title, a line of detail and the switch) with a chevron after the switch, as a broker's card in
/// Settings has; under a hairline come the options `body` draws, only while the switch is on and the
/// card is `open`.
///
/// A click on the header folds or unfolds it, and on a card that is off turns it on and unfolds it
/// (there is nothing to fold while it is off). Flipping the switch on unfolds the card too, so the
/// options it has just made available are in sight.
#[allow(clippy::too_many_arguments)]
pub fn folding_toggle_card(
    ui: &mut Ui,
    id: Id,
    icon: Icon,
    title: &str,
    detail: &str,
    is_on: &mut bool,
    open: &mut bool,
    body: impl FnOnce(&mut Ui),
) {
    let width = ui.available_width();
    let mut prepared = folding_frame(false).begin(ui);
    let inner = &mut prepared.content_ui;
    inner.set_width(width - 2.0 * FOLDING_EDGE - 2.0);
    let (rect, _) = inner.allocate_exact_size(
        vec2(inner.available_width(), FOLDING_HEADER_HEIGHT),
        Sense::hover(),
    );
    let head = inner
        .interact(rect, id.with("head"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let shown_open = *is_on && *open;
    let head = crate::ui::accessibility::label(
        head,
        if shown_open {
            crate::i18n::tr!("{name}, expanded", name = title)
        } else {
            crate::i18n::tr!("{name}, collapsed", name = title)
        },
    );

    let badge = Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - 15.0),
        Vec2::splat(30.0),
    );
    icons::paint(
        inner.painter(),
        Rect::from_center_size(badge.center(), Vec2::splat(18.0)),
        icon,
        if *is_on {
            theme::text_primary()
        } else {
            theme::text_secondary()
        },
    );
    let chevron = Rect::from_center_size(
        egui::pos2(rect.right() - 8.0, rect.center().y),
        Vec2::splat(16.0),
    );
    icons::paint(
        inner.painter(),
        chevron,
        if shown_open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        theme::text_secondary(),
    );
    let switch = Rect::from_min_size(
        egui::pos2(chevron.left() - 12.0 - 32.0, rect.center().y - 9.0),
        vec2(32.0, 18.0),
    );
    // The frame's hairline sits outside the content here and inside a `toggle_card`'s rect.
    let left = badge.right() + 11.0;
    let title_galley = super::galley(
        inner,
        title,
        super::size::SUBHEADLINE + 1.0,
        super::SEMIBOLD,
        theme::text_primary(),
        switch.left() - 12.0 - left,
    );
    let detail_galley = super::galley(
        inner,
        detail,
        super::size::CAPTION + 0.5,
        super::REGULAR,
        theme::text_secondary(),
        switch.left() - 12.0 - left,
    );
    let top = rect.center().y - (title_galley.size().y + 2.0 + detail_galley.size().y) / 2.0;
    let title_height = title_galley.size().y;
    inner
        .painter()
        .galley(egui::pos2(left, top), title_galley, theme::text_primary());
    inner.painter().galley(
        egui::pos2(left, top + title_height + 2.0),
        detail_galley,
        theme::text_secondary(),
    );
    let mut child = inner.new_child(egui::UiBuilder::new().max_rect(switch));
    let flipped = super::switch(&mut child, is_on, title).clicked();
    if flipped {
        *open = *is_on;
    } else if head.clicked() {
        if *is_on {
            *open = !*open;
        } else {
            *is_on = true;
            *open = true;
        }
    }
    if *is_on && *open {
        divider(inner);
        inner.add_space(FOLDING_BODY_PAD);
        body(inner);
        inner.add_space(FOLDING_BODY_PAD);
    }
    prepared.frame = folding_frame(head.hovered());
    prepared.end(ui);
}

/// An inset well in a card, for a preview or a sample to sit in: darker than the card, with a
/// hairline and a shadow along the top edge, as if the card were cut away there.
pub fn paint_well(ui: &Ui, rect: Rect, radius: f32) {
    let painter = ui.painter();
    painter.rect_filled(rect, radius, theme::well_fill());
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, theme::ink(10)),
        StrokeKind::Inside,
    );
    let inset = radius * 0.8;
    painter.hline(
        (rect.left() + inset)..=(rect.right() - inset),
        rect.top() + 1.0,
        Stroke::new(
            1.0,
            theme::pick(Color32::from_black_alpha(70), theme::ink(18)),
        ),
    );
}

/// A one-point hairline across the width: between a card's rows, under a pane's toolbar.
pub fn divider(ui: &mut Ui) {
    line_across(ui, hairline());
}

/// [`divider`] in the separator colour, between the bands of a docked panel.
pub fn panel_divider(ui: &mut Ui) {
    line_across(ui, theme::separator());
}

/// The space at the left of a docked panel's title.
const PANEL_PAD: f32 = 16.0;
const PANEL_HEADER_HEIGHT: f32 = 44.0;

/// A docked panel's header row: its title and what `detail` puts after it at the left, the close
/// button and what `trailing` puts before it at the right. The right side keeps its room; the left
/// takes what is left and is cut at its edge, however long the words are in the language in use.
/// Returns whether close was clicked.
pub fn panel_header(
    ui: &mut Ui,
    title: &str,
    close_tip: &str,
    trailing: impl FnOnce(&mut Ui),
    detail: impl FnOnce(&mut Ui),
) -> bool {
    let width = ui.available_width();
    let mut closed = false;
    ui.allocate_ui_with_layout(
        vec2(width, PANEL_HEADER_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            ui.add_space(PANEL_PAD - 4.0);
            let close = icons::button(ui, Icon::Xmark, 26.0, theme::text_secondary(), close_tip);
            closed = close.clicked();
            ui.add_space(4.0);
            trailing(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.shrink_clip_rect(ui.max_rect());
                ui.add_space(PANEL_PAD);
                let title = text(title, size::HEADLINE, SEMIBOLD, theme::text_primary());
                ui.add(egui::Label::new(title).truncate());
                detail(ui);
            });
        },
    );
    closed
}

fn line_across(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, color);
}
