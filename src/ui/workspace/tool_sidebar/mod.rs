//! The vertical tool strip down the left edge of a chart window (Swift `ToolSidebar`): the
//! drawing tools at the top; the trading panel and the alerts bell at the bottom.

mod cursor_menu;
#[cfg(test)]
mod tests;

use self::cursor_menu::CursorMenuAction;
use crate::i18n::{tr, tr_n};
use crate::model::drawings::favorites::Favorite;
use crate::model::drawings::synced::Reach;
use crate::model::{CursorMode, MagnetMode, Tool, ToolGroup};
use crate::ui::drawing::tool_icon::{cursor_icon, tool_icon};
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, shortcut, theme};
use eframe::egui::{
    self, Color32, Id, Pos2, Rect, RectAlign, Sense, SetOpenCommand, Stroke, StrokeKind, Ui, Vec2,
    pos2, vec2,
};
use std::sync::Arc;
use std::time::Duration;

pub const WIDTH: f32 = 44.0;
const BUTTON: f32 = 34.0;
const ICON: f32 = 18.0;
const SPACING: f32 = 6.0;
/// How long the pointer rests on a tile before its label appears beside the strip.
const TOOLTIP_DELAY: Duration = Duration::from_millis(250);

pub struct ToolSidebarInput {
    pub active_tool: Tool,
    /// The cursor the pointer rests on, shown on the first tile and ticked in its menu.
    pub cursor: CursorMode,
    /// Whether holding the button still shows the values of the bar under the pointer.
    pub values_tooltip: bool,
    /// The Zoom In mode is on: a drag on a plot selects the rectangle to zoom to.
    pub zoom_armed: bool,
    /// The focused chart has a zoom to go back from, so Zoom out is offered under Zoom in.
    pub can_zoom_out: bool,
    /// The tool the grouped brushes, arrows and shapes tile shows and arms: the last one used.
    pub group_tool: Tool,
    /// The tool the Lines tile shows and arms: the last one used from its menu.
    pub line_tool: Tool,
    /// The tool the text and notes tile shows and arms: the last one used from its menu.
    pub note_tool: Tool,
    /// The tool the chart patterns, Elliott waves and cycles tile shows and arms: the last one
    /// used from its menu.
    pub pattern_tool: Tool,
    /// The tool the forecasting, volume and measurement tile shows and arms: the last one used
    /// from its menu.
    pub forecast_tool: Tool,
    /// The tool the Fibonacci and Gann tile shows and arms: the last one used from its menu.
    pub fib_tool: Tool,
    pub magnet: MagnetMode,
    pub keep_drawing: bool,
    /// How far a new drawing is shared.
    pub drawing_sync: Option<Reach>,
    pub hide_all: bool,
    /// Every drawing on the tab is locked (and there is at least one).
    pub all_locked: bool,
    /// There is at least one drawing to lock or hide.
    pub has_drawings: bool,
    pub paper_open: bool,
    /// Zoom In needs a market chart to zoom.
    pub has_market: bool,
    /// Alerts fired since the Alerts window was last looked at.
    pub unseen_alerts: usize,
    /// The tools and cursors starred in the menus, in the user's order.
    pub favorites: Arc<Vec<Favorite>>,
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

/// How an active tile is drawn: a lit accent tile for an armed tool, or a tinted glyph on a
/// soft wash for a toggle (a panel open, replay running).
#[derive(Clone, Copy, Eq, PartialEq)]
enum Active {
    Off,
    Filled,
    Tinted,
}

struct Tile<'a> {
    icon: Icon,
    label: &'a str,
    tooltip: &'a str,
    active: Active,
    /// The colour of a lit tile; `None` is the neutral grey of every other selected surface.
    tint: Option<Color32>,
    enabled: bool,
    badge: usize,
    /// Identity of the tile when its tooltip changes with its state; empty uses the tooltip.
    key: &'a str,
    /// A one-letter caption in the corner (the magnet's strength).
    mark: Option<&'a str>,
}

