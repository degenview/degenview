//! What the two theme pages, Settings ▸ Appearance and Settings ▸ Pine Studio, draw alike: the
//! row of theme tiles, the sheet that names a theme, and the rows of the colour editor.

use crate::i18n::{tr, tr_n};
use crate::model::editor_theme::{MAX_NAME_CHARS, Rgba};
use crate::ui::icons::{self, Icon};
use crate::ui::{
    kit::{self, sheet},
    theme,
};
use eframe::egui::{self, Color32, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

pub const TILE_GAP: f32 = 12.0;
/// A tile's width when the row has room for them all; otherwise they are sized so the last one
/// visible is cut off by the edge, which says the row goes on.
const TILE_WIDTH: f32 = 150.0;
const TILE_MIN_WIDTH: f32 = 124.0;
/// The round arrow over each end of a row that goes on.
const ARROW_SIZE: f32 = 28.0;
const PREVIEW_HEIGHT: f32 = 66.0;
const TILE_HEIGHT: f32 = 10.0 + PREVIEW_HEIGHT + 9.0 + 34.0 + 8.0;
const DIALOG_WIDTH: f32 = 420.0;
/// The corners of the picture in a tile.
pub const MINIATURE_RADIUS: f32 = 8.0;

/// The width of a theme tile in a row `width` wide holding `count` of them.
pub fn tile_width(width: f32, count: usize) -> f32 {
    let all = count as f32 * TILE_WIDTH + count.saturating_sub(1) as f32 * TILE_GAP;
    if all <= width {
        return TILE_WIDTH;
    }
    // Whole tiles that fit, and a part of the next one.
    let whole = (width / (TILE_WIDTH + TILE_GAP)).floor().max(1.0);
    ((width - whole * TILE_GAP) / (whole + 0.4)).max(TILE_MIN_WIDTH)
}

/// The themes as one row of tiles that scrolls sideways. It is made obvious that it does: the
/// scroll bar stays visible under it, the tile at the edge is cut off, and a round arrow over
/// each end that has more beyond it moves the row. `tile` draws the tile at an index, with the id
/// of `ids` there; `worn` is the tile brought into view the first time.
pub fn tile_row<A>(
    ui: &mut Ui,
    row_id: Id,
    ids: &[Id],
    worn: usize,
    mut tile: impl FnMut(&mut Ui, Rect, usize) -> Option<A>,
) -> Option<A> {
    let width = ui.available_width();
    let count = ids.len();
    let tile_width = tile_width(width, count);
    let content = count as f32 * tile_width + count.saturating_sub(1) as f32 * TILE_GAP;
    let reach = (content - width).max(0.0);
    let mut action = None;

    let mut scroll = egui::ScrollArea::horizontal()
        .id_salt(row_id)
        .auto_shrink([false, true]);
    // An arrow asked for a new place last frame; the first time, the worn theme is brought in view.
    let target: Option<f32> = ui.data_mut(|data| data.remove_temp(row_id.with("target")));
    if let Some(x) = target {
        scroll = scroll.horizontal_scroll_offset(x);
    } else if ui.data(|data| data.get_temp::<bool>(row_id.with("seen")).is_none()) {
        ui.data_mut(|data| data.insert_temp(row_id.with("seen"), true));
        let at = worn as f32 * (tile_width + TILE_GAP) - (width - tile_width) / 2.0;
        scroll = scroll.horizontal_scroll_offset(at.clamp(0.0, reach));
    }
    let output = ui
        .scope(|ui| {
            // A bar that stays, with room of its own under the row, not one that floats in on hover.
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            scroll.show(ui, |ui| {
                let (area, _) = ui.allocate_exact_size(vec2(content, TILE_HEIGHT), Sense::hover());
                for index in 0..count {
                    let rect = Rect::from_min_size(
                        pos2(
                            area.left() + index as f32 * (tile_width + TILE_GAP),
                            area.top(),
                        ),
                        vec2(tile_width, TILE_HEIGHT),
                    );
                    if let Some(chosen) = tile(ui, rect, index) {
                        action = Some(chosen);
                    }
                }
            })
        })
        .inner;
    let offset = output.state.clamped_offset().x;
    let viewport = output.inner_rect;
    let step = (tile_width + TILE_GAP) * 2.0;
    let mut go = None;
    if offset > 1.0 {
        go = row_arrow(ui, viewport, false, row_id).then(|| (offset - step).max(0.0));
    }
    if offset < reach - 1.0 {
        let right = row_arrow(ui, viewport, true, row_id).then(|| (offset + step).min(reach));
        go = go.or(right);
    }
    if let Some(x) = go {
        ui.data_mut(|data| data.insert_temp(row_id.with("target"), x));
        ui.ctx().request_repaint();
    }
    // One row: left and right move between tiles, up and down have nowhere to go.
    arrow_focus(ui, ids, count);
    action
}

/// A fade and a round arrow over one end of the row; whether it was clicked.
fn row_arrow(ui: &mut Ui, viewport: Rect, right: bool, row_id: Id) -> bool {
    let fade_width = ARROW_SIZE + 24.0;
    let edge = if right {
        viewport.right()
    } else {
        viewport.left()
    };
    let fade = Rect::from_x_y_ranges(
        if right {
            edge - fade_width..=edge
        } else {
            edge..=edge + fade_width
        },
        viewport.top()..=viewport.top() + TILE_HEIGHT,
    );
    let solid = kit::window();
    let clear = solid.gamma_multiply(0.0);
    let (near, far) = if right {
        (clear, solid)
    } else {
        (solid, clear)
    };
    let mut mesh = egui::Mesh::default();
    let (a, b, c, d) = (
        fade.left_top(),
        fade.right_top(),
        fade.right_bottom(),
        fade.left_bottom(),
    );
    for (point, color) in [(a, near), (b, far), (c, far), (d, near)] {
        mesh.colored_vertex(point, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);

    let centre = pos2(
        if right {
            edge - ARROW_SIZE / 2.0 - 4.0
        } else {
            edge + ARROW_SIZE / 2.0 + 4.0
        },
        viewport.top() + TILE_HEIGHT / 2.0,
    );
    let rect = Rect::from_center_size(centre, Vec2::splat(ARROW_SIZE));
    let response = ui
        .interact(rect, row_id.with(("arrow", right)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::accessibility::label(
        response,
        if right {
            tr!("Show more themes")
        } else {
            tr!("Show earlier themes")
        },
    );
    let painter = ui.painter();
    painter.circle_filled(
        centre,
        ARROW_SIZE / 2.0,
        solid.blend(theme::card_fill(response.hovered())),
    );
    painter.circle_stroke(
        centre,
        ARROW_SIZE / 2.0,
        Stroke::new(1.0, theme::card_border(response.hovered())),
    );
    icons::paint(
        painter,
        Rect::from_center_size(centre, vec2(10.0, 12.0)),
        if right {
            Icon::ChevronRight
        } else {
            Icon::ChevronLeft
        },
        theme::text_primary(),
    );
    response.clicked()
}

/// Moves the focus between tiles with the arrow keys, as radio buttons do.
fn arrow_focus(ui: &Ui, ids: &[Id], columns: usize) {
    let Some(at) = ids.iter().position(|id| ui.memory(|m| m.has_focus(*id))) else {
        return;
    };
    let (left, right, up, down) = ui.input_mut(|input| {
        (
            input.consume_key(egui::Modifiers::NONE, Key::ArrowLeft),
            input.consume_key(egui::Modifiers::NONE, Key::ArrowRight),
            input.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
            input.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
        )
    });
    let next = if left {
        at.checked_sub(1)
    } else if right {
        Some(at + 1).filter(|next| *next < ids.len())
    } else if up {
        at.checked_sub(columns)
    } else if down {
        Some(at + columns).filter(|next| *next < ids.len())
    } else {
        None
    };
    if let Some(next) = next {
        ui.memory_mut(|memory| memory.request_focus(ids[next]));
    }
}

/// One theme as a tile of [`tile_row`].
pub struct Tile<'a> {
    pub id: Id,
    pub name: &'a str,
    pub caption: &'a str,
    /// What a screen reader calls it.
    pub label: String,
    pub selected: bool,
    /// Every row its menu can show, for the menu's width. None: the tile has no menu.
    pub menu_rows: &'a [&'a str],
}

/// Draws a tile: its picture, painted by `preview`, its name and caption, the round mark of the
/// selection and its menu. Returns whether it was picked, and what `menu` answered.
pub fn tile<A>(
    ui: &mut Ui,
    rect: Rect,
    tile: &Tile,
    preview_paint: impl FnOnce(&egui::Painter, Rect),
    mut menu: impl FnMut(&mut Ui) -> Option<A>,
) -> (bool, Option<A>) {
    let id = tile.id;
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response =
        crate::ui::accessibility::label_as(response, egui::Role::RadioButton, tile.label.clone());
    let focused = response.has_focus();
    if response.gained_focus() {
        // Arrow keys can reach a tile that is scrolled out of sight.
        response.scroll_to_me(None);
    }
    if focused {
        // The arrows move between tiles (see `arrow_focus`), not to whatever egui finds nearest.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    let painter = ui.painter().clone();
    let fill = if tile.selected {
        theme::selected_tint(false)
    } else if response.hovered() {
        kit::primary(0.07)
    } else {
        kit::primary(0.03)
    };
    painter.rect_filled(rect, 12.0, fill);
    painter.rect_stroke(
        rect,
        12.0,
        if tile.selected {
            theme::selected_stroke()
        } else {
            Stroke::new(1.0, kit::primary(0.12))
        },
        StrokeKind::Inside,
    );
    if focused {
        painter.rect_stroke(
            rect.expand(2.0),
            14.0,
            Stroke::new(2.0, theme::with_alpha(theme::text_secondary(), 0.7)),
            StrokeKind::Outside,
        );
    }
    let preview = Rect::from_min_size(
        rect.min + Vec2::splat(10.0),
        vec2(rect.width() - 20.0, PREVIEW_HEIGHT),
    );
    preview_paint(&painter, preview);
    painter.rect_stroke(
        preview,
        MINIATURE_RADIUS,
        Stroke::new(1.0, theme::separator()),
        StrokeKind::Inside,
    );

    // The name, its caption and the mark of the selection.
    let text_left = preview.left();
    let name_y = preview.bottom() + 9.0;
    let name = kit::galley(
        ui,
        tile.name,
        kit::size::SUBHEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
        preview.width() - 22.0,
    );
    let name_height = name.size().y;
    painter.galley(pos2(text_left, name_y), name, Color32::PLACEHOLDER);
    let caption = kit::galley(
        ui,
        tile.caption,
        kit::size::CAPTION,
        kit::REGULAR,
        theme::text_secondary(),
        preview.width() - 22.0,
    );
    painter.galley(
        pos2(text_left, name_y + name_height + 1.0),
        caption,
        Color32::PLACEHOLDER,
    );
    let check = Rect::from_center_size(
        pos2(preview.right() - 7.0, name_y + name_height / 2.0),
        Vec2::splat(14.0),
    );
    if tile.selected {
        icons::paint(
            &painter,
            check,
            Icon::CheckCircleFill,
            theme::text_primary(),
        );
    } else {
        icons::paint(
            &painter,
            check,
            Icon::Circle,
            theme::text_secondary().gamma_multiply(0.6),
        );
    }

    let clicked = response.clicked();
    let mut action = None;
    if tile.menu_rows.is_empty() {
        return (clicked, action);
    }
    // The menu: a button over the miniature's corner, and the right-click anywhere on the tile.
    let menu_rect = Rect::from_center_size(
        pos2(preview.right() - 13.0, preview.top() + 13.0),
        Vec2::splat(22.0),
    );
    let menu_response = ui
        .interact(menu_rect, id.with("menu"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let menu_response =
        crate::ui::accessibility::label(menu_response, tr!("Actions for {name}", name = tile.name));
    painter.circle_filled(menu_rect.center(), 11.0, Color32::from_black_alpha(110));
    icons::paint(
        &painter,
        Rect::from_center_size(menu_rect.center(), Vec2::splat(13.0)),
        Icon::Ellipsis,
        Color32::WHITE,
    );
    for popup in [
        kit::menu_popup(&menu_response),
        kit::context_popup(&response),
    ] {
        popup.show(|ui| {
            kit::menu_scope(ui, 0.0);
            kit::menu_fit(ui, tile.menu_rows);
            if let Some(chosen) = menu(ui) {
                action = Some(chosen);
            }
        });
    }
    (clicked, action)
}

/// A row of a tile's menu, which closes the menu when clicked.
pub fn menu_row(ui: &mut Ui, icon: Icon, label: &str, destructive: bool) -> bool {
    let clicked = kit::menu_item(ui, icon, label, true, destructive);
    if clicked {
        ui.close();
    }
    clicked
}

/// A small label over a field of a sheet.
fn caption(ui: &mut Ui, text: &str) {
    ui.label(kit::text(
        text,
        kit::size::SUBHEADLINE,
        kit::MEDIUM,
        theme::text_secondary(),
    ));
    ui.add_space(6.0);
}

/// A choice from a short list, drawn as the sheet's text fields are (same frame, same height) and
/// as wide as they are, with the choices in a menu under it. Returns the index chosen this frame.
fn field_select(
    ui: &mut Ui,
    id: Id,
    icon: Icon,
    labels: &[&str],
    selected: usize,
) -> Option<usize> {
    let current = labels.get(selected).copied().unwrap_or_default();
    let shown = kit::field_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            icons::inline(ui, icon, 13.0, theme::text_secondary());
            ui.label(kit::text(
                current,
                kit::size::BODY,
                kit::REGULAR,
                theme::text_primary(),
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                icons::inline(ui, Icon::ChevronUpDown, 12.0, theme::text_secondary());
            });
        });
    });
    let rect = shown.response.rect;
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response =
        crate::ui::accessibility::label(response, tr!("Based on: {current}", current = current));
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            10.0,
            Stroke::new(2.0, theme::with_alpha(theme::text_secondary(), 0.7)),
            StrokeKind::Outside,
        );
    }
    let mut picked = None;
    kit::menu_popup(&response).show(|ui| {
        kit::menu_scope(ui, rect.width() - 16.0);
        for (index, label) in labels.iter().enumerate() {
            let row = kit::menu_row(
                ui,
                kit::MenuRow {
                    current: index == selected,
                    reserve_icon: false,
                    ..kit::MenuRow::new(label)
                },
            );
            if row.clicked() {
                picked = Some(index);
                ui.close();
            }
        }
    });
    picked
}

