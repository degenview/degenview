//! A line with a name at the left and what it stands at on the right: `Total (estimate) … ≈ 90.54
//! USD`, as the live order dialogs and the order ticket list what an order costs, or a field's
//! title and its hint.

use eframe::egui::{self, Align, Rect, Sense, Ui, pos2, vec2};

use super::button::child_button_id;
use super::text::{MEDIUM, REGULAR, SEMIBOLD, aligned_paragraph, size};
use crate::ui::icons::{self, Icon};
use crate::ui::theme;

/// Between the name and the value, at least.
const GAP: f32 = 12.0;
/// The share of the line a long name keeps when the value has to wrap as well.
const NAME_SHARE: f32 = 0.3;
const INFO: f32 = 13.0;
const INFO_GAP: f32 = 6.0;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RowKind {
    /// A figure and what it is.
    #[default]
    Figure,
    /// The line that matters most: a total.
    Total,
    /// The title over a field, with a quiet hint.
    Field,
}

#[derive(Default)]
pub struct FigureRow<'a> {
    pub label: &'a str,
    /// Empty for a name alone.
    pub value: &'a str,
    pub kind: RowKind,
    /// The value stands for "not known".
    pub muted: bool,
    /// An info mark after the name, saying this on hover.
    pub info: Option<&'a str>,
}

impl<'a> FigureRow<'a> {
    pub fn new(label: &'a str, value: &'a str) -> Self {
        Self {
            label,
            value,
            ..Self::default()
        }
    }
}

/// A name too long for what the value leaves wraps, and the value stays on its line. Only a value
/// that would break a word of the name (a long size, or a warning in words) wraps as well, between
/// its own words. A word of it too wide for that (a huge total) goes under the name instead: a
/// number is never split.
pub fn figure_row(ui: &mut Ui, row: &FigureRow) {
    let (size, name_weight, name_color, value_weight, value_color) = match row.kind {
        RowKind::Figure => (
            size::BODY,
            REGULAR,
            theme::text_secondary(),
            MEDIUM,
            theme::text_primary(),
        ),
        RowKind::Total => (
            size::BODY,
            SEMIBOLD,
            theme::text_primary(),
            SEMIBOLD,
            theme::text_primary(),
        ),
        RowKind::Field => (
            size::SUBHEADLINE,
            MEDIUM,
            theme::text_secondary(),
            REGULAR,
            theme::text_tertiary(),
        ),
    };
    let value_color = if row.muted {
        theme::text_tertiary()
    } else {
        value_color
    };
    let name = |ui: &Ui, text: &str, width: f32| {
        aligned_paragraph(ui, text, size, name_weight, name_color, width, Align::Min)
    };
    let value = |ui: &Ui, text: &str, width: f32, align: Align| {
        aligned_paragraph(ui, text, size, value_weight, value_color, width, align)
    };

    let width = ui.available_width();
    let mark = row.info.map_or(0.0, |_| INFO + INFO_GAP);
    let room = (width - GAP - mark).max(1.0);
    let name_natural = name(ui, row.label, f32::INFINITY).size().x.ceil();
    let value_natural = value(ui, row.value, f32::INFINITY, Align::Min)
        .size()
        .x
        .ceil();
    let name_word = widest_word(row.label, |word| {
        name(ui, word, f32::INFINITY).size().x.ceil()
    })
    .min(width / 2.0);
    let value_word = widest_word(row.value, |word| {
        value(ui, word, f32::INFINITY, Align::Min).size().x.ceil()
    });
    let beside = if value_natural <= room - name_word {
        value_natural
    } else {
        room - name_natural.min(name_word.max(width * NAME_SHARE))
    };
    let below = value_word > beside;
    let (name_width, value_width) = if below {
        (width - mark, width)
    } else {
        (room - beside, beside)
    };
    let name = name(ui, row.label, name_natural.min(name_width));
    let value = value(ui, row.value, value_width, Align::Max);
    let value_drop = if below { name.size().y } else { 0.0 };

    // At least as tall as a control, the first line of each in the middle of that: a row of one
    // line each sits as `ui.horizontal` would put it, and a wrapped one grows downwards.
    let line = name.rows.first().map_or(INFO, |first| first.height());
    let pad = ((ui.spacing().interact_size.y - line) / 2.0).max(0.0);
    let height = name.size().y.max(value_drop + value.size().y) + 2.0 * pad;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let top = rect.top() + pad;

    let name_size = name.size();
    ui.place(
        Rect::from_min_size(pos2(rect.left(), top), name_size),
        egui::Label::new(name),
    );
    if let Some(info) = row.info {
        let at = pos2(
            rect.left() + name_size.x + INFO_GAP,
            top + (line - INFO) / 2.0,
        );
        let glyph = Rect::from_min_size(at, vec2(INFO, INFO));
        icons::paint(
            ui.painter(),
            glyph,
            Icon::InfoCircle,
            theme::text_tertiary(),
        );
        let id = child_button_id(response.id, "info");
        ui.interact(glyph, id, Sense::hover()).on_hover_text(info);
    }
    if !row.value.is_empty() {
        let value_size = value.size();
        ui.place(
            Rect::from_min_size(
                pos2(rect.right() - value_size.x, top + value_drop),
                value_size,
            ),
            egui::Label::new(value),
        );
    }
}

/// The width of the widest run of `text` with no space to break at.
fn widest_word(text: &str, width_of: impl Fn(&str) -> f32) -> f32 {
    text.split_whitespace().map(width_of).fold(0.0, f32::max)
}
