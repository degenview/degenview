//! The vertical tool strip down the left edge of a chart window (Swift `ToolSidebar`): the
//! drawing tools at the top; the trading panel and the alerts bell at the bottom.
//!
//! What is on the strip is a list ([`entries`]), where each entry goes and which give way on a
//! short window is [`layout`]'s, and a tile draws itself ([`tile`]), with a menu beside it when it
//! has one ([`flyout`]). A new tile is a new entry.

mod cursor_menu;
mod entries;
mod flyout;
mod layout;
mod menu_parts;
#[cfg(test)]
mod tests;
mod tile;
mod tool_menu;

use self::entries::{Content, Press};
use crate::model::drawings::favorites::Favorite;
use crate::model::drawings::synced::Reach;
use crate::model::{CursorMode, MagnetMode, Tool};
use crate::store::drawing_template::DrawingPrefs;
use crate::ui::theme;
use crate::ui::workspace::hand::Hand;
use eframe::egui::Ui;
use std::sync::Arc;

pub use self::flyout::close_menu_on_escape;
pub use self::layout::WIDTH;

pub struct ToolSidebarInput {
    /// What the pointer holds: the tile of it is lit.
    pub hand: Hand,
    /// The remembered options: the tool each tile with a menu shows, and the switches. Their
    /// `cursor` is the saved one; the strip shows this tab's, `hand.cursor`.
    pub prefs: DrawingPrefs,
    pub zoom: ZoomState,
    pub drawings: DrawingsState,
    pub paper_open: bool,
    /// Alerts fired since the Alerts window was last looked at.
    pub unseen_alerts: usize,
    /// The tools and cursors starred in the menus, in the user's order.
    pub favorites: Arc<Vec<Favorite>>,
}

/// What can be zoomed.
#[derive(Clone, Copy, Debug)]
pub struct ZoomState {
    /// Zoom In needs a market chart to zoom.
    pub has_market: bool,
    /// The focused chart has a zoom to go back from, so Zoom out is offered under Zoom in.
    pub can_zoom_out: bool,
}

/// The tab's drawings, which the strip locks and hides together.
#[derive(Clone, Copy, Debug)]
pub struct DrawingsState {
    /// There is at least one drawing to lock or hide.
    pub any: bool,
    /// Every drawing on the tab is locked (and there is at least one).
    pub all_locked: bool,
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolSidebarAction {
    /// Arm `tool` (a tile, or a row of a menu). Arming the armed tool changes nothing.
    Arm(Tool),
    /// Arm the Zoom In mode. Arming it again changes nothing.
    ArmZoomIn,
    /// Go back to the view the last zoom came from.
    ZoomOut,
    SetMagnet(MagnetMode),
    ToggleKeepDrawing,
    /// How far new drawings are shared from now on.
    SetDrawingSync(Option<Reach>),
    ToggleLockAll,
    ToggleHideAll,
    TogglePaper,
    OpenAlerts,
    /// Star `item`, or take its star away. The menu stays open.
    ToggleFavorite(Favorite),
    /// Put the pointer on this cursor (and put any armed tool or Zoom In down).
    SetCursor(CursorMode),
    /// Turn the values tooltip on long press on or off. The menu stays open.
    ToggleValuesTooltip,
}

pub fn show(ui: &mut Ui, input: &ToolSidebarInput) -> Vec<ToolSidebarAction> {
    let strip = ui.max_rect();
    ui.painter().rect_filled(strip, 0.0, theme::chrome());
    let mut actions = Vec::new();
    let (head, foot) = (entries::head(input), entries::foot(input));
    for (rect, entry) in layout::arrange(strip, &head, &foot) {
        match &entry.content {
            Content::Rule => {
                ui.painter().rect_filled(rect, 0.5, theme::separator());
            }
            Content::Tile(tile, Press::Ask(action)) => {
                if tile.show(ui, rect, strip.right()).clicked() {
                    actions.push(*action);
                }
            }
            Content::Tile(tile, Press::Menu(menu, pick)) => {
                let picked = menu.show_tile(ui, rect, strip.right(), tile, |ui| {
                    menu.show_rows(ui, input, &mut actions);
                });
                if picked {
                    actions.push(*pick);
                }
            }
        }
    }
    actions
}