/// What a sheet was answered with.
pub enum Outcome {
    Confirm,
    Cancel,
    Stay,
}

/// The sheet that names a theme: Create and Rename. `based_on` adds the choice of the theme a new
/// one starts from.
#[allow(clippy::too_many_arguments)]
pub fn name_dialog(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    subtitle: &str,
    name: &mut String,
    focus: &mut bool,
    problem: Option<&str>,
    action: &str,
    based_on: Option<(&mut usize, &[&str])>,
) -> Outcome {
    let valid = !name.trim().is_empty() && problem.is_none();
    let mut outcome = Outcome::Stay;
    sheet::show(ctx, Id::unique(id), DIALOG_WIDTH, |ui| {
        ui.add_space(24.0);
        sheet::inset(ui, |ui| {
            sheet::header(ui, Icon::Palette, title, subtitle, theme::accent());
            ui.add_space(20.0);
            caption(ui, tr!("Name"));
            crate::ui::chart::settings::templates::text_field(
                ui,
                Id::unique((id, "name")),
                Icon::Tag,
                name,
                tr!("Theme name"),
                focus,
                MAX_NAME_CHARS,
            );
            if let Some(problem) = problem {
                ui.add_space(8.0);
                ui.label(kit::text(
                    problem,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    kit::ORANGE,
                ));
            }
            if let Some((selected, sources)) = based_on {
                ui.add_space(18.0);
                caption(ui, tr!("Based on"));
                if let Some(picked) = field_select(
                    ui,
                    Id::unique((id, "based-on")),
                    Icon::Palette,
                    sources,
                    *selected,
                ) {
                    *selected = picked;
                }
            }
            ui.add_space(22.0);
        });
        sheet::footer(ui, |ui| {
            if kit::sheet_button(ui, action, true, valid).clicked() {
                outcome = Outcome::Confirm;
            }
            if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                outcome = Outcome::Cancel;
            }
        });
    });
    if ctx.input(|input| input.key_pressed(Key::Escape)) {
        outcome = Outcome::Cancel;
    } else if matches!(outcome, Outcome::Stay)
        && valid
        && ctx.input(|input| input.key_pressed(Key::Enter))
    {
        outcome = Outcome::Confirm;
    }
    outcome
}

