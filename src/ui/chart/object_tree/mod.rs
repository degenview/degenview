//! The Object Tree: the chart's symbol, indicators, scripts and drawings as a list you can
//! select, show or hide, lock, reorder, group and delete from. It behaves as TradingView's:
//! Ctrl/⌘-click and Shift-click select several, a group holds drawings and other groups, and a
//! group's eye and lock act on all it holds.
//!
//! A docked panel over `model::chart::object_tree`'s rows: a toolbar, a filter field, and collapsible
//! sections whose rows carry the glyph of what they are. It owns nothing: selecting a drawing
//! here is selecting it on the chart (the workspace's one selection), and every change is
//! returned as a [`TreeAction`] for the workspace to apply through the same paths the chart's own
//! controls use. Only the rows on screen are laid out.

use crate::i18n::{tr, tr_c, tr_n};
use crate::model::chart::object_tree::{
    Key, Mark, Row, Section, covered, draggable, drop_over, landing, siblings, targets, unfolded,
    wholly_in, without,
};
use crate::model::drawings::groups::{Item, Place};
use crate::model::drawings::synced::Reach;
use crate::model::{BuiltIn, IndicatorKey};
use crate::ui::drawing::sync;
use crate::ui::icons::{self, Icon};
use crate::ui::workspace::tool_sidebar::tool_icon;
use crate::ui::{accessibility, kit, theme};
use eframe::egui::{self, Align, Layout, Pos2, Rect, Sense, Ui, pos2, vec2};
use std::collections::HashSet;

const TOOLBAR_HEIGHT: f32 = 44.0;
const ROW_HEIGHT: f32 = 32.0;
/// Space between the panel's edge and a row's hover or selection pill.
const INSET: f32 = 8.0;
const BUTTON: f32 = 24.0;
const ICON: f32 = 15.0;
const FIELD_HEIGHT: f32 = 30.0;
const FIELD_MARGIN: f32 = 12.0;
/// How much further right each group's rows sit, and the deepest that still moves them.
const INDENT: f32 = 18.0;
const MAX_INDENTS: u8 = 6;

#[derive(Default)]
pub struct TreeState {
    pub filter: String,
    /// The sections folded away. Not kept across sessions.
    pub collapsed: HashSet<Section>,
    /// The groups opened. Every other is folded, as TradingView lists them: a list of many
    /// drawings opens as its folders. Not kept across sessions.
    pub opened: HashSet<u64>,
    /// The row being carried to a new place.
    pub dragging: Option<Key>,
    /// Where a Shift-click's range starts.
    pub anchor: Option<Key>,
    /// The name being typed in a row.
    pub renaming: Option<Renaming>,
    /// What the last click in the tree picked, a group clicked itself as the group
    /// (`object_tree::targets`).
    pub picked: Vec<Item>,
}

impl TreeState {
    /// Lets go of what was about the rows of the chart the tree showed.
    pub fn forget_chart(&mut self) {
        self.renaming = None;
        self.dragging = None;
        self.anchor = None;
        self.picked.clear();
    }
}

pub struct Renaming {
    pub key: Key,
    pub text: String,
    /// The field has yet to take the keyboard.
    pub fresh: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TreeAction {
    Close,
    /// A row that is not a drawing's or a group's was clicked.
    Select(Key),
    /// These drawings are the selection now.
    Pick(Vec<u64>),
    /// A row was double-clicked or "Settings…" was chosen.
    Settings(Key),
    /// An indicator's or a compared market's eye.
    ToggleShown(Key),
    SetShown(Vec<u64>, bool),
    SetLocked(Vec<u64>, bool),
    /// Share the drawings this far, or not at all.
    Share(Vec<u64>, Option<Reach>),
    Delete(Key),
    /// Delete these drawings, but for the locked ones.
    DeleteDrawings(Vec<u64>),
    /// A new group of these.
    Group(Vec<Item>),
    Clone(Vec<u64>),
    Copy(Vec<u64>),
    /// A drawing's or a group's new name.
    Rename(Key, String),
    /// Move a drawing in the stack: positive toward the front.
    Reorder(u64, i32),
    /// Drawings and groups were dragged to a place.
    Move {
        items: Vec<Item>,
        place: Place,
    },
    /// A row was dropped into another's place: `key` takes the place of `over`, both of the same
    /// kind (a compared market or a script).
    Drop {
        key: Key,
        over: Key,
    },
}

// MARK: Rows to show

/// Whether the chart holds nothing but its symbol, so the list can say how objects get here.
fn only_the_symbol(rows: &[Row]) -> bool {
    rows.iter()
        .all(|row| matches!(row.key, Key::Heading(_) | Key::Symbol))
}

/// What every row of a frame knows of the selection.
struct Selection {
    ids: Vec<u64>,
    /// What it stands for in an edit of the tree's shape (`object_tree::targets`).
    targets: Vec<Item>,
    /// The rows lit: the targets and all they hold.
    lit: HashSet<Key>,
}

impl Selection {
    fn new(every: &[Row], ids: &[u64], picked: &mut Vec<Item>) -> Self {
        let targets = targets(every, ids, picked);
        let lit = covered(every, &targets);
        Self {
            ids: ids.to_vec(),
            targets,
            lit,
        }
    }

    /// Whether the row is one of several things selected, or part of one, so that what is done to
    /// it is done to all that is selected.
    fn one_of_several(&self, row: &Row) -> bool {
        self.lit.contains(&row.key) && !row.key.item().is_some_and(|item| self.targets == [item])
    }
}

/// The groups of `rows` that are folded: all but the opened ones.
fn folded_groups<'a>(
    rows: impl IntoIterator<Item = &'a Row>,
    opened: &HashSet<u64>,
) -> HashSet<u64> {
    rows.into_iter()
        .filter_map(|row| match row.key {
            Key::Group(id) if !opened.contains(&id) => Some(id),
            _ => None,
        })
        .collect()
}

// MARK: Panel

