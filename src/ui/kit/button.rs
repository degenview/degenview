//! Buttons: push, footer, sheet, large, tinted and destructive buttons, and hover-only icon
//! buttons.

use super::focus;
use super::loading::LoadingIndicator;
use super::{MEDIUM, RED, REGULAR, SEMIBOLD, galley, primary, size};
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use eframe::egui::{self, Color32, Id, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// The id of a button inside a widget of its own, such as a row's.
///
/// egui names a widget's tooltips `widget.with(0)`, `with(1)` and so on, and a bare number or
/// fieldless enum hashes like those: `widget.with(button)` is then the tooltip's own id, which
/// panics in a debug build once the widget has a tooltip. The tuple keeps the two apart.
pub fn child_button_id(widget: Id, button: impl std::hash::Hash + std::fmt::Debug) -> Id {
    widget.with(("button", button))
}

/// An icon button that is drawn only while `shown` (the row is hovered), like the hover actions
/// on a card; returns whether it was clicked.
pub fn hover_button(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    icon: Icon,
    tooltip: &str,
    shown: bool,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let response = crate::ui::accessibility::label(response, tooltip);
    if shown || response.hovered() {
        let painter = ui.painter();
        if response.hovered() && enabled {
            painter.rect_filled(
                rect,
                6.0,
                primary(if response.is_pointer_button_down_on() {
                    0.12
                } else {
                    0.07
                }),
            );
        }
        icons::paint(
            painter,
            Rect::from_center_size(rect.center(), Vec2::splat(12.0)),
            icon,
            if enabled {
                theme::text_secondary()
            } else {
                theme::text_tertiary()
            },
        );
    }
    if shown {
        response.on_hover_text(tooltip)
    } else {
        response
    }
}

/// How wide `push_button` is for `label`. A card or row that keeps room for the button asks this, so
/// the room follows the words in any language instead of a width tuned to English.
pub fn push_button_width(ui: &Ui, icon: Option<Icon>, label: &str) -> f32 {
    let text = galley(
        ui,
        label,
        size::BODY,
        REGULAR,
        Color32::PLACEHOLDER,
        f32::INFINITY,
    );
    push_width(text.size().x, icon.is_some())
}

/// What a leading icon takes of a push button: its 12 points and the gap to the label.
const ICON_ROOM: f32 = 17.0;

fn push_width(text: f32, icon: bool) -> f32 {
    text + if icon { ICON_ROOM } else { 0.0 } + 22.0
}

/// A bordered push button with an optional leading icon, at the regular control size.
pub fn push_button(ui: &mut Ui, icon: Option<Icon>, label: &str, enabled: bool) -> egui::Response {
    let color = if enabled {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    bordered(ui, icon, label, enabled, color, primary)
}

/// [`push_button`] with its label and bezel drawn in `ink`, for a button that stands on a
/// background that is not the app's, such as a chart's.
pub fn push_button_on(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    ink: Color32,
) -> egui::Response {
    let own = ink == theme::text_primary();
    bordered(ui, icon, label, true, ink, |opacity| {
        if own {
            primary(opacity)
        } else {
            theme::with_alpha(ink, opacity)
        }
    })
}

fn bordered(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    color: Color32,
    wash: impl Fn(f32) -> Color32,
) -> egui::Response {
    let label_galley = galley(ui, label, size::BODY, REGULAR, color, f32::INFINITY);
    let size = vec2(push_width(label_galley.size().x, icon.is_some()), 24.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let response = crate::ui::accessibility::label(response, label);
    let fill = wash(
        match (
            enabled,
            response.is_pointer_button_down_on(),
            response.hovered(),
        ) {
            (false, _, _) => 0.05,
            (true, true, _) => 0.2,
            (true, false, true) => 0.14,
            _ => 0.1,
        },
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, fill);
    painter.rect_stroke(rect, 6.0, Stroke::new(1.0, wash(0.06)), StrokeKind::Inside);
    let mut x = rect.left() + 11.0;
    if let Some(icon) = icon {
        icons::paint(
            painter,
            Rect::from_min_size(pos2(x, rect.center().y - 6.0), Vec2::splat(12.0)),
            icon,
            color,
        );
        x += ICON_ROOM;
    }
    painter.galley(
        pos2(x, rect.center().y - label_galley.size().y / 2.0),
        label_galley,
        color,
    );
    response
}

/// How a sheet-footer button looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FooterButton {
    /// Cancel and the like: a quiet bordered button.
    Secondary,
    /// The sheet's main action in the neutral grey: a heavier plate and a semibold label.
    Primary,
}

/// A sheet-footer button at the large control size (28 pt). `min_width` keeps a primary action
/// from shrinking to its label.
pub fn footer_button(
    ui: &mut Ui,
    label: &str,
    kind: FooterButton,
    enabled: bool,
    min_width: f32,
) -> egui::Response {
    let text_color = match (kind, enabled) {
        (FooterButton::Primary | FooterButton::Secondary, true) => theme::text_primary(),
        (FooterButton::Primary | FooterButton::Secondary, false) => theme::text_tertiary(),
    };
    let weight = match kind {
        FooterButton::Primary => SEMIBOLD,
        FooterButton::Secondary => REGULAR,
    };
    let text = galley(ui, label, size::BODY, weight, text_color, 400.0);
    let width = (text.size().x + 28.0).max(min_width);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), sense);
    let response = crate::ui::accessibility::label(response, label);
    let pressed = enabled && response.is_pointer_button_down_on();
    let hovered = enabled && response.hovered();
    let painter = ui.painter();
    match kind {
        FooterButton::Primary | FooterButton::Secondary => {
            let lift = if kind == FooterButton::Primary {
                0.06
            } else {
                0.0
            };
            let fill = primary(
                lift + match (enabled, pressed, hovered) {
                    (false, _, _) => 0.05,
                    (true, true, _) => 0.2,
                    (true, false, true) => 0.14,
                    _ => 0.1,
                },
            );
            painter.rect_filled(rect, 7.0, fill);
            painter.rect_stroke(
                rect,
                7.0,
                Stroke::new(1.0, primary(0.1)),
                StrokeKind::Inside,
            );
        }
    }
    painter.galley(
        pos2(
            rect.center().x - text.size().x / 2.0,
            rect.center().y - text.size().y / 2.0,
        ),
        text,
        Color32::PLACEHOLDER,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// How tall a sheet button is.
pub const SHEET_BUTTON_HEIGHT: f32 = 28.0;

/// A large sheet button: the prominent one is accent-filled, the other a quiet fill.
pub fn sheet_button(ui: &mut Ui, label: &str, prominent: bool, enabled: bool) -> egui::Response {
    sheet_button_in(ui, None, label, prominent, enabled, SHEET_BUTTON_HEIGHT)
}

/// A quiet `sheet_button` as tall as a segmented control, to sit on a line with one.
pub fn sheet_button_beside_segments(ui: &mut Ui, label: &str) -> egui::Response {
    sheet_button_in(ui, None, label, false, true, super::outline::HEIGHT)
}

/// `sheet_button` under an id the sheet can put the keyboard focus on (`kit::focus::start_on`).
/// `ring` draws the focus ring while the button has it, like a dialog's buttons.
pub fn sheet_button_focusable(
    ui: &mut Ui,
    id: Id,
    ring: bool,
    label: &str,
    prominent: bool,
    enabled: bool,
) -> egui::Response {
    sheet_button_in(
        ui,
        Some(Focusable { id, ring }),
        label,
        prominent,
        enabled,
        SHEET_BUTTON_HEIGHT,
    )
}

/// A sheet button the keyboard focus can be put on: its own id, and whether it draws the focus ring.
#[derive(Clone, Copy)]
struct Focusable {
    id: Id,
    ring: bool,
}

/// How wide `sheet_button` is for `label`, for a card that keeps room for it (see
/// [`push_button_width`]).
pub fn sheet_button_width(ui: &Ui, label: &str, prominent: bool) -> f32 {
    let text = galley(
        ui,
        label,
        size::BODY,
        if prominent { MEDIUM } else { REGULAR },
        Color32::PLACEHOLDER,
        f32::INFINITY,
    );
    sheet_width(text.size().x)
}

fn sheet_width(text: f32) -> f32 {
    (text + 32.0).max(76.0)
}

fn sheet_button_in(
    ui: &mut Ui,
    focusable: Option<Focusable>,
    label: &str,
    prominent: bool,
    enabled: bool,
    height: f32,
) -> egui::Response {
    let text = galley(
        ui,
        label,
        size::BODY,
        if prominent { MEDIUM } else { REGULAR },
        Color32::PLACEHOLDER,
        f32::INFINITY,
    );
    let width = sheet_width(text.size().x);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = match focusable {
        Some(Focusable { id, .. }) => {
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            (rect, ui.interact(rect, id, sense))
        }
        None => ui.allocate_exact_size(vec2(width, height), sense),
    };
    let response = crate::ui::accessibility::label(response, label);
    let pressed = response.is_pointer_button_down_on();
    let hovered = response.hovered() && enabled;
    let (fill, color) = match (prominent, enabled) {
        (true, true) => (
            primary(if pressed {
                0.26
            } else if hovered {
                0.2
            } else {
                0.16
            }),
            theme::text_primary(),
        ),
        (true, false) => (primary(0.06), primary(0.45)),
        (false, _) => (
            primary(if pressed {
                0.18
            } else if hovered {
                0.14
            } else {
                0.1
            }),
            theme::text_primary(),
        ),
    };
    ui.painter().rect_filled(rect, 7.0, fill);
    if focusable.is_some_and(|focusable| focusable.ring) && response.has_focus() {
        focus::paint_ring(ui.painter(), rect, 7.0);
    }
    ui.painter()
        .galley(rect.center() - text.size() / 2.0, text, color);
    response
}

/// The neutral partner of `tinted_button`: a quiet 32 pt button, for a sheet's Cancel.
pub fn large_button(ui: &mut Ui, label: &str) -> egui::Response {
    let text = galley(
        ui,
        label,
        size::BODY + 1.0,
        REGULAR,
        theme::text_primary(),
        f32::INFINITY,
    );
    let (rect, response) =
        ui.allocate_exact_size(vec2((text.size().x + 36.0).max(80.0), 32.0), Sense::click());
    let response = crate::ui::accessibility::label(response, label);
    let fill = primary(if response.is_pointer_button_down_on() {
        0.18
    } else if response.hovered() {
        0.14
    } else {
        0.1
    });
    ui.painter().rect_filled(rect, 8.0, fill);
    ui.painter().galley(
        pos2(
            rect.center().x - text.size().x / 2.0,
            rect.center().y - text.size().y / 2.0,
        ),
        text,
        theme::text_primary(),
    );
    response
}

/// `large_button`'s emphasised twin, for a sheet's primary action: the same 32 pt size on a
/// stronger neutral fill, so it reads as the default without any colour. Greyed when disabled.
pub fn large_prominent_button(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    min_width: f32,
) -> egui::Response {
    let color = if enabled {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    let text = galley(ui, label, size::BODY + 1.0, MEDIUM, color, f32::INFINITY);
    let (rect, response) = ui.allocate_exact_size(
        vec2((text.size().x + 36.0).max(min_width), 32.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let response = crate::ui::accessibility::label(response, label);
    let hovered = response.hovered() && enabled;
    let fill = primary(
        match (enabled, response.is_pointer_button_down_on(), hovered) {
            (false, _, _) => 0.05,
            (true, true, _) => 0.3,
            (true, false, true) => 0.24,
            _ => 0.2,
        },
    );
    ui.painter().rect_filled(rect, 8.0, fill);
    if enabled {
        ui.painter().rect_stroke(
            rect,
            8.0,
            Stroke::new(1.0, primary(0.12)),
            StrokeKind::Inside,
        );
    }
    ui.painter()
        .galley(rect.center() - text.size() / 2.0, text, color);
    response
}

/// A large (32 pt) button filled with `tint`: the order ticket's Buy / Sell. While `busy` a
/// spinner replaces the label's left margin and the button ignores clicks.
pub fn tinted_button(
    ui: &mut Ui,
    label: &str,
    tint: Color32,
    enabled: bool,
    busy: bool,
    min_width: f32,
) -> egui::Response {
    button_in_tint(
        ui,
        label,
        ButtonLook {
            tint,
            label: Color32::WHITE,
            height: 32.0,
            size: size::BODY + 1.0,
            radius: 8.0,
        },
        enabled,
        busy,
        min_width,
    )
}

/// The call to action of a sheet: [`tinted_button`], taller and larger, with the label colour
/// the caller chooses for the fill (dark on a light green).
pub fn cta_button(
    ui: &mut Ui,
    label: &str,
    tint: Color32,
    label_color: Color32,
    enabled: bool,
    busy: bool,
    min_width: f32,
) -> egui::Response {
    button_in_tint(
        ui,
        label,
        ButtonLook {
            tint,
            label: label_color,
            height: 40.0,
            size: size::BODY + 1.0,
            radius: 10.0,
        },
        enabled,
        busy,
        min_width,
    )
}

/// Between a button's label and the two edges of it, together.
const LABEL_PADDING: f32 = 36.0;

/// How wide [`neutral_button`] is with `label` and `min_width`, for a row that needs to know
/// whether its buttons fit before it draws them.
pub fn neutral_button_width(ui: &Ui, label: &str, min_width: f32) -> f32 {
    let text = galley(
        ui,
        label,
        size::BODY + 1.0,
        SEMIBOLD,
        theme::text_primary(),
        f32::INFINITY,
    );
    (text.size().x + LABEL_PADDING).max(min_width)
}

/// A 32 pt button in neutral colours, for the main actions of a window that has no accent. The
/// prominent one is a plate in the label colour with the window's colour for its text (near white
/// in the dark theme, near black in the light one); the other is a quiet fill. While `busy` a
/// small candle indicator leads the label and clicks are ignored; `enabled` false dims it.
pub fn neutral_button(
    ui: &mut Ui,
    label: &str,
    prominent: bool,
    enabled: bool,
    busy: bool,
    min_width: f32,
) -> egui::Response {
    let (tint, label_color) = if prominent {
        (theme::text_primary(), theme::on_primary())
    } else {
        (primary(0.12), theme::text_primary())
    };
    button_in_tint(
        ui,
        label,
        ButtonLook {
            tint,
            label: label_color,
            height: 32.0,
            size: size::BODY + 1.0,
            radius: 8.0,
        },
        enabled && !busy,
        busy,
        min_width,
    )
}

struct ButtonLook {
    tint: Color32,
    /// The label's colour while the button can be pressed.
    label: Color32,
    height: f32,
    size: f32,
    radius: f32,
}

fn button_in_tint(
    ui: &mut Ui,
    label: &str,
    look: ButtonLook,
    enabled: bool,
    busy: bool,
    min_width: f32,
) -> egui::Response {
    let tint = look.tint;
    let color = if enabled || busy {
        look.label
    } else {
        primary(0.55)
    };
    let text = galley(ui, label, look.size, SEMIBOLD, color, f32::INFINITY);
    let spinner = if busy { 22.0 } else { 0.0 };
    let width = (text.size().x + LABEL_PADDING + spinner).max(min_width);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, look.height), sense);
    let response = crate::ui::accessibility::label(response, label);
    let pressed = response.is_pointer_button_down_on() && enabled;
    let hovered = response.hovered() && enabled;
    let fill = if !enabled && !busy {
        theme::with_alpha(tint, 0.3)
    } else if pressed {
        tint.gamma_multiply(0.8)
    } else if hovered {
        tint.gamma_multiply(1.12)
    } else {
        tint
    };
    ui.painter().rect_filled(rect, look.radius, fill);
    let content = text.size().x + spinner;
    let mut x = rect.center().x - content / 2.0;
    if busy {
        LoadingIndicator::new().size(14.0).color(color).paint_at(
            ui,
            Rect::from_center_size(pos2(x + 7.0, rect.center().y), Vec2::splat(14.0)),
        );
        x += spinner;
    }
    ui.painter()
        .galley(pos2(x, rect.center().y - text.size().y / 2.0), text, color);
    response
}

/// A large bordered destructive button with a leading glyph (`Button(role: .destructive)`):
/// red title and glyph on a quiet fill.
pub fn destructive_sheet_button(ui: &mut Ui, icon: Icon, label: &str) -> egui::Response {
    let text = galley(ui, label, size::BODY, REGULAR, RED, f32::INFINITY);
    let (rect, response) =
        ui.allocate_exact_size(vec2(text.size().x + 17.0 + 32.0, 28.0), Sense::click());
    let response = crate::ui::accessibility::label(response, label)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let pressed = response.is_pointer_button_down_on();
    let fill = if pressed {
        theme::with_alpha(RED, 0.2)
    } else if response.hovered() {
        theme::with_alpha(RED, 0.14)
    } else {
        theme::with_alpha(RED, 0.09)
    };
    ui.painter().rect_filled(rect, 7.0, fill);
    ui.painter().rect_stroke(
        rect,
        7.0,
        Stroke::new(1.0, theme::with_alpha(RED, 0.22)),
        StrokeKind::Inside,
    );
    let left = rect.center().x - (text.size().x + 17.0) / 2.0;
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(left + 6.0, rect.center().y), Vec2::splat(12.0)),
        icon,
        RED,
    );
    ui.painter().galley(
        pos2(left + 17.0, rect.center().y - text.size().y / 2.0),
        text,
        RED,
    );
    response
}

/// A button that opens `url` in the browser, beside the page's other buttons (Get API Key).
pub fn open_button(ui: &mut egui::Ui, label: &str, url: &str) {
    if sheet_button(ui, label, false, true)
        .on_hover_text(url)
        .clicked()
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

/// A destructive button: the regular button with red text.
pub fn destructive_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let galley = galley(ui, label, size::BODY, REGULAR, RED, f32::INFINITY);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2((galley.size().x + 32.0).max(76.0), 28.0),
        egui::Sense::click(),
    );
    let response = crate::ui::accessibility::label(response, label);
    ui.painter().rect_filled(
        rect,
        7.0,
        primary(if response.is_pointer_button_down_on() {
            0.18
        } else if response.hovered() {
            0.14
        } else {
            0.1
        }),
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, RED);
    response
}
/// A gray underlined text button: a link in this app is never blue.
pub fn link(ui: &mut Ui, label: &str) -> egui::Response {
    let color = theme::text_secondary();
    // In a column a long one is cut short of the edge; in a line of widgets it takes what it needs.
    let width = match ui.wrap_mode() {
        egui::TextWrapMode::Wrap => ui.available_width(),
        _ => f32::INFINITY,
    };
    let galley = galley(ui, label, size::SUBHEADLINE, REGULAR, color, width);
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::click());
    let response = crate::ui::accessibility::label(response, label)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().galley(rect.min, galley, color);
    ui.painter().hline(
        rect.left()..=rect.right(),
        rect.bottom() - 1.0,
        Stroke::new(1.0, color),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_button_never_takes_the_id_of_its_widgets_tooltip() {
        #[derive(Debug, Hash)]
        enum Button {
            First,
            Second,
        }
        let widget = Id::unique("row");
        for (count, button) in [Button::First, Button::Second].into_iter().enumerate() {
            let tooltip = egui::Tooltip::tooltip_id(widget, count);
            assert_ne!(child_button_id(widget, button), tooltip);
        }
    }
}
