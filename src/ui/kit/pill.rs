//! Capsules: status badges, icon chips, counts and quick-value pills; and the rounded-rectangle
//! chips of a grid of choices.

use super::{
    MEDIUM, REGULAR, SEMIBOLD, Tone, digits, galley, paint_star, primary, size, star_button,
};
use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use eframe::egui::{self, Color32, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// The size `paint_status_badge` draws `label` at.
pub fn status_badge_size(ui: &Ui, label: &str) -> Vec2 {
    let galley = galley(
        ui,
        label,
        size::CAPTION + 0.5,
        SEMIBOLD,
        Color32::WHITE,
        f32::INFINITY,
    );
    vec2(
        9.0 + 7.0 + 6.0 + galley.size().x + 9.0,
        galley.size().y + 8.0,
    )
}

/// A tinted capsule with a dot and a semibold caption, its right edge at `right`.
pub fn paint_status_badge(ui: &Ui, right: f32, center_y: f32, label: &str, tone: Tone) -> Rect {
    let text = tone.text();
    let galley = galley(
        ui,
        label,
        size::CAPTION + 0.5,
        SEMIBOLD,
        text,
        f32::INFINITY,
    );
    let size = status_badge_size(ui, label);
    let rect = Rect::from_min_size(pos2(right - size.x, center_y - size.y / 2.0), size);
    let painter = ui.painter();
    painter.rect_filled(rect, size.y / 2.0, tone.fill());
    painter.rect_stroke(
        rect,
        size.y / 2.0,
        Stroke::new(1.0, tone.edge()),
        StrokeKind::Inside,
    );
    // The dot is where a status reads from, so it keeps more colour than the words.
    painter.circle_filled(pos2(rect.left() + 12.5, center_y), 3.5, tone.dot());
    painter.galley(
        pos2(rect.left() + 22.0, center_y - galley.size().y / 2.0),
        galley,
        text,
    );
    rect
}

/// `paint_status_badge`, laid out inline where the cursor is.
pub fn status_badge(ui: &mut Ui, label: &str, tone: Tone) -> Rect {
    let (rect, _) = ui.allocate_exact_size(status_badge_size(ui, label), Sense::hover());
    paint_status_badge(ui, rect.right(), rect.center().y, label, tone)
}

/// How far [`paint_delay_badge`]'s plate reaches around its letter, on each side.
const DELAY_BADGE_PAD: f32 = 4.0;

fn delay_galley(ui: &Ui) -> std::sync::Arc<egui::Galley> {
    galley(
        ui,
        crate::model::labels::delay_badge(),
        size::CAPTION,
        SEMIBOLD,
        Tone::Warning.text(),
        f32::INFINITY,
    )
}

/// The size [`paint_delay_badge`] draws at.
pub fn delay_badge_size(ui: &Ui) -> Vec2 {
    let text = delay_galley(ui).size();
    vec2((text.x + 2.0 * DELAY_BADGE_PAD).max(14.0), text.y + 2.0)
}

/// The "D" that marks a delayed price, in the warning tone, its left edge at `left`.
pub fn paint_delay_badge(ui: &Ui, painter: &egui::Painter, left: f32, center_y: f32) -> Rect {
    let text = delay_galley(ui);
    let size = delay_badge_size(ui);
    let rect = Rect::from_min_size(pos2(left, center_y - size.y / 2.0), size);
    painter.rect_filled(rect, 4.0, Tone::Warning.fill());
    painter.galley(
        rect.center() - text.size() / 2.0,
        text,
        Tone::Warning.text(),
    );
    rect
}

/// [`paint_delay_badge`] laid out inline where the cursor is, saying `delay` under the pointer.
pub fn delay_badge(ui: &mut Ui, delay: std::time::Duration) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(delay_badge_size(ui), Sense::hover());
    paint_delay_badge(ui, ui.painter(), rect.left(), rect.center().y);
    response.on_hover_text(crate::model::labels::data_delay(delay))
}

/// [`title_pill`]'s icon, and where its words start.
const TITLE_PILL_ICON: f32 = 9.0;
const TITLE_PILL_WORDS: f32 = 8.0 + TITLE_PILL_ICON + 4.0;

fn title_pill_galley(ui: &Ui, words: &str, color: Color32) -> std::sync::Arc<egui::Galley> {
    galley(ui, words, 10.0, MEDIUM, color, f32::INFINITY)
}

