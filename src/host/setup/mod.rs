//! The Setup Assistant from launch to close: looks at the computer, decides whether anything is
//! worth asking, waits for a calm moment in a window, shows the sheet and carries out what it asks.
//! The pages and what is on them are `ui::setup`; which steps there are and in what order is
//! `model::setup`; this is the part with state and side effects. See `docs/setup-assistant.md`.
//!
//! The states are a ladder: `Looking` (a worker reads the machine) → `Waiting` (there is
//! something to ask, no window has shown it) → `Open` → `Idle`. The assistant opened by hand skips
//! to `Open`, with a welcome that waits for its own look.
//!
//! Lock order: this state first, then the store, then the forms (`SharedForms`). The sheet draws
//! under this state's lock and under neither of the others.

mod survey;

#[cfg(test)]
mod tests;

pub use survey::Survey;

use crate::clock::now_ms;
use crate::host::settings::forms::SharedForms;
use crate::host::sync::SyncHost;
use crate::model::setup::{Plan, Seen, StepKey, StepSet, on_launch, opened};
use crate::service::work_queue::{self, Pending};
use crate::store::SharedStore;
use crate::store::frame_cache::ChangeCached;
use crate::ui::setup::{self, SetupAction, SetupView};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};

/// `setting`: the steps the assistant has shown, as the saved names of `StepKey::key`. This
/// computer's own: a key or an account is per computer, so a step shown on one Mac says nothing
/// about another (the setting is not in iCloud Sync's list, `sync::record::policy`).
const SEEN_KEY: &str = "setup.seen";

/// What the assistant asks of the app that it cannot do itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// The person chose what to import from TradingView: the assistant is gone, open the import.
    ImportTradingView,
}

/// Remembers that `steps` were shown, together with the ones that were before.
pub fn mark_seen(store: &SharedStore, steps: &[StepKey]) {
    let store = lock(store);
    // A value that cannot be read is replaced: it only decides what to ask, and keeping it would
    // ask about everything at every launch.
    let seen: Seen = store.setting(SEEN_KEY).unwrap_or_default();
    // A write that fails leaves the step to be asked about again, which loses nothing.
    let _ = store.set_setting(SEEN_KEY, &seen.with(steps.iter().copied()));
}

fn seen(store: &SharedStore) -> Seen {
    lock(store).setting(SEEN_KEY).unwrap_or_default()
}

/// One run of the assistant on screen.
struct Session {
    plan: Plan,
    /// How the computer stood when it was looked at; `None` while the look of a hand-opened
    /// assistant runs (the plan is then a provisional one, at the welcome).
    survey: Option<Survey>,
    look: Option<Pending<Survey>>,
    /// The steps of the plan have been recorded as shown.
    marked: bool,
    /// The frame clock's seconds when the sheet first drew, and when its page last changed.
    opened_at: Option<f64>,
    changed_at: f64,
    /// Whether iCloud Sync is on, read again only after a database write.
    sync_enabled: ChangeCached<bool>,
}

impl Session {
    fn new(plan: Plan, survey: Option<Survey>, look: Option<Pending<Survey>>) -> Self {
        Self {
            plan,
            survey,
            look,
            marked: false,
            opened_at: None,
            changed_at: f64::NEG_INFINITY,
            sync_enabled: ChangeCached::default(),
        }
    }

    /// The welcome of an assistant opened by hand, before the look has answered.
    fn looking(look: Pending<Survey>) -> Self {
        Self::new(opened(&Survey::provisional().available), None, Some(look))
    }

    /// Takes in the look's answer, if it has come: the plan becomes the real one. Returns whether
    /// it did. The person cannot have left the welcome (its button waits), so nothing is lost.
    fn take_look(&mut self) -> bool {
        let Some(look) = &mut self.look else {
            return false;
        };
        let Some(survey) = look.poll_or(Survey::default) else {
            return false;
        };
        self.look = None;
        self.plan = opened(&survey.available);
        self.survey = Some(survey);
        self.marked = false;
        true
    }

