//! Open positions and reviewed SL/TP changes for the signed-in terminal account.

use super::trading::{Failure, Receipt, recorded};
use super::{Bridge, Raw};
use crate::model::metatrader::{
    AccountCurrency, AccountTotals, Position, PositionAction, PositionProfit, Protection,
    WorkingOrder,
};
use crate::service::{notify::Notify, work_queue};
use crate::store::{
    SharedStore,
    metatrader::{PendingOrder, PendingProtection},
};
use degenview_brokers::{Decimal, Side};
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(1);
const BUSY_RETRY: Duration = Duration::from_millis(250);
const MAX_AGE: Duration = Duration::from_secs(10);
const REVIEW_AGE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Account {
    pub server: String,
    pub login: i64,
    pub mode: u32,
}

pub struct Positions {
    pub account: Account,
    pub editable: bool,
    pub positions: Vec<Position>,
    pub currency: AccountCurrency,
    pub totals: AccountTotals,
    pub floating: HashMap<u64, Decimal>,
    pub orders: Option<Vec<WorkingOrder>>,
}

#[derive(Clone)]
pub struct Snapshot {
    pub book: Arc<Positions>,
    pub generation: u64,
    received: Instant,
    estimates: HashMap<(u64, Protection), Estimate>,
}

#[derive(Clone)]
struct Estimate {
    position: Position,
    value: Option<Decimal>,
    read_at: Instant,
}

fn same_estimate(before: &Position, after: &Position, kind: Protection) -> bool {
    before.ticket == after.ticket
        && before.identifier == after.identifier
        && before.symbol == after.symbol
        && before.side == after.side
        && before.lots == after.lots
        && before.entry == after.entry
        && before.level(kind) == after.level(kind)
}

#[cfg(test)]
#[test]
fn metatrader_estimates_are_invalidated_only_for_the_changed_level_or_position_basis() {
    let before = Position {
        ticket: 1,
        identifier: 2,
        symbol: "XAUUSD.a".into(),
        side: Side::Buy,
        lots: Decimal::ONE,
        entry: Decimal::from(100),
        sl: Some(Decimal::from(91)),
        tp: Some(Decimal::from(112)),
    };
    let mut after = before.clone();
    after.sl = Some(Decimal::from(92));
    assert!(!same_estimate(&before, &after, Protection::StopLoss));
    assert!(same_estimate(&before, &after, Protection::TakeProfit));
    after.lots = Decimal::new(5, 1);
    assert!(!same_estimate(&before, &after, Protection::TakeProfit));
}

impl Snapshot {
    fn next_estimate(
        &self,
        visible: &HashMap<String, Instant>,
    ) -> Option<(Position, Protection, Decimal)> {
        let mut oldest = None;
        for position in self
            .book
            .positions
            .iter()
            .filter(|position| visible.contains_key(&position.symbol))
        {
            for kind in [Protection::StopLoss, Protection::TakeProfit] {
                let Some(price) = position.level(kind) else {
                    continue;
                };
                let last = self
                    .estimates
                    .get(&(position.ticket, kind))
                    .map(|held| held.read_at);
                if last.is_none_or(|at| at.elapsed() >= MAX_AGE / 2)
                    && oldest
                        .as_ref()
                        .is_none_or(|(oldest, _, _, _)| last < *oldest)
                {
                    oldest = Some((last, position, kind, price));
                }
            }
        }
        oldest.map(|(_, position, kind, price)| (position.clone(), kind, price))
    }

    pub fn profit(&self, position: &Position) -> PositionProfit {
        let estimate = |kind| {
            self.estimates
                .get(&(position.ticket, kind))
                .filter(|held| held.read_at.elapsed() < MAX_AGE)
                .and_then(|held| held.value)
        };
        PositionProfit {
            floating: self.book.floating.get(&position.ticket).copied(),
            sl: estimate(Protection::StopLoss),
            tp: estimate(Protection::TakeProfit),
        }
    }
}

#[derive(Default)]
pub(super) struct Cache {
    snapshot: Option<Arc<Snapshot>>,
    pub(super) next_read: Option<Instant>,
    reading: bool,
    pub(super) stale: bool,
    pub(super) awaiting_refresh: bool,
    visible: HashMap<String, Instant>,
    estimating: bool,
    next_estimate: Option<Instant>,
}

