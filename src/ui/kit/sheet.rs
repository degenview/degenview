//! Shared shell for the compact macOS sheets used throughout the app.

use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, focus, popover, size};
use crate::ui::theme;
use eframe::egui::{self, Color32, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};

pub const INSET: i8 = 24;

pub fn show<R>(ctx: &egui::Context, id: Id, width: f32, body: impl FnOnce(&mut Ui) -> R) -> R {
    show_dismissable(ctx, id, width, body).0
}

/// `show`, also saying whether Esc asked to put the sheet away. The press is not the sheet's while
/// a menu or popover of its own is open, a field of it is being typed into, or another sheet lies
/// over it.
pub fn show_escapable<R>(
    ctx: &egui::Context,
    id: Id,
    width: f32,
    body: impl FnOnce(&mut Ui) -> R,
) -> (R, bool) {
    let (inner, escaped, _) = escapable(ctx, id, width, egui::Modal::default_area(id), body);
    (inner, escaped)
}

/// How the user asked to put a sheet away.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dismiss {
    Escape,
    ClickOutside,
}

/// A sheet that Esc and a click on the dimmed area around it both ask to put away, each on the
/// terms of [`show_escapable`] and [`show_dismissable`]. For one whose height changes while it is
/// used: its top stays where a sheet `tallest` high would be centred, so it grows downwards and
/// nothing moves under the pointer.
pub fn show_dismissable_from_top<R>(
    ctx: &egui::Context,
    id: Id,
    width: f32,
    tallest: f32,
    body: impl FnOnce(&mut Ui) -> R,
) -> (R, Option<Dismiss>) {
    let top = ((ctx.content_rect().height() - tallest) / 2.0).max(8.0);
    let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, top));
    let (inner, escaped, outside) = escapable(ctx, id, width, area, body);
    let asked = match (escaped, outside) {
        (true, _) => Some(Dismiss::Escape),
        (false, true) => Some(Dismiss::ClickOutside),
        (false, false) => None,
    };
    (inner, asked)
}

fn escapable<R>(
    ctx: &egui::Context,
    id: Id,
    width: f32,
    area: egui::Area,
    body: impl FnOnce(&mut Ui) -> R,
) -> (R, bool, bool) {
    // All of this as the press found it: drawing the body closes what Esc closes.
    let popover = popover::is_open(ctx);
    let typing = focus::was_typing(ctx, id);
    let shown = modal(ctx, id, width, area, body);
    focus::note_typing(ctx, id);
    let escaped = shown.is_top_modal
        && !shown.any_popup_open
        && !popover
        && !typing
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let outside = shown.backdrop_response.clicked() && !shown.any_popup_open;
    (shown.inner, escaped, outside)
}

/// `show`, also saying whether the dimmed area around the sheet was clicked. A click that only
/// closed a pop-up menu does not count.
pub fn show_dismissable<R>(
    ctx: &egui::Context,
    id: Id,
    width: f32,
    body: impl FnOnce(&mut Ui) -> R,
) -> (R, bool) {
    let shown = modal(ctx, id, width, egui::Modal::default_area(id), body);
    let outside = shown.backdrop_response.clicked() && !shown.any_popup_open;
    (shown.inner, outside)
}

/// `id` as the window drawing now holds it. Every window draws with one egui context, which keys
/// widget state (scroll positions among it) by id alone: the same ids in two windows share it, and
/// the shorter of two lists then holds the longer one short of its end.
pub fn window_id(ctx: &egui::Context, id: Id) -> Id {
    id.with(ctx.viewport_id())
}

/// Runs a sheet's `body` under ids of this window's own (see [`window_id`]). The sheet keeps its
/// own id, which callers know it by.
pub fn per_window<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let window = ui.ctx().viewport_id();
    ui.push_id(window, body).inner
}

fn modal<R>(
    ctx: &egui::Context,
    id: Id,
    width: f32,
    area: egui::Area,
    body: impl FnOnce(&mut Ui) -> R,
) -> egui::ModalResponse<R> {
    egui::Modal::new(id)
        .area(area)
        .backdrop_color(Color32::from_black_alpha(110))
        .frame(
            egui::Frame::new()
                .fill(theme::floating())
                .corner_radius(12.0)
                .stroke(Stroke::new(1.0, theme::ink(22)))
                .inner_margin(egui::Margin::ZERO)
                .shadow(egui::Shadow {
                    offset: [0, 12],
                    blur: 40,
                    spread: 0,
                    color: Color32::from_black_alpha(130),
                }),
        )
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            per_window(ui, body)
        })
}

pub fn header(ui: &mut Ui, icon: Icon, title: &str, subtitle: &str, tint: Color32) {
    header_with(ui, title, subtitle, |ui| {
        let (badge, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
        ui.painter()
            .rect_filled(badge, 12.0, theme::with_alpha(tint, 0.14));
        icons::paint(
            ui.painter(),
            Rect::from_center_size(badge.center(), Vec2::splat(20.0)),
            icon,
            tint,
        );
    });
}

/// `SheetHeader` with any badge: `badge` paints a 46-point square, then the title and a
/// one-line description (none when it is empty) follow it.
pub fn header_with(ui: &mut Ui, title: &str, subtitle: &str, badge: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        badge(ui);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(kit::text(
                title,
                size::TITLE2 + 1.0,
                SEMIBOLD,
                theme::text_primary(),
            ));
            if !subtitle.is_empty() {
                ui.add(
                    egui::Label::new(kit::text(
                        subtitle,
                        size::SUBHEADLINE + 1.0,
                        REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
            }
        });
    });
}

