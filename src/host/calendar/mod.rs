//! What charts and the calendar panel read the economic calendar through: what is held is shared by
//! every window. A chart asks each frame it marks releases and the panel each frame it is open;
//! each is fetched when stale and nothing is scheduled, so what nobody looks at asks for nothing.

#[cfg(test)]
mod tests;

use crate::clock::now_ms;
use crate::service::calendar;
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Pending};
use degenview_calendar::refresh::{COUNTRIES_FRESH_MS, Held, next_due};
use degenview_calendar::{Country, EconomicEvent, Error, Importance};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What is known of the calendar.
#[derive(Clone, Default)]
pub struct Calendar {
    pub events: Arc<Vec<EconomicEvent>>,
    /// Why the last fetch failed; the events are the last good ones.
    pub error: Option<Error>,
    /// Whether an answer, good or bad, has come at all.
    pub answered: bool,
}

/// One thing asked of the provider: what is held of it and the request under way.
#[derive(Default)]
struct Asked<T> {
    held: Held<T>,
    pending: Option<Pending<Result<T, Error>>>,
}

impl<T: Send + 'static> Asked<T> {
    fn poll(&mut self, now: i64, next_due: fn(&T, i64) -> i64) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        if let Some(answer) = pending.poll_or(|| Err(Error::Unreadable)) {
            self.pending = None;
            self.held.take(answer, now, next_due);
        }
    }
}

#[derive(Default)]
struct State {
    /// The important releases of the whole window, for charts.
    marks: Asked<Vec<EconomicEvent>>,
    /// Those and the medium ones, asked for only while a chart marks them.
    ranked: Asked<Vec<EconomicEvent>>,
    /// Every release of the weeks the panel has shown, by their Mondays.
    weeks: BTreeMap<i64, Asked<Vec<EconomicEvent>>>,
    countries: Asked<Vec<Country>>,
}

/// A cheap handle: clones share what is held.
#[derive(Clone, Default)]
pub struct CalendarHost {
    state: Arc<Mutex<State>>,
    viewers: Arc<Mutex<HashSet<egui::ViewportId>>>,
}

impl CalendarHost {
    /// The releases of the window rated `at_least` (medium or high), fetching again if stale.
    /// Remembers `ctx`'s window, which repaints when an answer comes and when the next one is
    /// due.
    pub fn view(&self, ctx: &egui::Context, at_least: Importance) -> Calendar {
        let now = now_ms();
        let mut state = lock(&self.state);
        if at_least < Importance::High {
            let ranked = self.ask(ctx, now, &mut state.ranked, releases_due, move || {
                calendar::fetch(now, Importance::Medium)
            });
            if !ranked.events.is_empty() {
                return ranked;
            }
        }
        // Also what a chart shows while the longer list is on its way.
        self.ask(ctx, now, &mut state.marks, releases_due, move || {
            calendar::fetch(now, Importance::High)
        })
    }

    /// Every release of the week from `monday`, fetched and kept like [`Self::view`]'s.
    pub fn week(&self, ctx: &egui::Context, monday: i64) -> Calendar {
        let now = now_ms();
        let mut state = lock(&self.state);
        let week = state.weeks.entry(monday).or_default();
        self.ask(ctx, now, week, releases_due, move || {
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
        Arc::clone(&state.countries.held.known)
    }

    /// What is known, asking for nothing: for a view that only reports on what a chart marking
    /// from `at_least` asked for.
    pub fn known(&self, at_least: Importance) -> Calendar {
        let mut state = lock(&self.state);
        let State { marks, ranked, .. } = &mut *state;
        let asked = if at_least < Importance::High {
            ranked
        } else {
            marks
        };
        asked.poll(now_ms(), releases_due);
        calendar_of(&asked.held)
    }

    fn ask(
        &self,
        ctx: &egui::Context,
        now: i64,
        asked: &mut Asked<Vec<EconomicEvent>>,
        next_due: fn(&Vec<EconomicEvent>, i64) -> i64,
        fetch: impl FnOnce() -> Result<Vec<EconomicEvent>, Error> + Send + 'static,
    ) -> Calendar {
        self.ask_held(ctx, now, asked, next_due, fetch);
        calendar_of(&asked.held)
    }

    fn ask_held<T: Send + 'static>(
        &self,
        ctx: &egui::Context,
        now: i64,
        asked: &mut Asked<T>,
        next_due: fn(&T, i64) -> i64,
        fetch: impl FnOnce() -> Result<T, Error> + Send + 'static,
    ) {
        lock(&self.viewers).insert(ctx.viewport_id());
        asked.poll(now, next_due);
        if asked.pending.is_none() && now >= asked.held.due_ms {
            let viewers = Arc::clone(&self.viewers);
            let repaint = ctx.clone();
            let notify = Notify::new(move || {
                for viewport in lock(&viewers).drain() {
                    repaint.request_repaint_of(viewport);
                }
            });
            asked.pending = Some(work_queue::start(Some(notify), fetch));
        }
        if asked.pending.is_none() {
            let wait = (asked.held.due_ms - now).max(0) as u64;
            ctx.request_repaint_after(Duration::from_millis(wait));
        }
    }
}

fn calendar_of(held: &Held<Vec<EconomicEvent>>) -> Calendar {
    Calendar {
        events: Arc::clone(&held.known),
        error: held.error.clone(),
        answered: held.answered,
    }
}

// The type of [`Held::take`]'s argument, which holds a `Vec`.
#[allow(clippy::ptr_arg)]
fn releases_due(events: &Vec<EconomicEvent>, now: i64) -> i64 {
    next_due(events, now)
}