/// A tile at the top of the strip: one tool, or a tile that opens a menu of them.
#[derive(Clone, Copy)]
enum Slot {
    /// The cursor: its tile shows the cursor in force and opens the cursor menu.
    Cursor,
    Tool(Tool, Icon, &'static str),
    Menu(Menu),
}

/// The menus a tile opens: the lines, channels and pitchforks; the Fibonacci and Gann tools; the
/// chart patterns, Elliott waves and cycles; the forecasting, volume and measurement tools; the
/// brushes, arrows and shapes; and the text and notes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Menu {
    Lines,
    Fib,
    Patterns,
    Forecast,
    Shapes,
    Notes,
}

impl Menu {
    const ALL: [Menu; 6] = [
        Self::Lines,
        Self::Fib,
        Self::Patterns,
        Self::Forecast,
        Self::Shapes,
        Self::Notes,
    ];

    fn groups(self) -> &'static [ToolGroup] {
        match self {
            Self::Lines => &ToolGroup::LINE_MENU,
            Self::Fib => &ToolGroup::FIB_MENU,
            Self::Patterns => &ToolGroup::PATTERN_MENU,
            Self::Forecast => &ToolGroup::FORECAST_MENU,
            Self::Shapes => &ToolGroup::MENU,
            Self::Notes => &ToolGroup::NOTE_MENU,
        }
    }

    fn contains(self, tool: Tool) -> bool {
        self.groups().contains(&tool.spec().group)
    }

    /// The tool the tile shows and arms.
    fn tool(self, input: &ToolSidebarInput) -> Tool {
        match self {
            Self::Lines => input.line_tool,
            Self::Fib => input.fib_tool,
            Self::Patterns => input.pattern_tool,
            Self::Forecast => input.forecast_tool,
            Self::Shapes => input.group_tool,
            Self::Notes => input.note_tool,
        }
    }

    /// The popup's width: the longest row (its name, and the shortcut's room when it has one, the
    /// check and the star) and the frame. Measured from the names in use, so a language with longer
    /// ones is not cut.
    fn width(self, ui: &Ui) -> f32 {
        let text = |text: &str| {
            kit::galley(
                ui,
                text,
                kit::size::BODY,
                kit::REGULAR,
                Color32::PLACEHOLDER,
                f32::INFINITY,
            )
            .size()
            .x
        };
        let widest = self
            .groups()
            .iter()
            .flat_map(|group| Tool::in_group(*group))
            .map(|tool| {
                let hint = if shortcut::tool(tool).is_some() {
                    ROW_HINT_ROOM
                } else {
                    0.0
                };
                text(tool.label()) + ROW_END_ROOM + hint
            })
            .fold(0.0, f32::max);
        // The list scrolls when the window is short: its bar, even a floating one, keeps its width
        // off the rows' right edge.
        let scroll = &ui.spacing().scroll;
        (widest + scroll.allocated_width().max(scroll.floating_width) + kit::MENU_FRAME_MARGIN)
            .ceil()
    }

    /// The height of the whole list: a heading for each group and a row for each tool.
    fn height(self) -> f32 {
        let groups = self.groups();
        let rows: usize = groups
            .iter()
            .map(|group| Tool::in_group(*group).count())
            .sum();
        rows as f32 * ROW_HEIGHT
            + groups.len() as f32 * 20.0
            + (groups.len() - 1) as f32 * 6.0
            + 4.0
    }

    fn key(self) -> &'static str {
        match self {
            Self::Lines => "lines",
            Self::Fib => "fib",
            Self::Patterns => "patterns",
            Self::Forecast => "forecast",
            Self::Shapes => "group",
            Self::Notes => "notes",
        }
    }

    fn arrow_label(self) -> &'static str {
        match self {
            Self::Lines => tr!("More lines, channels and pitchforks"),
            Self::Fib => tr!("More Fibonacci and Gann tools"),
            Self::Patterns => tr!("More chart patterns, Elliott waves and cycles"),
            Self::Forecast => tr!("More forecasting, volume and measurement tools"),
            Self::Shapes => tr!("More brushes, arrows and shapes"),
            Self::Notes => tr!("More text and notes"),
        }
    }
}

fn slots() -> [Slot; 8] {
    [
        Slot::Cursor,
        Slot::Menu(Menu::Lines),
        Slot::Menu(Menu::Fib),
        Slot::Menu(Menu::Patterns),
        Slot::Menu(Menu::Forecast),
        Slot::Menu(Menu::Shapes),
        Slot::Menu(Menu::Notes),
        Slot::Tool(Tool::Ruler, Icon::Ruler, tr!("Ruler")),
    ]
}

