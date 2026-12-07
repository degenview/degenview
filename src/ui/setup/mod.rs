//! The Setup Assistant's sheet: a welcome, a page per key, account or permission worth setting up,
//! and a summary, one sheet over the window that opens it. The pages draw Settings' own form pieces
//! over the same forms (`ui::settings::forms::KeyForms`), so what is typed here is what Settings
//! shows. Which pages there are and where the person is on them is the model's (`model::setup`);
//! what is set up now is the host's. See `docs/setup-assistant.md`.
//!
//! One fixed-size sheet, so it does not jump between pages: a header (the moving picture of the
//! welcome and the import, and the progress strip), a body that scrolls, and a footer of buttons.

mod art;
mod finish_page;
mod progress;
mod rows;
mod step_page;
mod welcome_page;
mod words;

#[cfg(test)]
mod gallery_tests;
#[cfg(test)]
mod tests;

use crate::host::sync::{SyncHost, SyncView};
use crate::i18n::tr;
use crate::model::setup::{Occasion, Page, Plan, StepKey, StepSet};
use crate::model::tradingview::library::Contents;
use crate::ui::kit::{self, focus, scroll, sheet};
use crate::ui::settings::forms::{FormAction, FormInputs, KeyForms};
use crate::ui::theme;
use crate::ui::tradingview::welcome::art as import_art;
use eframe::egui::{
    self, Align, Id, Layout, Rect, Response, Sense, Stroke, Ui, UiBuilder, pos2, vec2,
};
use std::collections::BTreeSet;

/// The sheet's width: what the window leaves, within these.
const MIN_WIDTH: f32 = 460.0;
const MAX_WIDTH: f32 = 620.0;
/// The tallest it gets, and the clear space it keeps from the window's edges. It is one height
/// whatever the page, so it never jumps; the smallest window the app opens holds it.
const MAX_HEIGHT: f32 = 640.0;
const MARGIN: f32 = 32.0;
const MIN_HEIGHT: f32 = 300.0;
/// Under this height the pictures are shorter, and under the lower one they are left out: the
/// words and the cards are what the page is for, and they get the room.
const SHORT: f32 = 560.0;
const TINY: f32 = 440.0;
/// The footer: a hairline, a button row and the room above and below it.
const FOOTER_HEIGHT: f32 = 66.0;
/// What a second row of buttons adds to it, and the room between two buttons.
const FOOTER_ROW: f32 = 42.0;
const FOOTER_GAP: f32 = 12.0;
/// Above the first and under the last thing of a page's body.
const BODY_TOP: f32 = 20.0;
const BODY_BOTTOM: f32 = 24.0;
/// How long a page takes to arrive, and how far it slides.
const ARRIVE: f64 = 0.18;
const SLIDE: f32 = 12.0;
/// A sheet nobody asked for does not answer Return for this long, so a key pressed for something
/// else does not choose for the person.
const UNASKED_DELAY: f64 = 0.4;
const BUTTON_WIDTH: f32 = 96.0;

/// What the sheet shows.
pub struct SetupView<'a> {
    pub plan: &'a Plan,
    /// What is set up now, read live by the host.
    pub done: &'a StepSet,
    /// A survey is still running (the assistant was opened by hand): the welcome waits for it.
    pub looking: bool,
    /// What TradingView's app holds; `None` while it is being read.
    pub tradingview: Option<&'a Contents>,
    pub inputs: &'a FormInputs,
    pub sync: &'a SyncHost,
    pub sync_view: &'a SyncView,
    pub now_ms: i64,
    /// When the page last changed, in the frame clock's seconds, for the arrival.
    pub changed_at: f64,
    /// When the sheet opened, in the same.
    pub opened_at: f64,
}

/// What the person asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum SetupAction {
    /// Forward, to the next page that has something to do; past the last it ends the assistant.
    Next,
    Back,
    /// A step picked from a list or the progress strip.
    Show(StepKey),
    /// Put the assistant away, whatever is left.
    Close,
    /// Choose what to import from TradingView.
    Import,
    /// A form asks the host to save something.
    Form(FormAction),
}

