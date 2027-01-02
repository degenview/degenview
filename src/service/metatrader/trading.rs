//! Manually reviewed market orders through the existing terminal connection.

use super::{Bridge, Raw, positions::Account};
use crate::store::{SharedStore, metatrader::PendingOrder};
use degenview_brokers::{Decimal, Side};
use degenview_market_core::lock::lock;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct Order {
    pub symbol: String,
    pub side: Side,
    pub lots: Decimal,
}

pub struct Preview {
    pub(super) order: Order,
    pub(super) server: String,
    pub(super) account: i64,
    pub(super) demo: bool,
    pub(super) price: f64,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(super) execution: u32,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(super) filling: u32,
    generation: u64,
    checked_at: Instant,
}

#[derive(Debug)]
pub enum Failure {
    Unavailable,
    Busy,
    #[cfg_attr(not(windows), allow(dead_code))]
    Permission,
    Expired,
    PositionChanged,
    #[cfg_attr(not(windows), allow(dead_code))]
    CloseWorking,
    #[cfg_attr(not(windows), allow(dead_code))]
    InvalidProtection,
    #[cfg_attr(not(windows), allow(dead_code))]
    InvalidPending,
    #[cfg_attr(not(windows), allow(dead_code))]
    Volume,
    #[cfg_attr(not(windows), allow(dead_code))]
    Terminal(String),
    #[cfg_attr(not(windows), allow(dead_code))]
    Rejected(String),
    Unknown,
    Journal,
    Pending(Box<PendingOrder>),
}

pub struct Receipt {
    pub code: u32,
    pub order: u64,
    pub deal: u64,
    pub volume: f64,
    pub comment: String,
}

impl Preview {
    #[cfg(any(windows, test))]
    pub(super) fn new(
        order: Order,
        server: String,
        account: i64,
        demo: bool,
        price: f64,
        execution: u32,
        filling: u32,
    ) -> Self {
        Self {
            order,
            server,
            account,
            demo,
            price,
            execution,
            filling,
            generation: 0,
            checked_at: Instant::now(),
        }
    }

    pub fn fresh(&self) -> bool {
        self.checked_at.elapsed() < Duration::from_secs(30)
    }

    pub fn order(&self) -> &Order {
        &self.order
    }

    pub fn account(&self) -> (&str, i64, bool) {
        (&self.server, self.account, self.demo)
    }

    pub fn price(&self) -> f64 {
        self.price
    }
}

impl Bridge {
    pub fn chart_trading_enabled(&self) -> bool {
        let state = lock(&self.state);
        cfg!(windows) && state.settings.enabled && state.settings.trading
    }

    pub fn chart_trade_quote(&self, symbol: &str) -> Option<(f64, f64)> {
        let state = lock(&self.state);
        let &(read_at, bid, ask) = state.trade_quotes.get(symbol)?;
        (state.status.connected
            && state.status.online
            && read_at.elapsed() < Duration::from_secs(10))
        .then_some((bid, ask))
    }

    pub fn preview_market_order(
        &self,
        order: Order,
        account: &Account,
        expected_generation: u64,
        store: &SharedStore,
    ) -> Result<Preview, Failure> {
        if let Some(pending) = lock(store)
            .metatrader_pending()
            .map_err(|_| Failure::Journal)?
        {
            return Err(Failure::Pending(Box::new(pending)));
        }
        self.with_trade_wire(|wire, generation| {
            if generation != expected_generation {
                return Err(Failure::Expired);
            }
            let mut preview = wire.check_trade(&order)?;
            if preview.account() != (account.server.as_str(), account.login, account.mode == 0) {
                return Err(Failure::Expired);
            }
            preview.generation = generation;
            Ok(preview)
        })
    }

    pub fn submit_reviewed_market_order(
        &self,
        review: Preview,
        store: &SharedStore,
    ) -> Result<Receipt, Failure> {
        self.with_trade_wire(|wire, generation| {
            let still_valid = || {
                let state = lock(&self.state);
                review.fresh()
                    && review.generation == generation
                    && generation == state.trading_generation
                    && !state.positions.awaiting_refresh
            };
            if !still_valid() {
                return Err(Failure::Expired);
            }
            let pending = PendingOrder {
                server: review.server.clone(),
                account: review.account,
                symbol: review.order.symbol.clone(),
                buy: review.order.side == Side::Buy,
                lots: review.order.lots.to_string(),
                submitted_ms: crate::clock::now_ms(),
                protection: None,
                close_ticket: None,
                pending_entry: None,
            };
            let result = recorded(store, pending, || wire.send_trade(&review, &still_valid));
            self.refresh_trading_after_send();
            result
        })
    }

    pub fn acknowledge_market_order(
        &self,
        store: &SharedStore,
        pending: &PendingOrder,
    ) -> Result<(), Failure> {
        let _wire = self.wire.try_lock().map_err(|_| Failure::Busy)?;
        clear_pending(store, pending)
    }

    // A write never goes through the market-data retry loop. A busy terminal takes no queued order.
    pub(super) fn with_trade_wire<T>(
        &self,
        operation: impl FnOnce(&mut dyn Raw, u64) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let mut wire = self.wire.try_lock().map_err(|_| Failure::Busy)?;
        let generation = {
            let state = lock(&self.state);
            if !state.settings.enabled || !state.settings.trading || state.redial {
                return Err(Failure::Unavailable);
            }
            state.trading_generation
        };
        let result = operation(wire.as_deref_mut().ok_or(Failure::Unavailable)?, generation);
        if matches!(result, Err(Failure::Unknown | Failure::Terminal(_))) {
            *wire = None;
            lock(&self.state).status.connected = false;
        }
        result
    }

    pub(super) fn refresh_trading_after_send(&self) {
        let mut state = lock(&self.state);
        state.history.next = None;
        state.positions.next_read = None;
        state.positions.awaiting_refresh = true;
    }
}

pub(super) fn recorded<T>(
    store: &SharedStore,
    pending: PendingOrder,
    send: impl FnOnce() -> Result<T, Failure>,
) -> Result<T, Failure> {
    {
        let store = lock(store);
        let existing = store
            .in_transaction(|| {
                let existing = store.metatrader_pending()?;
                if existing.is_none() {
                    store.set_metatrader_pending(Some(&pending))?;
                }
                Ok::<_, rusqlite::Error>(existing)
            })
            .map_err(|_| Failure::Journal)?;
        if let Some(existing) = existing {
            return Err(Failure::Pending(Box::new(existing)));
        }
    }
    let result = send();
    if !matches!(result, Err(Failure::Unknown)) {
        clear_pending(store, &pending)?;
    }
    result
}

fn clear_pending(store: &SharedStore, pending: &PendingOrder) -> Result<(), Failure> {
    let store = lock(store);
    store
        .in_transaction(|| {
            if store.metatrader_pending()?.as_ref() == Some(pending) {
                store.set_metatrader_pending(None)?;
            }
            Ok::<_, rusqlite::Error>(())
        })
        .map_err(|_| Failure::Journal)
}
