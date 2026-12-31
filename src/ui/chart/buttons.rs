//! The buttons a chart carries on its own canvas: the navigation group (zoom, scroll, reset) at
//! the foot of the plot, and the pane group (move, collapse, maximize, remove) on each script
//! pane. Whether each group shows is the canvas' Buttons setting; hiding a group hides only the
//! buttons, since the wheel, the trackpad, the drag and the keyboard drive the same viewport.
//!
//! What a card has besides them, its own group in the corner (`card::header_buttons`) and the price
//! scale's button, comes up with the pointer whatever that setting says ([`reveal`]).
//!
//! The newest bar has a button of its own at the other end of the foot of the plot, which shows
//! only while the newest bar is out of view ([`latest`]).
//!
//! A group gives way to a script's tables: Pine pins them to the plot's corners at the same inset,
//! so each group slides along its edge to the first place clear of them (see [`clear_place`]).
//! A pane's group keeps clear of the pane's title as well.
//!
//! These functions only draw and report a click. The chart card applies the action to its own
//! viewport and Pine instance list, so there is one zoom/scroll state and one pane order.

use super::canvas::CanvasStyle;
use super::scale_menu;
use crate::i18n::tr;
use crate::model::chart::canvas::ButtonVisibility;
use crate::ui::accessibility;
use crate::ui::icons::{self, Icon};
use crate::ui::shortcut;
use crate::ui::theme;
use eframe::egui::{self, CursorIcon, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, vec2};

pub(super) const BUTTON: f32 = 20.0;
pub(super) const GAP: f32 = 2.0;
pub(super) const PADDING: f32 = 2.0;
const INSET: f32 = 10.0;
/// The gap a sliding group keeps from a script table or a pane's title.
const CLEARANCE: f32 = 6.0;
/// What a pane's group sits in from the right of its pane.
const PANE_RIGHT: f32 = 6.0;
/// The least room a pane needs for a title beside its buttons.
const PANE_TITLE: f32 = 80.0;
/// How long a group takes to fade in or out.
const FADE: f32 = 0.12;
/// Clicks are taken once a fading group is this opaque.
pub(super) const CLICKABLE: f32 = 0.5;
/// The side of the scroll-to-latest button's plate.
const LATEST: f32 = BUTTON + 2.0 * PADDING;
/// How far in from the plot's right edge and up from its foot the pointer brings the
/// scroll-to-latest button up when the group shows on mouse over. Measured on TradingView (the
/// button came up at about 110 px to its left and 60 px above it, and not at 150 and 75).
const LATEST_ZONE: Vec2 = vec2(160.0, 105.0);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum NavAction {
    ZoomIn,
    ZoomOut,
    ScrollLeft,
    ScrollRight,
    Reset,
    /// To the newest bar, keeping the zoom. Not a button of the group: [`latest`] draws it.
    ScrollToLatest,
    /// Opens the "Go to" dialog. On the charts that offer it, the group's last button.
    GoTo,
}

impl NavAction {
    /// The buttons of the navigation group, left to right. [`Self::GoTo`] stays last: a chart
    /// that does not offer it has the ones before.
    const ALL: [Self; 6] = [
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ScrollLeft,
        Self::ScrollRight,
        Self::Reset,
        Self::GoTo,
    ];