    /// Records the steps of the plan as shown, once per plan and once the list is on screen: the
    /// welcome of a hand-opened assistant shows none while it is looking.
    fn mark(&mut self, store: &SharedStore) {
        if !self.marked && self.survey.is_some() {
            mark_seen(store, &self.plan.steps().collect::<Vec<_>>());
            self.marked = true;
        }
    }
}

enum State {
    /// The launch look: a worker is reading the computer.
    Looking(Pending<Survey>),
    /// There is something to ask, and no window has shown it yet.
    Waiting(Survey),
    /// On screen.
    Open(Session),
    Idle,
}

/// Shared by every window; the focused one draws it.
#[derive(Clone)]
pub struct SetupAssistant {
    store: SharedStore,
    forms: SharedForms,
    sync: SyncHost,
    /// What a look does, which a test replaces.
    look: Arc<dyn Fn() -> Survey + Send + Sync>,
    state: Arc<Mutex<State>>,
}

impl SetupAssistant {
    /// Starts looking at this computer for something to ask about.
    pub fn new(
        store: SharedStore,
        forms: SharedForms,
        sync: SyncHost,
        ctx: &egui::Context,
    ) -> Self {
        let (look_store, look_sync) = (store.clone(), sync.clone());
        Self::with_look(store, forms, sync, ctx, move || {
            Survey::look(&look_store, &look_sync)
        })
    }

    fn with_look(
        store: SharedStore,
        forms: SharedForms,
        sync: SyncHost,
        ctx: &egui::Context,
        look: impl Fn() -> Survey + Send + Sync + 'static,
    ) -> Self {
        let look: Arc<dyn Fn() -> Survey + Send + Sync> = Arc::new(look);
        let job = start(&look, ctx);
        Self {
            store,
            forms,
            sync,
            look,
            state: Arc::new(Mutex::new(State::Looking(job))),
        }
    }

    /// Takes in what a look found; `true` when something changed that a window should draw: there
    /// is now a sheet to show, or the hand-opened sheet has its list.
    pub fn poll(&self) -> bool {
        let mut state = lock(&self.state);
        match &mut *state {
            State::Looking(job) => {
                let Some(survey) = job.poll_or(Survey::default) else {
                    return false;
                };
                // Read now, not at the look's start: the import may have been opened by hand since.
                let asks = on_launch(&seen(&self.store), &survey.available, &survey.done).is_some();
                *state = if asks {
                    State::Waiting(survey)
                } else {
                    State::Idle
                };
                asks
            }
            State::Open(session) => session.take_look(),
            State::Waiting(_) | State::Idle => false,
        }
    }

    /// Opens the assistant by hand, at its welcome, with every step the computer has whether or not
    /// it was shown or is set up. Does nothing while it is open. The sheet is drawn by the focused
    /// window on its next frame.
    pub fn open(&self, ctx: &egui::Context) {
        let mut state = lock(&self.state);
        *state = match std::mem::replace(&mut *state, State::Idle) {
            open @ State::Open(_) => open,
            // The launch look becomes this one's: its answer is wanted either way.
            State::Looking(job) => State::Open(Session::looking(job)),
            State::Waiting(survey) => {
                let plan = opened(&survey.available);
                State::Open(Session::new(plan, Some(survey), None))
            }
            State::Idle => State::Open(Session::looking(start(&self.look, ctx))),
        };
        ctx.request_repaint();
    }

    /// The step is being done another way (the import was opened by hand): it counts as shown, and
    /// an assistant open on it goes away. One still waiting to appear is left to decide again, when
    /// a window is calm, whether there is anything left to ask.
    pub fn step_aside(&self, step: StepKey) {
        mark_seen(&self.store, &[step]);
        let mut state = lock(&self.state);
        if matches!(*state, State::Open(_)) {
            *state = State::Idle;
        }
    }

