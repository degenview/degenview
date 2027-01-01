//! What is on the strip, as two lists: the head (the tools, the zoom and the drawing options) and
//! the foot (the alerts bell and the trading panel). Each entry says what it looks like, what a
//! click does and whether it gives way on a short window; nothing here knows where it ends up.

use super::flyout::Flyout;
use super::layout::WhenShort;
use super::tile::Tile;
use super::{ToolSidebarAction, ToolSidebarInput};
use crate::i18n::{tr, tr_n};
use crate::model::drawings::synced::Reach;
use crate::model::drawings::tool_menu::ToolMenu;
use crate::model::{MagnetMode, Tool};
use crate::ui::drawing::tool_icon::{cursor_icon, tool_icon};
use crate::ui::icons::Icon;

pub struct Entry {
    pub content: Content,
    /// Only asked of the head's tiles: rules and the foot are always drawn.
    pub when_short: WhenShort,
}

pub enum Content {
    Tile(Tile, Press),
    /// A short inset rule between two groups.
    Rule,
}

/// What a click on a tile does.
pub enum Press {
    Ask(ToolSidebarAction),
    /// Asks for the action, which takes in hand what the tile shows; with that in hand already it
    /// opens or shuts the menu instead (see [`Flyout::show_tile`]).
    Menu(Flyout, ToolSidebarAction),
}

impl Entry {
    const fn new(content: Content) -> Self {
        Self {
            content,
            when_short: WhenShort::Stay,
        }
    }

    const fn button(tile: Tile, action: ToolSidebarAction) -> Self {
        Self::new(Content::Tile(tile, Press::Ask(action)))
    }

    const fn flyout(tile: Tile, menu: Flyout, pick: ToolSidebarAction) -> Self {
        Self::new(Content::Tile(tile, Press::Menu(menu, pick)))
    }

    const fn when_short(mut self, when_short: WhenShort) -> Self {
        self.when_short = when_short;
        self
    }
}

/// From the strip's top downwards.
pub fn head(input: &ToolSidebarInput) -> Vec<Entry> {
    let mut entries = tools(input);
    entries.extend(zoom(input));
    entries.push(Entry::new(Content::Rule));
    entries.extend(options(input).map(|entry| entry.when_short(WhenShort::GiveWay)));
    entries
}

/// The cursor, a tile per tool menu, and the ruler.
fn tools(input: &ToolSidebarInput) -> Vec<Entry> {
    let hand = input.hand;
    let cursor = Tile::new(
        Flyout::Cursors.key(),
        cursor_icon(hand.cursor),
        tr!("Cursors"),
    )
    .lit(hand.is_at_rest());
    let menus = ToolMenu::ALL.map(|menu| {
        let (flyout, tool) = (Flyout::Tools(menu), input.prefs.menu_tool(menu));
        let tile =
            Tile::new(flyout.key(), tool_icon(tool), tool.label()).lit(menu.contains(hand.tool));
        Entry::flyout(tile, flyout, ToolSidebarAction::Arm(tool))
    });
    let ruler = Tile::new("ruler", tool_icon(Tool::Ruler), Tool::Ruler.label())
        .lit(hand.tool == Tool::Ruler);

    let mut entries = vec![Entry::flyout(
        cursor,
        Flyout::Cursors,
        ToolSidebarAction::SetCursor(hand.cursor),
    )];
    entries.extend(menus);
    entries.push(Entry::button(ruler, ToolSidebarAction::Arm(Tool::Ruler)));
    entries
}

/// Zoom in sits under the ruler, as TradingView's does. It is a mode of the pointer rather than a
/// drawing tool, so it is lit from its own state. Zoom out appears under it only while the focused
/// chart has a zoom to go back from, and the options below make room. On a short window Zoom in
/// keeps its place empty, which keeps the rule below it where it was.
fn zoom(input: &ToolSidebarInput) -> impl Iterator<Item = Entry> {
    let zoom_in = Tile::new("zoom-in", Icon::ZoomIn, tr!("Zoom in"))
        .lit(input.hand.zoom_armed)
        .enabled(input.zoom.has_market);
    let zoom_out =
        Tile::new("zoom-out", Icon::ZoomOut, tr!("Zoom out")).enabled(input.zoom.has_market);
    let zoom_in = Entry::button(zoom_in, ToolSidebarAction::ArmZoomIn);
    let zoom_out = Entry::button(zoom_out, ToolSidebarAction::ZoomOut);
    std::iter::once(zoom_in.when_short(WhenShort::LeaveGap)).chain(
        input
            .zoom
            .can_zoom_out
            .then(|| zoom_out.when_short(WhenShort::GiveWay)),
    )
}