pub fn show(
    ui: &mut Ui,
    state: &mut TreeState,
    title: &str,
    rows: &[Row],
    every: &[Row],
    selected: &[u64],
) -> Vec<TreeAction> {
    let mut actions = Vec::new();
    // The content fills the panel however short the list is.
    ui.set_min_height(ui.available_height());
    let selection = Selection::new(every, selected, &mut state.picked);
    toolbar(ui, title, &selection, &mut actions);
    kit::divider(ui);
    ui.add_space(10.0);
    search(ui, state);
    ui.add_space(8.0);

    let filtering = !state.filter.trim().is_empty();
    if rows.is_empty() {
        no_matches(ui, state);
        return actions;
    }
    let folded = folded_groups(rows, &state.opened);
    let list = unfolded(rows, &state.collapsed, &folded, filtering);
    // A name being typed in a row that is gone is dropped with it.
    if state
        .renaming
        .as_ref()
        .is_some_and(|renaming| !list.iter().any(|row| row.key == renaming.key))
    {
        state.renaming = None;
    }
    let list_height = (list.len() as f32 * ROW_HEIGHT).min(ui.available_height());
    // Rows touch: the area sizes its content from the spacing it is shown with, so it must not
    // add a gap per row that is never drawn (it made the list scroll with nothing to scroll to,
    // and put the rows' places off the rows' own height).
    let area = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            egui::ScrollArea::vertical()
                .id_salt("object-tree-rows")
                .auto_shrink([false, true])
                .max_height(list_height)
                .show_rows(ui, ROW_HEIGHT, list.len(), |ui, range| {
                    if state.dragging.is_some() {
                        scroll_towards_pointer(ui);
                    }
                    let view = View {
                        rows: every,
                        list: &list,
                        selection: &selection,
                        folded: &folded,
                        filtering,
                    };
                    for row in &list[range] {
                        if let Key::Heading(section) = row.key {
                            heading(ui, row, section, state, filtering);
                        } else {
                            row_ui(ui, row, &view, state, &mut actions);
                        }
                    }
                })
        })
        .inner;
    if let Some(key) = state.dragging {
        let rows_area = RowsArea {
            rect: area.inner_rect,
            scrolled: area.state.unclamped_offset().y,
        };
        let going = if key.item().is_some() {
            carry_drawings(
                ui,
                &rows_area,
                every,
                &list,
                key,
                state,
                &selection,
                &mut actions,
            )
        } else {
            carry(ui, &rows_area, rows, &list, key, &mut actions)
        };
        if !going {
            state.dragging = None;
        }
    }
    if only_the_symbol(rows) && !filtering {
        hint(ui);
    }
    actions
}

/// A toolbar button that is greyed, and takes no click, when there is nothing for it to do.
fn tool_button(ui: &mut Ui, icon: Icon, tip: &str, enabled: bool) -> bool {
    let color = if enabled {
        theme::text_secondary()
    } else {
        theme::text_tertiary().gamma_multiply(0.6)
    };
    if enabled {
        return icons::button(ui, icon, 26.0, color, tip).clicked();
    }
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
    accessibility::label(response, tip).on_hover_text(tip);
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), vec2(16.0, 16.0)),
        icon,
        color,
    );
    false
}

fn toolbar(ui: &mut Ui, title: &str, selection: &Selection, actions: &mut Vec<TreeAction>) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(width, TOOLBAR_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            ui.add_space(16.0);
            ui.label(kit::text(
                tr!("Object tree"),
                kit::size::HEADLINE,
                kit::SEMIBOLD,
                theme::text_primary(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                let close = icons::button(
                    ui,
                    Icon::Xmark,
                    26.0,
                    theme::text_secondary(),
                    tr!("Close object tree"),
                );
                if close.clicked() {
                    actions.push(TreeAction::Close);
                }
                ui.spacing_mut().item_spacing.x = 2.0;
                let some = !selection.ids.is_empty();
                if tool_button(ui, Icon::CopyDoc, tr!("Duplicate"), some) {
                    actions.push(TreeAction::Clone(selection.ids.clone()));
                }
                if tool_button(
                    ui,
                    Icon::FolderPlus,
                    tr!("Create a group of drawings"),
                    some,
                ) {
                    actions.push(TreeAction::Group(selection.targets.clone()));
                }
                ui.add_space(6.0);
                // What the tree is of, quietly, in the space between.
                let room = (ui.available_width() - 8.0).max(0.0);
                let galley = kit::galley(
                    ui,
                    title,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_tertiary(),
                    room,
                );
                let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                ui.painter()
                    .galley(rect.min, galley, theme::text_tertiary());
            });
        },
    );
}

/// The filter field: a rounded well with a magnifier, and a clear button once there is text.
fn search(ui: &mut Ui, state: &mut TreeState) {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), FIELD_HEIGHT), Sense::hover());
    let well = Rect::from_min_size(
        pos2(rect.left() + FIELD_MARGIN, rect.top()),
        vec2(rect.width() - FIELD_MARGIN * 2.0, FIELD_HEIGHT),
    );
    let id = ui.scope_id().with("object-tree-filter");
    let focused = ui.memory(|memory| memory.has_focus(id));
    ui.painter().rect_filled(well, 8.0, theme::ink(10));
    ui.painter().rect_stroke(
        well,
        8.0,
        egui::Stroke::new(
            if focused { 1.5 } else { 1.0 },
            if focused { kit::ACCENT } else { theme::ink(14) },
        ),
        egui::StrokeKind::Inside,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(well.left() + 16.0, well.center().y), vec2(13.0, 13.0)),
        Icon::Magnifier,
        theme::text_tertiary(),
    );
    let clear_width = if state.filter.is_empty() { 8.0 } else { 30.0 };
    let field = Rect::from_min_max(
        pos2(well.left() + 30.0, well.top()),
        pos2(well.right() - clear_width, well.bottom()),
    );
    let edit = crate::ui::kit::TextEdit::singleline(&mut state.filter)
        .id(id)
        .frame(egui::Frame::NONE)
        .hint_text(tr!("Filter objects"))
        .font(egui::FontId::proportional(kit::size::BODY))
        .margin(egui::Margin::ZERO)
        .align(egui::Align2::LEFT_CENTER)
        .desired_width(field.width());
    let response = ui.put(field, edit);
    accessibility::label(response, tr!("Filter objects"));
    if !state.filter.is_empty() {
        let slot =
            Rect::from_center_size(pos2(well.right() - 15.0, well.center().y), vec2(22.0, 22.0));
        let clear = ui.interact(slot, id.with("clear"), Sense::click());
        let clear =
            accessibility::label(clear, tr!("Clear filter")).on_hover_text(tr!("Clear filter"));
        if clear.hovered() {
            ui.painter().rect_filled(slot, 11.0, theme::ink(18));
        }
        icons::paint(
            ui.painter(),
            Rect::from_center_size(slot.center(), vec2(9.0, 9.0)),
            Icon::Xmark,
            theme::text_secondary(),
        );
        if clear.clicked() {
            state.filter.clear();
            ui.memory_mut(|memory| memory.request_focus(id));
        }
    }
}