pub struct PositionChange {
    pub account: Account,
    pub position: Position,
    pub action: PositionAction,
}

#[derive(Clone, Copy)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Checked {
    Protection,
    Close {
        reference: Decimal,
        execution: u32,
        filling: u32,
    },
}

#[derive(Debug, Eq, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Completion {
    Protection,
    Closed,
    PartialClose,
}

pub struct Execution {
    pub completion: Completion,
    pub receipt: Option<Receipt>,
}

pub struct Report {
    pub completion: Completion,
    pub realized: Option<(AccountCurrency, Decimal)>,
}

pub struct CloseAllReport {
    pub closed: usize,
    pub total: usize,
    pub partial: bool,
    pub error: Option<Failure>,
}

pub struct CloseAllReview {
    snapshot: Arc<Snapshot>,
    opened: Instant,
}

impl CloseAllReview {
    pub fn new(snapshot: Arc<Snapshot>) -> Self {
        Self {
            snapshot,
            opened: Instant::now(),
        }
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub fn fresh(&self) -> bool {
        self.opened.elapsed() < REVIEW_AGE
    }
}

pub struct Review {
    change: PositionChange,
    checked: Checked,
    generation: u64,
    checked_at: Instant,
}

impl Review {
    pub fn change(&self) -> &PositionChange {
        &self.change
    }

    pub fn reference(&self) -> Option<Decimal> {
        match self.checked {
            Checked::Close { reference, .. } => Some(reference),
            Checked::Protection => None,
        }
    }

    pub fn fresh(&self) -> bool {
        self.checked_at.elapsed() < REVIEW_AGE
    }

    pub fn matches_snapshot(&self, snapshot: &Snapshot) -> bool {
        self.generation == snapshot.generation
            && snapshot.book.editable
            && snapshot.book.account == self.change.account
            && snapshot.book.positions.contains(&self.change.position)
    }
}

impl Bridge {
    pub fn chart_positions(&self) -> Option<(Arc<Snapshot>, bool)> {
        self.chart_position_view()
            .map(|(snapshot, fresh, ready)| (snapshot, fresh && ready))
    }

    /// Display freshness and permission to propose another write change independently.
    pub fn chart_position_view(&self) -> Option<(Arc<Snapshot>, bool, bool)> {
        let state = lock(&self.state);
        let snapshot = state.positions.snapshot.as_ref()?;
        if snapshot.generation != state.trading_generation {
            return None;
        }
        let fresh = !state.positions.stale
            && state.status.connected
            && state.status.online
            && snapshot.received.elapsed() < MAX_AGE;
        Some((
            Arc::clone(snapshot),
            fresh,
            fresh && !state.positions.awaiting_refresh,
        ))
    }

    pub fn refresh_chart_positions<'a>(
        self: &Arc<Self>,
        visible: impl Iterator<Item = &'a str>,
        notify: Notify,
    ) -> Duration {
        let estimate = {
            let mut state = lock(&self.state);
            let now = Instant::now();
            for symbol in visible {
                if let Some(last) = state.positions.visible.get_mut(symbol) {
                    *last = now;
                } else {
                    state.positions.visible.insert(symbol.to_owned(), now);
                }
            }
            if !state.settings.enabled || !state.settings.trading || !state.status.connected {
                return REFRESH;
            }
            if state.positions.reading {
                return BUSY_RETRY;
            }
            let due = state
                .positions
                .next_read
                .map_or(Duration::ZERO, |at| at.saturating_duration_since(now));
            if due.is_zero() {
                state
                    .positions
                    .visible
                    .retain(|_, at| now.duration_since(*at) < MAX_AGE);
                state.positions.reading = true;
                None
            } else {
                if state.positions.estimating
                    || state.positions.next_estimate.is_some_and(|at| at > now)
                {
                    return due.min(BUSY_RETRY);
                }
                let Some(snapshot) = &state.positions.snapshot else {
                    return due;
                };
                if state.positions.stale
                    || state.positions.awaiting_refresh
                    || snapshot.generation != state.trading_generation
                {
                    return due;
                }
                let Some((position, kind, price)) =
                    snapshot.next_estimate(&state.positions.visible)
                else {
                    return due;
                };
                let estimate = (
                    snapshot.generation,
                    snapshot.book.account.clone(),
                    position,
                    kind,
                    price,
                );
                state.positions.estimating = true;
                Some(estimate)
            }
        };
        let bridge = Arc::clone(self);
        if let Some((generation, account, position, kind, price)) = estimate {
            work_queue::submit(move || {
                bridge.read_estimate(generation, account, position, kind, price);
                notify.notify();
            });
        } else {
            work_queue::submit(move || {
                bridge.read_chart_positions();
                notify.notify();
            });
        }
        BUSY_RETRY
    }