/// The drawing options: magnet, keep drawing, sync, lock and hide. They take the room the foot
/// leaves; on a short window the last ones are dropped (their shortcuts and the plot's menu still
/// reach them).
fn options(input: &ToolSidebarInput) -> impl Iterator<Item = Entry> {
    let (prefs, drawings) = (&input.prefs, input.drawings);
    let magnet = Tile::new("magnet", Icon::Magnet, tr!("Magnet"))
        .tooltip(prefs.magnet.label())
        .lit(prefs.magnet != MagnetMode::Off)
        .mark(match prefs.magnet {
            MagnetMode::Off => None,
            MagnetMode::Weak => Some("W"),
            MagnetMode::Strong => Some("S"),
        });
    let keep = Tile::new("keep", Icon::KeepDrawing, tr!("Keep drawing"))
        .tooltip(if prefs.keep_drawing {
            tr!("Keep drawing: on (stay on the tool)")
        } else {
            tr!("Keep drawing: off (back to the crosshair)")
        })
        .lit(prefs.keep_drawing);
    let (sync_tip, sync_mark, next_reach) = match prefs.sync {
        None => (tr!("New drawings: no sync"), None, Some(Reach::Layout)),
        Some(Reach::Layout) => (
            tr!("New drawings: sync in layout"),
            Some("L"),
            Some(Reach::Global),
        ),
        Some(Reach::Global) => (tr!("New drawings: sync globally"), Some("G"), None),
    };
    let sync = Tile::new("sync", Icon::Globe, tr!("Sync new drawings"))
        .tooltip(sync_tip)
        .lit(prefs.sync.is_some())
        .mark(sync_mark);
    let (lock_icon, lock_tip) = if drawings.all_locked {
        (Icon::LockFill, tr!("Unlock all drawings"))
    } else {
        (Icon::LockOpen, tr!("Lock all drawings"))
    };
    let lock = Tile::new("lock", lock_icon, tr!("Lock all drawings"))
        .tooltip(lock_tip)
        .lit(drawings.all_locked)
        .enabled(drawings.any);
    let (hide_icon, hide_tip) = if drawings.hidden {
        (Icon::EyeSlash, tr!("Show all drawings"))
    } else {
        (Icon::Eye, tr!("Hide all drawings"))
    };
    let hide = Tile::new("hide", hide_icon, tr!("Hide all drawings"))
        .tooltip(hide_tip)
        .lit(drawings.hidden)
        .enabled(drawings.any || drawings.hidden);
    [
        (magnet, ToolSidebarAction::SetMagnet(prefs.magnet.next())),
        (keep, ToolSidebarAction::ToggleKeepDrawing),
        (sync, ToolSidebarAction::SetDrawingSync(next_reach)),
        (lock, ToolSidebarAction::ToggleLockAll),
        (hide, ToolSidebarAction::ToggleHideAll),
    ]
    .into_iter()
    .map(|(tile, action)| Entry::button(tile, action))
}

/// From the strip's bottom upwards.
pub fn foot(input: &ToolSidebarInput) -> Vec<Entry> {
    let mut bell =
        Tile::new("alerts", Icon::Bell, tr!("View Price Alerts")).badge(input.unseen_alerts);
    if input.unseen_alerts > 0 {
        bell = bell.spoken(tr_n!(
            input.unseen_alerts,
            "View Price Alerts, {count} new",
            "View Price Alerts, {count} new"
        ));
    }
    let (spoken, tooltip) = if input.paper_open {
        (tr!("Hide trading panel"), tr!("Hide trading panel"))
    } else {
        (tr!("Show trading panel"), tr!("Trading panel"))
    };
    // Named by its tooltip, so the label waits again once a click has changed what it says.
    let paper = Tile::new(tooltip, Icon::ArrowLeftRight, tooltip)
        .spoken(spoken)
        .lit(input.paper_open);
    vec![
        Entry::button(bell, ToolSidebarAction::OpenAlerts),
        Entry::new(Content::Rule),
        Entry::button(paper, ToolSidebarAction::TogglePaper),
    ]
}