/// The button that leaves a colour editor for the themes. Quiet, like the rest of the page's
/// chrome: neutral, a little stronger under the pointer.
pub fn back_button(ui: &mut Ui) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(84.0, 24.0), Sense::click());
    let response = crate::ui::accessibility::label(response, tr!("Back to the themes"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let ink = if response.hovered() {
        ui.painter().rect_filled(rect, 6.0, theme::ink(14));
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), vec2(10.0, 12.0)),
        Icon::ChevronLeft,
        ink,
    );
    let text = kit::galley(ui, tr!("Themes"), kit::size::BODY, kit::REGULAR, ink, 60.0);
    ui.painter().galley(
        pos2(rect.left() + 24.0, rect.center().y - text.size().y / 2.0),
        text,
        Color32::PLACEHOLDER,
    );
    response.clicked()
}

/// A colour group's heading, with a menu that resets the `changed` colours of it. Returns whether
/// that was asked.
pub fn group_heading(ui: &mut Ui, label: &str, changed: usize) -> bool {
    let mut reset = false;
    ui.horizontal(|ui| {
        ui.label(kit::text(
            label.to_uppercase(),
            kit::size::CAPTION,
            kit::SEMIBOLD,
            theme::text_secondary(),
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let more = icons::button(
                ui,
                Icon::Ellipsis,
                22.0,
                theme::text_secondary(),
                tr!("Reset this group"),
            );
            kit::menu_popup(&more).show(|ui| {
                let label = match changed {
                    0 => tr!("Nothing to reset").to_owned(),
                    count => tr_n!(count, "Reset {count} color", "Reset {count} colors"),
                };
                // As wide as its one row needs, not a guessed width.
                kit::menu_scope(ui, 0.0);
                kit::menu_fit(ui, &[&label]);
                if kit::menu_item(ui, Icon::Undo, &label, changed > 0, false) {
                    reset = true;
                    ui.close();
                }
            });
        });
    });
    reset
}