/// Draws the sheet and returns what was asked of it this frame.
///
/// Esc closes it, and a click beside it does nothing: it can open unasked, and a stray click must
/// not lose it. Return answers with the page's main button while nothing has the focus.
pub fn show(ctx: &egui::Context, view: &SetupView, forms: &mut KeyForms) -> Vec<SetupAction> {
    let id = Id::unique("setup-assistant");
    let screen = ctx.content_rect();
    let geometry = Geometry {
        width: (screen.width() - MARGIN).clamp(MIN_WIDTH, MAX_WIDTH),
        height: (screen.height() - MARGIN).clamp(MIN_HEIGHT, MAX_HEIGHT),
        time: ctx.input(|input| input.time),
    };
    let ready =
        view.plan.occasion() == Occasion::Opened || geometry.time - view.opened_at >= UNASKED_DELAY;
    let answer = main_action(view);
    let pressed = answer.is_some() && focus::default_enter(ctx, id, ready);
    // No button has the focus until the keyboard moves it there, so a key pressed for something
    // else answers nothing.
    let ring = focus::start_on(ctx, id, None);
    let mut actions = Vec::new();
    let ((), escaped) = sheet::show_escapable(ctx, id, geometry.width, |ui| {
        focus::note_modal(ui, id);
        sheet_body(ui, id, view, forms, &geometry, ring, &mut actions);
    });
    if actions.is_empty() {
        if escaped {
            actions.push(SetupAction::Close);
        } else if pressed && let Some(action) = answer {
            actions.push(action);
        }
    }
    actions
}

struct Geometry {
    width: f32,
    height: f32,
    time: f64,
}

impl Geometry {
    /// How tall a header picture is on this sheet: `full`, the `compact` one when the sheet is
    /// short, none when it is shorter still.
    fn picture(&self, full: f32, compact: f32) -> f32 {
        if self.height < TINY {
            0.0
        } else if self.height < SHORT {
            compact
        } else {
            full
        }
    }
}

// MARK: Buttons

/// One of the footer's buttons.
struct Button {
    label: &'static str,
    prominent: bool,
    enabled: bool,
    action: SetupAction,
}

impl Button {
    fn quiet(label: &'static str, action: SetupAction) -> Self {
        Self {
            label,
            prominent: false,
            enabled: true,
            action,
        }
    }

    fn main(label: &'static str, action: SetupAction, enabled: bool) -> Self {
        Self {
            label,
            prominent: true,
            enabled,
            action,
        }
    }
}

/// The footer's buttons for the page on show: the one at the leading edge, and the ones at the
/// trailing edge from the outermost in.
fn buttons(view: &SetupView) -> (Option<Button>, Vec<Button>) {
    let plan = view.plan;
    let back = (!plan.is_first_page()).then(|| Button::quiet(tr!("Back"), SetupAction::Back));
    match plan.page() {
        Page::Welcome => {
            let leave = if plan.occasion() == Occasion::Opened {
                tr!("Close")
            } else {
                tr!("Set Up Later")
            };
            (
                Some(Button::quiet(leave, SetupAction::Close)),
                vec![Button::main(
                    tr!("Get Started"),
                    SetupAction::Next,
                    !view.looking,
                )],
            )
        }
        Page::Step(StepKey::TradingView) => (
            back,
            vec![
                Button::main(
                    tr!("Choose What to Import"),
                    SetupAction::Import,
                    view.tradingview.is_some(),
                ),
                Button::quiet(tr!("Not Now"), SetupAction::Next),
            ],
        ),
        Page::Step(step) if plan.is_single_step() => {
            // One question, not a tour: leave it, or finish it once it is answered.
            let answered = view.done.contains(&step);
            (
                None,
                vec![if answered {
                    Button::main(tr!("Done"), SetupAction::Next, true)
                } else {
                    Button::quiet(tr!("Not Now"), SetupAction::Close)
                }],
            )
        }
        Page::Step(step) => {
            let answered = view.done.contains(&step);
            (
                Some(Button::quiet(tr!("Set Up Later"), SetupAction::Close)),
                vec![
                    Button {
                        label: if answered {
                            tr!("Continue")
                        } else {
                            tr!("Skip")
                        },
                        prominent: answered,
                        enabled: true,
                        action: SetupAction::Next,
                    },
                    Button::quiet(tr!("Back"), SetupAction::Back),
                ],
            )
        }
        Page::Finish => (
            back,
            vec![Button::main(tr!("Done"), SetupAction::Next, true)],
        ),
    }
}

