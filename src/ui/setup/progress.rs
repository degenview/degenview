//! Where the person is in the assistant: a caption ("Step 3 of 8", how many are set up) and one
//! capsule per step. A set-up step is green, one that was passed by is gray, and the step on show
//! is a plate that slides from capsule to capsule. A capsule is a way to a step: it grows under the
//! pointer, says what became of its step, and a click opens it.

use super::words;
use crate::i18n::{tr, tr_n};
use crate::model::setup::{Plan, StepKey, StepSet};
use crate::ui::accessibility;
use crate::ui::kit::{self, GREEN, REGULAR, focus, size};
use crate::ui::theme;
use eframe::egui::{self, CursorIcon, Id, Rect, Sense, Ui, pos2, vec2};

/// How tall the part of the strip that answers the pointer is, so a thin capsule is easy to hit.
const HIT_HEIGHT: f32 = 22.0;
const GAP: f32 = 4.0;
const BAR: f32 = 6.0;
/// What a capsule grows to under the pointer, and the plate's own height.
const GROWN: f32 = 8.0;
const PLATE: f32 = 8.0;
/// How long the plate takes to slide, and a capsule to grow.
const SLIDE: f32 = 0.22;
const GROW: f32 = 0.12;
/// The caption's own height, and the room above and below the strip.
const CAPTION: f32 = 16.0;
pub const TOP: f32 = 13.0;
pub const BOTTOM: f32 = 8.0;
const CAPTION_GAP: f32 = 4.0;

/// What the strip shows besides the plan.
pub struct Progress<'a> {
    pub plan: &'a Plan,
    pub done: &'a StepSet,
    /// The steps the person has been to: one that is not set up is then "skipped", not "not yet".
    pub visited: &'a StepSet,
    /// Whether the keyboard has been used, for the focus ring.
    pub ring: bool,
}

/// Draws the strip, `TOP` and `BOTTOM` included, and returns the step whose capsule was clicked.
pub fn show(ui: &mut Ui, id: Id, progress: &Progress) -> Option<StepKey> {
    let plan = progress.plan;
    let steps: Vec<StepKey> = plan.steps().collect();
    if steps.is_empty() {
        return None;
    }
    ui.add_space(TOP);
    caption(ui, plan, &steps, progress.done);
    ui.add_space(CAPTION_GAP);

    let width = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(width, HIT_HEIGHT), Sense::hover());
    let count = steps.len() as f32;
    let each = ((width - GAP * (count - 1.0)) / count).max(4.0);
    let current = plan.current_step().and_then(|step| plan.index_of(step));
    let mut clicked = None;
    for (index, step) in steps.iter().copied().enumerate() {
        let left = row.left() + index as f32 * (each + GAP);
        // The strip answers a little beyond each capsule, so there is no dead gap between two.
        let hit = Rect::from_min_max(
            pos2(left - GAP / 2.0, row.top()),
            pos2(left + each + GAP / 2.0, row.bottom()),
        );
        let response = ui
            .interact(hit, id.with(("capsule", step.key())), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let response = accessibility::label(response, words::title(step));
        let (name, state) = state_of(step, progress);
        let response = response.on_hover_text(name);
        let grown = ui.ctx().animate_bool_with_time(
            id.with(("grown", step.key())),
            response.hovered() || response.has_focus(),
            GROW,
        );
        let height = BAR + (GROWN - BAR) * grown;
        let capsule =
            Rect::from_center_size(pos2(left + each / 2.0, row.center().y), vec2(each, height));
        ui.painter()
            .rect_filled(capsule, height / 2.0, state.fill(grown));
        if progress.ring && response.has_focus() {
            focus::paint_ring(ui.painter(), capsule.expand2(vec2(0.0, 2.0)), height / 2.0);
        }
        if response.clicked() && Some(index) != current {
            clicked = Some(step);
        }
    }
    if let Some(current) = current {
        plate(
            ui,
            id,
            row,
            each,
            current,
            progress.done.contains(&steps[current]),
        );
    }
    ui.add_space(BOTTOM);
    clicked
}

