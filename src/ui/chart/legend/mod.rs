//! The indicator legend's rows: how they stand on a chart, how they are painted and what they do
//! under the pointer. What they say is `model::chart::legend`.
//!
//! Measured on TradingView's charts: 24px rows of 13px text, name and inputs in the scale's
//! colour, each value in its plot's. Under the pointer the values give way to a bordered pill
//! with the row's buttons, 28x22 each.

use crate::i18n::tr;
use crate::model::IndicatorKey;
use crate::model::chart::legend::{Ink, Mark, Row};
use crate::ui::chart::indicator_action::Action;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::theme;
use eframe::egui::{
    self, Color32, CornerRadius, FontId, Galley, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use std::sync::Arc;

pub const ROW_HEIGHT: f32 = 24.0;
/// How far rows start from the left edge of what they label: where the header's text does.
pub const LEFT: f32 = 8.0;
const TEXT_SIZE: f32 = 13.0;
/// Between the name and its inputs, and between values.
const GAP: f32 = 6.0;
/// The room either side of the text in the patch behind a row and in the pill.
const PAD: f32 = 4.0;
const BUTTON: Vec2 = vec2(28.0, 22.0);
const GLYPH: f32 = 14.0;
const TOGGLE: Vec2 = vec2(29.0, 21.0);
const MARK: f32 = 11.0;
/// How strong a hidden indicator's name is.
const HIDDEN: f32 = 0.55;

/// One stack of rows: the price chart's, or one script pane's.
pub struct Stack {
    /// The script whose pane this is; `None` for the price chart.
    pub pane: Option<u64>,
    /// Where the rows may stand: its top is the first row's, its bottom the last one's limit.
    pub area: Rect,
    pub rows: Vec<Row>,
}

/// A chart's legend for one frame.
pub struct Plan {
    pub stacks: Vec<Stack>,
    /// The toggle under the price chart's rows has folded those rows away; every pane keeps its own.
    pub collapsed: bool,
}

impl Plan {
    /// How many indicators the price chart's legend lists: what its toggle stands for, as on
    /// TradingView, where each pane counts its own.
    pub fn price_count(&self) -> usize {
        self.stacks
            .iter()
            .filter(|stack| stack.pane.is_none())
            .map(|stack| stack.rows.len())
            .sum()
    }
}

/// The colours a legend takes from its chart.
#[derive(Clone, Copy)]
pub struct Look {
    pub text: Color32,
    /// The chart's background.
    pub fill: Color32,
    pub up: Color32,
    pub down: Color32,
}

impl Look {
    fn ink(&self, ink: Ink) -> Color32 {
        match ink {
            Ink::Plot(color) => crate::ui::pine::geometry::rgba(color),
            Ink::Ema => theme::EMA,
            Ink::Bollinger => theme::BOLLINGER,
            Ink::Up => self.up,
            Ink::Down => self.down,
        }
    }
}

/// A row's text, set to the room it has.
struct Set {
    title: Arc<Galley>,
    inputs: Option<Arc<Galley>>,
    values: Vec<Arc<Galley>>,
}

impl Set {
    /// The width of the name, its inputs and its mark, with the patch's padding.
    fn name_width(&self, row: &Row) -> f32 {
        let inputs = self.inputs.as_ref().map_or(0.0, |g| GAP + g.size().x);
        let mark = row.mark.map_or(0.0, |_| GAP + MARK);
        2.0 * PAD + self.title.size().x + inputs + mark
    }

    /// The width of the row at rest.
    fn width(&self, row: &Row) -> f32 {
        let values: f32 = self.values.iter().map(|g| GAP + g.size().x).sum();
        self.name_width(row) + values
    }
}

/// Sets `row` to at most `room` wide: values go from the end first, then the inputs, then the
/// name is cut.
fn set(painter: &egui::Painter, row: &Row, room: f32, look: Look) -> Set {
    let ink = if row.visible {
        look.text
    } else {
        look.text.gamma_multiply(HIDDEN)
    };
    let galley = |text: &str, color: Color32| {
        painter.layout_no_wrap(text.to_owned(), FontId::proportional(TEXT_SIZE), color)
    };
    let mut set = Set {
        title: galley(&row.title, ink),
        inputs: (!row.inputs.is_empty()).then(|| galley(&row.inputs, ink.gamma_multiply(0.8))),
        values: row
            .values
            .iter()
            .map(|value| galley(&value.text, look.ink(value.ink)))
            .collect(),
    };
    while set.width(row) > room && set.values.pop().is_some() {}
    if set.width(row) > room {
        set.inputs = None;
    }
    if set.width(row) > room {
        let spare = (room - (set.width(row) - set.title.size().x)).max(TEXT_SIZE);
        let mut job = egui::text::LayoutJob::simple_singleline(
            row.title.clone(),
            FontId::proportional(TEXT_SIZE),
            ink,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(spare);
        set.title = painter.layout_job(job);
    }
    set
}

/// Where each row of `stack` stands, in order. The price chart's rows with no room left are not
/// listed, and `toggle` keeps room under them for the folding toggle. A pane's one row is all that
/// names it, so it always stands, as low as the pane if need be.
fn places(stack: &Stack, toggle: bool) -> Vec<Rect> {
    let area = stack.area;
    let (fit, height) = if stack.pane.is_some() {
        (1, area.height().min(ROW_HEIGHT))
    } else {
        let reserve = if toggle { TOGGLE.y + 4.0 } else { 0.0 };
        let fit = ((area.height() - reserve) / ROW_HEIGHT).floor().max(0.0);
        (fit as usize, ROW_HEIGHT)
    };
    (0..stack.rows.len().min(fit))
        .map(|at| {
            Rect::from_min_size(
                pos2(
                    area.left() + LEFT - PAD,
                    area.top() + at as f32 * ROW_HEIGHT,
                ),
                vec2((area.width() - LEFT).max(0.0), height),
            )
        })
        .collect()
}

/// The part of a pane's corner its row takes, at rest or under the pointer, whichever is wider:
/// what the pane's own buttons keep clear of, so they never move as the pointer comes and goes.
pub fn row_reach(painter: &egui::Painter, stack: &Stack, look: Look) -> Rect {
    let (Some(row), Some(place)) = (stack.rows.first(), places(stack, false).first().copied())
    else {
        return Rect::NOTHING;
    };
    let room = place.width();
    let rest = set(painter, row, room - eye_room(row), look).width(row) + eye_room(row);
    let width = rest
        .max(pill(painter, row, room, look).width(row))
        .min(room);
    Rect::from_min_size(place.min, vec2(width, place.height()))
}

fn mark_at(set: &Set, place: Rect) -> Rect {
    let inputs = set.inputs.as_ref().map_or(0.0, |g| GAP + g.size().x);
    let left = place.left() + PAD + set.title.size().x + inputs + GAP;
    Rect::from_center_size(pos2(left + MARK / 2.0, place.center().y), Vec2::splat(MARK))
}

/// The name, inputs and mark of a row at `place`.
fn paint_name(ui: Option<&Ui>, painter: &egui::Painter, row: &Row, set: &Set, place: Rect) {
    let mut x = place.left() + PAD;
    let mid = place.center().y;
    let write = |galley: &Arc<Galley>, x: f32| {
        painter.galley(
            pos2(x, mid - galley.size().y / 2.0),
            Arc::clone(galley),
            Color32::WHITE,
        );
    };
    write(&set.title, x);
    x += set.title.size().x;
    if let Some(inputs) = &set.inputs {
        x += GAP;
        write(inputs, x);
    }
    match row.mark {
        Some(Mark::Warning) => icons::paint(
            painter,
            mark_at(set, place),
            Icon::TriangleFill,
            kit::ORANGE,
        ),
        // A still picture has no run to watch.
        Some(Mark::Busy) => {
            if let Some(ui) = ui {
                LoadingIndicator::new()
                    .size(MARK)
                    .paint_at(ui, mark_at(set, place));
            }
        }
        None => {}
    }
}

/// A row at rest: its patch of the chart's background, name and values.
fn paint_resting(
    ui: Option<&Ui>,
    painter: &egui::Painter,
    row: &Row,
    set: &Set,
    place: Rect,
    look: Look,
) {
    let patch = Rect::from_min_size(
        pos2(place.left(), place.center().y - BUTTON.y / 2.0),
        vec2(
            set.width(row).min(place.width()),
            BUTTON.y.min(place.height()),
        ),
    );
    painter.rect_filled(patch, 4.0, look.fill.gamma_multiply(0.5));
    paint_name(ui, painter, row, set, place);
    let mut x = place.left() + set.name_width(row) - PAD;
    for value in &set.values {
        x += GAP;
        painter.galley(
            pos2(x, place.center().y - value.size().y / 2.0),
            Arc::clone(value),
            Color32::WHITE,
        );
        x += value.size().x;
    }
}

/// The stacks that show rows: all of them, or with the legend folded the panes', whose single
/// row is all that says what a pane is. The price chart's rows give way to the toggle's count.
fn shown(plan: &Plan) -> impl Iterator<Item = &Stack> {
    plan.stacks
        .iter()
        .filter(|stack| !plan.collapsed || stack.pane.is_some())
}

/// How far down the price chart's rows and toggle reach, for what stands under them.
pub fn bottom(plan: &Plan) -> f32 {
    let Some(price) = plan.stacks.iter().find(|stack| stack.pane.is_none()) else {
        return f32::NEG_INFINITY;
    };
    let rows = if plan.collapsed {
        0
    } else {
        places(price, true).len()
    };
    price.area.top() + rows as f32 * ROW_HEIGHT + TOGGLE.y + 2.0
}

/// Paints the legend as a still picture: no buttons, no toggle, nothing running.
pub fn paint(painter: &egui::Painter, plan: &Plan, look: Look) {
    for stack in shown(plan) {
        for (row, place) in stack.rows.iter().zip(places(stack, false)) {
            let set = set(painter, row, place.width(), look);
            paint_resting(None, painter, row, &set, place, look);
        }
    }
}

/// What a row's buttons do.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Button {
    Eye,
    Settings,
    Source,
    Remove,
    More,
}

/// The buttons a row has, left to right.
fn buttons(row: &Row) -> Vec<Button> {
    // A script still waiting for its inputs is not on the chart yet: it can only be taken off.
    if row.pending {
        return vec![Button::Remove];
    }
    let mut buttons = vec![Button::Eye];
    buttons.extend(row.has_settings.then_some(Button::Settings));
    buttons.extend(row.has_source.then_some(Button::Source));
    if row.removable {
        buttons.extend([Button::Remove, Button::More]);
    }
    buttons
}

/// The buttons that fit beside a name `name` wide in `room`: the source, the bin and the gear go
/// first, all of which the menu also offers.
fn fitting_buttons(row: &Row, name: f32, room: f32) -> Vec<Button> {
    let mut kept = buttons(row);
    for dropped in [Button::Source, Button::Remove, Button::Settings] {
        if row.pending || name + kept.len() as f32 * BUTTON.x <= room {
            break;
        }
        kept.retain(|button| *button != dropped);
    }
    kept
}

/// The room a row at rest keeps beside it: a hidden indicator's crossed eye, the way back.
fn eye_room(row: &Row) -> f32 {
    if row.visible { 0.0 } else { BUTTON.x }
}

/// A row under the pointer: its buttons, and its name set to the room they leave.
struct Pill {
    set: Set,
    buttons: Vec<Button>,
}

impl Pill {
    fn width(&self, row: &Row) -> f32 {
        self.set.name_width(row) + self.buttons.len() as f32 * BUTTON.x
    }
}

/// The pill of `row` at most `room` wide: buttons the menu also offers go first, then the name
/// gives way to the ones left.
fn pill(painter: &egui::Painter, row: &Row, room: f32, look: Look) -> Pill {
    let whole = set(painter, row, room, look);
    let buttons = fitting_buttons(row, whole.name_width(row), room);
    let spare = room - buttons.len() as f32 * BUTTON.x;
    let set = if whole.name_width(row) > spare {
        set(painter, row, spare, look)
    } else {
        whole
    };
    Pill { set, buttons }
}

fn icon(button: Button, row: &Row) -> Icon {
    match button {
        Button::Eye if row.visible => Icon::Eye,
        Button::Eye => Icon::EyeSlash,
        Button::Settings => Icon::Sliders,
        Button::Source => Icon::Braces,
        Button::Remove => Icon::Trash,
        Button::More => Icon::Ellipsis,
    }
}

fn tip(button: Button, row: &Row) -> &'static str {
    match button {
        Button::Eye if row.visible => tr!("Hide"),
        Button::Eye => tr!("Show"),
        Button::Settings => tr!("Settings"),
        Button::Source => tr!("Source code"),
        Button::Remove => tr!("Remove"),
        Button::More => tr!("More"),
    }
}