/// The height of one row of a menu.
const ROW_HEIGHT: f32 = 30.0;

pub fn show(ui: &mut Ui, input: &ToolSidebarInput) -> Vec<ToolSidebarAction> {
    let mut actions = Vec::new();
    let strip = ui.max_rect();
    let painter = ui.painter();
    painter.rect_filled(strip, 0.0, theme::chrome());

    let x = strip.center().x - BUTTON / 2.0;
    let mut y = strip.top() + 10.0;
    for slot in slots() {
        let rect = Rect::from_min_size(pos2(x, y), Vec2::splat(BUTTON));
        match slot {
            Slot::Cursor => cursor_tile(ui, rect, input, strip.right(), &mut actions),
            Slot::Tool(tool, icon, label) => {
                let tile = Tile {
                    icon,
                    label,
                    tooltip: label,
                    // The crosshair is the resting state, so like Swift's default nothing is lit
                    // until a drawing tool is armed; clicking it disarms whichever one is.
                    active: if input.active_tool == tool && tool != Tool::Cursor {
                        Active::Filled
                    } else {
                        Active::Off
                    },
                    tint: None,
                    enabled: true,
                    badge: 0,
                    key: "",
                    mark: None,
                };
                if tile_button(ui, rect, &tile, strip.right()).clicked() {
                    actions.push(ToolSidebarAction::Arm(tool));
                }
            }
            Slot::Menu(menu) => menu_tile(ui, rect, input, strip.right(), &mut actions, menu),
        }
        y += BUTTON + SPACING;
    }

    // Zoom in sits under the ruler, as TradingView's does. It is a mode of the pointer rather
    // than a drawing tool, so it is lit from its own state. Zoom out appears under it only while
    // the focused chart has a zoom to go back from, and the options below make room.
    let zoom = |icon, label, active| Tile {
        icon,
        label,
        tooltip: label,
        active,
        tint: None,
        enabled: input.has_market,
        badge: 0,
        key: "",
        mark: None,
    };
    // Like the options below, they give way to the bottom group on a short window.
    let limit = strip.bottom() - 135.0 - 10.0;
    let rect = Rect::from_min_size(pos2(x, y), Vec2::splat(BUTTON));
    let lit = if input.zoom_armed {
        Active::Filled
    } else {
        Active::Off
    };
    if rect.bottom() <= limit
        && tile_button(
            ui,
            rect,
            &zoom(Icon::ZoomIn, tr!("Zoom in"), lit),
            strip.right(),
        )
        .clicked()
    {
        actions.push(ToolSidebarAction::ArmZoomIn);
    }
    y += BUTTON + SPACING;
    if input.can_zoom_out && y + BUTTON <= limit {
        let rect = Rect::from_min_size(pos2(x, y), Vec2::splat(BUTTON));
        let tile = zoom(Icon::ZoomOut, tr!("Zoom out"), Active::Off);
        if tile_button(ui, rect, &tile, strip.right()).clicked() {
            actions.push(ToolSidebarAction::ZoomOut);
        }
        y += BUTTON + SPACING;
    }

    // The drawing options: magnet, keep drawing, lock and hide. They take the room the bottom
    // group leaves; on a short window the last ones are dropped (their shortcuts and the plot's
    // menu still reach them).
    y += 2.0;
    ui.painter().rect_filled(
        Rect::from_center_size(pos2(strip.center().x, y - SPACING / 2.0), vec2(22.0, 1.0)),
        0.5,
        theme::separator(),
    );
    y += SPACING / 2.0 + 2.0;
    let toggle = |icon, label, tooltip, key, active_on: bool, enabled, mark| Tile {
        icon,
        label,
        tooltip,
        active: if active_on {
            Active::Tinted
        } else {
            Active::Off
        },
        tint: None,
        enabled,
        badge: 0,
        key,
        mark,
    };
    let options = [
        (
            toggle(
                Icon::Magnet,
                tr!("Magnet"),
                input.magnet.label(),
                "magnet",
                input.magnet != MagnetMode::Off,
                true,
                match input.magnet {
                    MagnetMode::Off => None,
                    MagnetMode::Weak => Some("W"),
                    MagnetMode::Strong => Some("S"),
                },
            ),
            ToolSidebarAction::SetMagnet(input.magnet.next()),
        ),
        (
            toggle(
                Icon::KeepDrawing,
                tr!("Keep drawing"),
                if input.keep_drawing {
                    tr!("Keep drawing: on (stay on the tool)")
                } else {
                    tr!("Keep drawing: off (back to the crosshair)")
                },
                "keep",
                input.keep_drawing,
                true,
                None,
            ),
            ToolSidebarAction::ToggleKeepDrawing,
        ),
        (
            toggle(
                Icon::Globe,
                tr!("Sync new drawings"),
                match input.drawing_sync {
                    None => tr!("New drawings: no sync"),
                    Some(Reach::Layout) => tr!("New drawings: sync in layout"),
                    Some(Reach::Global) => tr!("New drawings: sync globally"),
                },
                "sync",
                input.drawing_sync.is_some(),
                true,
                match input.drawing_sync {
                    None => None,
                    Some(Reach::Layout) => Some("L"),
                    Some(Reach::Global) => Some("G"),
                },
            ),
            ToolSidebarAction::SetDrawingSync(match input.drawing_sync {
                None => Some(Reach::Layout),
                Some(Reach::Layout) => Some(Reach::Global),
                Some(Reach::Global) => None,
            }),
        ),
        (
            toggle(
                if input.all_locked {
                    Icon::LockFill
                } else {
                    Icon::LockOpen
                },
                tr!("Lock all drawings"),
                if input.all_locked {
                    tr!("Unlock all drawings")
                } else {
                    tr!("Lock all drawings")
                },
                "lock",
                input.all_locked,
                input.has_drawings,
                None,
            ),
            ToolSidebarAction::ToggleLockAll,
        ),
        (
            toggle(
                if input.hide_all {
                    Icon::EyeSlash
                } else {
                    Icon::Eye
                },
                tr!("Hide all drawings"),
                if input.hide_all {
                    tr!("Show all drawings")
                } else {
                    tr!("Hide all drawings")
                },
                "hide",
                input.hide_all,
                input.has_drawings || input.hide_all,
                None,
            ),
            ToolSidebarAction::ToggleHideAll,
        ),
    ];
    for (tile, action) in options {
        if y + BUTTON > limit {
            break;
        }
        let rect = Rect::from_min_size(pos2(x, y), Vec2::splat(BUTTON));
        if tile_button(ui, rect, &tile, strip.right()).clicked() {
            actions.push(action);
        }
        y += BUTTON + SPACING;
    }

    // The bottom group, laid out upwards from the strip's foot.
    let mut y = strip.bottom() - 10.0 - BUTTON;
    let bell = Rect::from_min_size(pos2(x, y), Vec2::splat(BUTTON));
    let bell_label = if input.unseen_alerts > 0 {
        tr_n!(
            input.unseen_alerts,
            "View Price Alerts, {count} new",
            "View Price Alerts, {count} new"
        )
    } else {
        tr!("View Price Alerts").to_owned()
    };
    if tile_button(
        ui,
        bell,
        &Tile {
            icon: Icon::Bell,
            label: &bell_label,
            tooltip: tr!("View Price Alerts"),
            active: Active::Off,
            tint: None,
            enabled: true,
            badge: input.unseen_alerts,
            key: "",
            mark: None,
        },
        strip.right(),
    )
    .clicked()
    {
        actions.push(ToolSidebarAction::OpenAlerts);
    }

    // A short inset rule between the groups.
    y -= SPACING + 1.0 + 2.0;
    ui.painter().rect_filled(
        Rect::from_center_size(pos2(strip.center().x, y + 0.5), vec2(22.0, 1.0)),
        0.5,
        theme::separator(),
    );
    y -= 2.0 + SPACING + BUTTON;

    let paper = Rect::from_min_size(pos2(x, y), Vec2::splat(BUTTON));
    if tile_button(
        ui,
        paper,
        &Tile {
            icon: Icon::ArrowLeftRight,
            label: if input.paper_open {
                tr!("Hide trading panel")
            } else {
                tr!("Show trading panel")
            },
            tooltip: if input.paper_open {
                tr!("Hide trading panel")
            } else {
                tr!("Trading panel")
            },
            active: if input.paper_open {
                Active::Tinted
            } else {
                Active::Off
            },
            tint: None,
            enabled: true,
            badge: 0,
            key: "",
            mark: None,
        },
        strip.right(),
    )
    .clicked()
    {
        actions.push(ToolSidebarAction::TogglePaper);
    }

    actions
}