/// What Return does: the page's main button, when it has one that can be pressed.
fn main_action(view: &SetupView) -> Option<SetupAction> {
    buttons(view)
        .1
        .into_iter()
        .find(|button| button.prominent && button.enabled)
        .map(|button| button.action)
}

/// How wide the footer's buttons are with the gaps between them, and the room they have.
fn footer_fit(ui: &Ui, view: &SetupView, width: f32) -> (f32, f32) {
    let (leading, trailing) = buttons(view);
    let widths: Vec<f32> = leading
        .iter()
        .chain(trailing.iter())
        .map(|button| kit::neutral_button_width(ui, button.label, BUTTON_WIDTH))
        .collect();
    let gaps = FOOTER_GAP * widths.len().saturating_sub(1) as f32;
    (
        widths.iter().sum::<f32>() + gaps,
        width - 2.0 * f32::from(sheet::INSET),
    )
}

/// How tall the footer is at `width`: one row of buttons, or two when a language writes them too
/// long to share one, the ones at the trailing edge over the one at the leading edge.
fn footer_height(ui: &Ui, view: &SetupView, width: f32) -> f32 {
    let (needs, room) = footer_fit(ui, view, width);
    if needs <= room {
        FOOTER_HEIGHT
    } else {
        FOOTER_HEIGHT + FOOTER_ROW
    }
}

fn footer(ui: &mut Ui, id: Id, view: &SetupView, ring: bool, actions: &mut Vec<SetupAction>) {
    let (leading, trailing) = buttons(view);
    let answered = view
        .plan
        .current_step()
        .is_some_and(|step| view.done.contains(&step));
    let (needs, room) = footer_fit(ui, view, ui.available_width());
    let (mut at_start, mut at_end) = (Vec::new(), Vec::new());
    let lead = |ui: &mut Ui| {
        if let Some(button) = leading {
            press(ui, &button, 1.0, ring, &mut at_start);
        }
    };
    let trail = |ui: &mut Ui| {
        for button in trailing {
            // The step's own button becomes the main one as it is set up: eased, not flipped.
            let eased = ui.ctx().animate_bool_with_time(
                id.with(("answered", button.label)),
                answered,
                0.22,
            );
            let dip = if button.action == SetupAction::Next && view.plan.current_step().is_some() {
                // Dims through the change from the quiet look to the main one.
                1.0 - 0.6 * (1.0 - (2.0 * eased - 1.0).abs())
            } else {
                1.0
            };
            press(ui, &button, dip, ring, &mut at_end);
        }
    };
    if needs <= room {
        sheet::footer_split(ui, lead, trail);
    } else {
        ui.separator();
        sheet::inset(ui, |ui| {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = FOOTER_GAP;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = FOOTER_GAP;
                    trail(ui);
                });
            });
            ui.add_space(FOOTER_ROW - 32.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = FOOTER_GAP;
                lead(ui);
            });
            ui.add_space(14.0);
        });
    }
    actions.extend(at_start);
    actions.extend(at_end);
}

fn press(ui: &mut Ui, button: &Button, opacity: f32, ring: bool, actions: &mut Vec<SetupAction>) {
    let response = ui
        .scope(|ui| {
            ui.multiply_opacity(opacity);
            kit::neutral_button(
                ui,
                button.label,
                button.prominent,
                button.enabled,
                false,
                BUTTON_WIDTH,
            )
        })
        .inner;
    paint_focus(ui, &response, ring);
    if response.clicked() {
        actions.push(button.action.clone());
    }
}