fn settings_action(row: &Row, anchor: Rect) -> Action {
    match row.key {
        IndicatorKey::Script(id) => Action::ConfigureScript(id, anchor),
        IndicatorKey::BuiltIn(_) => Action::OpenIndicatorSettings,
    }
}

fn remove_action(row: &Row) -> Action {
    match row.key {
        IndicatorKey::BuiltIn(kind) => Action::Remove(kind),
        IndicatorKey::Script(id) => Action::RemoveScript(id),
    }
}

/// What the live legend knows beside its rows.
#[derive(Clone, Copy, Default)]
pub struct Live {
    pub selected: Option<IndicatorKey>,
    /// The script whose settings popover is up: its row keeps its buttons meanwhile.
    pub open: Option<u64>,
    /// Rows answer the pointer. Off while a click on the chart means something else, or a drag
    /// that began on the plot is going on.
    pub interactive: bool,
}

/// What the live legend asks for after a frame.
#[derive(Default)]
pub struct Outcome {
    pub action: Option<Action>,
    /// Open this indicator's menu here.
    pub menu: Option<(IndicatorKey, Pos2)>,
    /// A row was right-clicked: open the status line's menu here.
    pub status_menu: Option<Pos2>,
    /// Open this script's source.
    pub source: Option<u64>,
    /// The folding toggle was clicked.
    pub toggled: bool,
    /// Where the toggle was drawn, which a still picture does not have.
    #[cfg(test)]
    pub toggle: Option<Rect>,
    /// Where rows, pills and the toggle stand: the chart under them sees no pointer.
    pub covered: Vec<Rect>,
}

