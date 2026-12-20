//! What charts read the economic calendar through: one list shared by every window. A chart asks
//! each frame it marks releases; the calendar is fetched when what is held has gone stale and
//! nothing is scheduled, so a chart nobody looks at asks for nothing.

use crate::clock::now_ms;
use crate::service::calendar;
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Pending};
use degenview_calendar::refresh::Held;
use degenview_calendar::{EconomicEvent, Error};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    held: Held<Vec<EconomicEvent>>,
    pending: Option<Pending<Answer>>,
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
        if state.pending.is_none() && now >= state.held.due_ms {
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
            ctx.request_repaint_after(Duration::from_millis(
                (state.held.due_ms - now).max(0) as u64
            ));
        }
        state.calendar()
    }

    /// What is known, asking for nothing: for a view that only reports on what others asked for.
    pub fn known(&self) -> Calendar {
        let mut state = lock(&self.state);
        state.poll(now_ms());
        state.calendar()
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
            self.held.take_releases(answer, now);
        }
    }

    fn calendar(&self) -> Calendar {
        Calendar {
            events: Arc::clone(&self.held.known),
            error: self.held.error.clone(),
        }
    }
}