/// The size [`title_pill`] draws `words` at.
pub fn title_pill_size(ui: &Ui, words: &str) -> Vec2 {
    vec2(
        TITLE_PILL_WORDS + title_pill_galley(ui, words, Color32::PLACEHOLDER).size().x + 8.0,
        20.0,
    )
}

/// A notice beside a chart's name (its session, a late price, replay): a faint capsule of neutral
/// words, with the icon in the colour of what it says. `ink` is the words' colour, one that reads
/// on the chart's own background, which the app's theme says nothing about.
pub fn title_pill(
    ui: &mut Ui,
    icon: Icon,
    tint: Color32,
    words: &str,
    ink: Color32,
) -> egui::Response {
    let text = title_pill_galley(ui, words, ink);
    let (rect, response) = ui.allocate_exact_size(title_pill_size(ui, words), Sense::hover());
    ui.painter()
        .rect_filled(rect, rect.height() / 2.0, ink.gamma_multiply(0.085));
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            pos2(rect.left() + 8.0 + TITLE_PILL_ICON / 2.0, rect.center().y),
            Vec2::splat(TITLE_PILL_ICON),
        ),
        icon,
        tint,
    );
    ui.painter().galley(
        pos2(
            rect.left() + TITLE_PILL_WORDS,
            rect.center().y - text.size().y / 2.0,
        ),
        text,
        ink,
    );
    response
}

/// `paint_chip`'s size for `label`.
pub fn chip_size(ui: &Ui, label: &str) -> Vec2 {
    let galley = galley(
        ui,
        label,
        size::CAPTION + 0.5,
        MEDIUM,
        Color32::WHITE,
        f32::INFINITY,
    );
    vec2(
        8.0 + 10.0 + 5.0 + galley.size().x + 8.0,
        galley.size().y + 8.0,
    )
}

/// A tinted capsule with a small bold glyph and a medium caption, right edge at `right`.
pub fn paint_chip(
    ui: &Ui,
    right: f32,
    center_y: f32,
    icon: Icon,
    label: &str,
    tint: Color32,
) -> Rect {
    let galley = galley(ui, label, size::CAPTION + 0.5, MEDIUM, tint, f32::INFINITY);
    let size = vec2(
        8.0 + 10.0 + 5.0 + galley.size().x + 8.0,
        galley.size().y + 8.0,
    );
    let rect = Rect::from_min_size(pos2(right - size.x, center_y - size.y / 2.0), size);
    let painter = ui.painter();
    painter.rect_filled(rect, size.y / 2.0, theme::with_alpha(tint, 0.14));
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.left() + 13.0, center_y), Vec2::splat(9.5)),
        icon,
        tint,
    );
    painter.galley(
        pos2(rect.left() + 23.0, center_y - galley.size().y / 2.0),
        galley,
        tint,
    );
    rect
}

/// A neutral count capsule ("12"), its left edge at `left`.
pub fn paint_count(
    ui: &Ui,
    left: f32,
    center_y: f32,
    count: usize,
    color: Color32,
    fill: Color32,
) -> Rect {
    let galley = digits(
        ui,
        &count.to_string(),
        size::CAPTION + 0.5,
        SEMIBOLD,
        color,
        f32::INFINITY,
    );
    let size = vec2(galley.size().x + 12.0, galley.size().y + 2.0);
    let rect = Rect::from_min_size(pos2(left, center_y - size.y / 2.0), size);
    ui.painter().rect_filled(rect, size.y / 2.0, fill);
    ui.painter().galley(
        pos2(rect.left() + 6.0, center_y - galley.size().y / 2.0),
        galley,
        color,
    );
    rect
}