/// Paints the live legend of the chart `chart_id` and answers the pointer and the keyboard.
pub fn show(
    ui: &mut Ui,
    painter: &egui::Painter,
    chart_id: u64,
    plan: &Plan,
    look: Look,
    live: Live,
) -> Outcome {
    let mut outcome = Outcome::default();
    for stack in shown(plan) {
        let toggle = stack.pane.is_none();
        for (row, place) in stack.rows.iter().zip(places(stack, toggle)) {
            show_row(ui, painter, chart_id, row, place, look, live, &mut outcome);
        }
    }
    show_toggle(ui, painter, chart_id, plan, look, live, &mut outcome);
    outcome
}

/// Where the row `id` keeps whether it was open last frame, which is what holds its buttons as the
/// pointer goes from the name to them. Chart ids restart at 1 in every workspace, so charts in two
/// windows have rows of the same id: each window keeps its own, or a repaint of the other one
/// closes the row under the pointer.
fn open_id(ui: &Ui, id: Id) -> Id {
    kit::sheet::window_id(ui.ctx(), id)
}

#[allow(clippy::too_many_arguments)]
fn show_row(
    ui: &mut Ui,
    painter: &egui::Painter,
    chart_id: u64,
    row: &Row,
    place: Rect,
    look: Look,
    live: Live,
    outcome: &mut Outcome,
) {
    let room = place.width();
    let rest = set(painter, row, room - eye_room(row), look);
    if !live.interactive {
        paint_resting(Some(ui), painter, row, &rest, place, look);
        return;
    }
    let id = Id::unique(("legend-row", chart_id, row.key));
    let hover = pill(painter, row, room, look);
    let resting = Rect::from_min_size(place.min, vec2(rest.width(row).min(room), place.height()));
    let pill = Rect::from_min_size(
        pos2(place.left(), place.center().y - BUTTON.y / 2.0 - 1.0),
        vec2(hover.width(row), (BUTTON.y + 2.0).min(place.height())),
    );
    let open_id = open_id(ui, id);
    let was_open = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(open_id))
        .unwrap_or(false);
    let reach = if was_open {
        resting.union(pill)
    } else {
        resting
    };
    let focused = ui.memory(|memory| memory.focused()).is_some_and(|focus| {
        focus == id
            || hover
                .buttons
                .iter()
                .any(|button| focus == kit::child_button_id(id, *button))
    });
    let under_pointer = ui.rect_contains_pointer(reach);
    let selected = live.selected == Some(row.key);
    let configuring = matches!(row.key, IndicatorKey::Script(id) if live.open == Some(id));
    let open = under_pointer || focused || selected || configuring;
    ui.ctx().data_mut(|data| data.insert_temp(open_id, open));
    outcome.covered.push(if open { pill } else { resting });

    // The row takes the clicks: select, open the settings, open the menu. It also takes the
    // drag, so a press on it never pans the chart under it. The pill's buttons lie over it.
    let name = ui.interact(resting, id, Sense::click_and_drag());
    let name = crate::ui::accessibility::label(
        name,
        if row.visible {
            tr!("{title}, shown", title = row.full_title)
        } else {
            tr!("{title}, hidden", title = row.full_title)
        },
    );
    if !row.pending {
        if name.double_clicked() && row.has_settings {
            // Under the pointer: the row can be as wide as the chart.
            let x = name
                .interact_pointer_pos()
                .map_or(resting.left(), |at| at.x);
            let anchor = Rect::from_x_y_ranges(x..=x, resting.y_range());
            outcome.action = Some(settings_action(row, anchor));
        } else if name.clicked() {
            outcome.action = Some(Action::Select(row.key));
        }
        if name.secondary_clicked() {
            outcome.status_menu = name.interact_pointer_pos();
        }
    }
    name.on_hover_text(&row.full_title);

    if !open {
        paint_resting(Some(ui), painter, row, &rest, place, look);
        // A hidden indicator keeps its crossed eye in view: the way back.
        if !row.visible {
            let slot = Rect::from_min_size(
                pos2(resting.right(), place.center().y - BUTTON.y / 2.0),
                BUTTON,
            );
            outcome.covered.push(slot);
            show_button(ui, painter, id, row, Button::Eye, slot, look, outcome);
        }
        return;
    }
    painter.rect(
        pill,
        CornerRadius::same(4),
        look.fill,
        Stroke::new(1.0, theme::border()),
        StrokeKind::Inside,
    );
    if selected {
        painter.rect_filled(pill, 4.0, theme::selected_tint(under_pointer));
    }
    paint_name(Some(ui), painter, row, &hover.set, place);
    let name_width = hover.set.name_width(row);
    for (at, button) in hover.buttons.into_iter().enumerate() {
        let slot = Rect::from_min_size(
            pos2(
                pill.left() + name_width + at as f32 * BUTTON.x,
                place.center().y - BUTTON.y / 2.0,
            ),
            BUTTON,
        );
        show_button(ui, painter, id, row, button, slot, look, outcome);
    }
}