fn paint_focus(ui: &Ui, response: &Response, ring: bool) {
    if ring && response.has_focus() {
        focus::paint_ring(ui.painter(), response.rect, 8.0);
    }
}

// MARK: Layout

/// Where a page is among the pages, for which way the next one arrives from.
fn rank(plan: &Plan) -> usize {
    match plan.page() {
        Page::Welcome => 0,
        Page::Step(step) => 1 + plan.index_of(step).unwrap_or(0),
        Page::Finish => usize::MAX,
    }
}

/// The way the person is going (`1.0` forward, `-1.0` back), and whether the page changed in this
/// frame. Kept across frames in the sheet's own memory.
fn travel(ctx: &egui::Context, id: Id, plan: &Plan) -> (f32, bool) {
    let key = id.with("travel");
    let now = rank(plan);
    let (before, mut direction): (usize, f32) =
        ctx.data(|data| data.get_temp(key)).unwrap_or((now, 1.0));
    let changed = before != now;
    if changed {
        direction = if now > before { 1.0 } else { -1.0 };
    }
    ctx.data_mut(|data| data.insert_temp(key, (now, direction)));
    (direction, changed)
}

/// The steps the person has been to in this run of the assistant, which is how a step that is not
/// set up is told from one not reached yet.
fn visited(ctx: &egui::Context, id: Id, view: &SetupView) -> StepSet {
    let key = id.with("visited");
    let opened = view.opened_at.to_bits();
    let (stamp, mut steps): (u64, BTreeSet<StepKey>) = ctx
        .data(|data| data.get_temp(key))
        .unwrap_or((opened, BTreeSet::new()));
    if stamp != opened {
        steps.clear();
    }
    if let Some(step) = view.plan.current_step() {
        steps.insert(step);
    }
    ctx.data_mut(|data| data.insert_temp(key, (opened, steps.clone())));
    steps
}

fn smoothstep(t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0) as f32;
    t * t * (3.0 - 2.0 * t)
}

fn sheet_body(
    ui: &mut Ui,
    id: Id,
    view: &SetupView,
    forms: &mut KeyForms,
    geometry: &Geometry,
    ring: bool,
    actions: &mut Vec<SetupAction>,
) {
    let (area, _) = ui.allocate_exact_size(vec2(geometry.width, geometry.height), Sense::hover());
    let footer_top = area.bottom() - footer_height(ui, view, geometry.width);
    let column = |top: f32, bottom: f32| {
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                pos2(area.left(), top),
                pos2(area.right(), bottom),
            ))
            .layout(Layout::top_down(Align::Min))
    };
    let ctx = ui.ctx().clone();
    let (direction, changed) = travel(&ctx, id, view.plan);
    let seen = visited(&ctx, id, view);

    let mut top = ui.new_child(column(area.top(), footer_top));
    top.spacing_mut().item_spacing = vec2(0.0, 0.0);
    header(&mut top, id, view, geometry, ring, &seen, actions);

    let arrived = smoothstep((geometry.time - view.changed_at) / ARRIVE);
    if arrived < 1.0 {
        ctx.request_repaint();
    }
    let room = footer_top - top.cursor().top();
    body(
        &mut top,
        id,
        view,
        forms,
        Arrival {
            progress: arrived,
            direction,
            changed,
        },
        room,
        ring,
        actions,
    );

    // Last, so the keyboard reaches the header and the body before it.
    let mut foot = ui.new_child(column(footer_top, area.bottom()));
    foot.spacing_mut().item_spacing.y = 0.0;
    footer(&mut foot, id, view, ring, actions);
}