/// One colour of a theme being edited.
pub struct ColorRow<'a> {
    /// Which colour this is: the open picker stays with it when rows above come and go.
    pub id: egui::Id,
    pub label: &'a str,
    /// What it is for, shown over the name.
    pub hint: Option<&'a str>,
    pub color: Rgba,
    /// Whether it may be see-through.
    pub translucent: bool,
    pub overridden: bool,
    /// The theme this one started from, and its colour here.
    pub base_name: &'a str,
    pub base_color: Rgba,
}

/// What a colour row asked for.
pub enum ColorEdit {
    Set(Rgba),
    Reset,
}

/// One colour: its swatch (which opens the colour picker), its name, its value, and a reset that
/// is there only while it differs from the base theme's.
pub fn color_row(ui: &mut Ui, row: &ColorRow) -> Option<ColorEdit> {
    ui.scope_builder(egui::UiBuilder::new().scope_id(row.id), |ui| {
        color_line(ui, row)
    })
    .inner
}

fn color_line(ui: &mut Ui, row: &ColorRow) -> Option<ColorEdit> {
    let mut edit = None;
    let color = row.color;
    ui.horizontal(|ui| {
        ui.set_min_height(24.0);
        ui.spacing_mut().item_spacing.x = 10.0;
        let alpha = if row.translucent {
            egui::color_picker::Alpha::OnlyBlend
        } else {
            egui::color_picker::Alpha::Opaque
        };
        let shown = Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a);
        if let Some(picked) = kit::color_well(ui, vec2(34.0, 22.0), row.label, shown, alpha) {
            let [r, g, b, a] = picked.to_srgba_unmultiplied();
            let a = if row.translucent { a } else { 255 };
            edit = Some(ColorEdit::Set(Rgba::new(r, g, b, a)));
        }
        let label = ui.label(kit::text(
            row.label,
            kit::size::BODY,
            if row.overridden { kit::MEDIUM } else { kit::REGULAR },
            theme::text_primary(),
        ));
        if let Some(hint) = row.hint {
            label.on_hover_text(hint);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if row.overridden {
                let back = tr!(
                    "Reset to {theme}'s {color}",
                    theme = row.base_name,
                    color = row.base_color.to_hex()
                );
                if icons::button(ui, Icon::Undo, 22.0, theme::text_secondary(), &back).clicked() {
                    edit = Some(ColorEdit::Reset);
                }
            } else {
                ui.allocate_space(vec2(22.0, 22.0));
            }
            ui.label(
                kit::text(color.to_hex(), kit::size::CAPTION + 0.5, kit::REGULAR, theme::text_secondary())
                    .monospace(),
            )
            .on_hover_text(tr!("Click the swatch to change it. The picker takes #RRGGBB, #RRGGBBAA, RGB values and system colors."));
        });
    });
    edit
}