/// Side of the square in a menu tile's bottom-right corner that opens its menu: the arrow.
const FLYOUT_CORNER: f32 = 16.0;

/// The id of the tile that has `key` (a tile whose tooltip changes with its state names itself).
fn tile_id(key: &str) -> Id {
    Id::unique(("tool-sidebar", key))
}

/// The key of the cursor tile, the one tile with a menu that is not a `Menu`.
const CURSOR_KEY: &str = "cursor";

/// The popups the strip's own tiles open: the cursor menu and each grouped tile's menu.
/// A popup anywhere else (a toolbar menu, another window's) is not the strip's business.
fn strip_popups() -> impl Iterator<Item = Id> {
    std::iter::once(CURSOR_KEY)
        .chain(Menu::ALL.iter().map(|menu| menu.key()))
        .map(|key| tile_id(key).with("popup"))
}

/// Closes an open tool menu on Escape and spends the key, so that it does not also put the tool
/// down, end a draft or deselect a drawing behind the menu: Escape closes the menu first, as it
/// does on TradingView. egui's popup closes on any Escape without taking it, and the charts read
/// the key before the strip is drawn: call this first in the frame, as the favorites bar's and
/// the chart scale menu's callers do.
pub fn close_menu_on_escape(ctx: &egui::Context) -> bool {
    let Some(popup) = strip_popups().find(|popup| egui::Popup::is_id_open(ctx, *popup)) else {
        return false;
    };
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        egui::Popup::close_id(ctx, popup);
        return true;
    }
    false
}

