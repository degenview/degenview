//! The vertical tool strip down the left edge of a chart window (Swift `ToolSidebar`): the
//! drawing tools at the top; Paper Trading and the alerts bell at the bottom.

use super::cursor_menu::{self, CursorMenuAction};
use crate::i18n::{tr, tr_n};
use crate::model::drawings::favorites::Favorite;
use crate::model::drawings::synced::Reach;
use crate::model::{CursorMode, MagnetMode, Tool, ToolGroup};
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
    /// The user hid the floating favorites bar.
    pub favorites_bar_hidden: bool,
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
    /// Hide the floating favorites bar, or show it again.
    ToggleFavoritesBar,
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

/// The glyph a tool has on the strip and in the grouped menu.
pub fn tool_icon(tool: Tool) -> Icon {
    match tool {
        Tool::Cursor => Icon::Plus,
        Tool::TrendLine => Icon::LineTrend,
        Tool::FibRetracement => Icon::FibRetracement,
        Tool::FibExtension => Icon::FibExtension,
        Tool::FibChannel => Icon::FibChannel,
        Tool::FibTimeZone => Icon::FibTimeZone,
        Tool::FibSpeedFan => Icon::FibSpeedFan,
        Tool::FibTrendTime => Icon::FibTrendTime,
        Tool::FibCircles => Icon::FibCircles,
        Tool::FibSpiral => Icon::FibSpiral,
        Tool::FibSpeedArcs => Icon::FibSpeedArcs,
        Tool::FibWedge => Icon::FibWedge,
        Tool::Pitchfan => Icon::Pitchfan,
        Tool::GannBox => Icon::GannBox,
        Tool::GannSquareFixed => Icon::GannSquareFixed,
        Tool::GannSquare => Icon::GannSquare,
        Tool::GannFan => Icon::GannFan,
        Tool::Brush => Icon::Paintbrush,
        Tool::Ruler => Icon::Ruler,
        Tool::Highlighter => Icon::Highlighter,
        Tool::ArrowMarker => Icon::ArrowMarkerTool,
        Tool::Arrow => Icon::ArrowTool,
        Tool::ArrowMarkUp => Icon::ArrowMarkUp,
        Tool::ArrowMarkDown => Icon::ArrowMarkDown,
        Tool::Rectangle => Icon::ShapeRectangle,
        Tool::RotatedRectangle => Icon::ShapeRotatedRect,
        Tool::Path => Icon::ShapePath,
        Tool::Circle => Icon::ShapeCircle,
        Tool::Ellipse => Icon::ShapeEllipse,
        Tool::Polyline => Icon::ShapePolyline,
        Tool::Triangle => Icon::ShapeTriangle,
        Tool::Arc => Icon::ShapeArc,
        Tool::Curve => Icon::ShapeCurve,
        Tool::DoubleCurve => Icon::ShapeDoubleCurve,
        Tool::Ray => Icon::LineRay,
        Tool::InfoLine => Icon::LineInfo,
        Tool::ExtendedLine => Icon::LineExtended,
        Tool::TrendAngle => Icon::LineAngle,
        Tool::HorizontalLine => Icon::LineHorizontal,
        Tool::HorizontalRay => Icon::LineHorizontalRay,
        Tool::VerticalLine => Icon::LineVertical,
        Tool::Crossline => Icon::LineCross,
        Tool::ParallelChannel => Icon::ChannelParallel,
        Tool::RegressionTrend => Icon::ChannelRegression,
        Tool::FlatChannel => Icon::ChannelFlat,
        Tool::DisjointChannel => Icon::ChannelDisjoint,
        Tool::Pitchfork => Icon::ForkAndrews,
        Tool::SchiffPitchfork => Icon::ForkSchiff,
        Tool::ModifiedSchiffPitchfork => Icon::ForkModifiedSchiff,
        Tool::InsidePitchfork => Icon::ForkInside,
        Tool::Text => Icon::TextTool,
        Tool::Comment => Icon::CommentTool,
        Tool::PriceLabel => Icon::PriceLabelTool,
        Tool::FlagMark => Icon::FlagTool,
        Tool::Pin => Icon::PinTool,
        Tool::Note => Icon::NoteTool,
        Tool::PriceNote => Icon::PriceNoteTool,
        Tool::Callout => Icon::CalloutTool,
        Tool::Signpost => Icon::SignpostTool,
        Tool::Table => Icon::TableTool,
        Tool::Image => Icon::ImageTool,
        Tool::Post => Icon::XLogo,
        Tool::XabcdPattern => Icon::PatternXabcd,
        Tool::CypherPattern => Icon::PatternCypher,
        Tool::HeadAndShoulders => Icon::PatternHeadShoulders,
        Tool::AbcdPattern => Icon::PatternAbcd,
        Tool::TrianglePattern => Icon::PatternTriangle,
        Tool::ThreeDrivesPattern => Icon::PatternThreeDrives,
        Tool::ElliottImpulse => Icon::WaveImpulse,
        Tool::ElliottCorrection => Icon::WaveCorrection,
        Tool::ElliottTriangle => Icon::WaveTriangle,
        Tool::ElliottDoubleCombo => Icon::WaveDouble,
        Tool::ElliottTripleCombo => Icon::WaveTriple,
        Tool::CyclicLines => Icon::CycleLines,
        Tool::TimeCycles => Icon::CycleArcs,
        Tool::SineLine => Icon::CycleSine,
        Tool::LongPosition => Icon::PositionLong,
        Tool::ShortPosition => Icon::PositionShort,
        Tool::PositionForecast => Icon::PositionForecast,
        Tool::BarsPattern => Icon::BarsPatternTool,
        Tool::GhostFeed => Icon::GhostFeedTool,
        Tool::Sector => Icon::SectorTool,
        Tool::AnchoredVwap => Icon::VwapTool,
        Tool::FixedRangeVolumeProfile => Icon::ProfileFixed,
        Tool::AnchoredVolumeProfile => Icon::ProfileAnchored,
        Tool::PriceRange => Icon::RangePrice,
        Tool::DateRange => Icon::RangeDate,
        Tool::DateAndPriceRange => Icon::RangeDatePrice,
    }
}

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
                tr!("Hide Paper Trading panel")
            } else {
                tr!("Show Paper Trading panel")
            },
            tooltip: if input.paper_open {
                tr!("Hide Paper Trading")
            } else {
                tr!("Paper Trading")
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
    y -= SPACING + BUTTON;

    // The star of the favorites bar, at the foot of the drawing tools as on TradingView. Without a
    // favorite there is no bar to show, and the label says how to get one.
    let starred = !input.favorites.is_empty();
    let shown = starred && !input.favorites_bar_hidden;
    let label = if !starred {
        tr!("Favorites toolbar: star a tool in its menu to add it")
    } else if shown {
        tr!("Hide favorites toolbar")
    } else {
        tr!("Show favorites toolbar")
    };
    let favorites = Tile {
        icon: if shown { Icon::StarFill } else { Icon::Star },
        label,
        tooltip: label,
        active: if shown { Active::Tinted } else { Active::Off },
        tint: None,
        enabled: starred,
        badge: 0,
        key: "favorites-bar",
        mark: None,
    };
    let rect = Rect::from_min_size(pos2(x, y), Vec2::splat(BUTTON));
    if tile_button(ui, rect, &favorites, strip.right()).clicked() {
        actions.push(ToolSidebarAction::ToggleFavoritesBar);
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
        icon: cursor_menu::icon(input.cursor),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_draws_headlessly_in_every_state() {
        let ctx = egui::Context::default();
        for (tool, paper, market, unseen) in [
            (Tool::Cursor, false, true, 0),
            (Tool::FibRetracement, true, true, 3),
            (Tool::Ruler, false, false, 120),
        ] {
            let state = ToolSidebarInput {
                cursor: CursorMode::Cross,
                values_tooltip: true,
                zoom_armed: false,
                can_zoom_out: false,
                active_tool: tool,
                group_tool: Tool::Brush,
                line_tool: Tool::TrendLine,
                note_tool: Tool::Text,
                pattern_tool: Tool::XabcdPattern,
                forecast_tool: Tool::LongPosition,
                fib_tool: Tool::FibRetracement,
                magnet: MagnetMode::Weak,
                keep_drawing: true,
                drawing_sync: None,
                hide_all: false,
                all_locked: false,
                has_drawings: true,
                paper_open: paper,
                has_market: market,
                unseen_alerts: unseen,
                favorites: Arc::default(),
                favorites_bar_hidden: false,
            };
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(show(ui, &state).is_empty(), "nothing was clicked");
            });
            output.textures_delta.clear();
        }
    }

    /// A list of favorites that are all tools.
    fn favs(tools: &[Tool]) -> Arc<Vec<Favorite>> {
        Arc::new(tools.iter().copied().map(Favorite::Tool).collect())
    }

    fn state() -> ToolSidebarInput {
        ToolSidebarInput {
            cursor: CursorMode::Cross,
            values_tooltip: true,
            zoom_armed: false,
            can_zoom_out: false,
            active_tool: Tool::Cursor,
            group_tool: Tool::Brush,
            line_tool: Tool::TrendLine,
            note_tool: Tool::Text,
            pattern_tool: Tool::XabcdPattern,
            forecast_tool: Tool::LongPosition,
            fib_tool: Tool::FibRetracement,
            magnet: MagnetMode::Off,
            keep_drawing: true,
            drawing_sync: None,
            hide_all: false,
            all_locked: false,
            has_drawings: true,
            paper_open: false,
            has_market: true,
            unseen_alerts: 0,
            favorites: Arc::default(),
            favorites_bar_hidden: false,
        }
    }

    /// Runs the strip in a screen of `size`, feeding it `events`, and returns what it asked for
    /// and the grouped menu's rectangle if it is open.
    fn frame(
        ctx: &egui::Context,
        time: &mut f64,
        size: Vec2,
        events: Vec<egui::Event>,
        input: &ToolSidebarInput,
    ) -> (Vec<ToolSidebarAction>, Option<Rect>) {
        *time += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(*time),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(raw, |ui| {
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, size.y))),
                |ui| actions = show(ui, input),
            );
        });
        output.textures_delta.clear();
        let menu = egui::Popup::is_any_open(ctx)
            .then(|| {
                ctx.memory(|memory| {
                    memory
                        .layer_ids()
                        .filter(|layer| layer.order == egui::Order::Foreground)
                        .find_map(|layer| memory.area_rect(layer.id))
                })
            })
            .flatten();
        (actions, menu)
    }

    fn click(
        ctx: &egui::Context,
        time: &mut f64,
        size: Vec2,
        at: Pos2,
        input: &ToolSidebarInput,
    ) -> Vec<ToolSidebarAction> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, time, size, vec![egui::Event::PointerMoved(at)], input);
        frame(ctx, time, size, vec![button(true)], input);
        frame(ctx, time, size, vec![button(false)], input).0
    }

    #[test]
    fn the_favorites_star_toggles_the_bar_once_a_tool_is_starred() {
        let size = vec2(300.0, 640.0);
        let star = pos2(22.0, size.y - 118.0);
        for (favorites, favorites_bar_hidden, expected) in [
            (favs(&[]), false, vec![]),
            (
                favs(&[Tool::Ray]),
                false,
                vec![ToolSidebarAction::ToggleFavoritesBar],
            ),
            (
                favs(&[Tool::Ray]),
                true,
                vec![ToolSidebarAction::ToggleFavoritesBar],
            ),
        ] {
            let input = ToolSidebarInput {
                favorites,
                favorites_bar_hidden,
                ..state()
            };
            let ctx = egui::Context::default();
            let mut time = 0.0;
            frame(&ctx, &mut time, size, Vec::new(), &input);
            assert_eq!(click(&ctx, &mut time, size, star, &input), expected);
        }
    }

    /// The grouped tile's arrow, where its menu opens from.
    const GROUP_ARROW: Pos2 = pos2(31.0, 236.0);

    /// The patterns tile's arrow, where its menu opens from.
    const PATTERNS_ARROW: Pos2 = pos2(31.0, 156.0);

    /// The forecasting, volume and measurement tile's arrow.
    const FORECAST_ARROW: Pos2 = pos2(31.0, 196.0);

    #[test]
    fn the_grouped_menu_opens_from_the_arrow_lists_every_tool_and_arms_the_pick() {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 900.0));
        let input = state();
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        // A click on the tile itself arms its tool and opens nothing.
        let actions = click(&ctx, &mut time, size, pos2(14.0, 220.0), &input);
        assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::Brush)]);
        assert!(frame(&ctx, &mut time, size, Vec::new(), &input).1.is_none());

        // The arrow opens the menu, beside the strip and whole on a tall window.
        let actions = click(&ctx, &mut time, size, GROUP_ARROW, &input);
        assert!(actions.is_empty());
        let mut menu = None;
        for _ in 0..3 {
            menu = frame(&ctx, &mut time, size, Vec::new(), &input).1;
        }
        let menu = menu.expect("the menu is open");
        assert!(
            menu.left() >= WIDTH,
            "beside the strip, not over it: {menu:?}"
        );
        assert!(
            menu.height() > 540.0,
            "every row fits on a tall window: {menu:?}"
        );
        assert!(menu.bottom() <= size.y, "{menu:?}");
    }

    #[test]
    fn the_grouped_menu_scrolls_on_a_short_window_and_stays_on_screen() {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 420.0));
        let input = state();
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        click(&ctx, &mut time, size, GROUP_ARROW, &input);
        let mut menu = None;
        for _ in 0..3 {
            menu = frame(&ctx, &mut time, size, Vec::new(), &input).1;
        }
        let menu = menu.expect("open");
        assert!(
            menu.top() >= 0.0 && menu.bottom() <= size.y + 0.5,
            "{menu:?}"
        );
    }

    /// The Lines tile's arrow, where its menu opens from.
    const LINES_ARROW: Pos2 = pos2(31.0, 76.0);
    /// The arrow of the Fibonacci and Gann tile, below the Lines tile.
    const FIB_ARROW: Pos2 = pos2(31.0, 116.0);

    /// Opens the menu from `arrow` on a tall window and returns the tools its rows arm, top to
    /// bottom, each by clicking it in a fresh strip.
    fn tools_armed_by_the_menu(arrow: Pos2) -> (Rect, Vec<Tool>) {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 1100.0));
        let input = state();
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        click(&ctx, &mut time, size, arrow, &input);
        let mut menu = None;
        for _ in 0..3 {
            menu = frame(&ctx, &mut time, size, Vec::new(), &input).1;
        }
        let menu = menu.expect("open");
        let mut armed = Vec::new();
        let mut y = menu.top() + 40.0;
        while y < menu.bottom() - 10.0 {
            let ctx = egui::Context::default();
            let mut time = 0.0;
            for _ in 0..3 {
                frame(&ctx, &mut time, size, Vec::new(), &input);
            }
            click(&ctx, &mut time, size, arrow, &input);
            for _ in 0..3 {
                frame(&ctx, &mut time, size, Vec::new(), &input);
            }
            let actions = click(&ctx, &mut time, size, pos2(menu.left() + 60.0, y), &input);
            if let [ToolSidebarAction::Arm(tool)] = actions[..] {
                assert!(Tool::GROUPED.contains(&tool));
                if !armed.contains(&tool) {
                    armed.push(tool);
                }
                // It closed.
                let after = frame(&ctx, &mut time, size, Vec::new(), &input).1;
                assert!(after.is_none(), "the menu stays open after {tool:?}");
            }
            y += 10.0;
        }
        (menu, armed)
    }

    #[test]
    fn picking_a_row_arms_that_tool_and_closes_the_menu() {
        let (_, armed) = tools_armed_by_the_menu(GROUP_ARROW);
        let expected: Vec<Tool> = ToolGroup::MENU
            .iter()
            .flat_map(|group| Tool::in_group(*group))
            .collect();
        assert_eq!(armed, expected, "every row, in order");
        assert_eq!(armed.len(), 16);
    }

    /// The cursor tile's centre.
    const CURSOR_TILE: Pos2 = pos2(WIDTH / 2.0, 10.0 + BUTTON / 2.0);

    /// The cursor tile's arrow, where its menu opens from.
    const CURSOR_ARROW: Pos2 = pos2(31.0, 36.0);

    fn open_cursor_menu(input: &ToolSidebarInput) -> (egui::Context, f64, Rect) {
        let size = vec2(900.0, 700.0);
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), input);
        }
        click(&ctx, &mut time, size, CURSOR_ARROW, input);
        let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), input);
        let menu = menu.expect("a click on the cursor tile's arrow opens its menu");
        (ctx, time, menu)
    }

    /// The centre of the `n`th row of the cursor menu (the toggle is row `CursorMode::ALL.len()`
    /// and sits after the separator).
    fn cursor_row(menu: Rect, n: usize) -> Pos2 {
        let separator = if n >= CursorMode::ALL.len() { 9.0 } else { 0.0 };
        pos2(
            menu.center().x,
            menu.top() + 5.0 + 32.0 * n as f32 + 16.0 + separator,
        )
    }

    /// Whether a frame with the pointer resting on `at` for a while draws a strip label.
    fn label_after_resting_on(
        ctx: &egui::Context,
        at: Pos2,
        label: &str,
        before_frame: impl Fn(&egui::Context),
    ) -> bool {
        fn has_text(shape: &egui::Shape, label: &str) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.text() == label,
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has_text(shape, label)),
                _ => false,
            }
        }
        let (mut time, size, input) = (0.0, vec2(900.0, 900.0), state());
        let mut shown = false;
        for step in 0..8 {
            time += 0.1;
            before_frame(ctx);
            let events = if step == 0 {
                vec![egui::Event::PointerMoved(at)]
            } else {
                Vec::new()
            };
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, size.y))),
                    |ui| {
                        show(ui, &input);
                    },
                );
            });
            output.textures_delta.clear();
            shown = output
                .shapes
                .iter()
                .any(|clipped| has_text(&clipped.shape, label));
        }
        shown
    }

    /// The label of the cursor tile, drawn once the pointer has rested on the tile.
    const CURSOR_LABEL: &str = "Cursors";

    #[test]
    fn a_tile_shows_its_label_once_the_pointer_rests_on_it() {
        let ctx = egui::Context::default();
        assert!(label_after_resting_on(
            &ctx,
            CURSOR_TILE,
            CURSOR_LABEL,
            |_| {}
        ));
    }

    #[test]
    fn a_popup_open_elsewhere_does_not_silence_the_labels() {
        // egui keeps one popup open per window: a menu of the top bar or a context menu, kept open
        // by the view that shows it, must not hide the strip's labels.
        let ctx = egui::Context::default();
        let elsewhere = Id::unique("a popup of some other view");
        let shown = label_after_resting_on(&ctx, CURSOR_TILE, CURSOR_LABEL, |ctx| {
            egui::Popup::open_id(ctx, elsewhere)
        });
        assert!(egui::Popup::is_any_open(&ctx), "the popup stayed open");
        assert!(shown);
    }

    #[test]
    fn a_menu_of_the_strip_takes_the_place_of_its_own_tiles_label() {
        let ctx = egui::Context::default();
        let open = |ctx: &egui::Context| {
            if !egui::Popup::is_any_open(ctx) {
                egui::Popup::open_id(ctx, tile_id(CURSOR_KEY).with("popup"));
            }
        };
        assert!(!label_after_resting_on(
            &ctx,
            CURSOR_TILE,
            CURSOR_LABEL,
            open
        ));
    }

    #[test]
    fn a_menu_of_the_strip_leaves_the_labels_of_tiles_away_from_it() {
        // The cursor menu hangs from the top; the bell is at the foot of the strip.
        let ctx = egui::Context::default();
        let open = |ctx: &egui::Context| {
            if !egui::Popup::is_any_open(ctx) {
                egui::Popup::open_id(ctx, tile_id(CURSOR_KEY).with("popup"));
            }
        };
        let bell = pos2(WIDTH / 2.0, 900.0 - 10.0 - BUTTON / 2.0);
        assert!(label_after_resting_on(
            &ctx,
            bell,
            "View Price Alerts",
            open
        ));
        assert!(egui::Popup::is_id_open(
            &ctx,
            tile_id(CURSOR_KEY).with("popup")
        ));
    }

    #[test]
    fn a_click_on_the_cursor_tile_with_the_cursor_in_hand_opens_its_menu_and_picks_nothing() {
        let size = vec2(900.0, 700.0);
        for cursor in CursorMode::ALL {
            let input = ToolSidebarInput { cursor, ..state() };
            let ctx = egui::Context::default();
            let mut time = 0.0;
            let (actions, _) = frame(&ctx, &mut time, size, Vec::new(), &input);
            assert!(actions.is_empty());
            let actions = click(&ctx, &mut time, size, CURSOR_TILE, &input);
            assert!(actions.is_empty(), "{cursor:?}: {actions:?}");
            let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
            assert!(menu.is_some(), "{cursor:?}: the click opened no menu");
            // The same click shuts it again.
            click(&ctx, &mut time, size, CURSOR_TILE, &input);
            let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
            assert!(menu.is_none(), "{cursor:?}: the second click left it open");
        }
    }

    #[test]
    fn a_click_on_the_cursor_tile_with_a_tool_armed_asks_for_the_cursor_back() {
        let size = vec2(900.0, 700.0);
        let input = ToolSidebarInput {
            active_tool: Tool::TrendLine,
            cursor: CursorMode::Dot,
            zoom_armed: true,
            ..state()
        };
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let actions = click(&ctx, &mut time, size, CURSOR_TILE, &input);
        assert_eq!(actions, vec![ToolSidebarAction::SetCursor(CursorMode::Dot)]);
        let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
        assert!(menu.is_none(), "putting the tool down opens no menu");
    }

    #[test]
    fn the_cursor_tiles_arrow_opens_the_menu_without_picking_anything() {
        let size = vec2(900.0, 700.0);
        for cursor in CursorMode::ALL {
            let input = ToolSidebarInput { cursor, ..state() };
            let ctx = egui::Context::default();
            let mut time = 0.0;
            for _ in 0..3 {
                frame(&ctx, &mut time, size, Vec::new(), &input);
            }
            let actions = click(&ctx, &mut time, size, CURSOR_ARROW, &input);
            assert!(
                actions.is_empty(),
                "opening the menu changes nothing: {actions:?}"
            );
            let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
            assert!(menu.is_some(), "{cursor:?}: the menu is open");
        }
    }

    #[test]
    fn a_right_click_on_a_tile_does_nothing() {
        let size = vec2(900.0, 700.0);
        let input = state();
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        for at in [CURSOR_TILE, pos2(14.0, 60.0), pos2(14.0, 220.0)] {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(
                &ctx,
                &mut time,
                size,
                vec![egui::Event::PointerMoved(at)],
                &input,
            );
            frame(&ctx, &mut time, size, vec![button(true)], &input);
            let (actions, _) = frame(&ctx, &mut time, size, vec![button(false)], &input);
            assert!(actions.is_empty(), "{at:?}: {actions:?}");
            let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
            assert!(menu.is_none(), "{at:?}: a right-click opened a menu");
        }
    }

    #[test]
    fn picking_a_cursor_row_reports_it_and_closes_the_menu() {
        let size = vec2(900.0, 700.0);
        for (n, cursor) in CursorMode::ALL.into_iter().enumerate() {
            let input = state();
            let (ctx, mut time, menu) = open_cursor_menu(&input);
            let actions = click(&ctx, &mut time, size, cursor_row(menu, n), &input);
            assert_eq!(actions, vec![ToolSidebarAction::SetCursor(cursor)]);
            let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
            assert!(menu.is_none(), "picking {cursor:?} closes the menu");
        }
    }

    #[test]
    fn a_cursors_star_marks_a_favorite_without_picking_the_cursor_or_closing_the_menu() {
        let size = vec2(900.0, 700.0);
        for starred in [Vec::new(), vec![Favorite::Cursor(CursorMode::Dot)]] {
            let input = ToolSidebarInput {
                favorites: Arc::new(starred),
                ..state()
            };
            for (n, mode) in CursorMode::ALL.into_iter().enumerate() {
                let (ctx, mut time, menu) = open_cursor_menu(&input);
                let row = cursor_row(menu, n);
                let star = pos2(menu.right() - 21.0, row.y);
                let actions = click(&ctx, &mut time, size, star, &input);
                assert_eq!(
                    actions,
                    [ToolSidebarAction::ToggleFavorite(Favorite::Cursor(mode))]
                );
                let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
                assert!(menu.is_some(), "the menu closed on the star of {mode:?}");
            }
        }
    }

    #[test]
    fn the_values_tooltip_switch_keeps_the_menu_open() {
        let size = vec2(900.0, 700.0);
        let input = state();
        let (ctx, mut time, menu) = open_cursor_menu(&input);
        let toggle = cursor_row(menu, CursorMode::ALL.len());
        let actions = click(&ctx, &mut time, size, toggle, &input);
        assert_eq!(actions, vec![ToolSidebarAction::ToggleValuesTooltip]);
        let (_, menu) = frame(&ctx, &mut time, size, Vec::new(), &input);
        assert!(menu.is_some(), "a switch does not close the menu");
    }

    #[test]
    fn the_cursor_menu_is_as_wide_as_its_rows_need() {
        let input = state();
        let (ctx, _, menu) = open_cursor_menu(&input);
        let mut wanted = 0.0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            wanted = cursor_menu::width(ui);
        });
        output.textures_delta.clear();
        assert!(
            (menu.width() - wanted).abs() <= 1.0,
            "the popup is {} wide, its rows need {wanted}",
            menu.width()
        );
        // The longest row is the switch's label: it, the switch and their padding fit, no more.
        assert!(wanted < 300.0, "no guessed width: {wanted}");
    }

    /// Lets the strip settle, then returns whether a menu is open.
    fn open_after(
        ctx: &egui::Context,
        time: &mut f64,
        size: Vec2,
        input: &ToolSidebarInput,
    ) -> bool {
        let mut open = false;
        for _ in 0..3 {
            open = frame(ctx, time, size, Vec::new(), input).1.is_some();
        }
        open
    }

    #[test]
    fn a_tile_whose_tool_is_in_hand_opens_its_menu_and_shuts_it_again_instead_of_arming() {
        let size = vec2(900.0, 900.0);
        // Each tile with a menu, with the tool it shows armed: the click opens the menu.
        for (y, tool) in [
            (60.0, Tool::TrendLine),
            (100.0, Tool::FibRetracement),
            (140.0, Tool::XabcdPattern),
            (180.0, Tool::LongPosition),
            (220.0, Tool::Brush),
            (260.0, Tool::Text),
        ] {
            let input = ToolSidebarInput {
                active_tool: tool,
                ..state()
            };
            let ctx = egui::Context::default();
            let mut time = 0.0;
            for _ in 0..3 {
                frame(&ctx, &mut time, size, Vec::new(), &input);
            }
            let actions = click(&ctx, &mut time, size, pos2(14.0, y), &input);
            assert!(actions.is_empty(), "{tool:?}: {actions:?}");
            assert!(
                open_after(&ctx, &mut time, size, &input),
                "{tool:?}: no menu"
            );
            click(&ctx, &mut time, size, pos2(14.0, y), &input);
            assert!(
                !open_after(&ctx, &mut time, size, &input),
                "{tool:?}: still open"
            );
        }
    }

    #[test]
    fn a_tile_arms_a_tool_that_is_not_in_hand_and_opens_nothing() {
        let size = vec2(900.0, 900.0);
        // Another tool, Zoom In and nothing at all are in hand: the tile arms what it shows.
        for held in [Tool::Rectangle, Tool::Cursor] {
            for zoom_armed in [false, true] {
                let input = ToolSidebarInput {
                    active_tool: held,
                    zoom_armed,
                    ..state()
                };
                let ctx = egui::Context::default();
                let mut time = 0.0;
                for _ in 0..3 {
                    frame(&ctx, &mut time, size, Vec::new(), &input);
                }
                let actions = click(&ctx, &mut time, size, pos2(14.0, 60.0), &input);
                assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::TrendLine)]);
                assert!(!open_after(&ctx, &mut time, size, &input));
            }
        }
    }

    #[test]
    fn the_arrow_opens_the_menu_without_arming_whatever_is_in_hand() {
        let size = vec2(900.0, 900.0);
        for held in [Tool::Cursor, Tool::Rectangle, Tool::TrendLine] {
            let input = ToolSidebarInput {
                active_tool: held,
                ..state()
            };
            let ctx = egui::Context::default();
            let mut time = 0.0;
            for _ in 0..3 {
                frame(&ctx, &mut time, size, Vec::new(), &input);
            }
            let actions = click(&ctx, &mut time, size, LINES_ARROW, &input);
            assert!(actions.is_empty(), "{held:?}: {actions:?}");
            assert!(open_after(&ctx, &mut time, size, &input), "{held:?}");
            click(&ctx, &mut time, size, LINES_ARROW, &input);
            assert!(!open_after(&ctx, &mut time, size, &input), "{held:?}");
        }
    }

    #[test]
    fn the_arrow_is_the_bottom_right_corner_and_the_rest_of_the_tile_arms() {
        let size = vec2(900.0, 900.0);
        let input = state();
        let (left, top) = ((WIDTH - BUTTON) / 2.0, 10.0 + BUTTON + SPACING);
        // Every point of the Lines tile on a 2 point grid: only the corner square opens the menu.
        for column in 0..(BUTTON as i32 / 2) {
            for row in 0..(BUTTON as i32 / 2) {
                let at = pos2(
                    left + column as f32 * 2.0 + 1.0,
                    top + row as f32 * 2.0 + 1.0,
                );
                let ctx = egui::Context::default();
                let mut time = 0.0;
                for _ in 0..3 {
                    frame(&ctx, &mut time, size, Vec::new(), &input);
                }
                let actions = click(&ctx, &mut time, size, at, &input);
                let in_corner =
                    at.x >= left + BUTTON - FLYOUT_CORNER && at.y >= top + BUTTON - FLYOUT_CORNER;
                if in_corner {
                    assert!(actions.is_empty(), "{at:?}: {actions:?}");
                    assert!(open_after(&ctx, &mut time, size, &input), "{at:?}");
                } else {
                    assert_eq!(
                        actions,
                        vec![ToolSidebarAction::Arm(Tool::TrendLine)],
                        "{at:?}"
                    );
                    assert!(!open_after(&ctx, &mut time, size, &input), "{at:?}");
                }
            }
        }
    }

    #[test]
    fn a_click_on_another_tile_with_a_menu_open_closes_it_and_arms_that_tile() {
        let size = vec2(900.0, 900.0);
        let input = state();
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        click(&ctx, &mut time, size, LINES_ARROW, &input);
        assert!(open_after(&ctx, &mut time, size, &input));
        let actions = click(&ctx, &mut time, size, pos2(14.0, 100.0), &input);
        assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::FibRetracement)]);
        assert!(!open_after(&ctx, &mut time, size, &input));
    }

    #[test]
    fn the_cursor_tile_is_lit_while_nothing_else_is_in_hand() {
        assert!(holds_cursor(&state()));
        for held in [Tool::TrendLine, Tool::Ruler, Tool::Brush] {
            let input = ToolSidebarInput {
                active_tool: held,
                ..state()
            };
            assert!(!holds_cursor(&input), "{held:?}");
        }
        let zooming = ToolSidebarInput {
            zoom_armed: true,
            ..state()
        };
        assert!(!holds_cursor(&zooming));
    }

    #[test]
    fn escape_shuts_an_open_menu_and_is_spent_on_it() {
        let size = vec2(900.0, 900.0);
        let input = state();
        let escape = |pressed| egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        // Every tile with a menu: its menu takes the key and nothing behind it does.
        for at in [
            CURSOR_ARROW,
            LINES_ARROW,
            FIB_ARROW,
            PATTERNS_ARROW,
            FORECAST_ARROW,
            GROUP_ARROW,
        ] {
            let ctx = egui::Context::default();
            let mut time = 0.0;
            for _ in 0..3 {
                frame(&ctx, &mut time, size, Vec::new(), &input);
            }
            click(&ctx, &mut time, size, at, &input);
            assert!(open_after(&ctx, &mut time, size, &input), "{at:?}");
            let raw = egui::RawInput {
                events: vec![escape(true)],
                ..Default::default()
            };
            let mut spent = false;
            let mut output = ctx.run_ui(raw, |ui| spent = close_menu_on_escape(ui.ctx()));
            output.textures_delta.clear();
            assert!(spent, "{at:?}: the menu left the key to the chart");
            assert!(!open_after(&ctx, &mut time, size, &input), "{at:?}");
            // With nothing open the key is the chart's.
            let mut spent = true;
            let raw = egui::RawInput {
                events: vec![escape(true)],
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| spent = close_menu_on_escape(ui.ctx()));
            output.textures_delta.clear();
            assert!(!spent, "{at:?}");
        }
    }

    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_cursor_menu() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        let _restore = theme::RestoreDefaultTheme;
        for (name, cursor, light) in [
            ("cursor-menu-cross", CursorMode::Cross, false),
            ("cursor-menu-eraser", CursorMode::Eraser, false),
            ("cursor-menu-dot-light", CursorMode::Dot, true),
        ] {
            let mut screen = Screen::new(vec2(360.0, 260.0));
            theme::apply(
                &screen.ctx,
                if light {
                    theme::AppTheme::Light
                } else {
                    theme::AppTheme::Dark
                },
            );
            let input = ToolSidebarInput {
                cursor,
                favorites: Arc::new(vec![
                    Favorite::Cursor(CursorMode::Cross),
                    Favorite::Cursor(CursorMode::Eraser),
                ]),
                ..state()
            };
            let run = |screen: &mut Screen, events: Vec<egui::Event>| {
                screen.run(events, |ui| {
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 260.0))),
                        |ui| {
                            show(ui, &input);
                        },
                    );
                })
            };
            let button = |pressed| egui::Event::PointerButton {
                pos: CURSOR_ARROW,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for _ in 0..3 {
                run(&mut screen, Vec::new());
            }
            run(&mut screen, vec![egui::Event::PointerMoved(CURSOR_ARROW)]);
            run(&mut screen, vec![button(true)]);
            run(&mut screen, vec![button(false)]);
            let mut last = None;
            for _ in 0..4 {
                last = Some(run(&mut screen, Vec::new()));
            }
            screen.save(name, last.expect("a frame"));
        }
    }

    /// A menu is as wide as its longest row needs, no more and no less: nothing is cut and no width
    /// is guessed.
    fn assert_menu_fits_its_rows(menu: Rect, which: Menu) {
        let ctx = egui::Context::default();
        let mut wanted = 0.0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            wanted = which.width(ui);
        });
        output.textures_delta.clear();
        assert!(
            (menu.width() - wanted).abs() <= 1.0,
            "{which:?}: the popup is {} wide, its rows need {wanted}",
            menu.width()
        );
    }

    #[test]
    fn the_lines_menu_lists_lines_channels_and_pitchforks_in_order() {
        let (menu, armed) = tools_armed_by_the_menu(LINES_ARROW);
        let expected: Vec<Tool> = ToolGroup::LINE_MENU
            .iter()
            .flat_map(|group| Tool::in_group(*group))
            .collect();
        assert_eq!(armed, expected, "every row, in order");
        assert_eq!(armed.len(), 17);
        assert_eq!(armed[0], Tool::TrendLine);
        assert_eq!(armed[9], Tool::ParallelChannel);
        assert_eq!(armed[13], Tool::Pitchfork);
        assert!(menu.left() >= WIDTH);
        assert_menu_fits_its_rows(menu, Menu::Lines);
    }

    #[test]
    fn the_fibonacci_menu_lists_fibonacci_then_gann_in_order() {
        let (menu, armed) = tools_armed_by_the_menu(FIB_ARROW);
        let expected: Vec<Tool> = ToolGroup::FIB_MENU
            .iter()
            .flat_map(|group| Tool::in_group(*group))
            .collect();
        assert_eq!(armed, expected, "every row, in order");
        assert_eq!(armed.len(), Tool::fib_tools().count());
        assert_eq!(armed[0], Tool::FibRetracement);
        assert!(menu.left() >= WIDTH);
        assert_menu_fits_its_rows(menu, Menu::Fib);
    }

    #[test]
    fn the_patterns_menu_lists_patterns_waves_and_cycles_in_order() {
        let (menu, armed) = tools_armed_by_the_menu(PATTERNS_ARROW);
        let expected: Vec<Tool> = ToolGroup::PATTERN_MENU
            .iter()
            .flat_map(|group| Tool::in_group(*group))
            .collect();
        assert_eq!(armed, expected, "every row, in order");
        assert_eq!(armed.len(), 14);
        assert_eq!(armed[0], Tool::XabcdPattern);
        assert_eq!(armed[6], Tool::ElliottImpulse);
        assert_eq!(armed[11], Tool::CyclicLines);
        assert!(menu.left() >= WIDTH);
        assert_menu_fits_its_rows(menu, Menu::Patterns);
    }

    #[test]
    fn the_forecast_menu_lists_forecasting_volume_and_measurement_in_order() {
        let (menu, armed) = tools_armed_by_the_menu(FORECAST_ARROW);
        let expected: Vec<Tool> = ToolGroup::FORECAST_MENU
            .iter()
            .flat_map(|group| Tool::in_group(*group))
            .collect();
        assert_eq!(armed, expected, "every row, in order");
        assert_eq!(armed.len(), 12);
        assert_eq!(armed[0], Tool::LongPosition);
        assert_eq!(armed[6], Tool::AnchoredVwap);
        assert_eq!(armed[9], Tool::PriceRange);
        assert!(menu.left() >= WIDTH);
        assert_menu_fits_its_rows(menu, Menu::Forecast);
    }

    #[test]
    fn the_forecast_tile_shows_its_last_tool_and_a_click_arms_it() {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 900.0));
        let mut input = state();
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let actions = click(&ctx, &mut time, size, pos2(14.0, 180.0), &input);
        assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::LongPosition)]);
        input.forecast_tool = Tool::DateAndPriceRange;
        let actions = click(&ctx, &mut time, size, pos2(14.0, 180.0), &input);
        assert_eq!(
            actions,
            vec![ToolSidebarAction::Arm(Tool::DateAndPriceRange)]
        );
        assert!(Menu::Forecast.contains(Tool::AnchoredVolumeProfile));
        assert!(!Menu::Forecast.contains(Tool::SineLine) && !Menu::Patterns.contains(Tool::Sector));
    }

    #[test]
    fn the_patterns_tile_shows_its_last_tool_and_a_click_arms_it() {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 900.0));
        let mut input = state();
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let actions = click(&ctx, &mut time, size, pos2(14.0, 140.0), &input);
        assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::XabcdPattern)]);
        input.pattern_tool = Tool::SineLine;
        let actions = click(&ctx, &mut time, size, pos2(14.0, 140.0), &input);
        assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::SineLine)]);
        assert!(Menu::Patterns.contains(Tool::ElliottTripleCombo));
        assert!(!Menu::Patterns.contains(Tool::Arc) && !Menu::Shapes.contains(Tool::SineLine));
    }

    #[test]
    fn zoom_in_sits_under_the_ruler_and_a_click_arms_the_mode() {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 900.0));
        let mut input = state();
        input.has_market = true;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        // The ruler is the ninth row's neighbour above: rows are 40 points apart from y = 10.
        let ruler = 10.0 + 40.0 * 7.0 + BUTTON / 2.0;
        let zoom = ruler + 40.0;
        let actions = click(&ctx, &mut time, size, pos2(22.0, ruler), &input);
        assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::Ruler)]);
        let actions = click(&ctx, &mut time, size, pos2(22.0, zoom), &input);
        assert_eq!(actions, vec![ToolSidebarAction::ArmZoomIn]);
        // The mode is its own state: lit from it, whatever drawing tool is armed.
        input.zoom_armed = true;
        let actions = click(&ctx, &mut time, size, pos2(22.0, zoom), &input);
        assert_eq!(actions, vec![ToolSidebarAction::ArmZoomIn]);
    }

    #[test]
    fn zoom_out_appears_under_zoom_in_only_with_a_zoom_to_go_back_from() {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 900.0));
        let mut input = state();
        input.has_market = true;
        let zoom_out = 10.0 + 40.0 * 9.0 + BUTTON / 2.0;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        // Nothing there: the row below Zoom in is the magnet, whose click is not Zoom out.
        let actions = click(&ctx, &mut time, size, pos2(22.0, zoom_out), &input);
        assert!(!actions.contains(&ToolSidebarAction::ZoomOut));
        input.can_zoom_out = true;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let actions = click(&ctx, &mut time, size, pos2(22.0, zoom_out), &input);
        assert_eq!(actions, vec![ToolSidebarAction::ZoomOut]);
    }

    #[test]
    fn on_a_short_window_zoom_out_gives_way_to_the_bottom_group() {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 520.0));
        let mut input = state();
        input.has_market = true;
        input.can_zoom_out = true;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let zoom_out = 10.0 + 40.0 * 9.0 + BUTTON / 2.0;
        let actions = click(&ctx, &mut time, size, pos2(22.0, zoom_out), &input);
        assert!(!actions.contains(&ToolSidebarAction::ZoomOut));
        // Zoom in itself still fits there.
        let zoom = zoom_out - 40.0;
        let actions = click(&ctx, &mut time, size, pos2(22.0, zoom), &input);
        assert_eq!(actions, vec![ToolSidebarAction::ArmZoomIn]);
    }

    #[test]
    fn zoom_in_is_inert_without_a_market_chart() {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 900.0));
        let mut input = state();
        input.has_market = false;
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let zoom = 10.0 + 40.0 * 8.0 + BUTTON / 2.0;
        assert!(click(&ctx, &mut time, size, pos2(22.0, zoom), &input).is_empty());
    }

    #[test]
    fn the_lines_tile_shows_its_last_tool_and_a_click_arms_it() {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 900.0));
        let mut input = state();
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), &input);
        }
        let actions = click(&ctx, &mut time, size, pos2(14.0, 60.0), &input);
        assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::TrendLine)]);
        input.line_tool = Tool::SchiffPitchfork;
        let actions = click(&ctx, &mut time, size, pos2(14.0, 60.0), &input);
        assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::SchiffPitchfork)]);
        // The Fibonacci tile is the next one down, and arming its tool lights neither of the others.
        let actions = click(&ctx, &mut time, size, pos2(14.0, 100.0), &input);
        assert_eq!(actions, vec![ToolSidebarAction::Arm(Tool::FibRetracement)]);
        assert!(Menu::Fib.contains(Tool::FibRetracement));
        assert!(
            !Menu::Lines.contains(Tool::FibRetracement)
                && !Menu::Shapes.contains(Tool::FibRetracement)
        );
        assert!(Menu::Lines.contains(Tool::Pitchfork) && !Menu::Shapes.contains(Tool::Pitchfork));
        assert!(Menu::Shapes.contains(Tool::Arc) && !Menu::Lines.contains(Tool::Arc));
    }

    /// Opens the grouped menu, clicks `at` (relative to the menu's top-left) and returns what
    /// that asked for and whether the menu is still open.
    fn click_in_the_grouped_menu(
        input: &ToolSidebarInput,
        at: impl Fn(Rect) -> Pos2,
    ) -> (Vec<ToolSidebarAction>, bool) {
        let ctx = egui::Context::default();
        let (mut time, size) = (0.0, vec2(900.0, 1100.0));
        for _ in 0..3 {
            frame(&ctx, &mut time, size, Vec::new(), input);
        }
        click(&ctx, &mut time, size, GROUP_ARROW, input);
        let mut menu = None;
        for _ in 0..3 {
            menu = frame(&ctx, &mut time, size, Vec::new(), input).1;
        }
        let menu = menu.expect("open");
        let actions = click(&ctx, &mut time, size, at(menu), input);
        let open = frame(&ctx, &mut time, size, Vec::new(), input).1.is_some();
        (actions, open)
    }

    #[test]
    fn a_star_marks_a_favorite_without_picking_the_tool_or_closing_the_menu() {
        for starred in [Vec::new(), vec![Tool::Brush, Tool::Highlighter]] {
            let input = ToolSidebarInput {
                favorites: favs(&starred),
                ..state()
            };
            // The centres of the first two rows, Brush and Highlighter, at the star's column.
            for (row, tool) in [(38.0, Tool::Brush), (68.0, Tool::Highlighter)] {
                let (actions, open) = click_in_the_grouped_menu(&input, |menu| {
                    pos2(menu.right() - 21.0, menu.top() + row)
                });
                assert_eq!(
                    actions,
                    [ToolSidebarAction::ToggleFavorite(Favorite::Tool(tool))]
                );
                assert!(open, "the menu closed on the star of {tool:?}");
            }
        }
    }

    /// The stars of Brush and Highlighter as a screen reader gets them with the Shapes menu open.
    fn star_states(
        starred: Vec<Tool>,
    ) -> (
        Option<egui::accesskit::Toggled>,
        Option<egui::accesskit::Toggled>,
    ) {
        use crate::ui::accessibility::AccessNodes;
        let ctx = egui::Context::default();
        let mut nodes = AccessNodes::start(&ctx);
        let input = ToolSidebarInput {
            favorites: favs(&starred),
            ..state()
        };
        let (mut time, size) = (0.0, vec2(900.0, 1100.0));
        let mut step = |events: Vec<egui::Event>| {
            time += 0.1;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(time),
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(raw, |ui| {
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, size.y))),
                    |ui| {
                        show(ui, &input);
                    },
                );
            });
            nodes.absorb(output);
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: GROUP_ARROW,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..3 {
            step(Vec::new());
        }
        step(vec![egui::Event::PointerMoved(GROUP_ARROW)]);
        step(vec![button(true)]);
        step(vec![button(false)]);
        for _ in 0..4 {
            step(Vec::new());
        }
        let toggled = |label: &str| nodes.find(label).expect(label).toggled();
        (toggled("Favorite Brush"), toggled("Favorite Highlighter"))
    }

    #[test]
    fn a_star_tells_a_screen_reader_whether_the_tool_is_a_favorite() {
        use egui::accesskit::Toggled;
        assert_eq!(
            star_states(vec![Tool::Brush]),
            (Some(Toggled::True), Some(Toggled::False))
        );
        assert_eq!(
            star_states(vec![Tool::Highlighter]),
            (Some(Toggled::False), Some(Toggled::True))
        );
    }

    #[test]
    fn a_click_on_the_name_still_arms_the_tool() {
        let (actions, open) =
            click_in_the_grouped_menu(&state(), |menu| pos2(menu.left() + 60.0, menu.top() + 40.0));
        assert!(
            matches!(actions[..], [ToolSidebarAction::Arm(_)]),
            "{actions:?}"
        );
        assert!(!open);
    }

    /// One frame of the strip with the favorites bar over the charts beside it.
    fn frame_with_the_bar(
        ctx: &egui::Context,
        time: &mut f64,
        events: Vec<egui::Event>,
        starred: &[Tool],
        prefs: crate::model::drawings::favorites::BarPrefs,
    ) -> Vec<ToolSidebarAction> {
        use crate::ui::workspace::favorites_bar::{self, FavoritesBarInput};
        let size = vec2(900.0, 700.0);
        *time += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(*time),
            events,
            ..Default::default()
        };
        let input = ToolSidebarInput {
            favorites: favs(starred),
            ..state()
        };
        let items = favs(starred);
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(raw, |ui| {
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, size.y))),
                |ui| actions = show(ui, &input),
            );
            favorites_bar::show(
                ui.ctx(),
                &FavoritesBarInput {
                    id: Id::unique("test-favorites-bar"),
                    items: &items,
                    active_tool: Tool::Cursor,
                    cursor: CursorMode::Cross,
                    zoom_armed: false,
                    prefs,
                    area: Rect::from_min_size(pos2(WIDTH, 0.0), vec2(size.x - WIDTH, size.y)),
                    window: Rect::from_min_size(Pos2::ZERO, size),
                },
            );
        });
        output.textures_delta.clear();
        actions
    }

    #[test]
    fn a_favorites_bar_that_appears_does_not_cover_the_open_menu() {
        use crate::model::drawings::favorites::{BarPrefs, placement_from};
        use crate::ui::workspace::favorites_bar::bar_size;
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut prefs = BarPrefs::default();
        let mut starred: Vec<Tool> = Vec::new();
        let mut run = |ctx: &egui::Context, events, starred: &[Tool], prefs| {
            frame_with_the_bar(ctx, &mut time, events, starred, prefs)
        };
        let click = |run: &mut dyn FnMut(Vec<egui::Event>) -> Vec<ToolSidebarAction>, at: Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(vec![egui::Event::PointerMoved(at)]);
            run(vec![button(true)]);
            run(vec![button(false)])
        };
        for _ in 0..3 {
            run(&ctx, Vec::new(), &starred, prefs);
        }
        click(
            &mut |events| run(&ctx, events, &starred, prefs),
            LINES_ARROW,
        );
        for _ in 0..3 {
            run(&ctx, Vec::new(), &starred, prefs);
        }
        let menu = ctx
            .memory(|memory| {
                memory
                    .layer_ids()
                    .filter(|layer| layer.order == egui::Order::Foreground)
                    .find_map(|layer| memory.area_rect(layer.id))
            })
            .expect("the Lines menu is open");
        // The first row's star: Trend line.
        let star = pos2(menu.right() - 21.0, menu.top() + 38.0);

        let actions = click(&mut |events| run(&ctx, events, &starred, prefs), star);
        assert_eq!(
            actions,
            [ToolSidebarAction::ToggleFavorite(Favorite::Tool(
                Tool::TrendLine
            ))]
        );
        starred.push(Tool::TrendLine);
        // The bar is saved right over that star, as in a narrow chart area.
        let size = bar_size(1);
        let at = star - vec2(40.0, 19.0);
        prefs.placement = Some(placement_from(
            [at.x, at.y],
            [WIDTH, 0.0],
            [900.0 - WIDTH, 700.0],
            [size.x, size.y],
        ));
        for _ in 0..3 {
            run(&ctx, Vec::new(), &starred, prefs);
        }
        let top = ctx.layer_id_at(star).expect("something is under the star");
        assert_ne!(
            top.id,
            Id::unique("test-favorites-bar"),
            "the bar is above the open menu"
        );
        let actions = click(&mut |events| run(&ctx, events, &starred, prefs), star);
        assert_eq!(
            actions,
            [ToolSidebarAction::ToggleFavorite(Favorite::Tool(
                Tool::TrendLine
            ))]
        );
    }

    /// The strip around Zoom in: resting, hovered, armed, and with Zoom out offered, in both
    /// themes. Run by hand with `DEGENVIEW_GALLERY_DIR` set.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_zoom_in() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::{self, AppTheme};
        if gallery_dir().is_none() {
            return;
        }
        let hover = pos2(22.0, 10.0 + 40.0 * 8.0 + BUTTON / 2.0);
        for (theme_name, appearance) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            for (name, armed, zoom_out, pointer) in [
                ("rest", false, false, None),
                ("hover", false, false, Some(hover)),
                ("armed", true, false, None),
                ("zoom-out", false, true, Some(hover + vec2(0.0, 40.0))),
            ] {
                let mut screen = Screen::new(vec2(300.0, 640.0));
                theme::apply(&screen.ctx, appearance);
                let mut input = state();
                input.has_market = true;
                input.zoom_armed = armed;
                input.can_zoom_out = zoom_out;
                let mut last = None;
                for _ in 0..5 {
                    theme::sync(&screen.ctx);
                    let events = pointer
                        .map(|at| vec![egui::Event::PointerMoved(at)])
                        .unwrap_or_default();
                    last = Some(screen.run(events, |ui| {
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 640.0))),
                            |ui| {
                                show(ui, &input);
                            },
                        );
                    }));
                }
                screen.save(
                    &format!("zoom-in-{name}-{theme_name}"),
                    last.expect("a frame"),
                );
            }
        }
    }

    /// Both menus as a picture. Run by hand with `DEGENVIEW_GALLERY_DIR` set.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_menus() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        for (name, corner) in [
            ("menu-lines", LINES_ARROW),
            ("menu-fib", FIB_ARROW),
            ("menu-patterns", PATTERNS_ARROW),
            ("menu-forecast", FORECAST_ARROW),
            ("menu-shapes", GROUP_ARROW),
        ] {
            let mut screen = Screen::new(vec2(420.0, 700.0));
            let input = ToolSidebarInput {
                favorites: favs(&[
                    Tool::Brush,
                    Tool::Highlighter,
                    Tool::TrendLine,
                    Tool::FibRetracement,
                    Tool::XabcdPattern,
                    Tool::LongPosition,
                ]),
                active_tool: Tool::Brush,
                ..state()
            };
            let run = |screen: &mut Screen, events: Vec<egui::Event>| {
                screen.run(events, |ui| {
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 700.0))),
                        |ui| {
                            show(ui, &input);
                        },
                    );
                })
            };
            let button = |pressed| egui::Event::PointerButton {
                pos: corner,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for _ in 0..3 {
                run(&mut screen, Vec::new());
            }
            run(&mut screen, vec![egui::Event::PointerMoved(corner)]);
            run(&mut screen, vec![button(true)]);
            run(&mut screen, vec![button(false)]);
            let mut last = None;
            for _ in 0..4 {
                last = Some(run(&mut screen, Vec::new()));
            }
            screen.save(name, last.expect("a frame"));
        }
    }

    /// `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery_of_the_favorites_star -- --ignored`
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_favorites_star() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        let _restore = theme::RestoreDefaultTheme;
        let size = vec2(420.0, 860.0);
        for (name, starred, hidden) in [
            ("shown", true, false),
            ("hidden", true, true),
            ("none", false, false),
        ] {
            let mut screen = Screen::new(size);
            theme::apply(&screen.ctx, theme::AppTheme::Dark);
            let input = ToolSidebarInput {
                favorites: favs(if starred { &[Tool::Ray] } else { &[] }),
                favorites_bar_hidden: hidden,
                ..state()
            };
            let mut last = None;
            for _ in 0..5 {
                theme::sync(&screen.ctx);
                let hover = vec![egui::Event::PointerMoved(pos2(22.0, size.y - 118.0))];
                last = Some(screen.run(hover, |ui| {
                    let strip = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, size.y));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(strip), |ui| {
                        show(ui, &input);
                    });
                }));
            }
            screen.save(&format!("favorites-star-{name}"), last.expect("a frame"));
        }
    }
}