/// What a capsule shows.
#[derive(Clone, Copy)]
enum State {
    Done,
    Passed,
    Waiting,
}

impl State {
    fn fill(self, grown: f32) -> egui::Color32 {
        match self {
            Self::Done => GREEN,
            Self::Passed => theme::text_tertiary(),
            Self::Waiting => theme::ink(14 + (12.0 * grown) as u8),
        }
    }
}

/// The step's name with what became of it, for the tooltip, and the capsule's state.
fn state_of(step: StepKey, progress: &Progress) -> (String, State) {
    let name = words::title(step);
    if step.is_action() {
        let state = if progress.visited.contains(&step) {
            State::Passed
        } else {
            State::Waiting
        };
        return (name.to_owned(), state);
    }
    if progress.done.contains(&step) {
        (tr!("{step}: set up", step = name), State::Done)
    } else if progress.visited.contains(&step) {
        (tr!("{step}: skipped", step = name), State::Passed)
    } else {
        (tr!("{step}: not set up", step = name), State::Waiting)
    }
}

/// The plate over the step on show; it is where `current` is, eased from where it was, and turns
/// green when the step is set up.
fn plate(ui: &Ui, id: Id, row: Rect, each: f32, current: usize, done: bool) {
    let at = ui
        .ctx()
        .animate_value_with_time(id.with("plate"), current as f32, SLIDE);
    let set_up = ui
        .ctx()
        .animate_bool_with_time(id.with("plate-done"), done, 0.25);
    let colour = theme::text_primary().lerp_to_gamma(GREEN, set_up);
    let left = row.left() + at * (each + GAP);
    let rect = Rect::from_center_size(pos2(left + each / 2.0, row.center().y), vec2(each, PLATE));
    ui.painter().rect_filled(rect, PLATE / 2.0, colour);
}

/// The header of a plan of one new step: no strip, only the caption that says the step is new,
/// with the strip's room around it so the page sits where a step of several does.
pub fn new_caption(ui: &mut Ui) {
    ui.add_space(TOP);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), CAPTION), Sense::hover());
    let secondary = theme::text_secondary();
    let text = kit::galley_words(
        ui,
        tr!("New in DegenView"),
        size::SUBHEADLINE,
        REGULAR,
        secondary,
        row.width(),
    );
    ui.painter().galley(
        pos2(row.left(), row.center().y - text.size().y / 2.0),
        text,
        secondary,
    );
    ui.add_space(BOTTOM + CAPTION_GAP);
}

fn caption(ui: &mut Ui, plan: &Plan, steps: &[StepKey], done: &StepSet) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), CAPTION), Sense::hover());
    let left = match plan.position() {
        Some((at, of)) => tr!("Step {at} of {of}", at = at, of = of),
        None => tr!("Summary").to_owned(),
    };
    let set_up = steps.iter().filter(|step| done.contains(step)).count();
    let painter = ui.painter();
    let secondary = theme::text_secondary();
    let left = kit::galley(
        ui,
        &left,
        size::SUBHEADLINE,
        REGULAR,
        secondary,
        row.width(),
    );
    let used = left.size().x;
    let centre = row.center().y;
    painter.galley(
        pos2(row.left(), centre - left.size().y / 2.0),
        left,
        secondary,
    );
    if set_up == 0 {
        return;
    }
    let text = tr_n!(set_up, "{count} set up", "{count} set up");
    let tertiary = theme::text_tertiary();
    let right = kit::galley(
        ui,
        &text,
        size::SUBHEADLINE,
        REGULAR,
        tertiary,
        (row.width() - used - 12.0).max(0.0),
    );
    painter.galley(
        pos2(row.right() - right.size().x, centre - right.size().y / 2.0),
        right,
        tertiary,
    );
}
