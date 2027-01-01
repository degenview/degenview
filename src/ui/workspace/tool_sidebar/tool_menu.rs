//! The menu of a tool tile: a heading for each group and a row for each tool, with the star that
//! makes it a favorite.

use super::flyout::Flyout;
use super::menu_parts::{Landing, ROW_STAR, name_width, row_star_target};
use super::{ToolSidebarAction, ToolSidebarInput};
use crate::model::Tool;
use crate::model::drawings::favorites::Favorite;
use crate::model::drawings::tool_menu::ToolMenu;
use crate::ui::drawing::tool_icon::tool_icon;
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, shortcut, theme};
use eframe::egui::{self, Id, Rect, Sense, Ui, Vec2, pos2, vec2};

/// The height of one row of a menu.
const ROW_HEIGHT: f32 = 30.0;
/// What a row keeps to the right of its name: the check and the star.
const ROW_END_ROOM: f32 = 96.0;
/// What the shortcut takes between the name and the check.
const ROW_HINT_ROOM: f32 = 56.0;

/// The popup's width: the longest row (its name, and the shortcut's room when it has one, the
/// check and the star) and the frame. Measured from the names in use, so a language with longer
/// ones is not cut.
pub fn width(ui: &Ui, menu: ToolMenu) -> f32 {
    let widest = menu
        .tools()
        .map(|tool| {
            let hint = if shortcut::tool(tool).is_some() {
                ROW_HINT_ROOM
            } else {
                0.0
            };
            name_width(ui, tool.label()) + ROW_END_ROOM + hint
        })
        .fold(0.0, f32::max);
    // The list scrolls when the window is short: its bar, even a floating one, keeps its width
    // off the rows' right edge.
    let scroll = &ui.spacing().scroll;
    (widest + scroll.allocated_width().max(scroll.floating_width) + kit::MENU_FRAME_MARGIN).ceil()
}

/// The height of the whole list: a heading for each group and a row for each tool.
fn height(menu: ToolMenu) -> f32 {
    let groups = menu.groups().len();
    menu.tools().count() as f32 * ROW_HEIGHT
        + groups as f32 * 20.0
        + (groups - 1) as f32 * 6.0
        + 4.0
}

/// A menu of tools: a heading for each group and one row per tool. Rows are focusable, so the
/// arrow keys move through them and Return picks one.
pub fn show(
    ui: &mut Ui,
    input: &ToolSidebarInput,
    actions: &mut Vec<ToolSidebarAction>,
    menu: ToolMenu,
) {
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    // Room from where the menu starts down to the window's foot.
    let room = (ui.ctx().content_rect().bottom() - ui.next_widget_position().y - 16.0).max(160.0);
    let max_height = room.min(height(menu));
    // A popup's area starts out short; the menu says how tall it wants to be.
    ui.set_max_height(max_height);
    ui.set_min_height(max_height);
    let shown = input.prefs.menu_tool(menu);
    let mut first = true;
    let landing = Landing::new(Id::unique((
        "tool-sidebar-menu-focused",
        Flyout::Tools(menu).key(),
    )));
    egui::ScrollArea::vertical()
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for group in menu.groups() {
                if !first {
                    ui.add_space(6.0);
                }
                first = false;
                ui.add_space(4.0);
                let heading = group.title().to_uppercase();
                ui.label(kit::text(
                    heading,
                    kit::size::CAPTION,
                    kit::SEMIBOLD,
                    theme::text_tertiary(),
                ));
                ui.add_space(3.0);
                for tool in Tool::in_group(*group) {
                    let selected = input.hand.tool == tool;
                    let favorite = input.favorites.contains(&Favorite::Tool(tool));
                    let (response, star) = menu_row(ui, tool, selected, favorite);
                    if star.clicked() {
                        actions.push(ToolSidebarAction::ToggleFavorite(Favorite::Tool(tool)));
                    }
                    // Land the keyboard on the armed tool (or the tile's) when it opens.
                    if selected || (input.hand.tool == Tool::Cursor && tool == shown) {
                        landing.land(ui, &response);
                    }
                    if response.clicked() {
                        actions.push(ToolSidebarAction::Arm(tool));
                        landing.reset(ui);
                        ui.close();
                    }
                }
            }
        });
    landing.settle(ui);
}

/// One row of a menu: glyph, name, the shortcut that arms the tool (if it has one), a check on the
/// armed tool and the star that marks it a favorite. Returns the row's response and the star's:
/// the star is a target of its own on top of the row, so a click on it never picks the tool.
fn menu_row(
    ui: &mut Ui,
    tool: Tool,
    selected: bool,
    favorite: bool,
) -> (egui::Response, egui::Response) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    let response = crate::ui::accessibility::label(response, tool.label());
    // Made after the row, so it is the one the pointer lands on where the two overlap.
    let star = kit::star_button(
        ui,
        row_star_target(rect),
        Id::unique(("tool-sidebar-star", tool)),
        tool.label(),
        favorite,
    );
    let highlighted = response.hovered() || star.hovered() || response.has_focus();
    let painter = ui.painter();
    if highlighted {
        painter.rect_filled(rect, 6.0, theme::selected_tint(true));
    }
    let color = theme::text_primary();
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(17.0)),
        tool_icon(tool),
        color,
    );
    // The shortcut sits between the name and the check.
    let hint = shortcut::tool(tool).map(|shortcut| shortcut.label());
    let hint_width = if hint.is_some() { ROW_HINT_ROOM } else { 0.0 };
    let galley = kit::galley(
        ui,
        tool.label(),
        kit::size::BODY,
        kit::REGULAR,
        color,
        width - ROW_END_ROOM - hint_width,
    );
    ui.painter().galley(
        pos2(rect.left() + 38.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    if let Some(hint) = hint {
        let tint = if highlighted {
            theme::text_secondary()
        } else {
            theme::text_tertiary()
        };
        let galley = kit::galley(
            ui,
            &hint,
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            tint,
            hint_width,
        );
        ui.painter().galley(
            pos2(
                rect.right() - 56.0 - galley.size().x,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            tint,
        );
    }
    if selected {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(
                pos2(rect.right() - 40.0, rect.center().y),
                Vec2::splat(12.0),
            ),
            Icon::Check,
            color,
        );
    }
    kit::paint_star(ui, &star, favorite, highlighted, None, ROW_STAR);
    (response, star)
}