    /// The group's buttons, with "Go to" where the chart has `go_to`.
    pub fn group(go_to: bool) -> &'static [Self] {
        &Self::ALL[..Self::ALL.len() - usize::from(!go_to)]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ZoomIn => tr!("Zoom in"),
            Self::ZoomOut => tr!("Zoom out"),
            Self::ScrollLeft => tr!("Scroll to the left"),
            Self::ScrollRight => tr!("Scroll to the right"),
            Self::Reset => tr!("Reset chart view"),
            Self::ScrollToLatest => tr!("Scroll to the most recent bar"),
            Self::GoTo => tr!("Go to date"),
        }
    }

    /// The shortcut that does what the button does, where there is one.
    fn shortcut(self) -> Option<shortcut::Shortcut> {
        match self {
            Self::Reset => Some(shortcut::RESET_VIEW),
            Self::ScrollToLatest => Some(shortcut::SCROLL_TO_LATEST),
            Self::GoTo => Some(shortcut::GO_TO),
            Self::ZoomIn | Self::ZoomOut | Self::ScrollLeft | Self::ScrollRight => None,
        }
    }

    /// The button's tooltip: its name, and the key that does the same.
    fn tooltip(self) -> String {
        self.shortcut().map_or_else(
            || self.label().to_owned(),
            |shortcut| shortcut.hint(self.label()),
        )
    }

    const fn icon(self) -> Icon {
        match self {
            Self::ZoomIn => Icon::Plus,
            Self::ZoomOut => Icon::Minus,
            Self::ScrollLeft => Icon::ChevronLeft,
            Self::ScrollRight => Icon::ChevronRight,
            Self::Reset => Icon::Undo,
            Self::ScrollToLatest => Icon::ChevronsRight,
            Self::GoTo => Icon::Calendar,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PaneAction {
    MoveUp,
    MoveDown,
    ToggleCollapse,
    ToggleMaximize,
    Remove,
}

/// What a pane's buttons need to know about the pane.
#[derive(Clone, Copy, Debug)]
pub struct PaneState {
    pub can_move_up: bool,
    pub can_move_down: bool,
    pub collapsed: bool,
    pub maximized: bool,
}

impl PaneState {
    fn buttons(self) -> [(PaneAction, Icon, &'static str, bool); 5] {
        [
            (
                PaneAction::MoveUp,
                Icon::ChevronUp,
                tr!("Move pane up"),
                self.can_move_up,
            ),
            (
                PaneAction::MoveDown,
                Icon::ChevronDown,
                tr!("Move pane down"),
                self.can_move_down,
            ),
            (
                PaneAction::ToggleCollapse,
                if self.collapsed {
                    Icon::Plus
                } else {
                    Icon::Minus
                },
                if self.collapsed {
                    tr!("Expand pane")
                } else {
                    tr!("Collapse pane")
                },
                // A maximized pane cannot also be collapsed.
                !self.maximized,
            ),
            (
                PaneAction::ToggleMaximize,
                if self.maximized {
                    Icon::Restore
                } else {
                    Icon::Maximize
                },
                if self.maximized {
                    tr!("Restore pane")
                } else {
                    tr!("Maximize pane")
                },
                !self.collapsed,
            ),
            (
                PaneAction::Remove,
                Icon::Xmark,
                tr!("Remove script from the chart"),
                true,
            ),
        ]
    }
}

// MARK: Geometry

/// The least plot that has room for the navigation group: its pill and its inset above and
/// below, which a script pane's foot has.
pub fn navigation_fits(plot: Rect) -> bool {
    group_fits(plot, NavAction::group(false))
        && plot.height() >= BUTTON + 2.0 * PADDING + 2.0 * INSET
}

fn group_fits(plot: Rect, group: &[NavAction]) -> bool {
    plot.width() >= group_width(group.len()) + 2.0 * INSET
}

/// Whether the scroll-to-latest button has room beside `group`.
fn latest_fits_beside(plot: Rect, group: &[NavAction]) -> bool {
    plot.width() >= group_width(group.len()) + LATEST + 3.0 * INSET
}

/// The buttons of the group on `plot`. "Go to" joins them, where the chart has `go_to`, only on
/// a plot with room for it that costs no other control its place; the shortcut and the menus
/// open the dialog on any.
pub fn navigation_group(plot: Rect, go_to: bool) -> &'static [NavAction] {
    let plain = NavAction::group(false);
    let with = NavAction::group(true);
    let room = go_to
        && group_fits(plot, with)
        && (latest_fits_beside(plot, with) || !latest_fits_beside(plot, plain));
    if room { with } else { plain }
}

fn group_width(count: usize) -> f32 {
    count as f32 * BUTTON + count.saturating_sub(1) as f32 * GAP + 2.0 * PADDING
}

/// The group's pill and the rect of each button, in the middle of `plot`'s foot as TradingView
/// has them, or at the nearest clear place along it where something (`taken`: a script table, the
/// DegenView mark) stands there.
pub fn navigation_rects(plot: Rect, tables: &[Rect], go_to: bool) -> (Rect, Vec<Rect>) {
    let count = navigation_group(plot, go_to).len();
    let size = vec2(group_width(count), BUTTON + 2.0 * PADDING);
    let lane = Rect::from_x_y_ranges(
        plot.left() + INSET..=plot.right() - INSET,
        plot.bottom() - INSET - size.y..=plot.bottom() - INSET,
    );
    let pill = clear_place(lane, size.x, Edge::Centre, tables);
    let buttons = (0..count).map(|index| button_rect(pill, index)).collect();
    (pill, buttons)
}

/// The least plot that has room for the scroll-to-latest button beside the navigation group.
pub fn latest_fits(plot: Rect, go_to: bool) -> bool {
    navigation_fits(plot) && latest_fits_beside(plot, navigation_group(plot, go_to))
}

/// The scroll-to-latest button's plate, bottom-right of `plot` in the navigation group's row, or
/// further left along its foot where a script table stands in the corner.
pub fn latest_rect(plot: Rect, tables: &[Rect]) -> Rect {
    let lane = Rect::from_x_y_ranges(
        plot.left() + INSET..=plot.right() - INSET,
        plot.bottom() - INSET - LATEST..=plot.bottom() - INSET,
    );
    clear_place(lane, LATEST, Edge::Right, tables)
}

/// The corner of `plot` where the pointer brings the scroll-to-latest button up.
fn latest_zone(plot: Rect) -> Rect {
    Rect::from_min_max(plot.right_bottom() - LATEST_ZONE, plot.right_bottom())
}

/// The group's pill and button rects, along the top-right of `pane` (left of `right`), or further
/// left where a script table stands in that corner. It never slides over the pane's `title`.
pub fn pane_rects(pane: Rect, right: f32, title: Rect, tables: &[Rect]) -> (Rect, [Rect; 5]) {
    let size = vec2(group_width(5), BUTTON + 2.0 * PADDING);
    let top = pane.top() + (4.0f32).min((pane.height() - size.y).max(0.0) / 2.0);
    let lane = Rect::from_x_y_ranges(pane.left()..=right - PANE_RIGHT, top..=top + size.y);
    let taken: Vec<Rect> = tables.iter().copied().chain([title]).collect();
    let pill = clear_place(lane, size.x, Edge::Right, &taken);
    (pill, button_rects(pill))
}

/// The end of a lane a group starts from.
#[derive(Clone, Copy)]
enum Edge {
    Right,
    /// The middle of the lane: a blocked group moves to the nearest clear place on either side.
    Centre,
}

/// Where a group `width` wide stands in `lane`: at its `home` when nothing `taken` is in the way,
/// else just past the nearest of it (for the middle, the nearest to the middle on either side). With
/// no clear place it stays home: a script never takes a chart's controls away, and a maximized pane's buttons are the only
/// way back.
fn clear_place(lane: Rect, width: f32, home: Edge, taken: &[Rect]) -> Rect {
    let at = |left: f32| Rect::from_x_y_ranges(left..=left + width, lane.y_range());
    let blocked = |place: Rect| {
        taken.iter().any(|other| {
            let other = other.expand(CLEARANCE);
            place.left() < other.right()
                && other.left() < place.right()
                && place.top() < other.bottom()
                && other.top() < place.bottom()
        })
    };
    let (start, mut lefts): (f32, Vec<f32>) = match home {
        Edge::Right => (
            lane.right() - width,
            taken.iter().map(|t| t.left() - CLEARANCE - width).collect(),
        ),
        Edge::Centre => (
            lane.center().x - width / 2.0,
            taken
                .iter()
                .flat_map(|t| [t.right() + CLEARANCE, t.left() - CLEARANCE - width])
                .collect(),
        ),
    };
    lefts.retain(|left| (lane.left()..=lane.right() - width).contains(left));
    match home {
        Edge::Right => lefts.sort_by(|a, b| b.total_cmp(a)),
        Edge::Centre => lefts.sort_by(|a, b| (a - start).abs().total_cmp(&(b - start).abs())),
    }
    std::iter::once(start)
        .chain(lefts)
        .map(at)
        .find(|place| !blocked(*place))
        .unwrap_or_else(|| at(start))
}

fn button_rects(pill: Rect) -> [Rect; 5] {
    std::array::from_fn(|index| button_rect(pill, index))
}

fn button_rect(pill: Rect, index: usize) -> Rect {
    Rect::from_min_size(
        Pos2::new(
            pill.left() + PADDING + index as f32 * (BUTTON + GAP),
            pill.top() + PADDING,
        ),
        Vec2::splat(BUTTON),
    )
}

/// Whether a pane is tall and wide enough for its buttons beside a title.
pub fn pane_fits(pane: Rect, right: f32) -> bool {
    pane.height() >= BUTTON + 2.0 * PADDING && right - pane.left() >= group_width(5) + PANE_TITLE
}

// MARK: Drawing

/// How visible a group is this frame: animated towards the wanted state, so a group fades rather
/// than pops, and stays up while the pointer is on one of its own buttons.
fn fade(ui: &Ui, id: Id, visibility: ButtonVisibility, hovered: bool) -> f32 {
    fade_to(ui, id, visibility.wanted(hovered))
}

fn fade_to(ui: &Ui, id: Id, wanted: bool) -> f32 {
    ui.ctx()
        .animate_bool_with_time(fade_id(ui, id), wanted, FADE)
}

/// Whether the pointer is on `card`, a card of the grid. Where the pointer last was outlives it by a
/// frame when it leaves the window, and that may be the last frame for a while.
pub(in crate::ui) fn pointer_on(ui: &Ui, card: Rect) -> bool {
    ui.rect_contains_pointer(card) && ui.input(|input| input.pointer.has_pointer())
}

/// How visible the card's own `buttons` are this frame: up while the pointer is on the card
/// (`hovered`), and while the keyboard or a screen reader is on one of them or its menu is open,
/// which take the pointer elsewhere. A touch screen has no pointer to bring them up, so on one they
/// stay.
pub(super) fn reveal(ui: &Ui, id: Id, hovered: bool, buttons: &[Id]) -> f32 {
    let ctx = ui.ctx();
    let in_use = buttons.iter().any(|button| {
        ctx.memory(|memory| memory.has_focus(*button))
            || egui::Popup::is_id_open(ctx, scale_menu::popup_id(*button))
    });
    let touch = ui.input(egui::InputState::has_touch_screen);
    fade_to(ui, id, hovered || in_use || touch)
}

/// The animation key of a group's fade. Chart ids restart at 1 in every workspace, so charts in
/// different windows share `id`; every window is a viewport of one context, whose animation store
/// they share while each keeps its own clock. Without the viewport in the key, a repaint of
/// another window's chart (hovered or not) reads as negative elapsed time here and snaps the
/// fade to hidden.
fn fade_id(ui: &Ui, id: Id) -> Id {
    id.with(("fade", ui.ctx().viewport_id()))
}

pub(super) fn paint_group(ui: &Ui, pill: Rect, opacity: f32) {
    let radius = 8.0;
    ui.painter().rect_filled(
        pill,
        radius,
        theme::surface().gamma_multiply(0.92 * opacity),
    );
    ui.painter().rect_stroke(
        pill,
        radius,
        Stroke::new(1.0, theme::border().gamma_multiply(opacity)),
        StrokeKind::Inside,
    );
}

pub(super) fn paint_button(
    ui: &Ui,
    rect: Rect,
    icon: Icon,
    hovered: bool,
    enabled: bool,
    opacity: f32,
) {
    if hovered && enabled {
        ui.painter()
            .rect_filled(rect, 6.0, theme::ink(26).gamma_multiply(opacity));
    }
    let color = if enabled {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(rect.center(), Vec2::splat(12.0)),
        icon,
        color.gamma_multiply(opacity),
    );
}

/// The navigation group over `plot`, clear of the script `tables` drawn there. `hovered` is
/// whether the pointer is over the chart. Adds the group's pill to `covered` when it is drawn.
/// Returns the button clicked this frame.
#[allow(clippy::too_many_arguments)]
pub fn navigation(
    ui: &mut Ui,
    id: Id,
    plot: Rect,
    tables: &[Rect],
    style: &CanvasStyle,
    hovered: bool,
    go_to: bool,
    covered: &mut Vec<Rect>,
) -> Option<NavAction> {
    if !navigation_fits(plot) {
        return None;
    }
    let (pill, rects) = navigation_rects(plot, tables, go_to);
    // The group counts as hovered while the pointer is over it too, so it never vanishes under
    // the pointer however the chart's own hover state resolves.
    let over_group = ui.rect_contains_pointer(pill.expand(4.0));
    let opacity = fade(ui, id, style.navigation, hovered || over_group);
    if opacity <= 0.01 {
        return None;
    }
    paint_group(ui, pill, opacity);
    covered.push(pill);
    let mut clicked = None;
    for (&action, rect) in navigation_group(plot, go_to).iter().zip(rects) {
        let response = ui
            .interact(rect, id.with(action), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(action.tooltip());
        let response = accessibility::label(response, action.label());
        paint_button(ui, rect, action.icon(), response.hovered(), true, opacity);
        if response.clicked() && opacity >= CLICKABLE {
            clicked = Some(action);
        }
    }
    clicked
}

/// Whether the scroll-to-latest button is wanted: the newest bar is out of view and the navigation
/// buttons' setting asks for it, where "on mouse over" means the pointer is in its corner.
fn latest_wanted(visibility: ButtonVisibility, away: bool, in_corner: bool) -> bool {
    away && visibility.wanted(in_corner)
}

/// The button that scrolls back to the newest bar, at the right end of the navigation group's
/// row, clear of the script `tables` drawn there. It is part of the navigation buttons: their
/// setting decides when it shows (never, always, or on mouse over, which for it means the pointer
/// is in the corner it stands in), but only while the newest bar is out of view (`away`), as on
/// TradingView. Returns the action when it is clicked this frame.
#[allow(clippy::too_many_arguments)]
pub fn latest(
    ui: &mut Ui,
    id: Id,
    plot: Rect,
    tables: &[Rect],
    style: &CanvasStyle,
    away: bool,
    go_to: bool,
    covered: &mut Vec<Rect>,
) -> Option<NavAction> {
    if !latest_fits(plot, go_to) {
        return None;
    }
    let plate = latest_rect(plot, tables);
    let in_corner = ui.rect_contains_pointer(latest_zone(plot).union(plate.expand(4.0)));
    let opacity = fade_to(ui, id, latest_wanted(style.navigation, away, in_corner));
    if opacity <= 0.01 {
        return None;
    }
    paint_group(ui, plate, opacity);
    covered.push(plate);
    let action = NavAction::ScrollToLatest;
    let rect = plate.shrink(PADDING);
    let response = ui
        .interact(rect, id.with(action), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(action.tooltip());
    let response = accessibility::label(response, action.label());
    paint_button(ui, rect, action.icon(), response.hovered(), true, opacity);
    (response.clicked() && opacity >= CLICKABLE).then_some(action)
}

/// One script pane's buttons along its top-right, clear of the script `tables` drawn in it and of
/// the pane's `title`. `hovered` is whether the pointer is over the pane. Returns the button
/// clicked this frame.
#[allow(clippy::too_many_arguments)]
pub fn pane(
    ui: &mut Ui,
    id: Id,
    pane: Rect,
    right: f32,
    title: Rect,
    tables: &[Rect],
    style: &CanvasStyle,
    state: PaneState,
    hovered: bool,
    covered: &mut Vec<Rect>,
) -> Option<PaneAction> {
    if !pane_fits(pane, right) {
        return None;
    }
    let (pill, rects) = pane_rects(pane, right, title, tables);
    let over_group = ui.rect_contains_pointer(pill.expand(4.0));
    // A collapsed or maximized pane keeps its buttons: they are the only way back.
    let visibility = if state.collapsed || state.maximized {
        ButtonVisibility::Always
    } else {
        style.pane_buttons
    };
    let opacity = fade(ui, id, visibility, hovered || over_group);
    if opacity <= 0.01 {
        return None;
    }
    paint_group(ui, pill, opacity);
    covered.push(pill);
    let mut clicked = None;
    for ((action, icon, label, enabled), rect) in state.buttons().into_iter().zip(rects) {
        let response = ui.interact(
            rect,
            id.with(action),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let response = accessibility::label(response, label).on_hover_text(label);
        let response = if enabled {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        };
        paint_button(ui, rect, icon, response.hovered(), enabled, opacity);
        if enabled && response.clicked() && opacity >= CLICKABLE {
            clicked = Some(action);
        }
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot() -> Rect {
        Rect::from_min_size(Pos2::new(20.0, 30.0), vec2(600.0, 320.0))
    }

    #[test]
    fn navigation_is_left_out_of_a_plot_too_small_for_it() {
        assert!(navigation_fits(plot()));
        assert!(!navigation_fits(Rect::from_min_size(
            Pos2::ZERO,
            vec2(100.0, 320.0)
        )));
        assert!(!navigation_fits(Rect::from_min_size(
            Pos2::ZERO,
            vec2(600.0, 40.0)
        )));
        assert!(!navigation_fits(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::ZERO
        )));
    }

    /// A pane title `width` wide, where a pane sets it.
    fn title_in(pane: Rect, width: f32) -> Rect {
        Rect::from_min_size(pane.min + vec2(8.0, 6.0), vec2(width, 13.0))
    }

    /// A table as Pine pins it: `size` at a corner of `area`, `TABLE_MARGIN` in from its edges.
    fn table_at_bottom_left(area: Rect, size: Vec2) -> Rect {
        let margin = crate::ui::pine::geometry::TABLE_MARGIN;
        Rect::from_min_size(
            Pos2::new(area.left() + margin, area.bottom() - margin - size.y),
            size,
        )
    }

    fn table_at_top_right(area: Rect, size: Vec2) -> Rect {
        let margin = crate::ui::pine::geometry::TABLE_MARGIN;
        Rect::from_min_size(
            Pos2::new(area.right() - margin - size.x, area.top() + margin),
            size,
        )
    }

    fn clear_of(pill: Rect, tables: &[Rect]) -> bool {
        tables
            .iter()
            .all(|table| !table.intersects(pill) && !table.contains_rect(pill))
    }

    #[test]
    fn the_navigation_group_stands_in_the_middle_of_the_plots_foot() {
        let (pill, buttons) = navigation_rects(plot(), &[], false);
        assert!((pill.center().x - plot().center().x).abs() < 0.5);
        assert_eq!(pill.bottom(), plot().bottom() - INSET);
        assert!(pill.contains_rect(buttons[0]) && pill.contains_rect(buttons[4]));
    }

    #[test]
    fn a_table_in_the_middle_of_the_foot_moves_the_group_to_the_nearest_clear_place() {
        let home = navigation_rects(plot(), &[], false).0;
        // Pine pins a bottom-left table at the same inset the group stands at; this one reaches
        // the middle, a little more to the left of it than to the right.
        let table = Rect::from_min_max(
            Pos2::new(home.left() - 40.0, home.top()),
            Pos2::new(home.center().x + 10.0, home.bottom()),
        );
        let (pill, _) = navigation_rects(plot(), &[table], false);
        assert!(clear_of(pill, &[table]), "{pill:?} covers {table:?}");
        assert_eq!(pill.left(), table.right() + CLEARANCE);
        assert!(plot().contains_rect(pill));
    }

    #[test]
    fn the_navigation_group_slides_past_every_table_on_the_plots_foot() {
        let home = navigation_rects(plot(), &[], false).0;
        let near = Rect::from_center_size(home.center(), vec2(60.0, 30.0));
        // One more beside it that leaves no room between the two on the right.
        let next = Rect::from_min_size(
            Pos2::new(near.right() + CLEARANCE + 20.0, near.top()),
            vec2(80.0, 30.0),
        );
        let (pill, _) = navigation_rects(plot(), &[near, next], false);
        assert!(clear_of(pill, &[near, next]), "{pill:?}");
        assert!(plot().contains_rect(pill));
    }

    #[test]
    fn a_table_away_from_the_middle_leaves_the_navigation_group_home() {
        let home = navigation_rects(plot(), &[], false).0;
        let top_right = table_at_top_right(plot(), vec2(90.0, 30.0));
        let bottom_left = table_at_bottom_left(plot(), vec2(90.0, 30.0));
        assert_eq!(navigation_rects(plot(), &[top_right], false).0, home);
        assert_eq!(navigation_rects(plot(), &[bottom_left], false).0, home);
    }

    #[test]
    fn with_no_clear_place_the_navigation_group_stays_home() {
        // A table across the whole foot: the controls are never taken away by a script.
        let wide = table_at_bottom_left(plot(), vec2(plot().width() - 20.0, 30.0));
        assert_eq!(
            navigation_rects(plot(), &[wide], false).0,
            navigation_rects(plot(), &[], false).0
        );
    }

    /// A script pane, its right edge and the area its script draws in: the pane's plot runs under
    /// the price chart's, 8 points into the pane.
    fn script_pane() -> (Rect, f32, Rect) {
        let pane = Rect::from_min_size(Pos2::new(20.0, 400.0), vec2(600.0, 90.0));
        let right = 520.0;
        let plot =
            Rect::from_x_y_ranges(pane.left()..=right, pane.top() + 8.0..=pane.bottom() - 8.0);
        (pane, right, plot)
    }

    #[test]
    fn a_top_right_table_keeps_a_panes_buttons_beside_it() {
        let (pane_rect, right, pane_plot) = script_pane();
        let title = title_in(pane_rect, 60.0);
        let home = pane_rects(pane_rect, right, title, &[]).0;
        let table = table_at_top_right(pane_plot, vec2(90.0, 30.0));
        assert!(table.intersects(home));
        let (pill, _) = pane_rects(pane_rect, right, title, &[table]);
        assert!(clear_of(pill, &[table, title]), "{pill:?} covers {table:?}");
        assert_eq!(pill.right(), table.left() - CLEARANCE);
        // A table as wide as the pane leaves them home, the only way back from a maximized pane.
        let wide = table_at_top_right(pane_plot, vec2(pane_plot.width() - 20.0, 30.0));
        assert_eq!(pane_rects(pane_rect, right, title, &[wide]).0, home);
    }

    #[test]
    fn a_panes_buttons_never_slide_over_its_title() {
        let (pane_rect, right, pane_plot) = script_pane();
        let table = table_at_top_right(pane_plot, vec2(200.0, 30.0));
        // A short title leaves room left of the table.
        let short = title_in(pane_rect, 25.0);
        let (pill, _) = pane_rects(pane_rect, right, short, &[table]);
        assert!(clear_of(pill, &[table, short]));
        // A long one does not: the buttons stay home rather than cover it.
        let long = title_in(pane_rect, 212.0);
        let (pill, _) = pane_rects(pane_rect, right, long, &[table]);
        assert!(clear_of(pill, &[long]), "{pill:?} covers {long:?}");
        assert_eq!(pill, pane_rects(pane_rect, right, long, &[]).0);
    }

    #[test]
    fn pane_buttons_switch_with_the_panes_state() {
        let normal = PaneState {
            can_move_up: false,
            can_move_down: true,
            collapsed: false,
            maximized: false,
        };
        let buttons = normal.buttons();
        assert!(!buttons[0].3 && buttons[1].3, "the first pane cannot go up");
        assert_eq!(buttons[2].2, "Collapse pane");
        assert_eq!(buttons[3].2, "Maximize pane");
        let collapsed = PaneState {
            collapsed: true,
            ..normal
        }
        .buttons();
        assert_eq!(collapsed[2].2, "Expand pane");
        assert!(
            !collapsed[3].3,
            "a collapsed pane is expanded before it is maximized"
        );
        let maximized = PaneState {
            maximized: true,
            ..normal
        }
        .buttons();
        assert_eq!(maximized[3].2, "Restore pane");
        assert!(!maximized[2].3);
        assert!(maximized[4].3, "a script can always be removed");
    }

    fn click_at(ctx: &egui::Context, at: Pos2, mut draw: impl FnMut(&mut Ui)) {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>| {
            time += 0.2;
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| draw(ui));
            output.textures_delta.clear();
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(at)]);
        frame(Vec::new());
        frame(vec![button(true)]);
        frame(vec![button(false)]);
    }

    #[test]
    fn a_visible_group_reports_the_button_that_was_clicked_and_a_hidden_one_nothing() {
        use crate::model::chart::canvas::ChartCanvas;
        for (visibility, expected) in [
            (ButtonVisibility::Always, Some(NavAction::ZoomOut)),
            (ButtonVisibility::OnHover, Some(NavAction::ZoomOut)),
            (ButtonVisibility::Never, None),
        ] {
            let mut canvas = ChartCanvas::default();
            canvas.buttons.navigation = visibility;
            let style = CanvasStyle::resolve(&canvas);
            let (_, buttons) = navigation_rects(plot(), &[], false);
            let ctx = egui::Context::default();
            let mut clicked = None;
            click_at(&ctx, buttons[1].center(), |ui| {
                // The pointer is over the chart, as it is when it reaches a button.
                if let Some(action) = navigation(
                    ui,
                    Id::unique("nav"),
                    plot(),
                    &[],
                    &style,
                    true,
                    false,
                    &mut Vec::new(),
                ) {
                    clicked = Some(action);
                }
            });
            assert_eq!(clicked, expected, "{visibility:?}");
        }
    }

    #[test]
    fn a_group_keeps_its_fade_when_another_windows_chart_with_the_same_id_repaints() {
        use egui::{RawInput, ViewportId};
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let other = ViewportId::from_hash_of("other window");
        let id = Id::unique(("nav-buttons", 1_u64));
        let frame = |viewport, time, hovered| {
            let mut opacity = 0.0;
            let input = RawInput {
                viewport_id: viewport,
                viewports: std::iter::once((viewport, egui::ViewportInfo::default())).collect(),
                screen_rect: Some(screen),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                opacity = fade(ui, id, ButtonVisibility::OnHover, hovered);
            });
            output.textures_delta.clear();
            opacity
        };
        // The window under the pointer is fully faded in.
        let mut time = 3.0;
        for _ in 0..10 {
            time += 0.1;
            frame(ViewportId::ROOT, time, true);
        }
        assert_eq!(frame(ViewportId::ROOT, time + 0.1, true), 1.0);
        // The other window, opened earlier so its clock reads far higher, repaints its own chart
        // with the same id; the pointer rests still on the first window.
        frame(other, 500.0, false);
        time += 0.2;
        let opacity = frame(ViewportId::ROOT, time, true);
        assert!(
            opacity > 0.99,
            "another window's repaint made the group flicker: {opacity}"
        );
    }

    #[test]
    fn a_group_that_is_hover_only_stays_hidden_while_the_pointer_is_away() {
        use crate::model::chart::canvas::ChartCanvas;
        let style = CanvasStyle::resolve(&ChartCanvas::default());
        let (_, buttons) = navigation_rects(plot(), &[], false);
        let ctx = egui::Context::default();
        let mut clicked = None;
        click_at(&ctx, buttons[0].center(), |ui| {
            if let Some(action) = navigation(
                ui,
                Id::unique("nav"),
                plot(),
                &[],
                &style,
                false,
                false,
                &mut Vec::new(),
            ) {
                clicked = Some(action);
            }
        });
        // Over a button the group counts itself as hovered, so the click still lands: the group
        // does not vanish from under the pointer.
        assert_eq!(clicked, Some(NavAction::ZoomIn));
    }

    #[test]
    fn the_latest_button_stands_in_the_groups_row_at_the_right_end() {
        let plate = latest_rect(plot(), &[]);
        let (pill, _) = navigation_rects(plot(), &[], false);
        assert_eq!(plate.size(), Vec2::splat(LATEST));
        assert_eq!(plate.right(), plot().right() - INSET);
        assert_eq!(plate.bottom(), pill.bottom());
        assert!(plot().contains_rect(plate));
        assert!(!plate.intersects(pill));
        // The corner the pointer brings it up from holds the plate and ends at the plot's corner.
        let zone = latest_zone(plot());
        assert!(zone.contains_rect(plate));
        assert_eq!(zone.right_bottom(), plot().right_bottom());
    }

    #[test]
    fn the_latest_button_gives_way_to_a_table_in_its_corner() {
        let table = Rect::from_min_max(
            Pos2::new(plot().right() - 150.0, plot().bottom() - 70.0),
            Pos2::new(plot().right() - INSET, plot().bottom() - INSET),
        );
        let plate = latest_rect(plot(), &[table]);
        assert!(!plate.intersects(table));
        assert!(plot().contains_rect(plate));
        assert_eq!(latest_rect(plot(), &[]).right(), plot().right() - INSET);
    }

    #[test]
    fn the_latest_button_needs_room_beside_the_group() {
        assert!(latest_fits(plot(), false));
        let narrow = Rect::from_min_size(
            Pos2::ZERO,
            vec2(
                group_width(NavAction::group(false).len()) + 2.0 * INSET + 5.0,
                320.0,
            ),
        );
        assert!(navigation_fits(narrow) && !latest_fits(narrow, false));
    }

    #[test]
    fn the_latest_button_shows_only_while_the_newest_bar_is_out_of_view() {
        for visibility in ButtonVisibility::ALL {
            for in_corner in [false, true] {
                assert!(
                    !latest_wanted(visibility, false, in_corner),
                    "{visibility:?} {in_corner}"
                );
            }
        }
        assert!(latest_wanted(ButtonVisibility::Always, true, false));
        assert!(latest_wanted(ButtonVisibility::OnHover, true, true));
        assert!(!latest_wanted(ButtonVisibility::OnHover, true, false));
        assert!(!latest_wanted(ButtonVisibility::Never, true, true));
    }

    #[test]
    fn the_latest_button_reports_a_click_only_while_it_is_up() {
        use crate::model::chart::canvas::ChartCanvas;
        for (visibility, away, expected) in [
            (
                ButtonVisibility::Always,
                true,
                Some(NavAction::ScrollToLatest),
            ),
            (
                ButtonVisibility::OnHover,
                true,
                Some(NavAction::ScrollToLatest),
            ),
            (ButtonVisibility::Always, false, None),
            (ButtonVisibility::Never, true, None),
        ] {
            let mut canvas = ChartCanvas::default();
            canvas.buttons.navigation = visibility;
            let style = CanvasStyle::resolve(&canvas);
            let ctx = egui::Context::default();
            let mut clicked = None;
            click_at(&ctx, latest_rect(plot(), &[]).center(), |ui| {
                if let Some(action) = latest(
                    ui,
                    Id::unique("latest"),
                    plot(),
                    &[],
                    &style,
                    away,
                    false,
                    &mut Vec::new(),
                ) {
                    clicked = Some(action);
                }
            });
            assert_eq!(clicked, expected, "{visibility:?} away: {away}");
        }
    }

    #[test]
    fn the_latest_button_names_itself_and_its_key() {
        let tooltip = NavAction::ScrollToLatest.tooltip();
        assert!(tooltip.starts_with("Scroll to the most recent bar"));
        assert!(tooltip.contains(&shortcut::SCROLL_TO_LATEST.label()));
        assert_eq!(NavAction::ZoomIn.tooltip(), NavAction::ZoomIn.label());
    }

    #[test]
    fn the_go_to_button_takes_no_other_controls_place() {
        let mut offered = false;
        for width in 60..600 {
            let plot = Rect::from_min_size(Pos2::ZERO, vec2(width as f32, 300.0));
            assert_eq!(
                latest_fits(plot, true),
                latest_fits(plot, false),
                "{width}: the latest button"
            );
            let group = navigation_group(plot, true);
            assert!(group.starts_with(NavAction::group(false)), "{width}");
            offered |= group.contains(&NavAction::GoTo);
        }
        assert!(offered);
    }
}