/// `header_with` for a scene picture (`kit::art`): the picture's `size` box, the title and the
/// description centred on its height, the way a Settings page's header is; both wrap, and the row is
/// as tall as the picture or the words, whichever is more. `paint` draws
/// into the box, which starts `lead` points left of the sheet's inset so the picture's card lines
/// up with the body's left edge.
pub fn header_picture(
    ui: &mut Ui,
    size: Vec2,
    lead: f32,
    title: &str,
    subtitle: &str,
    paint: impl FnOnce(&Ui, Rect),
) {
    // The words wrap beside the picture and the row grows with them, so a language that writes the
    // title longer than English still shows all of it.
    let offset = size.x - lead + 14.0;
    let width = ui.available_width() - offset;
    let title = kit::paragraph(
        ui,
        title,
        size::TITLE2 + 1.0,
        SEMIBOLD,
        theme::text_primary(),
        width,
    );
    let detail = kit::paragraph(
        ui,
        subtitle,
        size::SUBHEADLINE + 1.0,
        REGULAR,
        theme::text_secondary(),
        width,
    );
    let gap = 3.0;
    let text_height = title.size().y + gap + detail.size().y;
    let (row, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), size.y.max(text_height)),
        Sense::hover(),
    );
    paint(
        ui,
        Rect::from_min_size(row.min - Vec2::new(lead, 0.0), size),
    );
    let left = row.min.x + offset;
    let top = row.center().y - (title.size().y + gap + detail.size().y) / 2.0;
    let title_height = title.size().y;
    ui.painter()
        .galley(Pos2::new(left, top), title, theme::text_primary());
    ui.painter().galley(
        Pos2::new(left, top + title_height + gap),
        detail,
        theme::text_secondary(),
    );
}

pub fn inset<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(INSET, 0))
        .show(ui, body)
        .inner
}

/// The hairline and the button row, right to left. The row sits in a `horizontal` so it takes
/// its own height only; a bare right-to-left layout claims all remaining height and the sheet
/// grows every frame.
pub fn footer(ui: &mut Ui, buttons: impl FnOnce(&mut Ui)) {
    footer_split(ui, |_| {}, buttons);
}

/// `footer` with a button on the leading edge too: the macOS save sheet keeps its "Don’t Save"
/// there, away from the two answers that keep the work.
pub fn footer_split(ui: &mut Ui, leading: impl FnOnce(&mut Ui), trailing: impl FnOnce(&mut Ui)) {
    ui.separator();
    inset(ui, |ui| {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            leading(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                trailing(ui);
            });
        });
        ui.add_space(14.0);
    });
}

#[cfg(test)]
mod tests {
    /// The ids a sheet's body hands out in the window `viewport`.
    fn body_id(ctx: &egui::Context, viewport: egui::ViewportId) -> Id {
        let raw = egui::RawInput {
            viewport_id: viewport,
            viewports: std::iter::once((viewport, egui::ViewportInfo::default())).collect(),
            ..Default::default()
        };
        let mut found = Id::NULL;
        let mut output = ctx.run_ui(raw, |ui| {
            super::show(ui.ctx(), Id::unique("a-sheet"), 300.0, |ui| {
                found = ui.make_persistent_id("list");
            });
        });
        output.textures_delta.clear();
        found
    }

    #[test]
    fn a_sheet_open_in_two_windows_shares_no_widget_state() {
        let ctx = egui::Context::default();
        let second = egui::ViewportId::from_hash_of("another window");
        let first = body_id(&ctx, egui::ViewportId::ROOT);
        assert_ne!(first, body_id(&ctx, second));
        assert_eq!(first, body_id(&ctx, egui::ViewportId::ROOT));
    }

    use super::*;

    const SHEET: &str = "escapable";

    /// One frame with the sheet up; whether it was asked to go.
    fn frame(ctx: &egui::Context, escape: bool, mut body: impl FnMut(&mut Ui)) -> bool {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0))),
            events: escape
                .then_some(egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let mut escaped = false;
        let mut output = ctx.run_ui(input, |ui| {
            escaped |= show_escapable(ui.ctx(), Id::unique(SHEET), 200.0, &mut body).1;
        });
        output.textures_delta.clear();
        escaped
    }

    #[test]
    fn esc_closes_the_sheets_own_menu_before_the_sheet() {
        let ctx = egui::Context::default();
        let mut open = true;
        let mut body = |ui: &mut Ui| {
            let button = ui.button("Choices");
            if std::mem::take(&mut open) {
                egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&button));
            }
            egui::Popup::menu(&button).show(|ui| ui.label("One"));
        };
        frame(&ctx, false, &mut body);
        frame(&ctx, false, &mut body);
        assert!(egui::Popup::is_any_open(&ctx));
        assert!(!frame(&ctx, true, &mut body), "the menu takes it");
        assert!(!egui::Popup::is_any_open(&ctx));
        frame(&ctx, false, &mut body);
        assert!(frame(&ctx, true, &mut body));
    }

    #[test]
    fn esc_ends_typing_before_it_closes_the_sheet() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        let mut focus = true;
        let mut body = |ui: &mut Ui| {
            let field = ui.text_edit_singleline(&mut text);
            if std::mem::take(&mut focus) {
                field.request_focus();
            }
        };
        for _ in 0..3 {
            frame(&ctx, false, &mut body);
        }
        assert!(!frame(&ctx, true, &mut body), "typing takes it");
        frame(&ctx, false, &mut body);
        assert!(frame(&ctx, true, &mut body));
    }
}