/// A quick-value pill; the one already chosen is tinted with the accent.
pub fn value_chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let color = if selected {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let text = galley(
        ui,
        label,
        size::CAPTION + 0.5,
        SEMIBOLD,
        color,
        f32::INFINITY,
    );
    let size = vec2(text.size().x + 20.0, text.size().y + 8.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if selected {
        theme::selected_tint(response.hovered())
    } else {
        primary(if response.hovered() { 0.1 } else { 0.06 })
    };
    ui.painter().rect_filled(rect, size.y / 2.0, fill);
    ui.painter()
        .galley(rect.center() - text.size() / 2.0, text, color);
    response
}

const TILE_RADIUS: f32 = 6.0;

/// How wide `label` is inside a [`tile_chip_starred`], at its widest weight; a grid sizes its
/// chips from the widest of its labels.
pub fn tile_chip_text_width(ui: &Ui, label: &str) -> f32 {
    galley(
        ui,
        label,
        size::BODY,
        SEMIBOLD,
        Color32::PLACEHOLDER,
        f32::INFINITY,
    )
    .size()
    .x
}

/// The star's target at the right end of a chip, its centre this far in from the edge.
const CHIP_STAR_TARGET: f32 = 20.0;
const CHIP_STAR_CENTRE: f32 = 12.0;
const CHIP_STAR: f32 = 12.0;
const CHIP_MARK: f32 = 10.0;
/// How far left of centre the label sits, to balance the star.
const CHIP_STAR_SHIFT: f32 = 5.0;

/// The mark at a chip's left end while its list is being edited.
#[derive(Clone, Copy, PartialEq)]
pub enum ChipMark {
    /// A cross: take the choice out of the list.
    Remove,
    /// A plus, on a chip drawn dimmed: it is out of the list and can come back.
    Add,
}

/// A chip's targets.
pub struct StarredChip {
    pub chip: egui::Response,
    pub star: egui::Response,
    pub mark: Option<egui::Response>,
}

/// One choice of a grid with a favorite star at its right end: a rounded rectangle of exactly
/// `extent` with a hairline border. `selected` is the choice made (lit, semibold); `highlighted`
/// is the keyboard's place, drawn like a hover. The star shows on a favorite, and on any chip
/// under the pointer or the keyboard.
pub fn tile_chip_starred(
    ui: &mut Ui,
    extent: Vec2,
    label: &str,
    selected: bool,
    highlighted: bool,
    favorite: bool,
    mark: Option<ChipMark>,
) -> StarredChip {
    let (rect, chip) = ui.allocate_exact_size(extent, Sense::click());
    let chip = chip.on_hover_cursor(egui::CursorIcon::PointingHand);
    chip.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    let target = Rect::from_center_size(
        pos2(rect.right() - CHIP_STAR_CENTRE, rect.center().y),
        Vec2::splat(CHIP_STAR_TARGET),
    );
    let star = star_button(ui, target, chip.id.with("star"), label, favorite);
    let mark = mark.map(|mark| {
        let target = Rect::from_center_size(
            pos2(rect.left() + CHIP_STAR_CENTRE, rect.center().y),
            Vec2::splat(CHIP_STAR_TARGET),
        );
        let (text, icon) = match mark {
            ChipMark::Remove => (tr!("Remove {name}", name = label), Icon::Xmark),
            ChipMark::Add => (tr!("Add {name}", name = label), Icon::Plus),
        };
        let response = ui
            .interact(target, chip.id.with("mark"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&text);
        (crate::ui::accessibility::label(response, &text), icon, mark)
    });
    let removed = mark
        .as_ref()
        .is_some_and(|(_, _, mark)| *mark == ChipMark::Add);
    let marked = mark
        .as_ref()
        .is_some_and(|(response, _, _)| response.hovered());
    let lit = chip.hovered() || star.hovered() || marked || highlighted;
    let fill = if selected {
        theme::selected_tint(lit)
    } else {
        theme::card_fill(lit)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, TILE_RADIUS, fill);
    painter.rect_stroke(
        rect,
        TILE_RADIUS,
        Stroke::new(1.0, theme::card_border(lit)),
        StrokeKind::Inside,
    );
    let ink = if removed {
        theme::text_tertiary()
    } else {
        theme::text_primary()
    };
    let text = galley(
        ui,
        label,
        size::BODY,
        if selected { SEMIBOLD } else { REGULAR },
        ink,
        f32::INFINITY,
    );
    // Centred, and moved off the star's side while only the star shows.
    let shift = if mark.is_none() && favorite {
        CHIP_STAR_SHIFT
    } else {
        0.0
    };
    ui.painter().galley(
        rect.center() - text.size() / 2.0 - vec2(shift, 0.0),
        text,
        ink,
    );
    if favorite || chip.hovered() || star.hovered() || star.has_focus() || highlighted {
        paint_star(ui, &star, favorite, lit, None, CHIP_STAR);
    }
    let mark = mark.map(|(response, icon, _)| {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(response.rect.center(), Vec2::splat(CHIP_MARK)),
            icon,
            if response.hovered() || response.has_focus() {
                theme::text_primary()
            } else {
                theme::text_tertiary()
            },
        );
        response
    });
    StarredChip { chip, star, mark }
}