#[allow(clippy::too_many_arguments)]
fn show_button(
    ui: &mut Ui,
    painter: &egui::Painter,
    row_id: Id,
    row: &Row,
    button: Button,
    slot: Rect,
    look: Look,
    outcome: &mut Outcome,
) {
    let response = ui
        .interact(slot, kit::child_button_id(row_id, button), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::accessibility::label(
        response,
        format!("{} {}", tip(button, row), row.full_title),
    )
    .on_hover_text(tip(button, row));
    if response.hovered() || response.has_focus() {
        painter.rect_filled(slot.shrink(1.0), 4.0, kit::primary(0.10));
    }
    icons::paint(
        painter,
        Rect::from_center_size(slot.center(), Vec2::splat(GLYPH)),
        icon(button, row),
        look.text,
    );
    if !response.clicked() {
        return;
    }
    match button {
        Button::Eye => outcome.action = Some(Action::ToggleVisible(row.key)),
        Button::Settings => outcome.action = Some(settings_action(row, slot)),
        Button::Source => {
            if let IndicatorKey::Script(id) = row.key {
                outcome.source = Some(id);
            }
        }
        Button::Remove => outcome.action = Some(remove_action(row)),
        Button::More => outcome.menu = Some((row.key, slot.left_bottom())),
    }
}

/// The toggle under the price chart's rows: folds those rows away, and brings them back. Folded it
/// also says how many there are, where that is more than one.
fn show_toggle(
    ui: &mut Ui,
    painter: &egui::Painter,
    chart_id: u64,
    plan: &Plan,
    look: Look,
    live: Live,
    outcome: &mut Outcome,
) {
    let count = plan.price_count();
    let Some(price) = plan.stacks.iter().find(|stack| stack.pane.is_none()) else {
        return;
    };
    if count == 0 {
        return;
    }
    let above = if plan.collapsed {
        0
    } else {
        places(price, true).len()
    };
    let number = (plan.collapsed && count > 1).then(|| {
        painter.layout_no_wrap(
            count.to_string(),
            FontId::proportional(TEXT_SIZE - 1.0),
            look.text,
        )
    });
    let width = TOGGLE.x + number.as_ref().map_or(0.0, |g| g.size().x);
    let rect = Rect::from_min_size(
        pos2(
            price.area.left() + LEFT - PAD,
            price.area.top() + above as f32 * ROW_HEIGHT + 2.0,
        ),
        vec2(width, TOGGLE.y),
    );
    if rect.bottom() > price.area.bottom() {
        return;
    }
    let label = if plan.collapsed {
        tr!("Show indicators legend")
    } else {
        tr!("Hide indicators legend")
    };
    #[cfg(test)]
    {
        outcome.toggle = Some(rect);
    }
    let mut hovered = false;
    if live.interactive {
        outcome.covered.push(rect);
        let response = ui
            .interact(
                rect,
                Id::unique(("legend-toggle", chart_id)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let response = crate::ui::accessibility::label(response, label).on_hover_text(label);
        hovered = response.hovered() || response.has_focus();
        outcome.toggled = response.clicked();
    }
    painter.rect(
        rect,
        CornerRadius::same(3),
        look.fill.gamma_multiply(if hovered { 1.0 } else { 0.5 }),
        Stroke::new(1.0, theme::border()),
        StrokeKind::Inside,
    );
    let chevron = Rect::from_center_size(
        pos2(rect.left() + TOGGLE.x / 2.0 - 2.0, rect.center().y),
        Vec2::splat(11.0),
    );
    let icon = if plan.collapsed {
        Icon::ChevronDown
    } else {
        Icon::ChevronUp
    };
    icons::paint(painter, chevron, icon, look.text);
    if let Some(number) = number {
        painter.galley(
            pos2(
                chevron.right() + 4.0,
                rect.center().y - number.size().y / 2.0,
            ),
            number,
            look.text,
        );
    }
}

#[cfg(test)]
mod tests;