/// The picture of a page that has one, and the progress strip of a page that is one of several.
fn header(
    ui: &mut Ui,
    id: Id,
    view: &SetupView,
    geometry: &Geometry,
    ring: bool,
    seen: &StepSet,
    actions: &mut Vec<SetupAction>,
) {
    let page = view.plan.page();
    let age = geometry.time - view.opened_at;
    match page {
        Page::Welcome => {
            let height = geometry.picture(art::HEIGHT, art::COMPACT_HEIGHT);
            if height > 0.0 {
                let (picture, _) =
                    ui.allocate_exact_size(vec2(geometry.width, height), Sense::hover());
                // Inside the sheet's rounded corners and hairline.
                art::paint(ui, picture.shrink(1.0), geometry.time, age);
            }
        }
        Page::Step(StepKey::TradingView) => {
            let height = geometry.picture(import_art::HEIGHT, COMPACT_IMPORT_HEIGHT);
            if height > 0.0 {
                let (picture, _) =
                    ui.allocate_exact_size(vec2(geometry.width, height), Sense::hover());
                import_art::paint(ui, picture.shrink(1.0), geometry.time);
                ui.ctx().request_repaint_after(IMPORT_FRAME);
            }
        }
        _ => {}
    }
    if matches!(page, Page::Welcome) {
        return;
    }
    if view.plan.is_single_step() {
        // One step that appeared on its own, months after setup: the caption says why it is here.
        sheet::inset(ui, progress::new_caption);
    } else {
        let strip = progress::Progress {
            plan: view.plan,
            done: view.done,
            visited: seen,
            ring,
        };
        // Inset like the body and the footer, so the caption and the capsules start and end where
        // they do and the corner of the sheet does not cut the count.
        if let Some(step) = sheet::inset(ui, |ui| progress::show(ui, id.with("progress"), &strip)) {
            actions.push(SetupAction::Show(step));
        }
    }
    let line = ui.cursor().top();
    ui.painter().hline(
        ui.max_rect().x_range(),
        line - 0.5,
        Stroke::new(1.0, theme::ink(14)),
    );
}

/// The import's picture is as tall as its chart window needs when the sheet is short.
const COMPACT_IMPORT_HEIGHT: f32 = 132.0;
const IMPORT_FRAME: std::time::Duration = std::time::Duration::from_millis(33);

/// How the page arrives after a change: how far, which way, and whether it just changed.
struct Arrival {
    progress: f32,
    direction: f32,
    changed: bool,
}

/// The page's body: it scrolls when there is more of it than room, and says so at its edges.
#[allow(clippy::too_many_arguments)]
fn body(
    ui: &mut Ui,
    id: Id,
    view: &SetupView,
    forms: &mut KeyForms,
    arrival: Arrival,
    room: f32,
    ring: bool,
    actions: &mut Vec<SetupAction>,
) {
    let page = view.plan.page();
    let key = match page {
        Page::Welcome => "welcome".to_owned(),
        Page::Step(step) => step.key().to_owned(),
        Page::Finish => "finish".to_owned(),
    };
    kit::scroll::keep_bars_visible(ui);
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("setup-body", key))
        .max_height(room)
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
    if arrival.changed {
        area = area.vertical_scroll_offset(0.0);
    }
    let output = area.show(ui, |ui| {
        ui.multiply_opacity(arrival.progress);
        let slid = vec2(SLIDE * (1.0 - arrival.progress) * arrival.direction, 0.0);
        sheet::inset(ui, |ui| {
            let shifted = ui.available_rect_before_wrap().translate(slid);
            ui.scope_builder(UiBuilder::new().max_rect(shifted), |ui| {
                ui.add_space(BODY_TOP);
                page_content(ui, id, view, forms, ring, actions);
                ui.add_space(BODY_BOTTOM);
            });
        });
    });
    let beyond = scroll::Beyond::of(
        output.state.clamped_offset().y,
        output.content_size.y,
        output.inner_rect.height(),
    );
    scroll::fade_edges(ui.painter(), output.inner_rect, theme::chrome(), beyond);
}

fn page_content(
    ui: &mut Ui,
    id: Id,
    view: &SetupView,
    forms: &mut KeyForms,
    ring: bool,
    actions: &mut Vec<SetupAction>,
) {
    match view.plan.page() {
        Page::Welcome => welcome_page::show(ui, id, view, ring, actions),
        Page::Step(StepKey::TradingView) => step_page::tradingview(ui, view.tradingview),
        Page::Step(step) => step_page::show(ui, step, view, forms, actions),
        Page::Finish => finish_page::show(ui, id, view, ring, actions),
    }
}