fn no_matches(ui: &mut Ui, state: &mut TreeState) {
    ui.add_space(28.0);
    ui.vertical_centered(|ui| {
        ui.label(kit::text(
            tr!("No matches"),
            kit::size::HEADLINE,
            kit::SEMIBOLD,
            theme::text_secondary(),
        ));
        ui.add_space(2.0);
        ui.label(kit::text(
            tr!("Nothing on this chart matches the filter."),
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_tertiary(),
        ));
        ui.add_space(10.0);
        if kit::push_button(ui, None, tr!("Clear filter"), true).clicked() {
            state.filter.clear();
        }
    });
}

/// Under a list of nothing but the symbol: where the rest comes from.
fn hint(ui: &mut Ui) {
    ui.add_space(20.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(ui.available_width() - FIELD_MARGIN * 4.0);
        icons::inline(ui, Icon::Layers, 20.0, theme::text_tertiary());
        ui.add_space(6.0);
        ui.label(kit::text(
            tr!("Nothing else here yet"),
            kit::size::BODY,
            kit::SEMIBOLD,
            theme::text_secondary(),
        ));
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(kit::text(
                tr!("Draw with the tools on the left or add an indicator, and it is listed here."),
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_tertiary(),
            ))
            .halign(Align::Center),
        );
    });
}

// MARK: Rows

/// A section's heading: a chevron that folds it, its name and how many it holds.
fn heading(ui: &mut Ui, row: &Row, section: Section, state: &mut TreeState, filtering: bool) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, ROW_HEIGHT),
        if filtering {
            Sense::hover()
        } else {
            Sense::click()
        },
    );
    #[cfg(test)]
    probe::record(row.key, rect);
    let folded = !filtering && state.collapsed.contains(&section);
    let pill = rect.shrink2(vec2(INSET, 1.0));
    if !filtering && ui.rect_contains_pointer(rect) {
        ui.painter().rect_filled(pill, 6.0, theme::ink(8));
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(pill.left() + 14.0, rect.center().y), vec2(10.0, 10.0)),
        if folded {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        },
        theme::text_tertiary(),
    );
    let title = kit::galley(
        ui,
        heading_text(section),
        kit::size::CAPTION,
        kit::SEMIBOLD,
        theme::text_secondary(),
        f32::INFINITY,
    );
    ui.painter().galley(
        pos2(pill.left() + 30.0, rect.center().y - title.size().y / 2.0),
        title,
        theme::text_secondary(),
    );
    if row.count > 0 {
        let text = kit::galley(
            ui,
            &row.count.to_string(),
            kit::size::CAPTION,
            kit::SEMIBOLD,
            theme::text_secondary(),
            f32::INFINITY,
        );
        let badge = Rect::from_center_size(
            pos2(pill.right() - 14.0, rect.center().y),
            vec2((text.size().x + 12.0).max(20.0), 18.0),
        );
        ui.painter().rect_filled(badge, 9.0, theme::ink(16));
        ui.painter().galley(
            pos2(
                badge.center().x - text.size().x / 2.0,
                badge.center().y - text.size().y / 2.0,
            ),
            text,
            theme::text_secondary(),
        );
    }
    let description = if folded {
        tr_n!(
            row.count,
            "{label}, {count} item, collapsed",
            "{label}, {count} items, collapsed",
            label = row.label
        )
    } else {
        tr_n!(
            row.count,
            "{label}, {count} item, expanded",
            "{label}, {count} items, expanded",
            label = row.label
        )
    };
    let response = accessibility::label(response, description);
    if !filtering && response.clicked() {
        if folded {
            state.collapsed.remove(&section);
        } else {
            state.collapsed.insert(section);
        }
    }
}

// MARK: Reordering

/// Where the rows are on screen: their viewport and how far the list is scrolled. The one place
/// that knows a row's place: the list is shown with no spacing, so `show_rows` lays row `n` at
/// `n * ROW_HEIGHT`, and both the drop and its line are measured here.
struct RowsArea {
    rect: Rect,
    scrolled: f32,
}

impl RowsArea {
    /// Where the top of list row `index` is on screen; `index == len` is the bottom of the last.
    fn row_top(&self, index: usize) -> f32 {
        self.rect.top() - self.scrolled + index as f32 * ROW_HEIGHT
    }

    /// The list row under `pointer` and how far down it, for a list of `len` rows; just under
    /// the last row is `(len, _)`. `None` outside the list.
    fn row_at(&self, pointer: Pos2, len: usize) -> Option<(usize, f32)> {
        let end = self.row_top(len).min(self.rect.bottom());
        let over = pointer.x >= self.rect.left() - DROP_REACH
            && pointer.x <= self.rect.right() + DROP_REACH
            && pointer.y >= self.rect.top()
            && pointer.y <= end + ROW_HEIGHT / 2.0;
        over.then(|| {
            let at = (pointer.y - self.rect.top() + self.scrolled) / ROW_HEIGHT;
            let index = (at.floor() as usize).min(len);
            (index, at - index as f32)
        })
    }

    /// The row boundary nearest `pointer`, as an index into the list (0 is above the first row),
    /// when the pointer is over the list: inside its viewport, or just beside it.
    fn line_at(&self, pointer: Pos2) -> Option<usize> {
        let over = pointer.x >= self.rect.left() - DROP_REACH
            && pointer.x <= self.rect.right() + DROP_REACH
            && pointer.y >= self.rect.top()
            && pointer.y <= self.rect.bottom();
        over.then(|| ((pointer.y - self.rect.top() + self.scrolled) / ROW_HEIGHT).round() as usize)
    }
}

/// How near the viewport's top or bottom a carried row scrolls the list, and how fast (points a
/// second).
const SCROLL_EDGE: f32 = 28.0;
const SCROLL_SPEED: f32 = 480.0;
/// How far beside the list a drop still counts; further out it is let go of, which cancels.
const DROP_REACH: f32 = 12.0;
/// How long, in seconds, a finger rests on a row to pick it up (a finger that moves is scrolling).
const LONG_PRESS: f64 = 0.4;

