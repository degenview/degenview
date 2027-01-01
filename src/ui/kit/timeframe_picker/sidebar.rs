//! The sidebar behind "Customize": a form that makes a new timeframe, and the way back to the
//! presets that were removed.

use super::TimeframePick;
use super::chips::heading;
use super::state::Form;
use crate::i18n::tr;
use crate::model::labels;
use crate::model::picker::timeframe::TimeframeEdit;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, HEADING_INSET, REGULAR, Segment, galley, galley_rows, size};
use crate::ui::theme;
use degenview_market_core::{TimeUnit, Timeframe};
use eframe::egui::{self, Color32, Id, Key, Sense, Stroke, Ui, pos2, vec2};

/// The sidebar's width.
pub(super) const WIDTH: f32 = 264.0;
const INNER: f32 = WIDTH - 2.0 * HEADING_INSET;
/// Where the first heading sits: level with the picker's title.
const HEADER_TOP: f32 = 13.0;
const NOTE_HEIGHT: f32 = 34.0;
const BUTTON_HEIGHT: f32 = 30.0;

/// The identity of the form's number field, which keeps Return while it has the keyboard.
pub(super) fn count_id(picker: Id) -> Id {
    picker.with("count")
}

/// Up to two lines of caption text under a control.
fn note(ui: &mut Ui, message: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(INNER, NOTE_HEIGHT), Sense::hover());
    let line = galley_rows(ui, message, size::CAPTION, REGULAR, color, INNER, 2);
    ui.painter()
        .galley(pos2(rect.left(), rect.top() + 2.0), line, color);
}

/// A button as wide as the sidebar's content.
fn wide_button(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(INNER, BUTTON_HEIGHT), sense);
    let response = crate::ui::accessibility::label(response, label);
    let hovered = response.hovered() && enabled;
    let fill = kit::primary(if !enabled {
        0.06
    } else if response.is_pointer_button_down_on() {
        0.26
    } else if hovered {
        0.2
    } else {
        0.14
    });
    let ink = if enabled {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    ui.painter().rect_filled(rect, 7.0, fill);
    let text = galley(ui, label, size::BODY, kit::MEDIUM, ink, INNER - 16.0);
    ui.painter()
        .galley(rect.center() - text.size() / 2.0, text, ink);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// An action that reads as text: gray, underlined under the pointer.
fn text_action(ui: &mut Ui, label: &str) -> egui::Response {
    let text = galley(
        ui,
        label,
        size::SUBHEADLINE,
        REGULAR,
        theme::text_secondary(),
        INNER,
    );
    let (rect, response) = ui.allocate_exact_size(vec2(INNER, text.size().y + 8.0), Sense::click());
    let response = crate::ui::accessibility::label(response, label)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let ink = if response.hovered() {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let at = pos2(rect.left(), rect.center().y - text.size().y / 2.0);
    if response.hovered() {
        ui.painter().hline(
            at.x..=at.x + text.size().x,
            at.y + text.size().y,
            Stroke::new(1.0, ink),
        );
    }
    ui.painter().galley(at, text, ink);
    response
}

/// The number field and the units under it, then the button that adds what they say.
fn new_timeframe(
    ui: &mut Ui,
    form: &mut Form,
    favorites: &[Timeframe],
    picker: Id,
) -> Option<TimeframePick> {
    heading(ui, Icon::Plus, tr!("New timeframe"), 0.0);
    let id = count_id(picker);
    let focused = ui.memory(|memory| memory.has_focus(id));
    let field = kit::input_frame(focused)
        .show(ui, |ui| {
            ui.set_height(crate::ui::kit::search_box::COMPACT_HEIGHT - 2.0);
            ui.horizontal_centered(|ui| {
                kit::plain_field(
                    ui,
                    id,
                    &mut form.count,
                    tr!("Number and unit, such as 22m"),
                    size::BODY,
                    REGULAR,
                    INNER - 22.0,
                )
            })
            .inner
        })
        .inner;
    let field = crate::ui::accessibility::label_as(
        field,
        eframe::egui::Role::TextInput,
        tr!("Number of the timeframe"),
    );
    if field.changed() {
        form.type_in();
    }
    ui.add_space(8.0);
    let units = [
        Segment::new(TimeUnit::Second, "s").tooltip(tr!("Seconds")),
        Segment::new(TimeUnit::Minute, "m").tooltip(tr!("Minutes")),
        Segment::new(TimeUnit::Hour, "h").tooltip(tr!("Hours")),
        Segment::new(TimeUnit::Day, "D").tooltip(tr!("Days")),
        Segment::new(TimeUnit::Week, "W").tooltip(tr!("Weeks")),
        Segment::new(TimeUnit::Month, "M").tooltip(tr!("Months")),
    ];
    if let Some(unit) = kit::segments_filling(ui, picker.with("unit"), &units, form.unit, INNER) {
        form.unit = unit;
    }
    let typed = form.timeframe();
    match &typed {
        Some(Ok(timeframe)) => note(
            ui,
            &labels::timeframe_description(*timeframe),
            theme::text_secondary(),
        ),
        Some(Err(error)) => note(
            ui,
            &labels::timeframe_error(*error),
            theme::text_secondary(),
        ),
        None => note(
            ui,
            tr!("Type a number, then choose a unit"),
            theme::text_tertiary(),
        ),
    }
    kit::switch_row(ui, tr!("Add to favorites"), &mut form.favorite);
    ui.add_space(6.0);
    let valid = typed.and_then(Result::ok);
    let button = wide_button(ui, tr!("Add timeframe"), valid.is_some());
    let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
    let timeframe = valid.filter(|_| button.clicked() || entered)?;
    form.count.clear();
    let edit = if form.favorite && !favorites.contains(&timeframe) {
        TimeframeEdit::ToggleFavorite(timeframe)
    } else {
        TimeframeEdit::Keep(timeframe)
    };
    Some(TimeframePick::Edit(edit))
}

/// The whole sidebar: the form that adds a timeframe, and the way back to the presets that were
/// removed. The custom timeframes are chips in the grid, removed there like any other.
pub(super) fn show(
    ui: &mut Ui,
    form: &mut Form,
    favorites: &[Timeframe],
    removed_presets: bool,
    picker: Id,
) -> Option<TimeframePick> {
    let mut pick = None;
    ui.add_space(HEADER_TOP);
    ui.horizontal(|ui| {
        ui.add_space(HEADING_INSET);
        ui.vertical(|ui| {
            ui.set_width(INNER);
            ui.spacing_mut().item_spacing.y = 0.0;
            pick = new_timeframe(ui, form, favorites, picker);
            if removed_presets {
                ui.add_space(10.0);
                if text_action(ui, tr!("Restore removed defaults")).clicked() {
                    pick = Some(TimeframePick::Edit(TimeframeEdit::RestoreDefaults));
                }
            }
            ui.add_space(12.0);
        });
    });
    pick
}