    /// Draws the sheet, if there is one, in the window calling; returns what the app has to do
    /// because of it. Every step of a sheet counts as shown as soon as it is on screen, so closing
    /// it by any means never asks again.
    pub fn show(&self, ctx: &egui::Context) -> Option<Outcome> {
        let now = ctx.input(|input| input.time);
        let mut state = lock(&self.state);
        if matches!(*state, State::Waiting(_)) && calm(ctx) {
            *state = match std::mem::replace(&mut *state, State::Idle) {
                State::Waiting(survey) => {
                    // The shown steps are read again: another path may have shown some meanwhile.
                    match on_launch(&seen(&self.store), &survey.available, &survey.done) {
                        Some(plan) => State::Open(Session::new(plan, Some(survey), None)),
                        None => State::Idle,
                    }
                }
                other => other,
            };
        }
        let State::Open(session) = &mut *state else {
            return None;
        };
        session.take_look();
        session.mark(&self.store);
        let opened_at = *session.opened_at.get_or_insert(now);

        let (inputs, sync_enabled) = {
            let store = lock(&self.store);
            let inputs = self.forms.inputs(&store);
            let enabled = *session
                .sync_enabled
                .get(store.change_stamp(), || store.sync_enabled());
            (inputs, enabled)
        };
        let sync_view = self.sync.view();
        let from_env = session
            .survey
            .as_ref()
            .map(|survey| survey.from_env.clone())
            .unwrap_or_default();
        let done = survey::done_now(&from_env, &inputs, sync_enabled, &sync_view);
        let actions = {
            let view = SetupView {
                plan: &session.plan,
                done: &done,
                looking: session.survey.is_none(),
                tradingview: session
                    .survey
                    .as_ref()
                    .and_then(|survey| survey.tradingview.as_ref()),
                inputs: &inputs,
                sync: &self.sync,
                sync_view: &sync_view,
                now_ms: now_ms(),
                changed_at: session.changed_at,
                opened_at,
            };
            self.forms.with(|forms| setup::show(ctx, &view, forms))
        };

        let before = session.plan.page();
        let (outcome, over) = self.apply(session, actions, &done);
        if session.plan.page() != before {
            session.changed_at = now;
        }
        if over {
            *state = State::Idle;
        }
        outcome
    }

    /// Carries out what the sheet asked. Returns what the app must do, and whether the assistant
    /// is over.
    fn apply(
        &self,
        session: &mut Session,
        actions: Vec<SetupAction>,
        done: &StepSet,
    ) -> (Option<Outcome>, bool) {
        for action in actions {
            match action {
                SetupAction::Next => {
                    if !session.plan.advance(done) {
                        return (None, true);
                    }
                }
                SetupAction::Back => {
                    session.plan.back();
                }
                SetupAction::Show(step) => session.plan.show(step),
                SetupAction::Close => return (None, true),
                SetupAction::Import => return (Some(Outcome::ImportTradingView), true),
                SetupAction::Form(form) => {
                    let store = lock(&self.store);
                    self.forms.apply(&store, form);
                }
            }
        }
        (None, false)
    }
}

/// Starts a look on the queue for what the user is waiting on.
fn start(look: &Arc<dyn Fn() -> Survey + Send + Sync>, ctx: &egui::Context) -> Pending<Survey> {
    let look = Arc::clone(look);
    work_queue::SNAPSHOTS.start(Some(ctx.into()), move || look())
}

/// Whether nothing else is asking for the window's attention: no other sheet or dialog was drawn
/// last frame, no menu is open, no field is being typed into and nothing is being dragged. A
/// sheet nobody asked for waits for such a frame instead of covering what the person is doing.
fn calm(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| memory.top_modal_layer()).is_none()
        && !egui::Popup::is_any_open(ctx)
        && !ctx.egui_wants_keyboard_input()
        && ctx.dragged_id().is_none()
        && !ctx.input(|input| input.pointer.any_down())
}