/// Where the pointer is for a carried row. A finger that has just lifted has no pointer position,
/// but still has the place it lifted from.
fn pointer_of(ui: &Ui) -> Option<Pos2> {
    ui.input(|input| input.pointer.interact_pos())
}

/// Picks the row `key` up under a press that is on it. A mouse takes it as soon as it moves; a
/// finger moving over a row is scrolling the list, so it scrolls and only a finger that rests on the
/// row picks it up.
fn grab(ui: &Ui, response: &egui::Response, key: Key, state: &mut TreeState) {
    if state.dragging.is_some() {
        return;
    }
    if !ui.input(|input| input.any_touches()) {
        if response.drag_started_by(egui::PointerButton::Primary) {
            state.dragging = Some(key);
        }
        return;
    }
    if response.dragged() {
        // Under the finger, not eased towards it.
        ui.scroll_with_delta_animation(response.drag_delta(), egui::style::ScrollAnimation::none());
    } else if response.is_pointer_button_down_on() {
        let held = ui.input(|input| {
            input
                .pointer
                .press_start_time()
                .map_or(0.0, |start| input.time - start)
        });
        if held >= LONG_PRESS {
            state.dragging = Some(key);
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(LONG_PRESS - held));
        }
    }
}

/// Scrolls the list while a carried row is held near its top or bottom edge.
fn scroll_towards_pointer(ui: &mut Ui) {
    let Some(pointer) = pointer_of(ui) else {
        return;
    };
    let view = ui.clip_rect();
    let step = ui.input(|input| input.stable_dt) * SCROLL_SPEED;
    let delta = if pointer.y < view.top() + SCROLL_EDGE {
        step
    } else if pointer.y > view.bottom() - SCROLL_EDGE {
        -step
    } else {
        return;
    };
    ui.scroll_with_delta(vec2(0.0, delta));
    ui.ctx().request_repaint();
}

/// Follows the carried row `key` while the button is down, with a line where it would land, and
/// reports the drop when it is let go over the list. Returns whether the drag goes on.
fn carry(
    ui: &Ui,
    area: &RowsArea,
    rows: &[Row],
    list: &[&Row],
    key: Key,
    actions: &mut Vec<TreeAction>,
) -> bool {
    let stack = siblings(rows, key);
    let Some(first) = stack
        .first()
        .and_then(|top| list.iter().position(|row| row.key == *top))
    else {
        // The row went away, or was folded away, under the pointer.
        return false;
    };
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    // The line nearest the pointer among the stack's lines (0 above its first row): over another
    // section of the list it is the stack's end, over anything outside the list there is none.
    let gap = pointer_of(ui)
        .and_then(|pointer| area.line_at(pointer))
        .map(|line| line.saturating_sub(first).min(stack.len()));
    let landing = gap.and_then(|gap| drop_over(&stack, key, gap).map(|over| (gap, over)));
    if let Some((gap, _)) = landing {
        let y = area.row_top(first + gap);
        ui.painter_at(area.rect).line_segment(
            [
                pos2(area.rect.left() + INSET, y),
                pos2(area.rect.right() - INSET, y),
            ],
            egui::Stroke::new(2.0, theme::text_primary()),
        );
    }
    if ui.input(|input| input.pointer.primary_down()) {
        return true;
    }
    if let Some((_, over)) = landing {
        actions.push(TreeAction::Drop { key, over });
    }
    false
}

/// `carry` for drawings and groups, which move anywhere in the tree: a line shows where they
/// would land, or the group that would take them lights up.
#[allow(clippy::too_many_arguments)]
fn carry_drawings(
    ui: &Ui,
    area: &RowsArea,
    every: &[Row],
    list: &[&Row],
    key: Key,
    state: &TreeState,
    selection: &Selection,
    actions: &mut Vec<TreeAction>,
) -> bool {
    if !list.iter().any(|row| row.key == key) {
        // The row went away, or was folded away, under the pointer.
        return false;
    }
    // A row that is selected, or inside something selected, takes the selection with it. What the
    // line is drawn for and what is moved are this one list.
    let items: Vec<Item> = if selection.lit.contains(&key) {
        selection.targets.clone()
    } else {
        key.item().into_iter().collect()
    };
    let carried: HashSet<Item> = covered(every, &items)
        .into_iter()
        .filter_map(Key::item)
        .collect();
    let moved: HashSet<Item> = items.iter().copied().collect();
    let height = every
        .iter()
        .filter(|row| row.key.item().is_some_and(|item| moved.contains(&item)))
        .map(|row| row.height)
        .max()
        .unwrap_or(0);
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let target = pointer_of(ui)
        .and_then(|pointer| area.row_at(pointer, list.len()))
        .and_then(|(index, fraction)| {
            let folded = folded_groups(list.iter().copied(), &state.opened);
            landing(list, index, fraction, &carried, height, &folded)
        });
    let painter = ui.painter_at(area.rect.expand2(vec2(0.0, 2.0)));
    match target {
        Some((_, Mark::Line { index, depth })) => {
            let y = area.row_top(index);
            painter.line_segment(
                [
                    pos2(area.rect.left() + INSET + indent(depth), y),
                    pos2(area.rect.right() - INSET, y),
                ],
                egui::Stroke::new(2.0, theme::text_primary()),
            );
        }
        Some((_, Mark::Into { index })) => {
            let rect = Rect::from_min_size(
                pos2(area.rect.left(), area.row_top(index)),
                vec2(area.rect.width(), ROW_HEIGHT),
            );
            painter.rect_stroke(
                rect.shrink2(vec2(INSET, 1.0)),
                6.0,
                egui::Stroke::new(2.0, theme::text_primary()),
                egui::StrokeKind::Inside,
            );
        }
        None => {}
    }
    if ui.input(|input| input.pointer.primary_down()) {
        return true;
    }
    if let Some((place, _)) = target {
        actions.push(TreeAction::Move { items, place });
    }
    false
}

fn indent(depth: u8) -> f32 {
    f32::from(depth.min(MAX_INDENTS)) * INDENT
}

/// The buttons a row can have, rightmost first.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Btn {
    Delete,
    Lock,
    Show,
    Settings,
}

