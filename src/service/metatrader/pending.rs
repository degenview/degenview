//! Reviewed changes to resting orders in the local MetaTrader terminal.

use super::{
    Bridge,
    positions::{Account, Snapshot},
    trading::{Failure, recorded},
};
use crate::model::metatrader::{PendingAction, PendingAmendment, Protection};
use crate::store::{
    SharedStore,
    metatrader::{PendingEntry, PendingOrder, PendingProtection},
};
use degenview_brokers::Side;
use degenview_market_core::lock::lock;
use std::time::{Duration, Instant};

pub struct Change {
    pub account: Account,
    pub action: PendingAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terms {
    pub time: u32,
}

pub struct Review {
    pub change: Change,
    pub terms: Terms,
    generation: u64,
    checked: Instant,
}

impl Review {
    fn fresh(&self) -> bool {
        self.checked.elapsed() < Duration::from_secs(30)
    }

    pub fn valid_on(&self, snapshot: &Snapshot) -> bool {
        self.fresh()
            && self.generation == snapshot.generation
            && self.change.account == snapshot.book.account
            && snapshot.book.editable
            && snapshot.book.orders.as_ref().is_some_and(|orders| {
                self.change
                    .action
                    .target()
                    .is_none_or(|target| orders.contains(target))
            })
    }
}

impl Bridge {
    pub fn preview_chart_pending(
        &self,
        change: Change,
        generation: u64,
        store: &SharedStore,
    ) -> Result<Review, Failure> {
        if let Some(pending) = lock(store)
            .metatrader_pending()
            .map_err(|_| Failure::Journal)?
        {
            return Err(Failure::Pending(Box::new(pending)));
        }
        self.with_trade_wire(|wire, current| {
            if current != generation {
                return Err(Failure::PositionChanged);
            }
            let terms = wire.check_pending(&change)?;
            Ok(Review {
                change,
                terms,
                generation,
                checked: Instant::now(),
            })
        })
    }

    pub fn submit_chart_pending(&self, review: Review, store: &SharedStore) -> Result<(), Failure> {
        self.with_trade_wire(|wire, generation| {
            let still_valid = || {
                let state = lock(&self.state);
                review.fresh()
                    && generation == review.generation
                    && generation == state.trading_generation
                    && !state.positions.awaiting_refresh
            };
            if !still_valid() {
                return Err(Failure::PositionChanged);
            }
            let action = &review.change.action;
            let draft = action.requested();
            let record = PendingOrder {
                server: review.change.account.server.clone(),
                account: review.change.account.login,
                symbol: draft.symbol.clone(),
                buy: draft.kind.side() == Side::Buy,
                lots: draft.lots.to_string(),
                submitted_ms: crate::clock::now_ms(),
                close_ticket: None,
                protection: match action {
                    PendingAction::Amend {
                        order,
                        edit: PendingAmendment::Level(kind, price),
                    } => Some(PendingProtection {
                        ticket: order.ticket,
                        stop_loss: *kind == Protection::StopLoss,
                        price: price.map(|value| value.to_string()),
                    }),
                    _ => None,
                },
                pending_entry: Some(PendingEntry {
                    ticket: action.target().map(|order| order.ticket),
                    price: draft.price.to_string(),
                    cancel: matches!(action, PendingAction::Cancel(_)),
                    sl: draft.sl.map(|price| price.to_string()),
                    tp: draft.tp.map(|price| price.to_string()),
                }),
            };
            let result = recorded(store, record, || {
                wire.send_pending(&review.change, review.terms, &still_valid)
            });
            self.refresh_trading_after_send();
            result
        })
    }
}
