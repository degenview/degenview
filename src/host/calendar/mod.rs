//! What charts and the calendar panel read the economic calendar through: what is held is shared by
//! every window. A chart asks each frame it marks releases and the panel each frame it is open;
//! each is fetched when stale and nothing is scheduled, so what nobody looks at asks for nothing.

#[cfg(test)]
mod tests;

use crate::clock::now_ms;
use crate::model::calendar::{Country, EconomicEvent};
use crate::service::calendar::{self, Error};
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Pending};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long an answer is trusted: the calendar changes by the day.
const FRESH_MS: i64 = 15 * 60_000;
/// How often a release that is out, with its figure still missing, is asked about again.
const AWAITING_MS: i64 = 60_000;
/// How long after its time a release is still awaited.
const AWAITED_FOR_MS: i64 = 30 * 60_000;
/// After a fetch that failed.
const RETRY_MS: i64 = 60_000;
/// The list of economies all but never changes.
const COUNTRIES_FRESH_MS: i64 = 24 * 3_600_000;

/// What is known of the calendar.
#[derive(Clone, Default)]
pub struct Calendar {
    pub events: Arc<Vec<EconomicEvent>>,
    /// Why the last fetch failed; the events are the last good ones.
    pub error: Option<Error>,
    /// Whether an answer, good or bad, has come at all.
    pub answered: bool,
}

/// One thing asked of the provider and what is held of it.
struct Held<T> {
    known: Arc<T>,
    error: Option<Error>,
    answered: bool,
    pending: Option<Pending<Result<T, Error>>>,
    due_ms: i64,
}

impl<T: Default> Default for Held<T> {
    fn default() -> Self {
        Self {
            known: Arc::default(),
            error: None,
            answered: false,
            pending: None,
            due_ms: 0,
        }
    }
}

impl<T: Send + 'static> Held<T> {
    fn poll(&mut self, now: i64, next_due: fn(&T, i64) -> i64) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        if let Some(answer) = pending.poll_or(|| Err(Error::Unreadable)) {
            self.pending = None;
            self.take(answer, now, next_due);
        }
    }

    fn take(&mut self, answer: Result<T, Error>, now: i64, next_due: fn(&T, i64) -> i64) {
        self.answered = true;
        match answer {
            Ok(known) => {
                self.due_ms = next_due(&known, now);
                self.known = Arc::new(known);
                self.error = None;
            }
            Err(error) => {
                self.due_ms = now + RETRY_MS;
                self.error = Some(error);
            }
        }
    }
}

#[derive(Default)]
struct State {
    /// The important releases of the whole window, for charts.
    marks: Held<Vec<EconomicEvent>>,
    /// Every release of the weeks the panel has shown, by their Mondays.
    weeks: BTreeMap<i64, Held<Vec<EconomicEvent>>>,
    countries: Held<Vec<Country>>,
}

/// A cheap handle: clones share what is held.
#[derive(Clone, Default)]
pub struct CalendarHost {
    state: Arc<Mutex<State>>,
    viewers: Arc<Mutex<HashSet<egui::ViewportId>>>,
}

impl CalendarHost {
    /// The important releases, fetching again if stale. Remembers `ctx`'s window, which repaints
    /// when an answer comes and when the next one is due.
    pub fn view(&self, ctx: &egui::Context) -> Calendar {
        let now = now_ms();
        let mut state = lock(&self.state);
        self.ask(ctx, now, &mut state.marks, releases_due, move || {
            calendar::fetch(now)
        })
    }

    /// Every release of the week from `monday`, fetched and kept like [`Self::view`]'s.
    pub fn week(&self, ctx: &egui::Context, monday: i64) -> Calendar {
        let now = now_ms();
        let mut state = lock(&self.state);
        let held = state.weeks.entry(monday).or_default();
        self.ask(ctx, now, held, releases_due, move || {
            calendar::fetch_week(monday)
        })
    }

    /// The economies the calendar carries; empty until they have come.
    pub fn countries(&self, ctx: &egui::Context) -> Arc<Vec<Country>> {
        let now = now_ms();
        let mut state = lock(&self.state);
        let due: fn(&Vec<Country>, i64) -> i64 = |_, now| now + COUNTRIES_FRESH_MS;
        self.ask_held(
            ctx,
            now,
            &mut state.countries,
            due,
            calendar::fetch_countries,
        );
        Arc::clone(&state.countries.known)
    }

    /// What is known, asking for nothing: for a view that only reports on what others asked for.
    pub fn known(&self) -> Calendar {
        let mut state = lock(&self.state);
        state.marks.poll(now_ms(), releases_due);
        state.marks.calendar()
    }

    fn ask(
        &self,
        ctx: &egui::Context,
        now: i64,
        held: &mut Held<Vec<EconomicEvent>>,
        next_due: fn(&Vec<EconomicEvent>, i64) -> i64,
        fetch: impl FnOnce() -> Result<Vec<EconomicEvent>, Error> + Send + 'static,
    ) -> Calendar {
        self.ask_held(ctx, now, held, next_due, fetch);
        held.calendar()
    }

    fn ask_held<T: Send + 'static>(
        &self,
        ctx: &egui::Context,
        now: i64,
        held: &mut Held<T>,
        next_due: fn(&T, i64) -> i64,
        fetch: impl FnOnce() -> Result<T, Error> + Send + 'static,
    ) {
        lock(&self.viewers).insert(ctx.viewport_id());
        held.poll(now, next_due);
        if held.pending.is_none() && now >= held.due_ms {
            let viewers = Arc::clone(&self.viewers);
            let repaint = ctx.clone();
            let notify = Notify::new(move || {
                for viewport in lock(&viewers).drain() {
                    repaint.request_repaint_of(viewport);
                }
            });
            held.pending = Some(work_queue::start(Some(notify), fetch));
        }
        if held.pending.is_none() {
            ctx.request_repaint_after(Duration::from_millis((held.due_ms - now).max(0) as u64));
        }
    }
}

impl Held<Vec<EconomicEvent>> {
    fn calendar(&self) -> Calendar {
        Calendar {
            events: Arc::clone(&self.known),
            error: self.error.clone(),
            answered: self.answered,
        }
    }
}

// The type of [`Held::take`]'s argument, which holds a `Vec`.
#[allow(clippy::ptr_arg)]
fn releases_due(events: &Vec<EconomicEvent>, now: i64) -> i64 {
    next_due(events, now)
}

/// When a list fetched at `now` is to be fetched again: sooner than [`FRESH_MS`] while a release
/// that is out still lacks its figure, and right after the next one comes out.
fn next_due(events: &[EconomicEvent], now: i64) -> i64 {
    // Only a release with a figure to expect is awaited: a speech never gets one.
    let numbered = |event: &&EconomicEvent| event.forecast.is_some() || event.prior.is_some();
    let awaiting = events.iter().filter(numbered).any(|event| {
        event.exact_time
            && event.actual.is_none()
            && event.at_ms <= now
            && now - event.at_ms < AWAITED_FOR_MS
    });
    if awaiting {
        return now + AWAITING_MS;
    }
    events
        .iter()
        .filter(numbered)
        .filter(|event| event.exact_time && event.at_ms > now)
        .map(|event| event.at_ms + AWAITING_MS / 2)
        .min()
        .map_or(now + FRESH_MS, |next| next.min(now + FRESH_MS))
}