/// A row's buttons, in slot order: everything but the symbol can be deleted, only drawings and
/// their groups lock, and whatever can be hidden has an eye. A locked drawing keeps its (greyed) delete so locking
/// moves nothing. Settings is last so it never shifts the Delete / Lock / Show slots.
fn row_buttons(row: &Row) -> Vec<Btn> {
    let mut buttons = Vec::new();
    if matches!(row.key, Key::Heading(_)) {
        return buttons;
    }
    if !matches!(row.key, Key::Symbol) {
        buttons.push(Btn::Delete);
    }
    if row.key.item().is_some() && row.locked.is_some() {
        buttons.push(Btn::Lock);
    }
    if row.shown.is_some() {
        buttons.push(Btn::Show);
    }
    // What the row's menu offers Settings… for: indicators, compared markets and drawings.
    // Groups and the symbol have none, and a drawing from a newer version (no tool) can only be
    // deleted, not configured.
    if matches!(
        row.key,
        Key::Indicator(_) | Key::Overlay(_) | Key::Drawing(_)
    ) && readable(row)
    {
        buttons.push(Btn::Settings);
    }
    buttons
}

/// Whether a button shows without the pointer on the row: a lock that is on, an object hidden.
fn shows_at_rest(row: &Row, button: Btn) -> bool {
    match button {
        Btn::Delete => false,
        Btn::Settings => false,
        Btn::Lock => row.locked == Some(true),
        Btn::Show => row.shown == Some(false),
    }
}

/// Where a row's button `index` sits: 0 is the rightmost.
fn button_slot(row: Rect, index: usize) -> Rect {
    let center_x = row.right() - INSET - 6.0 - BUTTON / 2.0 - index as f32 * (BUTTON + 2.0);
    Rect::from_center_size(pos2(center_x, row.center().y), vec2(BUTTON, BUTTON))
}

/// The glyph a row leads with: what it is.
fn row_icon(row: &Row) -> Icon {
    match row.key {
        Key::Symbol | Key::Heading(_) => Icon::ChartLine,
        Key::Indicator(IndicatorKey::BuiltIn(indicator)) => match indicator {
            BuiltIn::Volume => Icon::BarChart,
            BuiltIn::Ema | BuiltIn::Bollinger | BuiltIn::TrendFlips => Icon::ChartUptrend,
        },
        Key::Indicator(IndicatorKey::Script(_)) => Icon::AngleBrackets,
        Key::Overlay(_) => Icon::Compare,
        Key::Group(_) => Icon::Folder,
        Key::Drawing(_) => row.tool.map_or(Icon::Pencil, tool_icon),
    }
}

/// What every row of a frame is drawn against.
struct View<'a> {
    /// Every row, folded or filtered out or not.
    rows: &'a [Row],
    /// The rows listed.
    list: &'a [&'a Row],
    selection: &'a Selection,
    /// The groups folded.
    folded: &'a HashSet<u64>,
    filtering: bool,
}

/// What a click on a drawing's or a group's row selects: with Ctrl/⌘ the row joins or leaves the
/// selection, with Shift everything from the last row clicked, else the row alone. Returns the
/// drawings and what they were picked as.
fn pick(
    row: &Row,
    view: &View,
    anchor: &mut Option<Key>,
    modifiers: egui::Modifiers,
) -> (Vec<u64>, Vec<Item>) {
    let place = |key: Key| view.list.iter().position(|other| other.key == key);
    if modifiers.shift
        && let Some((from, to)) = anchor.and_then(place).zip(place(row.key))
    {
        let range = &view.list[from.min(to)..=from.max(to)];
        let taken: HashSet<Key> = range.iter().map(|row| row.key).collect();
        let mut ids = Vec::new();
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        for listed in range {
            let Some(item) = listed.key.item() else {
                continue;
            };
            // A group's header inside the range counts when all the group holds is in the range
            // too; else the rows under it are there to be in the range or not. At either end it
            // was clicked.
            let end = listed.key == row.key || Some(listed.key) == *anchor;
            if matches!(item, Item::Group(_))
                && !end
                && !view
                    .rows
                    .iter()
                    .position(|other| other.key == listed.key)
                    .is_some_and(|at| wholly_in(view.rows, at, &taken, view.folded))
            {
                continue;
            }
            items.push(item);
            ids.extend(listed.members.iter().filter(|id| seen.insert(**id)));
        }
        return (ids, items);
    }
    *anchor = Some(row.key);
    let own: Vec<Item> = row.key.item().into_iter().collect();
    if !modifiers.command {
        return (row.members.clone(), own);
    }
    let selection = view.selection;
    let mut ids = selection.ids.clone();
    let items = if selection.lit.contains(&row.key) {
        ids.retain(|id| !row.members.contains(id));
        without(view.rows, &selection.targets, row.key)
    } else {
        ids.extend(row.members.iter().filter(|id| !selection.ids.contains(id)));
        selection.targets.iter().copied().chain(own).collect()
    };
    (ids, items)
}