/// A tile with a menu beside it, which is TradingView's tile with a flyout:
///
/// - a click on the tile arms what it shows (`true` is returned), unless the pointer already holds
///   that: then the same click opens the menu, or shuts it again;
/// - the arrow, the small triangle in the tile's bottom-right corner, and the Right arrow key open
///   or shut the menu and never arm anything;
/// - a right-click does nothing.
///
/// The menu beside a tile (see `flyout_tile`).
struct Flyout<'a> {
    /// What the arrow is called, for the hover text and screen readers.
    arrow_label: &'a str,
    /// The pointer already holds what the tile shows.
    held: bool,
    width: f32,
}

/// The menu is `flyout.width` wide, its content what `menu` draws.
fn flyout_tile(
    ui: &mut Ui,
    rect: Rect,
    tile: &Tile,
    strip_right: f32,
    flyout: &Flyout,
    menu: impl FnOnce(&mut Ui),
) -> bool {
    let Flyout {
        arrow_label,
        held,
        width,
    } = *flyout;
    let response = tile_button(ui, rect, tile, strip_right);
    let arrow = Rect::from_min_size(
        rect.right_bottom() - Vec2::splat(FLYOUT_CORNER),
        Vec2::splat(FLYOUT_CORNER),
    );
    // Made after the tile, so it is the one the pointer lands on where the two overlap.
    let arrow_response = ui
        .interact(arrow, tile_id(tile.key).with("arrow"), Sense::click())
        .on_hover_text(arrow_label);
    let arrow_response = crate::ui::accessibility::label(arrow_response, arrow_label);
    // The triangle says the tile has a menu; it brightens under the pointer.
    let tip = rect.right_bottom() - vec2(4.0, 4.0);
    let tint = if arrow_response.hovered() || response.hovered() {
        theme::text_primary()
    } else {
        kit::primary(0.75)
    };
    ui.painter().add(egui::Shape::convex_polygon(
        vec![tip, tip - vec2(5.0, 0.0), tip - vec2(0.0, 5.0)],
        tint.gamma_multiply(if arrow_response.hovered() { 1.0 } else { 0.7 }),
        Stroke::NONE,
    ));
    let clicked = response.clicked();
    let toggle = arrow_response.clicked()
        || (clicked && held)
        || (response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::ArrowRight)));
    egui::Popup::menu(&response)
        .open_memory(toggle.then_some(SetOpenCommand::Toggle))
        .align(RectAlign::RIGHT_START)
        .align_alternatives(&[RectAlign::RIGHT_END])
        .gap(10.0)
        // A star is clicked inside the menu without picking anything, and a switch keeps it open:
        // only a pick (which closes the menu itself) or a click outside closes it.
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(kit::menu_frame())
        .width(width)
        .show(menu);
    clicked && !held
}

