//! What charts read the economic calendar through: one list shared by every window. A chart asks
//! each frame it marks releases; the calendar is fetched when what is held has gone stale and
//! nothing is scheduled, so a chart nobody looks at asks for nothing.

#[cfg(test)]
mod tests;

use crate::clock::now_ms;
use crate::model::calendar::EconomicEvent;
use crate::service::calendar::{self, Error};
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Pending};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::collections::HashSet;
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

type Answer = Result<Vec<EconomicEvent>, Error>;

/// What is known of the calendar.
#[derive(Clone, Default)]
pub struct Calendar {
    pub events: Arc<Vec<EconomicEvent>>,
    /// Why the last fetch failed; the events are the last good ones.
    pub error: Option<Error>,
}

#[derive(Default)]
struct State {
    known: Calendar,
    pending: Option<Pending<Answer>>,
    due_ms: i64,
}

/// A cheap handle: clones share one list.
#[derive(Clone, Default)]
pub struct CalendarHost {
    state: Arc<Mutex<State>>,
    viewers: Arc<Mutex<HashSet<egui::ViewportId>>>,
}

impl CalendarHost {
    /// What is known, fetching again if stale. Remembers `ctx`'s window, which repaints when an
    /// answer comes and when the next one is due.
    pub fn view(&self, ctx: &egui::Context) -> Calendar {
        lock(&self.viewers).insert(ctx.viewport_id());
        let now = now_ms();
        let mut state = lock(&self.state);
        state.poll(now);
        if state.pending.is_none() && now >= state.due_ms {
            let viewers = Arc::clone(&self.viewers);
            let repaint = ctx.clone();
            let notify = Notify::new(move || {
                for viewport in lock(&viewers).drain() {
                    repaint.request_repaint_of(viewport);
                }
            });
            state.pending = Some(work_queue::start(Some(notify), move || {
                calendar::fetch(now)
            }));
        }
        if state.pending.is_none() {
            ctx.request_repaint_after(Duration::from_millis((state.due_ms - now).max(0) as u64));
        }
        state.known.clone()
    }

    /// What is known, asking for nothing: for a view that only reports on what others asked for.
    pub fn known(&self) -> Calendar {
        let mut state = lock(&self.state);
        state.poll(now_ms());
        state.known.clone()
    }
}

impl State {
    fn poll(&mut self, now: i64) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        let answer = pending.poll_or(|| Err(Error::Unreadable));
        if let Some(answer) = answer {
            self.pending = None;
            self.take(answer, now);
        }
    }

    fn take(&mut self, answer: Answer, now: i64) {
        match answer {
            Ok(events) => {
                self.due_ms = next_due(&events, now);
                self.known = Calendar {
                    events: Arc::new(events),
                    error: None,
                };
            }
            Err(error) => {
                self.due_ms = now + RETRY_MS;
                self.known.error = Some(error);
            }
        }
    }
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
