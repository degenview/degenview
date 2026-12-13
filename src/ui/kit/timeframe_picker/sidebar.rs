//! The sidebar behind "Customize": the custom timeframes with their stars, a form that makes a
//! new one, and the way back to the presets that were removed.

use super::TimeframePick;
use super::chips::heading;
use super::state::Form;
use crate::i18n::tr;
use crate::model::labels;
use crate::store::timeframe_picker::TimeframeEdit;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, HEADING_INSET, REGULAR, SEMIBOLD, Segment, galley, galley_rows, size};
use crate::ui::theme;
use degenview_market_core::{TimeUnit, Timeframe};
use eframe::egui::{self, Color32, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// The sidebar's width.
pub(super) const WIDTH: f32 = 264.0;
const INNER: f32 = WIDTH - 2.0 * HEADING_INSET;
const ROW_HEIGHT: f32 = 30.0;
/// Where the first heading sits: level with the picker's title.
const HEADER_TOP: f32 = 13.0;
const LIST_HEIGHT: f32 = 4.0 * ROW_HEIGHT;
const LABEL_WIDTH: f32 = 44.0;
const BUTTON: f32 = 24.0;
const ICON: f32 = 13.0;
const NOTE_HEIGHT: f32 = 34.0;
const EMPTY_HEIGHT: f32 = 44.0;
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

/// What the list says while it is empty.
fn empty(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(INNER, EMPTY_HEIGHT), Sense::hover());
    ui.painter().rect_filled(rect, 6.0, theme::card_fill(false));
    ui.painter().rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0, theme::card_border(false)),
        StrokeKind::Inside,
    );
    let line = galley_rows(
        ui,
        tr!("None yet. Add one below."),
        size::CAPTION,
        REGULAR,
        theme::text_tertiary(),
        INNER - 16.0,
        2,
    );
    ui.painter().galley(
        rect.center() - line.size() / 2.0,
        line,
        theme::text_tertiary(),
    );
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

/// One custom timeframe: its label and length, its star and the bin. A click on the rest of the
/// row charts it.
fn row(ui: &mut Ui, timeframe: Timeframe, favorite: bool) -> Option<TimeframePick> {
    let (rect, response) = ui.allocate_exact_size(vec2(INNER, ROW_HEIGHT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let label = timeframe.label();
    let bin_rect = Rect::from_center_size(
        pos2(rect.right() - BUTTON / 2.0, rect.center().y),
        Vec2::splat(BUTTON),
    );
    let star_rect = bin_rect.translate(vec2(-BUTTON, 0.0));
    let star = kit::star_button(ui, star_rect, response.id.with("star"), &label, favorite);
    let bin = ui
        .interact(
            bin_rect,
            kit::child_button_id(response.id, "remove"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr!("Remove"));
    let bin = crate::ui::accessibility::label(bin, &tr!("Remove {name}", name = label));
    let lit = response.hovered() || star.hovered() || bin.hovered();
    if lit {
        ui.painter().rect_filled(rect, 6.0, theme::card_fill(true));
    }
    let name = galley(
        ui,
        &label,
        size::BODY,
        SEMIBOLD,
        theme::text_primary(),
        LABEL_WIDTH,
    );
    let description = galley(
        ui,
        &labels::timeframe_description(timeframe),
        size::CAPTION,
        REGULAR,
        theme::text_secondary(),
        INNER - LABEL_WIDTH - 2.0 * BUTTON - 12.0,
    );
    let middle = rect.center().y;
    ui.painter().galley(
        pos2(rect.left() + 6.0, middle - name.size().y / 2.0),
        name,
        theme::text_primary(),
    );
    ui.painter().galley(
        pos2(
            rect.left() + 6.0 + LABEL_WIDTH,
            middle - description.size().y / 2.0,
        ),
        description,
        theme::text_secondary(),
    );
    kit::paint_star(ui, &star, favorite, lit, None, ICON);
    icons::paint(
        ui.painter(),
        Rect::from_center_size(bin_rect.center(), Vec2::splat(ICON)),
        Icon::Trash,
        if bin.hovered() || bin.has_focus() {
            theme::text_primary()
        } else {
            theme::text_tertiary()
        },
    );
    if star.clicked() {
        Some(TimeframePick::Edit(TimeframeEdit::ToggleFavorite(
            timeframe,
        )))
    } else if bin.clicked() {
        Some(TimeframePick::Edit(TimeframeEdit::Remove(timeframe)))
    } else if response.clicked() {
        Some(TimeframePick::Chart(timeframe))
    } else {
        None
    }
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
                    tr!("Number, such as 22"),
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
        form.count.retain(|character| character.is_ascii_digit());
        form.count.truncate(4);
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
        Some(Err(error)) => note(ui, &error.to_string(), theme::text_secondary()),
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

/// The whole sidebar. `custom` are the added timeframes, shortest first.
pub(super) fn show(
    ui: &mut Ui,
    form: &mut Form,
    custom: &[Timeframe],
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
            heading(ui, Icon::List, tr!("Custom timeframes"), 0.0);
            if custom.is_empty() {
                empty(ui);
            } else {
                kit::scroll::keep_bars_visible(ui);
                egui::ScrollArea::vertical()
                    .id_salt(picker.with("custom"))
                    .max_height(LIST_HEIGHT)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for &timeframe in custom {
                            pick = row(ui, timeframe, favorites.contains(&timeframe)).or(pick);
                        }
                    });
            }
            ui.add_space(6.0);
            ui.scope(|ui| {
                ui.add_space(0.0);
                separator_in(ui);
            });
            pick = new_timeframe(ui, form, favorites, picker).or(pick);
            if removed_presets {
                ui.add_space(4.0);
                if text_action(ui, tr!("Restore removed defaults")).clicked() {
                    pick = Some(TimeframePick::Edit(TimeframeEdit::RestoreDefaults));
                }
            }
            ui.add_space(12.0);
        });
    });
    pick
}

/// A hairline across the sidebar's content.
fn separator_in(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(INNER, 13.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, kit::hairline()),
    );
}