fn row_ui(
    ui: &mut Ui,
    row: &Row,
    view: &View,
    state: &mut TreeState,
    actions: &mut Vec<TreeAction>,
) {
    let width = ui.available_width();
    let is_selected = view.selection.lit.contains(&row.key);
    let renaming = state
        .renaming
        .as_ref()
        .is_some_and(|renaming| renaming.key == row.key);
    // Rows move within their own stack or the drawings' tree, and not in a filtered list, where a
    // row's neighbours are not the ones it would be placed among. Only a row that can move senses
    // a drag: on any other a finger's swipe goes on to scroll the list.
    let movable = draggable(row) && !view.filtering && !renaming;
    let sense = if movable {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    // The row's id is what it shows, not its place among the widgets: a row's menu stays that
    // row's while a name field above it comes and goes.
    let (rect, _) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::hover());
    let response = ui.interact(
        rect,
        ui.scope_id().with(("object-tree-row", row.key)),
        sense,
    );
    #[cfg(test)]
    probe::record(row.key, rect);
    #[cfg(test)]
    probe::record_id(row.key, response.id);
    if movable {
        grab(ui, &response, row.key, state);
    }
    let carried = state.dragging == Some(row.key);
    // Over the row by position, not by the row's own response: a button on top of the row takes
    // the pointer from it, and a row that stopped counting as hovered would drop its buttons the
    // moment the pointer reached one. While a row is carried none lights up or offers buttons.
    let over = state.dragging.is_none() && ui.rect_contains_pointer(rect);
    let dimmed = row.shown == Some(false) || carried;
    let pill = rect.shrink2(vec2(INSET, 1.0));
    if is_selected {
        ui.painter()
            .rect_filled(pill, 6.0, kit::ACCENT.gamma_multiply(0.30));
    } else if over {
        ui.painter().rect_filled(pill, 6.0, theme::ink(12));
    }
    let color = if dimmed {
        theme::text_tertiary()
    } else {
        theme::text_primary()
    };

    // The row's buttons sit in slots numbered over the buttons it can have, so a row without a
    // lock has no gap where one would be, and nothing shifts under the pointer as buttons
    // appear: a lock or a hide stays visible, the rest show on hover.
    let buttons = row_buttons(row);
    let mut reserved = 0;
    for (index, kind) in buttons.iter().enumerate() {
        if renaming || !(over || shows_at_rest(row, *kind)) {
            continue;
        }
        reserved = index + 1;
        let slot = button_slot(rect, index);
        let (icon, tip, tint, enabled) = match *kind {
            // A group goes whole or asks about its locked drawings; one locked drawing stays.
            Btn::Delete if row.locked == Some(true) && !matches!(row.key, Key::Group(_)) => (
                Icon::Trash,
                tr!("Unlock to delete"),
                theme::text_tertiary(),
                false,
            ),
            Btn::Delete => (Icon::Trash, tr!("Delete"), theme::text_secondary(), true),
            Btn::Lock if row.locked == Some(true) => {
                (Icon::LockFill, tr!("Unlock"), kit::ACCENT, true)
            }
            Btn::Lock => (Icon::LockOpen, tr!("Lock"), theme::text_secondary(), true),
            Btn::Show if row.shown == Some(false) => {
                (Icon::EyeSlash, tr!("Show"), theme::text_secondary(), true)
            }
            Btn::Show => (Icon::Eye, tr!("Hide"), theme::text_secondary(), true),
            Btn::Settings => (
                Icon::Sliders,
                tr!("Settings"),
                if settings_open(row) {
                    theme::text_secondary()
                } else {
                    theme::text_tertiary()
                },
                settings_open(row),
            ),
        };
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let button = ui.interact(slot, kit::child_button_id(response.id, *kind), sense);
        let button = accessibility::label(button, tip).on_hover_text(tip);
        let hot = enabled && button.hovered();
        if hot {
            ui.painter().rect_filled(slot, 6.0, theme::ink(20));
        }
        icons::paint(
            ui.painter(),
            Rect::from_center_size(slot.center(), vec2(14.0, 14.0)),
            icon,
            if hot { theme::text_primary() } else { tint },
        );
        if enabled && button.clicked() {
            actions.push(match (*kind, row.key) {
                (Btn::Lock, _) => {
                    TreeAction::SetLocked(row.members.clone(), row.locked != Some(true))
                }
                (Btn::Delete, Key::Group(_)) => TreeAction::DeleteDrawings(row.members.clone()),
                (Btn::Delete, key) => TreeAction::Delete(key),
                (Btn::Show, key) if key.item().is_some() => {
                    TreeAction::SetShown(row.members.clone(), row.shown == Some(false))
                }
                (Btn::Show, key) => TreeAction::ToggleShown(key),
                (Btn::Settings, key) => TreeAction::Settings(key),
            });
        }
    }
    let mut right = rect.right() - INSET - 6.0 - reserved as f32 * (BUTTON + 2.0);
    // A shared drawing is marked, before the buttons.
    if row.reach.is_some() && !renaming {
        let slot = button_slot(rect, reserved);
        let marker = ui.interact(slot, response.id.with("sync"), Sense::hover());
        let tip = sync::label(row.reach);
        accessibility::label(marker, tip).on_hover_text(tip);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(slot.center(), vec2(12.0, 12.0)),
            sync::icon(row.reach),
            theme::text_tertiary(),
        );
        right -= BUTTON + 2.0;
    }

    // A group's chevron sits in the gutter before its folder, so folders line up with the
    // drawings beside them.
    let left = pill.left() + indent(row.depth);
    let mut folding = false;
    if let Key::Group(id) = row.key {
        let folded = !view.filtering && !state.opened.contains(&id);
        let slot = Rect::from_center_size(pos2(left + 8.0, rect.center().y), vec2(14.0, 22.0));
        icons::paint(
            ui.painter(),
            Rect::from_center_size(slot.center(), vec2(9.0, 9.0)),
            if folded {
                Icon::ChevronRight
            } else {
                Icon::ChevronDown
            },
            theme::text_tertiary(),
        );
        if !view.filtering {
            let tip = if folded {
                tr!("Expand group")
            } else {
                tr!("Collapse group")
            };
            let chevron = ui.interact(slot, response.id.with("fold"), Sense::click());
            let chevron = accessibility::label(chevron, tip);
            if chevron.clicked() {
                folding = true;
                if folded {
                    state.opened.insert(id);
                } else {
                    state.opened.remove(&id);
                }
            }
        }
    }

    // The glyph, the label and the quiet detail after it.
    let icon_color = if dimmed {
        theme::text_tertiary()
    } else if is_selected {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(left + 24.0, rect.center().y), vec2(ICON, ICON)),
        row_icon(row),
        icon_color,
    );
    let text_left = left + 40.0;
    if renaming {
        name_field(ui, rect, text_left, state, actions);
    } else {
        let galley = kit::galley(
            ui,
            &row.label,
            kit::size::BODY,
            kit::REGULAR,
            color,
            (right - text_left - 6.0).max(40.0),
        );
        ui.painter().galley(
            pos2(text_left, rect.center().y - galley.size().y / 2.0),
            galley.clone(),
            color,
        );
        if !row.detail.is_empty() {
            let detail_left = text_left + galley.size().x + 8.0;
            let room = right - detail_left - 6.0;
            if room > 30.0 {
                let detail = kit::galley(
                    ui,
                    &row.detail,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_tertiary(),
                    room,
                );
                ui.painter().galley(
                    pos2(detail_left, rect.center().y - detail.size().y / 2.0),
                    detail,
                    theme::text_tertiary(),
                );
            }
        }
    }
    let response = accessibility::label(response, accessible_name(row));

    if renaming || folding {
        return;
    }
    if response.double_clicked() {
        match row.key {
            Key::Group(_) => start_renaming(state, row),
            key => actions.push(TreeAction::Settings(key)),
        }
    } else if response.clicked() {
        if row.members.is_empty() {
            actions.push(TreeAction::Select(row.key));
        } else {
            let modifiers = ui.input(|input| input.modifiers);
            let (ids, items) = pick(row, view, &mut state.anchor, modifiers);
            state.picked = items;
            actions.push(TreeAction::Pick(ids));
        }
    }
    // A right-click selects what it is about, unless that is selected already.
    if response.secondary_clicked() && !row.members.is_empty() && !is_selected {
        state.anchor = Some(row.key);
        state.picked = row.key.item().into_iter().collect();
        actions.push(TreeAction::Pick(row.members.clone()));
    }
    // A row held down to be carried is not asking for its menu, which a long touch would open.
    if !carried {
        row_menu(ui, &response, row, view, state, actions);
    }
}