/// Whether the pointer rests on the cursor: no drawing tool and not Zoom In in hand.
fn holds_cursor(input: &ToolSidebarInput) -> bool {
    input.active_tool == Tool::Cursor && !input.zoom_armed
}

/// The first tile: the cursor the user chose, lit while nothing else is in hand. A click puts an
/// armed tool or Zoom In down and picks the chosen cursor; with the cursor already in hand it opens
/// the cursor menu instead, as on every other tile with a menu.
fn cursor_tile(
    ui: &mut Ui,
    rect: Rect,
    input: &ToolSidebarInput,
    strip_right: f32,
    actions: &mut Vec<ToolSidebarAction>,
) {
    let held = holds_cursor(input);
    let tile = Tile {
        icon: cursor_icon(input.cursor),
        label: tr!("Cursors"),
        tooltip: tr!("Cursors"),
        active: if held { Active::Filled } else { Active::Off },
        tint: None,
        enabled: true,
        badge: 0,
        key: CURSOR_KEY,
        mark: None,
    };
    let width = cursor_menu::width(ui);
    let picked = flyout_tile(
        ui,
        rect,
        &tile,
        strip_right,
        &Flyout {
            arrow_label: tr!("More cursors"),
            held,
            width,
        },
        |ui| {
            for action in
                cursor_menu::show(ui, input.cursor, input.values_tooltip, &input.favorites)
            {
                actions.push(match action {
                    CursorMenuAction::Set(mode) => ToolSidebarAction::SetCursor(mode),
                    CursorMenuAction::ToggleFavorite(mode) => {
                        ToolSidebarAction::ToggleFavorite(Favorite::Cursor(mode))
                    }
                    CursorMenuAction::ToggleValuesTooltip => ToolSidebarAction::ToggleValuesTooltip,
                });
            }
        },
    );
    if picked {
        actions.push(ToolSidebarAction::SetCursor(input.cursor));
    }
}

fn menu_tile(
    ui: &mut Ui,
    rect: Rect,
    input: &ToolSidebarInput,
    strip_right: f32,
    actions: &mut Vec<ToolSidebarAction>,
    menu: Menu,
) {
    let tool = menu.tool(input);
    let label = tool.label();
    let held = menu.contains(input.active_tool);
    let tile = Tile {
        icon: tool_icon(tool),
        label,
        tooltip: label,
        active: if held { Active::Filled } else { Active::Off },
        tint: None,
        enabled: true,
        badge: 0,
        key: menu.key(),
        mark: None,
    };
    let picked = flyout_tile(
        ui,
        rect,
        &tile,
        strip_right,
        &Flyout {
            arrow_label: menu.arrow_label(),
            held,
            width: menu.width(ui),
        },
        |ui| tool_menu(ui, input, actions, menu),
    );
    if picked {
        actions.push(ToolSidebarAction::Arm(tool));
    }
}