    pub(super) fn read_chart_positions(&self) {
        let result = self.with_trade_wire(|wire, generation| {
            let book = wire.positions()?;
            let received = Instant::now();
            let mut state = lock(&self.state);
            if generation != state.trading_generation {
                return Ok(());
            }
            let estimates = state
                .positions
                .snapshot
                .as_ref()
                .filter(|old| {
                    old.generation == generation
                        && old.book.account == book.account
                        && old.book.currency == book.currency
                })
                .map_or_else(HashMap::new, |old| {
                    book.positions
                        .iter()
                        .filter(|position| state.positions.visible.contains_key(&position.symbol))
                        .flat_map(|position| {
                            [Protection::StopLoss, Protection::TakeProfit]
                                .into_iter()
                                .filter_map(move |kind| {
                                    let key = (position.ticket, kind);
                                    let estimate = old.estimates.get(&key)?;
                                    same_estimate(&estimate.position, position, kind)
                                        .then(|| (key, estimate.clone()))
                                })
                        })
                        .collect()
                });
            state.positions.snapshot = Some(Arc::new(Snapshot {
                book: Arc::new(book),
                generation,
                received,
                estimates,
            }));
            state.positions.stale = false;
            state.positions.awaiting_refresh = false;
            state.positions.next_read = Some(received + REFRESH);
            Ok(())
        });
        let mut state = lock(&self.state);
        state.positions.reading = false;
        if result.is_err() {
            let delay = if matches!(result, Err(Failure::Busy | Failure::PositionChanged)) {
                BUSY_RETRY
            } else {
                REFRESH
            };
            state.positions.next_read = Some(Instant::now() + delay);
        }
        match result {
            Ok(()) | Err(Failure::Busy) => {}
            Err(Failure::PositionChanged) => state.positions.snapshot = None,
            _ => state.positions.stale = true,
        }
    }

    fn read_estimate(
        &self,
        generation: u64,
        account: Account,
        position: Position,
        kind: Protection,
        price: Decimal,
    ) {
        let result = self.with_trade_wire(|wire, current| {
            if current != generation {
                return Err(Failure::PositionChanged);
            }
            {
                let state = lock(&self.state);
                if state.positions.reading
                    || state
                        .positions
                        .next_read
                        .is_none_or(|at| at <= Instant::now())
                {
                    return Err(Failure::Busy);
                }
            }
            wire.estimate_position_profit(&account, &position, price)
        });
        let mut state = lock(&self.state);
        let cache = &mut state.positions;
        cache.estimating = false;
        cache.next_estimate = Some(Instant::now() + BUSY_RETRY);
        if let Ok(value) = result
            && let Some(snapshot) = cache.snapshot.as_mut()
            && snapshot.generation == generation
            && snapshot.book.account == account
            && snapshot
                .book
                .positions
                .iter()
                .any(|held| same_estimate(&position, held, kind))
        {
            let snapshot = Arc::make_mut(snapshot);
            snapshot.estimates.insert(
                (position.ticket, kind),
                Estimate {
                    position,
                    value,
                    read_at: Instant::now(),
                },
            );
        }
    }

    pub fn preview_chart_position_change(
        &self,
        change: PositionChange,
        expected_generation: u64,
        store: &SharedStore,
    ) -> Result<Review, Failure> {
        if let Some(pending) = lock(store)
            .metatrader_pending()
            .map_err(|_| Failure::Journal)?
        {
            return Err(Failure::Pending(Box::new(pending)));
        }
        self.with_trade_wire(|wire, generation| {
            if generation != expected_generation {
                return Err(Failure::PositionChanged);
            }
            let checked = wire.check_position_change(&change)?;
            Ok(Review {
                change,
                checked,
                generation,
                checked_at: Instant::now(),
            })
        })
    }