fn start_renaming(state: &mut TreeState, row: &Row) {
    // From the name it has: a drawing with none starts empty rather than with its prices, and
    // leaving the field as it was changes nothing.
    state.renaming = Some(Renaming {
        key: row.key,
        text: row.name.clone(),
        fresh: true,
    });
}

/// The field a row's name is typed in. Return or leaving it keeps the name, Esc drops it.
fn name_field(
    ui: &mut Ui,
    row: Rect,
    left: f32,
    state: &mut TreeState,
    actions: &mut Vec<TreeAction>,
) {
    let Some(renaming) = &mut state.renaming else {
        return;
    };
    let field = Rect::from_min_max(
        pos2(left - 4.0, row.top() + 4.0),
        pos2(row.right() - INSET - 6.0, row.bottom() - 4.0),
    );
    let id = ui.scope_id().with("object-tree-name");
    ui.painter().rect_stroke(
        field,
        5.0,
        egui::Stroke::new(1.0, theme::text_secondary()),
        egui::StrokeKind::Inside,
    );
    let fresh = renaming.fresh;
    if renaming.fresh {
        renaming.fresh = false;
        ui.memory_mut(|memory| memory.request_focus(id));
        let mut edit = egui::text_edit::TextEditState::default();
        edit.cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(renaming.text.chars().count()),
            )));
        edit.store(ui.ctx(), id);
    }
    // In a Ui of its own: the rows below keep their places.
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(field.shrink2(vec2(4.0, 0.0))));
    let response = inside.add_sized(
        field.shrink2(vec2(4.0, 0.0)).size(),
        crate::ui::kit::TextEdit::singleline(&mut renaming.text)
            .id(id)
            .frame(egui::Frame::NONE)
            .char_limit(crate::model::drawings::filing::MAX_NAME_CHARS)
            .font(egui::FontId::proportional(kit::size::BODY))
            .margin(egui::Margin::ZERO)
            .align(egui::Align2::LEFT_CENTER)
            .desired_width(field.width() - 8.0),
    );
    let response = accessibility::label(response, tr!("Name"));
    // Scrolled away or behind another tab, the field lost the keyboard unseen: leaving it
    // keeps the name, however it was left.
    let left_unseen = !fresh && !response.has_focus() && !response.lost_focus();
    if response.lost_focus() || left_unseen {
        // The key that ended the field is the field's: not the chart's, which would open the
        // selected drawing's settings on Return and drop the selection on Esc.
        let escaped = crate::ui::kit::focus::take_escape(ui.ctx());
        ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        if let Some(renaming) = state.renaming.take()
            && !escaped
        {
            actions.push(TreeAction::Rename(renaming.key, renaming.text));
        }
    }
}

/// An entry of a drawing's or a group's menu: its icon, its words and what choosing it does.
struct Entry {
    icon: Icon,
    label: &'static str,
    enabled: bool,
    destructive: bool,
    choice: Choice,
}

enum Choice {
    Do(TreeAction),
    Rename,
}

impl Entry {
    fn new(icon: Icon, label: &'static str, choice: TreeAction) -> Self {
        Self {
            icon,
            label,
            enabled: true,
            destructive: false,
            choice: Choice::Do(choice),
        }
    }
}

/// The menu of a row, in groups with a divider between them.
fn menu_entries(row: &Row, view: &View) -> Vec<Vec<Entry>> {
    let settings = |key| Entry {
        enabled: settings_open(row),
        ..Entry::new(Icon::Sliders, tr!("Settings…"), TreeAction::Settings(key))
    };
    let delete = |action, enabled| Entry {
        enabled,
        destructive: true,
        ..Entry::new(Icon::Trash, tr!("Delete"), action)
    };
    if row.key.item().is_none() {
        return vec![
            vec![settings(row.key)],
            vec![delete(TreeAction::Delete(row.key), true)],
        ];
    }
    if row.members.is_empty() {
        // From a newer version, or a group of nothing but those.
        return match row.key {
            Key::Drawing(_) => vec![vec![delete(TreeAction::Delete(row.key), true)]],
            _ => Vec::new(),
        };
    }

    let several = view.selection.one_of_several(row);
    let ids: Vec<u64> = if several {
        view.selection.ids.clone()
    } else {
        row.members.clone()
    };
    let drawings = || {
        view.rows
            .iter()
            .filter(|other| matches!(other.key, Key::Drawing(id) if ids.contains(&id)))
    };
    let locked = drawings().all(|row| row.locked == Some(true));
    let shown = drawings().any(|row| row.shown == Some(true));
    let single = (!several).then_some(row.key);

    let mut groups = Vec::new();
    if let Some(Key::Drawing(id)) = single {
        groups.push(
            [
                (tr!("Bring forward"), 1),
                (tr!("Send backward"), -1),
                (tr!("Bring to front"), i32::MAX / 2),
                (tr!("Send to back"), i32::MIN / 2),
            ]
            .map(|(label, step)| Entry::new(Icon::Layers, label, TreeAction::Reorder(id, step)))
            .into(),
        );
    }
    let mut make = vec![Entry::new(
        Icon::FolderPlus,
        tr!("Create a group of drawings"),
        TreeAction::Group(match single.and_then(Key::item) {
            Some(item) => vec![item],
            None => view.selection.targets.clone(),
        }),
    )];
    if !matches!(single, Some(Key::Group(_))) {
        make.push(Entry::new(
            Icon::CopyDoc,
            tr!("Duplicate"),
            TreeAction::Clone(ids.clone()),
        ));
        make.push(Entry::new(
            Icon::Clipboard,
            tr!("Copy"),
            TreeAction::Copy(ids.clone()),
        ));
    }
    if single.is_some() {
        make.push(Entry {
            icon: Icon::Pencil,
            label: tr!("Rename"),
            enabled: true,
            destructive: false,
            choice: Choice::Rename,
        });
    }
    groups.push(make);
    let reaches: Vec<Option<Reach>> = drawings().map(|row| row.reach).collect();
    groups.push(
        sync::REACHES
            .into_iter()
            .map(|reach| {
                let current = reaches.iter().all(|now| *now == reach);
                Entry::new(
                    if current {
                        Icon::Check
                    } else {
                        sync::icon(reach)
                    },
                    sync::label(reach),
                    TreeAction::Share(ids.clone(), reach),
                )
            })
            .collect(),
    );
    groups.push(vec![
        Entry::new(
            if locked {
                Icon::LockOpen
            } else {
                Icon::LockFill
            },
            if locked { tr!("Unlock") } else { tr!("Lock") },
            TreeAction::SetLocked(ids.clone(), !locked),
        ),
        Entry::new(
            if shown { Icon::EyeSlash } else { Icon::Eye },
            if shown { tr!("Hide") } else { tr!("Show") },
            TreeAction::SetShown(ids.clone(), !shown),
        ),
        match single {
            Some(key @ Key::Drawing(_)) => delete(TreeAction::Delete(key), !locked),
            // A group or a selection can always be removed: locked drawings are asked about.
            _ => delete(TreeAction::DeleteDrawings(ids.clone()), true),
        },
    ]);
    if let Some(key @ Key::Drawing(_)) = single {
        groups.push(vec![settings(key)]);
    }
    groups
}