/// A menu of tools: a heading for each group and one row per tool. Rows are focusable, so the
/// arrow keys move through them and Return picks one.
fn tool_menu(
    ui: &mut Ui,
    input: &ToolSidebarInput,
    actions: &mut Vec<ToolSidebarAction>,
    menu: Menu,
) {
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    // Room from where the menu starts down to the window's foot.
    let room = (ui.ctx().content_rect().bottom() - ui.next_widget_position().y - 16.0).max(160.0);
    let max_height = room.min(menu.height());
    // A popup's area starts out short; the menu says how tall it wants to be.
    ui.set_max_height(max_height);
    ui.set_min_height(max_height);
    let mut first = true;
    let seen = Id::unique(("tool-sidebar-menu-focused", menu.key()));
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
                    let selected = input.active_tool == tool;
                    let favorite = input.favorites.contains(&Favorite::Tool(tool));
                    let (response, star) = menu_row(ui, tool, selected, favorite);
                    if star.clicked() {
                        actions.push(ToolSidebarAction::ToggleFavorite(Favorite::Tool(tool)));
                    }
                    // Land the keyboard on the armed tool (or the first row) when it opens.
                    let landed = ui.data(|data| data.get_temp::<bool>(seen).unwrap_or(false));
                    if !landed
                        && (selected
                            || (input.active_tool == Tool::Cursor && tool == menu.tool(input)))
                    {
                        response.request_focus();
                        ui.data_mut(|data| data.insert_temp(seen, true));
                    }
                    if response.clicked() {
                        actions.push(ToolSidebarAction::Arm(tool));
                        ui.data_mut(|data| data.remove::<bool>(seen));
                        ui.close();
                    }
                }
            }
        });
    if !ui.ctx().memory(|memory| memory.focused().is_some()) {
        // Nothing took the focus: allow the next opening to place it again.
        ui.data_mut(|data| data.remove::<bool>(seen));
    }
}

/// What a row keeps to the right of its name: the check and the star.
const ROW_END_ROOM: f32 = 96.0;
/// What the shortcut takes between the name and the check.
const ROW_HINT_ROOM: f32 = 56.0;

/// The star's target at the right end of a row: a little larger than the glyph, so it is easy to
/// hit and cannot be mistaken for the row.
pub(super) const STAR_TARGET: f32 = 24.0;
/// How wide a menu row draws its star.
pub(super) const ROW_STAR: f32 = 14.0;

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

/// Where the star of the menu row in `rect` takes clicks: its right end.
pub(super) fn row_star_target(rect: Rect) -> Rect {
    Rect::from_center_size(
        pos2(rect.right() - 16.0, rect.center().y),
        Vec2::splat(STAR_TARGET),
    )
}

/// The tile every strip control shares: glyph, hover wash, press feedback, active styles, the
/// red count badge and the label that slides out beside the strip.
fn tile_button(ui: &mut Ui, rect: Rect, tile: &Tile, strip_right: f32) -> egui::Response {
    let id = Id::unique((
        "tool-sidebar",
        if tile.key.is_empty() {
            tile.tooltip
        } else {
            tile.key
        },
    ));
    let sense = if tile.enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let response = crate::ui::accessibility::label(response, tile.label);
    let hovered = response.hovered() && tile.enabled;
    let pressed = response.is_pointer_button_down_on() && tile.enabled;

    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.expand(8.0)));
    if !tile.enabled {
        child.multiply_opacity(0.35);
    }
    let painter = child.painter();
    // Pressed tiles shrink a touch, like the Swift `scaleEffect(0.94)`.
    let shape = if pressed {
        Rect::from_center_size(rect.center(), rect.size() * 0.94)
    } else {
        rect
    };
    let lit = tile.active == Active::Filled && tile.tint.is_some();
    let grey_lit = tile.active != Active::Off && tile.tint.is_none();
    let (fill, glyph) = match (tile.active, tile.tint) {
        (Active::Off, _) => (
            if pressed {
                kit::primary(0.14)
            } else if hovered {
                kit::primary(0.08)
            } else {
                Color32::TRANSPARENT
            },
            if hovered || pressed {
                theme::text_primary()
            } else {
                kit::primary(0.75)
            },
        ),
        (_, None) => (
            theme::selected_tint(hovered || pressed),
            theme::text_primary(),
        ),
        (Active::Filled, Some(tint)) => (
            if pressed {
                tint.gamma_multiply(0.85)
            } else {
                tint
            },
            Color32::WHITE,
        ),
        (Active::Tinted, Some(tint)) => (
            theme::with_alpha(
                tint,
                if pressed {
                    0.26
                } else if hovered {
                    0.22
                } else {
                    0.16
                },
            ),
            tint,
        ),
    };
    if let (true, Some(tint)) = (lit, tile.tint) {
        painter.add(
            egui::Shadow {
                offset: [0, 2],
                blur: 10,
                spread: 0,
                color: theme::with_alpha(tint, 0.35),
            }
            .as_shape(shape, 10.0),
        );
    }
    painter.rect_filled(shape, 10.0, fill);
    if grey_lit {
        painter.rect_stroke(shape, 10.0, theme::selected_stroke(), StrokeKind::Inside);
    }
    if lit {
        // A faint rim, brightest along the top edge, like the Swift gradient stroke.
        painter.rect_stroke(
            shape,
            10.0,
            Stroke::new(1.0, Color32::from_white_alpha(18)),
            StrokeKind::Inside,
        );
        painter.hline(
            (shape.left() + 7.0)..=(shape.right() - 7.0),
            shape.top() + 0.5,
            Stroke::new(1.0, Color32::from_white_alpha(60)),
        );
    }
    icons::paint(
        painter,
        Rect::from_center_size(
            shape.center(),
            Vec2::splat(ICON * if pressed { 0.94 } else { 1.0 }),
        ),
        tile.icon,
        glyph,
    );
    if let Some(mark) = tile.mark {
        painter.text(
            shape.right_bottom() - vec2(5.0, 4.0),
            egui::Align2::RIGHT_BOTTOM,
            mark,
            egui::FontId::proportional(9.0),
            glyph,
        );
    }
    if tile.badge > 0 {
        badge(
            &child,
            rect.right_top() + vec2(5.0 - 8.0, -5.0 + 8.0),
            tile.badge,
        );
    }

    tooltip(ui, id, &response, rect, strip_right, tile.tooltip);
    response
}