    pub fn submit_chart_position_change(
        &self,
        review: Review,
        store: &SharedStore,
    ) -> Result<Report, Failure> {
        let (generation, execution) = self.with_trade_wire(|wire, generation| {
            let still_valid = || {
                let state = lock(&self.state);
                review.fresh()
                    && review.generation == generation
                    && state.trading_generation == generation
                    && !state.positions.awaiting_refresh
            };
            if !still_valid() {
                return Err(Failure::PositionChanged);
            }
            let result =
                record_position_change(wire, &review.change, review.checked, store, &still_valid);
            self.refresh_trading_after_send();
            result.map(|execution| (generation, execution))
        })?;
        let realized = execution
            .receipt
            .as_ref()
            .and_then(|receipt| self.close_amount(&review.change, receipt, generation));
        Ok(Report {
            completion: execution.completion,
            realized,
        })
    }

    pub fn submit_reviewed_close_all(
        &self,
        review: CloseAllReview,
        store: &SharedStore,
    ) -> CloseAllReport {
        let expected = review.snapshot();
        let total = expected.book.positions.len();
        let mut closed = 0;
        let mut partial = false;
        let result = self.with_trade_wire(|wire, generation| {
            let still_valid = || {
                let state = lock(&self.state);
                review.fresh()
                    && generation == expected.generation
                    && generation == state.trading_generation
                    && !state.positions.awaiting_refresh
            };
            if !still_valid() {
                return Err(Failure::PositionChanged);
            }
            let current = wire.positions()?;
            let by_ticket: HashMap<_, _> = current
                .positions
                .iter()
                .map(|position| (position.ticket, position))
                .collect();
            if !current.editable
                || current.account != expected.book.account
                || current.positions.len() != total
                || expected
                    .book
                    .positions
                    .iter()
                    .any(|position| by_ticket.get(&position.ticket) != Some(&position))
            {
                return Err(Failure::PositionChanged);
            }
            let mut attempted = false;
            let result = (|| {
                for position in &expected.book.positions {
                    if !still_valid() {
                        return Err(Failure::PositionChanged);
                    }
                    let change = PositionChange {
                        account: expected.book.account.clone(),
                        position: position.clone(),
                        action: PositionAction::Close,
                    };
                    let checked = wire.check_position_change(&change)?;
                    attempted = true;
                    let execution =
                        record_position_change(wire, &change, checked, store, &still_valid)?;
                    match execution.completion {
                        Completion::Closed => closed += 1,
                        Completion::PartialClose => {
                            partial = true;
                            break;
                        }
                        Completion::Protection => return Err(Failure::Unknown),
                    }
                }
                Ok(())
            })();
            if attempted {
                self.refresh_trading_after_send();
            }
            result
        });
        CloseAllReport {
            closed,
            total,
            partial,
            error: result.err(),
        }
    }
}

fn record_position_change(
    wire: &mut dyn Raw,
    change: &PositionChange,
    checked: Checked,
    store: &SharedStore,
    still_valid: &dyn Fn() -> bool,
) -> Result<Execution, Failure> {
    let (protection, close_ticket) = match change.action {
        PositionAction::Protection { kind, price } => (
            Some(PendingProtection {
                ticket: change.position.ticket,
                stop_loss: kind == Protection::StopLoss,
                price: price.map(|price| price.to_string()),
            }),
            None,
        ),
        PositionAction::Close => (None, Some(change.position.ticket)),
    };
    let pending = PendingOrder {
        server: change.account.server.clone(),
        account: change.account.login,
        symbol: change.position.symbol.clone(),
        buy: change.position.side == Side::Buy,
        lots: change.position.lots.to_string(),
        submitted_ms: crate::clock::now_ms(),
        protection,
        close_ticket,
        pending_entry: None,
    };
    recorded(store, pending, || {
        wire.send_position_change(change, checked, still_valid)
    })
}
