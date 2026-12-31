//! A number that can be typed in more than one way: its name is a menu of them, and beside what is
//! typed stands what it comes to in another. An order's size and its exits use it.

use eframe::egui::{self, Id, Rect, Sense, Ui, Vec2, pos2, vec2};

use super::fields::{FIELD_HEIGHT, FIELD_RADIUS};
use crate::i18n::tr;
use crate::ui::accessibility;
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, theme};

/// One way of typing the number.
pub struct Way {
    pub label: String,
    /// What the number is counted in: shown after what is typed.
    pub unit: String,
    /// What the number is in this way, with its unit; none when it cannot be worked out.
    pub value: Option<String>,
    /// It can be typed this way now. One that cannot still shows its value.
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConvertEdit {
    None,
    Typed,
    /// Type it this way from now on.
    Type(usize),
    /// Show this way beside the field.
    Show(usize),
}

/// The ways, which of them is typed and which stands beside it.
pub struct Ways<'a> {
    /// Tells this field apart from the others on the sheet.
    pub scope: (&'a str, usize),
    pub all: &'a [Way],
    pub typed: usize,
    pub shown: usize,
}

const NOT_KNOWN: &str = "—";

/// The menu of ways on `response`, each with what the number is in it.
fn menu(
    ui: &Ui,
    response: &egui::Response,
    ways: &Ways,
    current: usize,
    any: bool,
) -> Option<usize> {
    let rows: Vec<(&str, Option<&str>)> = ways
        .all
        .iter()
        .map(|way| {
            (
                way.label.as_str(),
                Some(way.value.as_deref().unwrap_or(NOT_KNOWN)),
            )
        })
        .collect();
    kit::fitted_menu_rows(ui, response, egui::RectAlign::BOTTOM_START, &rows, |ui| {
        let mut picked = None;
        for (index, (label, value)) in rows.iter().enumerate() {
            let row = kit::MenuRow {
                shortcut: *value,
                enabled: any || ways.all[index].enabled,
                checked: index == current,
                ..kit::MenuRow::new(label)
            };
            if kit::menu_row(ui, row).clicked() {
                picked = Some(index);
                ui.close();
            }
        }
        picked
    })
    .flatten()
}

/// The field's name, which opens the menu of ways to type it. `hint` stands quietly at the other
/// end of the line; `trailing` is the room kept free there.
pub fn way_label(
    ui: &mut Ui,
    name: &str,
    ways: &Ways,
    hint: Option<&str>,
    trailing: f32,
) -> ConvertEdit {
    const HEIGHT: f32 = 20.0;
    const CHEVRON: f32 = 9.0;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let hint = hint.map(|hint| {
        kit::galley(
            ui,
            hint,
            kit::size::CAPTION + 1.0,
            kit::REGULAR,
            theme::text_tertiary(),
            row.width() * 0.5,
        )
    });
    let taken = trailing + hint.as_ref().map_or(0.0, |hint| hint.size().x + 10.0);
    let room = (row.width() - taken - CHEVRON - 5.0).max(40.0);
    let text = |color| kit::galley(ui, name, kit::size::SUBHEADLINE, kit::MEDIUM, color, room);
    let size = text(theme::text_secondary()).size();
    let hot = Rect::from_min_size(row.min, vec2(size.x + 5.0 + CHEVRON, HEIGHT));
    let response = ui
        .interact(
            hot,
            Id::unique(("trade-way-label", ways.scope)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = accessibility::label(response, name);
    let color = if response.hovered() {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    ui.painter().galley(
        pos2(row.left(), row.center().y - size.y / 2.0),
        text(color),
        color,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            pos2(hot.right() - CHEVRON / 2.0, row.center().y),
            Vec2::splat(CHEVRON),
        ),
        Icon::ChevronDown,
        color,
    );
    if let Some(hint) = hint {
        ui.painter().galley(
            pos2(
                row.right() - trailing - hint.size().x,
                row.center().y - hint.size().y / 2.0,
            ),
            hint,
            theme::text_tertiary(),
        );
    }
    ui.add_space(5.0);
    menu(ui, &response, ways, ways.typed, false).map_or(ConvertEdit::None, ConvertEdit::Type)
}

/// The box: what is typed and its unit, then ⇄ and what it comes to in another way, which is a menu
/// too. ⇄ swaps the two.
pub fn convert_field(
    ui: &mut Ui,
    text: &mut String,
    ways: &Ways,
    placeholder: &str,
    is_error: bool,
) -> ConvertEdit {
    const SIZE: f32 = 14.0;
    const PAD: f32 = 12.0;
    const SWAP: f32 = 26.0;
    const CHEVRON: f32 = 9.0;
    let id = Id::unique(("trade-convert-field", ways.scope));
    let focused = ui.memory(|memory| memory.has_focus(id));
    let (rect, background) =
        ui.allocate_exact_size(vec2(ui.available_width(), FIELD_HEIGHT), Sense::click());
    super::fields::paint_box(ui, rect, focused, is_error);

    let mut edit = ConvertEdit::None;
    // The other way of saying it, from the right.
    let shown = &ways.all[ways.shown];
    let value = shown.value.as_deref().unwrap_or(NOT_KNOWN);
    let quiet = |ui: &Ui, text: &str, color, room| {
        kit::galley(
            ui,
            text,
            kit::size::CAPTION + 1.0,
            kit::REGULAR,
            color,
            room,
        )
    };
    let ink = theme::text_secondary();
    let value_galley = quiet(ui, value, ink, rect.width() * 0.45);
    let value_rect = Rect::from_min_max(
        pos2(
            rect.right() - PAD - CHEVRON - 5.0 - value_galley.size().x - 4.0,
            rect.top() + 6.0,
        ),
        pos2(rect.right() - 6.0, rect.bottom() - 6.0),
    );
    let swap_rect = Rect::from_min_size(
        pos2(value_rect.left() - SWAP, value_rect.top()),
        vec2(SWAP, value_rect.height()),
    );
    let value_response = ui
        .interact(value_rect, id.with("shown"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let value_response = accessibility::label(value_response, format!("{}: {value}", shown.label));
    let swap_response = ui.interact(swap_rect, id.with("swap"), Sense::click());
    let swap_response = accessibility::label(
        swap_response,
        tr!("Type it as: {way}", way = shown.label.as_str()),
    );
    for response in [&value_response, &swap_response] {
        if response.hovered() && (shown.enabled || response.id == value_response.id) {
            ui.painter()
                .rect_filled(response.rect, FIELD_RADIUS - 3.0, kit::primary(0.07));
        }
    }
    let swap_ink = if shown.enabled {
        ink
    } else {
        theme::text_tertiary()
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(swap_rect.center(), Vec2::splat(13.0)),
        Icon::ArrowLeftRight,
        swap_ink,
    );
    ui.painter().galley(
        pos2(
            value_rect.left() + 4.0,
            rect.center().y - value_galley.size().y / 2.0,
        ),
        value_galley,
        ink,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            pos2(rect.right() - PAD - CHEVRON / 2.0, rect.center().y),
            Vec2::splat(CHEVRON),
        ),
        Icon::ChevronDown,
        ink,
    );
    if swap_response.clicked() && shown.enabled {
        edit = ConvertEdit::Type(ways.shown);
    }
    if shown.enabled {
        swap_response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tr!("Type it as: {way}", way = shown.label.as_str()));
    }
    if let Some(index) = menu(ui, &value_response, ways, ways.shown, true) {
        edit = ConvertEdit::Show(index);
    }

    // What is typed, and its unit as far as there is room for it.
    let before = text.clone();
    let room = (swap_rect.left() - rect.left() - PAD - 4.0).max(40.0);
    let unit = &ways.all[ways.typed].unit;
    let unit_galley = quiet(ui, unit, ink, f32::INFINITY);
    let measured = kit::galley(
        ui,
        if text.is_empty() { placeholder } else { text },
        SIZE,
        kit::REGULAR,
        theme::text_primary(),
        f32::INFINITY,
    )
    .size()
    .x + 10.0;
    let unit_room = unit_galley.size().x + 4.0;
    let with_unit = !unit.is_empty() && measured.min(60.0) + unit_room <= room;
    let width = measured.clamp(
        36.0,
        (room - if with_unit { unit_room } else { 0.0 }).max(36.0),
    );
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(
                rect.min + vec2(PAD, 0.0),
                vec2(room, FIELD_HEIGHT),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    inner.spacing_mut().item_spacing.x = 0.0;
    kit::plain_field(&mut inner, id, text, placeholder, SIZE, kit::REGULAR, width);
    // After the text box exists, as in `fields::number_field`.
    if background.clicked() {
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    if with_unit {
        ui.painter().galley(
            pos2(
                rect.left() + PAD + width + 4.0,
                rect.center().y - unit_galley.size().y / 2.0,
            ),
            unit_galley,
            ink,
        );
    }
    if edit == ConvertEdit::None && *text != before {
        edit = ConvertEdit::Typed;
    }
    edit
}
