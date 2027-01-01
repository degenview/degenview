//! The menus beside the strip's tiles: which there are, the tile that opens one, and Escape.

use super::cursor_menu::{self, CursorMenuAction};
use super::tile::{Tile, tile_id};
use super::{ToolSidebarAction, ToolSidebarInput, tool_menu};
use crate::i18n::tr;
use crate::model::drawings::favorites::Favorite;
use crate::model::drawings::tool_menu::ToolMenu;
use crate::ui::{accessibility, kit, theme};
use eframe::egui::{
    self, Id, Rect, RectAlign, Response, Sense, SetOpenCommand, Stroke, Ui, Vec2, vec2,
};

/// Side of the square in a menu tile's bottom-right corner that opens its menu: the arrow.
pub const FLYOUT_CORNER: f32 = 16.0;

/// A menu a tile of the strip opens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flyout {
    Cursors,
    Tools(ToolMenu),
}

impl Flyout {
    fn all() -> impl Iterator<Item = Self> {
        std::iter::once(Self::Cursors).chain(ToolMenu::ALL.into_iter().map(Self::Tools))
    }

    /// The key of the tile that opens it.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Cursors => "cursor",
            Self::Tools(ToolMenu::Lines) => "lines",
            Self::Tools(ToolMenu::Fib) => "fib",
            Self::Tools(ToolMenu::Patterns) => "patterns",
            Self::Tools(ToolMenu::Forecast) => "forecast",
            Self::Tools(ToolMenu::Shapes) => "group",
            Self::Tools(ToolMenu::Notes) => "notes",
        }
    }

    /// What the tile's arrow is called, for the hover text and screen readers.
    fn arrow_label(self) -> &'static str {
        match self {
            Self::Cursors => tr!("More cursors"),
            Self::Tools(ToolMenu::Lines) => tr!("More lines, channels and pitchforks"),
            Self::Tools(ToolMenu::Fib) => tr!("More Fibonacci and Gann tools"),
            Self::Tools(ToolMenu::Patterns) => {
                tr!("More chart patterns, Elliott waves and cycles")
            }
            Self::Tools(ToolMenu::Forecast) => {
                tr!("More forecasting, volume and measurement tools")
            }
            Self::Tools(ToolMenu::Shapes) => tr!("More brushes, arrows and shapes"),
            Self::Tools(ToolMenu::Notes) => tr!("More text and notes"),
        }
    }

    /// The popup's width: as wide as its longest row, measured from the names in use.
    pub fn width(self, ui: &Ui) -> f32 {
        match self {
            Self::Cursors => cursor_menu::width(ui),
            Self::Tools(menu) => tool_menu::width(ui, menu),
        }
    }

    /// The id of its popup, which is egui's default for the tile's response.
    pub fn popup_id(self) -> Id {
        tile_id(self.key()).with("popup")
    }

    /// The menu's content.
    pub fn show_rows(
        self,
        ui: &mut Ui,
        input: &ToolSidebarInput,
        actions: &mut Vec<ToolSidebarAction>,
    ) {
        match self {
            Self::Cursors => {
                let (cursor, tooltip) = (input.hand.cursor, input.prefs.values_tooltip);
                let asked = cursor_menu::show(ui, cursor, tooltip, &input.favorites);
                actions.extend(asked.into_iter().map(|action| match action {
                    CursorMenuAction::Set(mode) => ToolSidebarAction::SetCursor(mode),
                    CursorMenuAction::ToggleFavorite(mode) => {
                        ToolSidebarAction::ToggleFavorite(Favorite::Cursor(mode))
                    }
                    CursorMenuAction::ToggleValuesTooltip => ToolSidebarAction::ToggleValuesTooltip,
                }));
            }
            Self::Tools(menu) => tool_menu::show(ui, input, actions, menu),
        }
    }

    /// Draws `tile` with this menu beside it, its content what `rows` draws. This is TradingView's
    /// tile with a flyout:
    ///
    /// - a click on the tile asks for what it shows (`true` is returned), unless the pointer
    ///   already holds that (the tile is lit): then the same click opens the menu, or shuts it
    ///   again;
    /// - the arrow, the small triangle in the tile's bottom-right corner, and the Right arrow key
    ///   open or shut the menu and never arm anything;
    /// - a right-click does nothing.
    pub fn show_tile(
        self,
        ui: &mut Ui,
        rect: Rect,
        strip_right: f32,
        tile: &Tile,
        rows: impl FnOnce(&mut Ui),
    ) -> bool {
        let width = self.width(ui);
        let response = tile.show(ui, rect, strip_right);
        let arrow = self.arrow(ui, rect, tile, &response);
        let clicked = response.clicked();
        let toggle = arrow.clicked()
            || (clicked && tile.lit)
            || (response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::ArrowRight)));
        egui::Popup::menu(&response)
            .open_memory(toggle.then_some(SetOpenCommand::Toggle))
            .align(RectAlign::RIGHT_START)
            .align_alternatives(&[RectAlign::RIGHT_END])
            .gap(10.0)
            // A star is clicked inside the menu without picking anything, and a switch keeps it
            // open: only a pick (which closes the menu itself) or a click outside closes it.
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .frame(kit::menu_frame())
            .width(width)
            .show(rows);
        clicked && !tile.lit
    }

    /// The triangle that says the tile has a menu, and opens it; it brightens under the pointer.
    fn arrow(self, ui: &Ui, rect: Rect, tile: &Tile, tile_response: &Response) -> Response {
        let corner = Rect::from_min_size(
            rect.right_bottom() - Vec2::splat(FLYOUT_CORNER),
            Vec2::splat(FLYOUT_CORNER),
        );
        // Made after the tile, so it is the one the pointer lands on where the two overlap.
        let response = ui
            .interact(corner, tile.id().with("arrow"), Sense::click())
            .on_hover_text(self.arrow_label());
        let response = accessibility::label(response, self.arrow_label());
        let tip = rect.right_bottom() - vec2(4.0, 4.0);
        let tint = if response.hovered() || tile_response.hovered() {
            theme::text_primary()
        } else {
            kit::primary(0.75)
        };
        ui.painter().add(egui::Shape::convex_polygon(
            vec![tip, tip - vec2(5.0, 0.0), tip - vec2(0.0, 5.0)],
            tint.gamma_multiply(if response.hovered() { 1.0 } else { 0.7 }),
            Stroke::NONE,
        ));
        response
    }
}

/// Whether an open menu of the strip lies over `rect`. A popup anywhere else (a toolbar menu,
/// another window's) is not the strip's business.
pub fn open_menu_covers(ctx: &egui::Context, rect: Rect) -> bool {
    Flyout::all()
        .map(Flyout::popup_id)
        .filter(|popup| egui::Popup::is_id_open(ctx, *popup))
        .filter_map(|popup| ctx.memory(|memory| memory.area_rect(popup)))
        .any(|menu| menu.intersects(rect))
}

/// Closes an open tool menu on Escape and spends the key, so that it does not also put the tool
/// down, end a draft or deselect a drawing behind the menu: Escape closes the menu first, as it
/// does on TradingView. egui's popup closes on any Escape without taking it, and the charts read
/// the key before the strip is drawn: call this first in the frame, as the favorites bar's and
/// the chart scale menu's callers do.
pub fn close_menu_on_escape(ctx: &egui::Context) -> bool {
    let Some(popup) = Flyout::all()
        .map(Flyout::popup_id)
        .find(|popup| egui::Popup::is_id_open(ctx, *popup))
    else {
        return false;
    };
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        egui::Popup::close_id(ctx, popup);
        return true;
    }
    false
}