/// The red count bubble, centred on `at` (the tile's top-right corner, nudged outwards).
fn badge(ui: &Ui, at: Pos2, count: usize) {
    let text = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    let galley = kit::digits(
        ui,
        &text,
        10.0,
        kit::SEMIBOLD,
        Color32::WHITE,
        f32::INFINITY,
    );
    let size = vec2((galley.size().x + 8.0).max(16.0), 16.0);
    let bubble = Rect::from_center_size(at, size);
    let painter = ui.painter();
    painter.rect_filled(bubble.expand(1.5), 9.5, theme::chrome());
    painter.rect_filled(bubble, 8.0, kit::RED);
    painter.galley(
        bubble.center() - galley.size() / 2.0,
        galley,
        Color32::WHITE,
    );
}

/// The label that appears beside the strip once the pointer has rested on a tile.
///
/// A menu opened from the strip hides the label of its own tile and of any tile whose label would
/// land on it; the labels of the other tiles still show. Only the strip's own menus count: egui
/// keeps one popup open per window, and one open anywhere else (a toolbar menu, a context menu)
/// must not silence the labels.
fn tooltip(ui: &Ui, id: Id, response: &egui::Response, tile: Rect, strip_right: f32, label: &str) {
    let since = id.with("hover-since");
    let now = ui.input(|input| input.time);
    let ctx = ui.ctx();
    if !response.hovered() || egui::Popup::is_id_open(ctx, id.with("popup")) {
        ctx.data_mut(|data| data.remove::<f64>(since));
        return;
    }
    let started = ctx.data_mut(|data| *data.get_temp_mut_or_insert_with(since, || now));
    let waited = now - started;
    if waited < TOOLTIP_DELAY.as_secs_f64() {
        ctx.request_repaint_after(Duration::from_secs_f64(
            TOOLTIP_DELAY.as_secs_f64() - waited,
        ));
        return;
    }
    let galley = kit::galley(
        ui,
        label,
        kit::size::BODY - 1.0,
        kit::REGULAR,
        theme::text_primary(),
        360.0,
    );
    let size = galley.size() + vec2(24.0, 14.0);
    let rect = Rect::from_min_size(
        pos2(strip_right + 8.0, tile.center().y - size.y / 2.0),
        size,
    );
    let under_a_menu = strip_popups()
        .filter(|popup| egui::Popup::is_id_open(ctx, *popup))
        .filter_map(|popup| ctx.memory(|memory| memory.area_rect(popup)))
        .any(|menu| menu.intersects(rect));
    if under_a_menu {
        return;
    }
    let painter = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, id.with("tooltip")));
    painter.add(
        egui::Shadow {
            offset: [0, 3],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(36),
        }
        .as_shape(rect, 8.0),
    );
    painter.rect_filled(rect, 8.0, theme::popover());
    painter.rect_stroke(
        rect,
        8.0,
        Stroke::new(0.5, kit::primary(0.12)),
        StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(12.0, 7.0), galley, theme::text_primary());
}