/// What an import says: the theme, and whether anything in its file was left out.
pub fn imported_message(name: &str, skipped: &[String]) -> String {
    match (skipped.len(), skipped.first()) {
        (0, _) | (_, None) => tr!("Imported “{name}”.", name = name),
        (1, Some(value)) => tr!(
            "Imported “{name}”. One value in the file was not usable and was skipped: {value}",
            name = name,
            value = value
        ),
        (count, Some(value)) => tr_n!(
            count,
            "Imported “{name}”. {count} value in the file was not usable and was skipped, such as: {value}",
            "Imported “{name}”. {count} values in the file were not usable and were skipped, such as: {value}",
            name = name,
            value = value
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Clicker;

    #[test]
    fn a_rows_picker_stays_open_when_something_appears_above_it() {
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        let mut screen = Clicker::new(vec2(600.0, 600.0));
        let row = |warned: bool| {
            move |ui: &mut Ui| {
                // A contrast warning comes and goes while a colour is dragged.
                if warned {
                    ui.label("hard to read");
                }
                color_row(
                    ui,
                    &ColorRow {
                        id: egui::Id::unique("row-under-test"),
                        label: "Text color",
                        hint: None,
                        color: Rgba::hex(0x808080),
                        translucent: false,
                        overridden: false,
                        base_name: "Dark",
                        base_color: Rgba::hex(0xFFFFFF),
                    },
                );
            }
        };
        screen.frame(Vec::new(), &mut row(false));
        // The swatch leads the row.
        screen.click_at(egui::pos2(20.0, 14.0), &mut row(false));
        assert!(screen.popup_open(), "the swatch opens the picker");
        screen.frame(Vec::new(), &mut row(true));
        screen.frame(Vec::new(), &mut row(true));
        assert!(screen.popup_open(), "the warning closed the picker");
        screen.frame(Vec::new(), &mut row(false));
        assert!(screen.popup_open(), "its leaving closed the picker");
    }
}