fn row_menu(
    ui: &Ui,
    response: &egui::Response,
    row: &Row,
    view: &View,
    state: &mut TreeState,
    actions: &mut Vec<TreeAction>,
) {
    if matches!(row.key, Key::Symbol) {
        return;
    }
    // The entries are worked out only for a row whose menu is wanted.
    let open = response.secondary_clicked()
        || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(response));
    if !open {
        return;
    }
    let groups = menu_entries(row, view);
    let labels: Vec<(&str, Option<&str>)> = groups
        .iter()
        .flatten()
        .map(|entry| (entry.label, None))
        .collect();
    let mut rename = false;
    kit::fitted_context_menu(ui, response, &labels, |ui| {
        for (index, group) in groups.into_iter().enumerate() {
            if index > 0 {
                kit::menu_separator(ui);
            }
            for entry in group {
                if kit::menu_item(
                    ui,
                    entry.icon,
                    entry.label,
                    entry.enabled,
                    entry.destructive,
                ) {
                    match entry.choice {
                        Choice::Do(action) => actions.push(action),
                        Choice::Rename => rename = true,
                    }
                    ui.close();
                }
            }
        }
    });
    if rename {
        start_renaming(state, row);
    }
}

/// Whether a row's settings can be opened: a locked drawing's cannot until it is unlocked.
fn settings_open(row: &Row) -> bool {
    row.locked != Some(true) && readable(row)
}

/// Whether a row can be changed: a drawing from a newer version (it has no tool) can only be deleted.
fn readable(row: &Row) -> bool {
    !matches!(row.key, Key::Drawing(_)) || row.tool.is_some()
}

fn heading_text(section: Section) -> &'static str {
    match section {
        Section::Symbol => tr!("SYMBOL"),
        Section::Overlays => tr!("COMPARED SYMBOLS"),
        Section::Indicators => tr!("INDICATORS"),
        Section::Drawings => tr!("DRAWINGS"),
    }
}

fn accessible_name(row: &Row) -> String {
    let kind = match row.key {
        Key::Symbol => tr!("Symbol"),
        Key::Overlay(_) => tr!("Compared symbol"),
        Key::Indicator(IndicatorKey::BuiltIn(_)) => tr!("Indicator"),
        Key::Indicator(IndicatorKey::Script(_)) => tr!("Script"),
        // The row's words no longer name the tool, so a screen reader is told it here.
        Key::Drawing(_) => row.tool.map_or(tr!("Drawing"), |tool| tool.label()),
        Key::Group(_) => tr_c!("a group of drawings in the Object tree", "Group"),
        Key::Heading(_) => "",
    };
    let name = tr!("{kind} {label}", kind = kind, label = row.label);
    match (row.shown == Some(false), row.locked == Some(true)) {
        (false, false) => name,
        (true, false) => tr!("{name}, hidden", name = name),
        (false, true) => tr!("{name}, locked", name = name),
        (true, true) => tr!("{name}, hidden, locked", name = name),
    }
}

/// Where the rows were drawn last, for the tests that click them.
#[cfg(test)]
mod probe {
    use super::Key;
    use eframe::egui::Rect;
    use std::cell::RefCell;

    thread_local! {
        static ROWS: RefCell<Vec<(Key, Rect)>> = const { RefCell::new(Vec::new()) };
    }

    pub fn record(key: Key, rect: Rect) {
        ROWS.with(|rows| {
            let mut rows = rows.borrow_mut();
            rows.retain(|(existing, _)| *existing != key);
            rows.push((key, rect));
        });
    }

    thread_local! {
        static IDS: RefCell<Vec<(Key, eframe::egui::Id)>> = const { RefCell::new(Vec::new()) };
    }

    pub fn record_id(key: Key, id: eframe::egui::Id) {
        IDS.with(|ids| {
            let mut ids = ids.borrow_mut();
            ids.retain(|(existing, _)| *existing != key);
            ids.push((key, id));
        });
    }

    pub fn id_of(key: Key) -> Option<eframe::egui::Id> {
        IDS.with(|ids| {
            ids.borrow()
                .iter()
                .find(|(existing, _)| *existing == key)
                .map(|(_, id)| *id)
        })
    }

    pub fn rect_of(key: Key) -> Option<Rect> {
        ROWS.with(|rows| {
            rows.borrow()
                .iter()
                .find(|(existing, _)| *existing == key)
                .map(|(_, rect)| *rect)
        })
    }

    pub fn clear() {
        ROWS.with(|rows| rows.borrow_mut().clear());
    }
}

#[cfg(test)]
mod tests;
