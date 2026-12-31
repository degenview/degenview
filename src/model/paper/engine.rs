//! Paper-trading execution engine: the order/fill/position state machine over
//! `PaperTradingSnapshot`. Ported from `PaperTradingEngine.swift`. Quotes arrive
//! via `process`; the engine itself never touches the network.

use std::collections::HashSet;

use crate::clock::now_ms;
use crate::model::paper::ticket::{ExitSide, misplaced_exit};
use crate::model::paper::{
    PaperAccount, PaperAccountMetrics, PaperAccountSettings, PaperClosedTrade, PaperCurrency,
    PaperFill, PaperFillPriceSource, PaperInstrument, PaperJournalEntry, PaperNote, PaperOrder,
    PaperOrderChanges, PaperOrderEvent, PaperOrderEventKind, PaperOrderRequest, PaperOrderRole,
    PaperOrderSide, PaperOrderStatus, PaperOrderType, PaperPosition, PaperPositionSide, PaperQuote,
    PaperTimeInForce, PaperTradingError, PaperTradingSnapshot,
};

pub struct PaperTradingEngine {
    snapshot: PaperTradingSnapshot,
    next_id: u64,
    quote_max_age_ms: i64,
}

/// How old a price may be and still fill an order.
pub const QUOTE_MAX_AGE_MS: i64 = 30_000;

impl PaperTradingEngine {
    pub fn new(snapshot: PaperTradingSnapshot) -> Self {
        let next_id = snapshot
            .accounts
            .iter()
            .map(|account| account.id)
            .chain(snapshot.orders.iter().map(|order| order.id))
            .chain(snapshot.fills.iter().map(|fill| fill.id))
            .chain(snapshot.order_events.iter().map(|event| event.id))
            .chain(snapshot.closed_trades.iter().map(|trade| trade.id))
            .chain(snapshot.journal.iter().map(|entry| entry.id))
            // Ids at or above the legacy limit belong to records that arrived from another Mac.
            .filter(|id| *id < crate::model::ids::LEGACY_LIMIT)
            .max()
            .map_or(1, |max| max + 1);
        Self {
            snapshot,
            next_id,
            quote_max_age_ms: QUOTE_MAX_AGE_MS,
        }
    }

    pub fn snapshot(&self) -> &PaperTradingSnapshot {
        &self.snapshot
    }

    #[cfg(test)]
    pub fn into_snapshot(self) -> PaperTradingSnapshot {
        self.snapshot
    }

    // MARK: Accounts

    pub fn create_account(
        &mut self,
        name: &str,
        currency: PaperCurrency,
        initial_balance: f64,
        settings: PaperAccountSettings,
    ) -> Result<u64, PaperTradingError> {
        if initial_balance <= 0.0 {
            return Err(PaperTradingError::InvalidQuantity(
                "Initial balance must be greater than zero.".to_owned(),
            ));
        }
        let id = self.mint();
        let account = PaperAccount {
            id,
            name: if name.is_empty() {
                "Paper Trading".to_owned()
            } else {
                name.to_owned()
            },
            base_currency: currency,
            initial_balance,
            cash_balance: initial_balance,
            realized_pnl: 0.0,
            settings,
            created_at: now_ms(),
        };
        self.snapshot.accounts.push(account);
        self.snapshot.selected_account_id = Some(id);
        self.journal(
            id,
            format!("PAPER account created with {initial_balance} {currency:?}"),
            PaperNote::AccountCreated {
                balance: initial_balance,
                currency,
            },
        );
        Ok(id)
    }

    pub fn select_account(&mut self, id: u64) -> Result<(), PaperTradingError> {
        if !self
            .snapshot
            .accounts
            .iter()
            .any(|account| account.id == id)
        {
            return Err(PaperTradingError::AccountNotFound);
        }
        self.snapshot.selected_account_id = Some(id);
        Ok(())
    }

    pub fn reset_account(
        &mut self,
        id: u64,
        currency: PaperCurrency,
        initial_balance: f64,
        settings: PaperAccountSettings,
    ) -> Result<(), PaperTradingError> {
        let index = self
            .account_index(id)
            .ok_or(PaperTradingError::AccountNotFound)?;
        if initial_balance <= 0.0 {
            return Err(PaperTradingError::InvalidQuantity(
                "Initial balance must be greater than zero.".to_owned(),
            ));
        }
        let name = self.snapshot.accounts[index].name.clone();
        self.snapshot.accounts[index] = PaperAccount {
            id,
            name,
            base_currency: currency,
            initial_balance,
            cash_balance: initial_balance,
            realized_pnl: 0.0,
            settings,
            created_at: now_ms(),
        };
        self.snapshot.orders.retain(|order| order.account_id != id);
        self.snapshot.fills.retain(|fill| fill.account_id != id);
        self.snapshot
            .positions
            .retain(|position| position.account_id != id);
        self.snapshot
            .order_events
            .retain(|event| event.account_id != id);
        self.snapshot
            .closed_trades
            .retain(|trade| trade.account_id != id);
        self.snapshot.journal.retain(|entry| entry.account_id != id);
        self.journal(
            id,
            format!("PAPER account reset to {initial_balance} {currency:?}"),
            PaperNote::AccountReset {
                balance: initial_balance,
                currency,
            },
        );
        Ok(())
    }

    pub fn delete_account(&mut self, id: u64) -> Result<(), PaperTradingError> {
        if !self
            .snapshot
            .accounts
            .iter()
            .any(|account| account.id == id)
        {
            return Err(PaperTradingError::AccountNotFound);
        }
        self.snapshot.accounts.retain(|account| account.id != id);
        self.snapshot.orders.retain(|order| order.account_id != id);
        self.snapshot.fills.retain(|fill| fill.account_id != id);
        self.snapshot
            .positions
            .retain(|position| position.account_id != id);
        self.snapshot
            .order_events
            .retain(|event| event.account_id != id);
        self.snapshot
            .closed_trades
            .retain(|trade| trade.account_id != id);
        self.snapshot.journal.retain(|entry| entry.account_id != id);
        if self.snapshot.selected_account_id == Some(id) {
            self.snapshot.selected_account_id =
                self.snapshot.accounts.first().map(|account| account.id);
        }
        Ok(())
    }

    // MARK: Orders

    pub fn submit(&mut self, request: PaperOrderRequest) -> Result<u64, PaperTradingError> {
        let request = with_typed_prices(request);
        let account = self.account(request.account_id)?;
        self.validate(&request, &account)?;
        let timestamp = now_ms();
        let id = self.mint();
        let mut order = PaperOrder {
            id,
            account_id: request.account_id,
            instrument: request.instrument.clone(),
            side: request.side,
            kind: request.kind,
            original_quantity: request.quantity,
            filled_quantity: 0.0,
            average_fill_price: None,
            limit_price: request.limit_price,
            stop_price: request.stop_price,
            time_in_force: request.time_in_force,
            status: PaperOrderStatus::PendingSubmission,
            role: PaperOrderRole::Entry,
            parent_order_id: None,
            oco_group_id: None,
            stop_triggered: false,
            reserved_margin: 0.0,
            rejection_reason: None,
            created_at: timestamp,
            updated_at: timestamp,
            take_profit: request.take_profit,
            stop_loss: request.stop_loss,
        };
        self.check_exits(&order)?;
        self.snapshot.orders.push(order.clone());
        self.event(
            order.clone(),
            PaperOrderEventKind::Placed,
            format!(
                "{} {} {} {:?} order submitted",
                side_label(request.side),
                request.quantity,
                request.instrument.written(),
                request.kind
            ),
            PaperNote::OrderSubmitted {
                side: request.side,
                quantity: request.quantity,
                symbol: request.instrument.written(),
                kind: request.kind,
            },
        );

        match self.try_accept(&mut order, &account, timestamp) {
            Ok(()) => Ok(id),
            Err(error) => {
                order.status = PaperOrderStatus::Rejected;
                order.rejection_reason = Some(error.message());
                order.updated_at = timestamp;
                self.replace(order.clone());
                self.event(
                    order,
                    PaperOrderEventKind::Rejected,
                    error.message(),
                    PaperNote::Rejected {
                        error: error.clone(),
                    },
                );
                Err(error)
            }
        }
    }

    fn try_accept(
        &mut self,
        order: &mut PaperOrder,
        account: &PaperAccount,
        timestamp: i64,
    ) -> Result<(), PaperTradingError> {
        let (margin, needed) = self.funds_needed(order, account)?;
        let available = self.available_excluding(account.id, order.id);
        if needed > available {
            return Err(PaperTradingError::InsufficientFunds {
                required: needed,
                available,
            });
        }
        order.reserved_margin = margin;
        order.status = PaperOrderStatus::Working;
        order.updated_at = timestamp;
        self.replace(order.clone());
        self.event(
            order.clone(),
            PaperOrderEventKind::Accepted,
            "PAPER order accepted".to_owned(),
            PaperNote::OrderAccepted,
        );
        self.evaluate(order.id)
    }

    pub fn cancel(&mut self, order_id: u64) -> Result<(), PaperTradingError> {
        let Some(mut order) = self
            .snapshot
            .orders
            .iter()
            .find(|order| order.id == order_id)
            .cloned()
        else {
            return Err(PaperTradingError::OrderNotFound);
        };
        if !order.status.is_working() {
            return Err(PaperTradingError::InvalidTransition);
        }
        order.status = PaperOrderStatus::PendingCancel;
        order.updated_at = now_ms();
        self.replace(order.clone());
        order.status = PaperOrderStatus::Canceled;
        order.reserved_margin = 0.0;
        self.replace(order.clone());
        self.event(
            order,
            PaperOrderEventKind::Canceled,
            "PAPER order canceled".to_owned(),
            PaperNote::OrderCanceled { expired: false },
        );
        Ok(())
    }

    pub fn modify(
        &mut self,
        order_id: u64,
        changes: PaperOrderChanges,
    ) -> Result<(), PaperTradingError> {
        let Some(mut order) = self
            .snapshot
            .orders
            .iter()
            .find(|order| order.id == order_id)
            .cloned()
        else {
            return Err(PaperTradingError::OrderNotFound);
        };
        if !order.status.is_working() {
            return Err(PaperTradingError::InvalidTransition);
        }
        // No quote since its day ended: changed now, it could fill on the last one from before.
        let now = now_ms();
        if order.day_is_over(now) {
            self.expire(order, now);
            return Err(PaperTradingError::InvalidTransition);
        }
        if let Some(quantity) = changes.quantity {
            if quantity < order.filled_quantity || quantity <= 0.0 {
                return Err(PaperTradingError::InvalidQuantity(
                    "Quantity cannot be below the already-filled quantity.".to_owned(),
                ));
            }
            validate_step(quantity, order.instrument.quantity_increment, false)?;
            // A protective order is checked for funds as one that only closes, so it may not be
            // made larger than the position it closes: the rest would open the other way with no
            // check at all.
            if order.role != PaperOrderRole::Entry
                && order
                    .instrument
                    .snap_quantity(quantity - order.filled_quantity)
                    > self.closable_quantity(&order)
            {
                return Err(PaperTradingError::InvalidQuantity(
                    "A take profit or stop loss cannot be larger than the position it closes."
                        .to_owned(),
                ));
            }
            order.original_quantity = quantity;
        }
        if let Some(price) = changes.limit_price {
            let price = order.instrument.typed_price(price);
            validate_price(price, &order.instrument)?;
            order.limit_price = Some(price);
        }
        if let Some(price) = changes.stop_price {
            let price = order.instrument.typed_price(price);
            validate_price(price, &order.instrument)?;
            order.stop_price = Some(price);
        }
        self.check_exits(&order)?;
        order.updated_at = now_ms();
        let account = self.account(order.account_id)?;
        // The same check as at submission, so a modification cannot grow an order past what the
        // account could have placed. The order's own current reservation is not held against it.
        let (margin, needed) = self.funds_needed(&order, &account)?;
        let available = self.available_excluding(account.id, order.id);
        if needed > available {
            return Err(PaperTradingError::InsufficientFunds {
                required: needed,
                available,
            });
        }
        order.reserved_margin = margin;
        self.replace(order.clone());
        self.event(
            order.clone(),
            PaperOrderEventKind::Modified,
            "PAPER order modified".to_owned(),
            PaperNote::OrderModified,
        );
        match self.evaluate(order.id) {
            Err(error @ PaperTradingError::InsufficientFunds { .. }) => {
                self.reject_working(order.id, &error);
                Err(error)
            }
            other => other,
        }
    }

    /// `process_except` with no account skipped.
    #[cfg(test)]
    pub fn process(&mut self, quote: PaperQuote) -> Result<(), PaperTradingError> {
        self.process_except(quote, &HashSet::new())
    }

    /// Feed a live quote. Only quotes that could have moved an order are persisted. The orders of
    /// the accounts in `skip` are never filled: an account that another Mac runs is only shown
    /// here, so a working order is not filled twice.
    pub fn process_except(
        &mut self,
        quote: PaperQuote,
        skip: &HashSet<u64>,
    ) -> Result<(), PaperTradingError> {
        if let Some(previous) = self.snapshot.quotes.get(&quote.instrument_key)
            && quote.timestamp < previous.timestamp
        {
            return Ok(());
        }
        let key = quote.instrument_key.clone();
        self.expire_day_orders(&key, quote.timestamp, skip);
        self.snapshot.quotes.insert(key.clone(), quote);
        let ids: Vec<u64> = {
            let mut working: Vec<&PaperOrder> = self
                .snapshot
                .orders
                .iter()
                .filter(|order| {
                    order.instrument.key == key
                        && order.status.is_working()
                        && !skip.contains(&order.account_id)
                })
                .collect();
            working.sort_by_key(|order| order.created_at);
            working.iter().map(|order| order.id).collect()
        };
        // One order's failure must not leave the rest of the quote's orders unevaluated.
        let mut first_error = None;
        for id in ids {
            match self.evaluate(id) {
                Ok(()) => {}
                Err(error @ PaperTradingError::InsufficientFunds { .. }) => {
                    // Reserved at a better price than it filled at (a gap through a stop, slippage,
                    // a commission): the order is refused, not filled into a deficit.
                    self.reject_working(id, &error);
                }
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// How much of its position `order` can close: the position's size when the order is on the
    /// other side of it, else nothing.
    fn closable_quantity(&self, order: &PaperOrder) -> f64 {
        let signed = self
            .snapshot
            .positions
            .iter()
            .find(|position| {
                position.account_id == order.account_id
                    && position.instrument.key == order.instrument.key
            })
            .map_or(0.0, |position| position.signed_quantity);
        let reduces = (signed > 0.0 && order.side == PaperOrderSide::Sell)
            || (signed < 0.0 && order.side == PaperOrderSide::Buy);
        if reduces {
            order.instrument.snap_quantity(signed.abs())
        } else {
            0.0
        }
    }

    /// Ends the day orders on `key` whose trading day is over at `now`, before the quote that
    /// comes after it can fill them.
    fn expire_day_orders(&mut self, key: &str, now: i64, skip: &HashSet<u64>) {
        let expired: Vec<PaperOrder> = self
            .snapshot
            .orders
            .iter()
            .filter(|order| {
                order.instrument.key == key
                    && order.status.is_working()
                    && !skip.contains(&order.account_id)
                    && order.day_is_over(now)
            })
            .cloned()
            .collect();
        for order in expired {
            self.expire(order, now);
        }
    }

    fn expire(&mut self, mut order: PaperOrder, now: i64) {
        order.status = PaperOrderStatus::Expired;
        order.reserved_margin = 0.0;
        order.updated_at = now;
        self.replace(order.clone());
        self.event(
            order,
            PaperOrderEventKind::Expired,
            "PAPER day order expired".to_owned(),
            PaperNote::OrderCanceled { expired: true },
        );
    }

    /// Ends a working order that can no longer be afforded, with an audit row.
    fn reject_working(&mut self, order_id: u64, error: &PaperTradingError) {
        let Some(mut order) = self
            .snapshot
            .orders
            .iter()
            .find(|order| order.id == order_id && order.status.is_working())
            .cloned()
        else {
            return;
        };
        order.status = PaperOrderStatus::Rejected;
        order.rejection_reason = Some(error.message());
        order.reserved_margin = 0.0;
        order.updated_at = now_ms();
        self.replace(order.clone());
        self.event(
            order,
            PaperOrderEventKind::Rejected,
            error.message(),
            PaperNote::Rejected {
                error: error.clone(),
            },
        );
    }

    // MARK: Retired terms

    /// Whether the account holds a working order or a position booked on terms that do not hold:
    /// a market its currency cannot book, or a point of its price valued as it is not. Only
    /// earlier builds, which priced every market in dollars and every future at one a point,
    /// left such rows.
    pub fn has_unbookable(&self, account_id: u64) -> bool {
        let Ok(account) = self.account(account_id) else {
            return false;
        };
        self.snapshot.orders.iter().any(|order| {
            order.account_id == account_id
                && order.status.is_working()
                && !bookable(&account, &order.instrument)
        }) || self.snapshot.positions.iter().any(|position| {
            position.account_id == account_id && !bookable(&account, &position.instrument)
        })
    }

    /// Cancels those orders and removes those positions at their entry price, so neither profit
    /// nor loss is booked from numbers that do not hold. Both are written to the journal. Fills,
    /// closed trades and cash booked before stay as they were.
    pub fn retire_unbookable(&mut self, account_id: u64) {
        let Ok(account) = self.account(account_id) else {
            return;
        };
        let currency = account.base_currency;
        let orders: Vec<PaperOrder> = self
            .snapshot
            .orders
            .iter()
            .filter(|order| {
                order.account_id == account_id
                    && order.status.is_working()
                    && !bookable(&account, &order.instrument)
            })
            .cloned()
            .collect();
        for mut order in orders {
            order.status = PaperOrderStatus::Canceled;
            order.reserved_margin = 0.0;
            order.updated_at = now_ms();
            self.replace(order.clone());
            let symbol = order.instrument.written();
            let quote = order.instrument.money_currency();
            let (message, note) = if account.check_currency(&order.instrument).is_err() {
                (
                    format!(
                        "PAPER order for {symbol} canceled: it is priced in {quote}, which a {} account cannot book",
                        currency.code()
                    ),
                    PaperNote::OrderRetired {
                        symbol,
                        quote,
                        currency,
                    },
                )
            } else {
                (
                    format!(
                        "PAPER order for {symbol} canceled: it was not placed at the contract's size"
                    ),
                    PaperNote::OrderResized { symbol },
                )
            };
            self.event(order, PaperOrderEventKind::Canceled, message, note);
        }
        let (retired, kept): (Vec<PaperPosition>, Vec<PaperPosition>) =
            std::mem::take(&mut self.snapshot.positions)
                .into_iter()
                .partition(|position| {
                    position.account_id == account_id && !bookable(&account, &position.instrument)
                });
        self.snapshot.positions = kept;
        for position in retired {
            let quantity = position.quantity();
            let symbol = position.instrument.written();
            let quote = position.instrument.money_currency();
            let (message, note) = if account.check_currency(&position.instrument).is_err() {
                (
                    format!(
                        "PAPER position of {quantity} {symbol} removed with no profit or loss: it is priced in {quote}, which a {} account cannot book",
                        currency.code()
                    ),
                    PaperNote::PositionRetired {
                        quantity,
                        symbol,
                        quote,
                        currency,
                    },
                )
            } else {
                (
                    format!(
                        "PAPER position of {quantity} {symbol} removed with no profit or loss: it was not opened at the contract's size"
                    ),
                    PaperNote::PositionResized { quantity, symbol },
                )
            };
            self.journal(account_id, message, note);
        }
    }

    // MARK: Metrics

    pub fn metrics(&self, account_id: u64) -> PaperAccountMetrics {
        let Some(account) = self
            .snapshot
            .accounts
            .iter()
            .find(|account| account.id == account_id)
        else {
            return PaperAccountMetrics::default();
        };
        let positions: Vec<&PaperPosition> = self
            .snapshot
            .positions
            .iter()
            .filter(|position| position.account_id == account_id)
            .collect();
        let unrealized: f64 = positions
            .iter()
            .map(|position| self.unrealized_pnl(position))
            .sum();
        let position_margin: f64 = positions
            .iter()
            .map(|position| {
                let mark = self
                    .liquidation_price(position)
                    .unwrap_or(position.average_entry_price);
                let leverage = account
                    .settings
                    .leverage
                    .leverage(position.instrument.asset_class)
                    .max(1.0);
                position.quantity() * mark * position.instrument.contract_multiplier / leverage
            })
            .sum();
        let orders_margin: f64 = self
            .snapshot
            .orders
            .iter()
            .filter(|order| order.account_id == account_id && order.status.is_working())
            .map(|order| order.reserved_margin)
            .sum();
        let equity = account.cash_balance + unrealized;
        let available = (equity - position_margin - orders_margin).max(0.0);
        PaperAccountMetrics {
            balance: account.cash_balance,
            equity,
            realized_pnl: account.realized_pnl,
            unrealized_pnl: unrealized,
            position_margin,
            orders_margin,
            available_funds: available,
            margin_buffer: if equity == 0.0 {
                0.0
            } else {
                available / equity.abs()
            },
        }
    }

    pub fn unrealized_pnl(&self, position: &PaperPosition) -> f64 {
        let Some(liquidation) = self.liquidation_price(position) else {
            return 0.0;
        };
        let difference = if position.signed_quantity >= 0.0 {
            liquidation - position.average_entry_price
        } else {
            position.average_entry_price - liquidation
        };
        difference * position.quantity() * position.instrument.point_value
    }

    // MARK: Execution

    fn evaluate(&mut self, order_id: u64) -> Result<(), PaperTradingError> {
        let Some(mut order) = self
            .snapshot
            .orders
            .iter()
            .find(|order| order.id == order_id)
            .cloned()
        else {
            return Ok(());
        };
        if !order.status.is_working() {
            return Ok(());
        }
        // An order stored on terms that no longer hold never fills, retired or not.
        if !bookable(&self.account(order.account_id)?, &order.instrument) {
            return Ok(());
        }
        let Some(quote) = self.snapshot.quotes.get(&order.instrument.key).cloned() else {
            if order.kind == PaperOrderType::Market {
                return Err(PaperTradingError::NoMarketData);
            }
            return Ok(());
        };
        if !quote.is_market_open {
            return Ok(());
        }
        if now_ms() - quote.timestamp > self.quote_max_age_ms {
            if order.kind == PaperOrderType::Market {
                return Err(PaperTradingError::StaleMarketData);
            }
            return Ok(());
        }
        let Some((executable, source)) = quote.executable_price(order.side) else {
            return Ok(());
        };

        let mut fill_price = None;
        match order.kind {
            PaperOrderType::Market => fill_price = Some(executable),
            PaperOrderType::Limit => {
                if limit_eligible(&order, executable) {
                    fill_price = Some(better_price(&order, executable));
                }
            }
            PaperOrderType::Stop => {
                if stop_eligible(&order, executable) {
                    fill_price = Some(executable);
                }
            }
            PaperOrderType::StopLimit => {
                if !order.stop_triggered && stop_eligible(&order, executable) {
                    order.stop_triggered = true;
                    order.updated_at = now_ms();
                    self.replace(order.clone());
                    self.event(
                        order.clone(),
                        PaperOrderEventKind::Modified,
                        "Stop triggered; PAPER stop-limit activated".to_owned(),
                        PaperNote::StopTriggered,
                    );
                }
                if order.stop_triggered && limit_eligible(&order, executable) {
                    fill_price = Some(better_price(&order, executable));
                }
            }
        }
        let Some(mut price) = fill_price else {
            return Ok(());
        };
        let ticks = self
            .account(order.account_id)
            .map(|account| account.settings.slippage_ticks)
            .unwrap_or(0.0);
        if ticks != 0.0 {
            price = order.instrument.slipped_price(price, order.side, ticks);
            // A limit is never filled worse than its price, whatever the slippage.
            if let Some(limit) = order.limit_price.filter(|_| {
                matches!(
                    order.kind,
                    PaperOrderType::Limit | PaperOrderType::StopLimit
                )
            }) {
                price = if order.side == PaperOrderSide::Buy {
                    price.min(limit)
                } else {
                    price.max(limit)
                };
            }
        }
        let quantity = order.remaining_quantity();
        self.fill(&mut order, quantity, price, source)
    }

    fn fill(
        &mut self,
        order: &mut PaperOrder,
        quantity: f64,
        price: f64,
        source: PaperFillPriceSource,
    ) -> Result<(), PaperTradingError> {
        if quantity <= 0.0 || !order.status.is_working() {
            return Ok(());
        }
        let account = self.account(order.account_id)?;
        self.check_fill_funds(order, &account, quantity, price)?;
        let commission = account
            .settings
            .commission
            .of(quantity, price, &order.instrument);
        let fill = PaperFill {
            id: self.mint(),
            order_id: order.id,
            account_id: order.account_id,
            instrument: order.instrument.clone(),
            side: order.side,
            quantity,
            price,
            commission,
            price_source: source,
            timestamp: now_ms(),
        };
        let prior_filled = order.filled_quantity;
        order.filled_quantity += quantity;
        order.average_fill_price = Some(
            (order.average_fill_price.unwrap_or(0.0) * prior_filled + price * quantity)
                / order.filled_quantity,
        );
        order.status = if order.remaining_quantity() == 0.0 {
            PaperOrderStatus::Filled
        } else {
            PaperOrderStatus::PartiallyFilled
        };
        order.reserved_margin = 0.0;
        order.updated_at = now_ms();
        self.replace(order.clone());
        self.snapshot.fills.push(fill.clone());

        let realized = self.apply_position(fill.clone());
        let account_index = self
            .account_index(order.account_id)
            .ok_or(PaperTradingError::AccountNotFound)?;
        self.snapshot.accounts[account_index].cash_balance += realized - commission;
        self.snapshot.accounts[account_index].realized_pnl += realized - commission;

        let kind = if order.status == PaperOrderStatus::Filled {
            PaperOrderEventKind::Filled
        } else {
            PaperOrderEventKind::PartiallyFilled
        };
        self.event(
            order.clone(),
            kind,
            format!(
                "Filled {} {} @ {} [{:?}]; commission {}",
                quantity,
                order.instrument.written(),
                price,
                source,
                commission
            ),
            PaperNote::Filled {
                quantity,
                symbol: order.instrument.written(),
                price,
                source,
                commission,
            },
        );
        if realized != 0.0 {
            self.journal(
                order.account_id,
                format!("Realized gross P&L {} before commission", realized),
                PaperNote::RealizedPnl { amount: realized },
            );
        }
        if order.status == PaperOrderStatus::Filled {
            let group = order.oco_group_id;
            self.cancel_oco_counterpart(order.id, group);
            if order.role == PaperOrderRole::Entry {
                self.create_bracket_children(order);
            }
        }
        Ok(())
    }

    /// Apply a fill to the position it touches, returning the realized gross P&L.
    fn apply_position(&mut self, fill: PaperFill) -> f64 {
        let delta = if fill.side == PaperOrderSide::Buy {
            fill.quantity
        } else {
            -fill.quantity
        };
        let Some(index) = self.snapshot.positions.iter().position(|position| {
            position.account_id == fill.account_id && position.instrument.key == fill.instrument.key
        }) else {
            self.snapshot.positions.push(PaperPosition {
                account_id: fill.account_id,
                instrument: fill.instrument.clone(),
                signed_quantity: fill.instrument.snap_quantity(delta),
                average_entry_price: fill.price,
                realized_gross_pnl: 0.0,
                commissions: fill.commission,
                opened_at: fill.timestamp,
                updated_at: fill.timestamp,
            });
            return 0.0;
        };

        let mut position = self.snapshot.positions[index].clone();
        let old_signed = position.signed_quantity;
        let same_direction =
            (old_signed >= 0.0 && delta > 0.0) || (old_signed <= 0.0 && delta < 0.0);
        if same_direction {
            let total = old_signed.abs() + delta.abs();
            position.average_entry_price = (position.average_entry_price * old_signed.abs()
                + fill.price * delta.abs())
                / total;
            position.signed_quantity = position.instrument.snap_quantity(old_signed + delta);
            position.commissions += fill.commission;
            position.updated_at = fill.timestamp;
            self.snapshot.positions[index] = position;
            return 0.0;
        }

        let closed_quantity = old_signed.abs().min(delta.abs());
        let gross = (if old_signed > 0.0 {
            fill.price - position.average_entry_price
        } else {
            position.average_entry_price - fill.price
        }) * closed_quantity
            * position.instrument.point_value;
        let allocated_entry_commission = if position.quantity() == 0.0 {
            0.0
        } else {
            position.commissions * closed_quantity / position.quantity()
        };
        let closing_commission = if fill.quantity == 0.0 {
            0.0
        } else {
            fill.commission * closed_quantity / fill.quantity
        };
        let opening_commission = fill.commission - closing_commission;
        let trade_commission = allocated_entry_commission + closing_commission;

        let trade_id = self.mint();
        self.snapshot.closed_trades.push(PaperClosedTrade {
            id: trade_id,
            account_id: fill.account_id,
            instrument: fill.instrument.clone(),
            side: if old_signed > 0.0 {
                PaperPositionSide::Long
            } else {
                PaperPositionSide::Short
            },
            entry_timestamp: position.opened_at,
            exit_timestamp: fill.timestamp,
            entry_price: position.average_entry_price,
            exit_price: fill.price,
            quantity: closed_quantity,
            gross_pnl: gross,
            commission: trade_commission,
        });

        position.realized_gross_pnl += gross;
        position.commissions -= allocated_entry_commission;
        position.signed_quantity = position.instrument.snap_quantity(old_signed + delta);
        position.updated_at = fill.timestamp;
        if position.signed_quantity == 0.0 {
            self.snapshot.positions.remove(index);
        } else if (old_signed > 0.0) != (position.signed_quantity > 0.0) {
            position.average_entry_price = fill.price;
            position.opened_at = fill.timestamp;
            position.commissions = opening_commission;
            self.snapshot.positions[index] = position;
        } else {
            self.snapshot.positions[index] = position;
        }
        self.rebalance_protection(fill.account_id, &fill.instrument.key);
        gross
    }

    fn create_bracket_children(&mut self, parent: &PaperOrder) {
        let (take_profit, stop_loss) = (parent.take_profit, parent.stop_loss);
        if take_profit.is_none() && stop_loss.is_none() {
            return;
        }
        // Protection is sized to the position the entry left, on the entry's side: an entry that
        // only reduced or reversed an existing position must not arm an exit larger than it.
        let protected = self
            .snapshot
            .positions
            .iter()
            .find(|position| {
                position.account_id == parent.account_id
                    && position.instrument.key == parent.instrument.key
            })
            .filter(|position| {
                (position.signed_quantity > 0.0) == (parent.side == PaperOrderSide::Buy)
            })
            .map_or(0.0, |position| {
                position.quantity().min(parent.filled_quantity)
            });
        if protected <= 0.0 {
            return;
        }
        let group = self.mint();
        if let Some(price) = take_profit {
            self.append_bracket_child(
                parent,
                group,
                PaperOrderType::Limit,
                price,
                PaperOrderRole::TakeProfit,
                protected,
            );
        }
        if let Some(price) = stop_loss {
            self.append_bracket_child(
                parent,
                group,
                PaperOrderType::Stop,
                price,
                PaperOrderRole::StopLoss,
                protected,
            );
        }
    }

    fn append_bracket_child(
        &mut self,
        parent: &PaperOrder,
        group: u64,
        kind: PaperOrderType,
        price: f64,
        role: PaperOrderRole,
        quantity: f64,
    ) {
        let side = if parent.side == PaperOrderSide::Buy {
            PaperOrderSide::Sell
        } else {
            PaperOrderSide::Buy
        };
        let child = PaperOrder {
            id: self.mint(),
            account_id: parent.account_id,
            instrument: parent.instrument.clone(),
            side,
            kind,
            original_quantity: quantity,
            filled_quantity: 0.0,
            average_fill_price: None,
            limit_price: (kind == PaperOrderType::Limit).then_some(price),
            stop_price: (kind == PaperOrderType::Stop).then_some(price),
            time_in_force: PaperTimeInForce::GoodTilCanceled,
            status: PaperOrderStatus::Working,
            role,
            parent_order_id: Some(parent.id),
            oco_group_id: Some(group),
            stop_triggered: false,
            reserved_margin: 0.0,
            rejection_reason: None,
            created_at: now_ms(),
            updated_at: now_ms(),
            take_profit: None,
            stop_loss: None,
        };
        self.snapshot.orders.push(child.clone());
        self.event(
            child,
            PaperOrderEventKind::Accepted,
            format!("PAPER {role:?} protection activated"),
            PaperNote::ProtectionActivated { role },
        );
    }

    fn cancel_oco_counterpart(&mut self, order_id: u64, group: Option<u64>) {
        let Some(group) = group else {
            return;
        };
        let indices: Vec<usize> = self
            .snapshot
            .orders
            .iter()
            .enumerate()
            .filter(|(_, order)| {
                order.oco_group_id == Some(group)
                    && order.id != order_id
                    && order.status.is_working()
            })
            .map(|(index, _)| index)
            .collect();
        for index in indices {
            self.snapshot.orders[index].status = PaperOrderStatus::Canceled;
            self.snapshot.orders[index].reserved_margin = 0.0;
            self.snapshot.orders[index].updated_at = now_ms();
            let order = self.snapshot.orders[index].clone();
            self.event(
                order,
                PaperOrderEventKind::Canceled,
                "PAPER OCO counterpart canceled".to_owned(),
                PaperNote::OcoCounterpartCanceled,
            );
        }
    }

    /// Keeps stops and take-profits honest after the position changed. Protection that no longer
    /// reduces the position (it was closed, or reversed so the old exit now adds to the new side)
    /// is canceled; protection larger than what is left is shrunk to it, never grown. Every
    /// change is audited. A protective order can therefore at worst close the position.
    fn rebalance_protection(&mut self, account_id: u64, instrument_key: &str) {
        let signed = self
            .snapshot
            .positions
            .iter()
            .find(|position| {
                position.account_id == account_id && position.instrument.key == instrument_key
            })
            .map_or(0.0, |position| position.signed_quantity);
        let size = signed.abs();
        let indices: Vec<usize> = self
            .snapshot
            .orders
            .iter()
            .enumerate()
            .filter(|(_, order)| {
                order.account_id == account_id
                    && order.instrument.key == instrument_key
                    && order.role != PaperOrderRole::Entry
                    && order.status.is_working()
            })
            .map(|(index, _)| index)
            .collect();
        for index in indices {
            let order = &self.snapshot.orders[index];
            let reduces = (signed > 0.0 && order.side == PaperOrderSide::Sell)
                || (signed < 0.0 && order.side == PaperOrderSide::Buy);
            if !reduces {
                let (message, note) = if size == 0.0 {
                    (
                        "PAPER protection canceled; the position is closed",
                        PaperNote::ProtectionClosed,
                    )
                } else {
                    (
                        "PAPER protection canceled; the position reversed",
                        PaperNote::ProtectionReversed,
                    )
                };
                self.snapshot.orders[index].status = PaperOrderStatus::Canceled;
                self.snapshot.orders[index].reserved_margin = 0.0;
                self.snapshot.orders[index].updated_at = now_ms();
                let order = self.snapshot.orders[index].clone();
                self.event(
                    order,
                    PaperOrderEventKind::Canceled,
                    message.to_owned(),
                    note,
                );
            } else if order.original_quantity > order.filled_quantity + size {
                self.snapshot.orders[index].original_quantity =
                    self.snapshot.orders[index].filled_quantity + size;
                self.snapshot.orders[index].updated_at = now_ms();
                let order = self.snapshot.orders[index].clone();
                self.event(
                    order,
                    PaperOrderEventKind::Modified,
                    format!("PAPER protection resized to the remaining {size}"),
                    PaperNote::ProtectionResized { size },
                );
            }
        }
    }

    // MARK: Validation / calculations

    fn validate(
        &self,
        request: &PaperOrderRequest,
        account: &PaperAccount,
    ) -> Result<(), PaperTradingError> {
        let instrument = &request.instrument;
        if !instrument.source.has_tradable_price_of(&instrument.symbol) {
            return Err(PaperTradingError::UnsupportedSymbol);
        }
        account.check_currency(&request.instrument)?;
        if request.quantity < request.instrument.minimum_quantity {
            return Err(PaperTradingError::InvalidQuantity(format!(
                "Quantity must be at least {}.",
                request.instrument.minimum_quantity
            )));
        }
        validate_step(
            request.quantity,
            request.instrument.quantity_increment,
            false,
        )?;
        match request.kind {
            PaperOrderType::Market => {}
            PaperOrderType::Limit => {
                let Some(price) = request.limit_price else {
                    return Err(PaperTradingError::InvalidPrice(
                        "A limit price is required.".to_owned(),
                    ));
                };
                validate_price(price, &request.instrument)?;
            }
            PaperOrderType::Stop => {
                let Some(price) = request.stop_price else {
                    return Err(PaperTradingError::InvalidPrice(
                        "A stop price is required.".to_owned(),
                    ));
                };
                validate_price(price, &request.instrument)?;
            }
            PaperOrderType::StopLimit => {
                let (Some(limit), Some(stop)) = (request.limit_price, request.stop_price) else {
                    return Err(PaperTradingError::InvalidPrice(
                        "Stop and limit prices are required.".to_owned(),
                    ));
                };
                validate_price(limit, &request.instrument)?;
                validate_price(stop, &request.instrument)?;
            }
        }
        if let Some(price) = request.take_profit {
            validate_price(price, &request.instrument)?;
        }
        if let Some(price) = request.stop_loss {
            validate_price(price, &request.instrument)?;
        }
        Ok(())
    }

    /// Refuses an entry whose take profit or stop loss is on the wrong side of the price it enters
    /// at: it would close the position the moment it opened.
    fn check_exits(&self, order: &PaperOrder) -> Result<(), PaperTradingError> {
        if order.role != PaperOrderRole::Entry {
            return Ok(());
        }
        for (exit, name, is_take_profit) in [
            (order.take_profit, "take profit", true),
            (order.stop_loss, "stop loss", false),
        ] {
            let Some(exit) = exit else { continue };
            // A market order with no price yet is refused for that.
            let Ok(entry) = self.reference_price(order) else {
                return Ok(());
            };
            if let Some(side) = misplaced_exit(order.side, entry, exit, is_take_profit) {
                let word = match side {
                    ExitSide::Above => "above",
                    ExitSide::Below => "below",
                };
                return Err(PaperTradingError::InvalidPrice(format!(
                    "The {name} must be {word} the entry price of {entry}."
                )));
            }
        }
        Ok(())
    }

    /// The price an entry order enters at: its limit or stop, else what the quote offers.
    fn reference_price(&self, order: &PaperOrder) -> Result<f64, PaperTradingError> {
        if matches!(
            order.kind,
            PaperOrderType::Limit | PaperOrderType::StopLimit
        ) && let Some(limit) = order.limit_price
        {
            return Ok(limit);
        }
        if order.kind == PaperOrderType::Stop
            && let Some(stop) = order.stop_price
        {
            return Ok(stop);
        }
        self.snapshot
            .quotes
            .get(&order.instrument.key)
            .and_then(|quote| quote.executable_price(order.side))
            .map(|(price, _)| price)
            .ok_or(PaperTradingError::NoMarketData)
    }

    /// How much of the open position this order may count as reducing: the position, less what
    /// older working entry orders on the same side already counted. Without that, any number of
    /// one-unit exits against a one-unit position would each reserve nothing, and the second to
    /// fill would open an unfunded short.
    fn reducible_quantity(&self, order: &PaperOrder) -> f64 {
        let claimed = self.snapshot.claimed_quantity(
            order.account_id,
            &order.instrument.key,
            order.side,
            Some(order),
        );
        (self.closable_quantity(order) - claimed).max(0.0)
    }

    fn leverage(account: &PaperAccount, instrument: &PaperInstrument) -> f64 {
        account
            .settings
            .leverage
            .leverage(instrument.asset_class)
            .max(1.0)
    }

    /// The margin an entry order reserves, and the funds it needs in all: the margin plus its
    /// commission, when it adds exposure. An order that only closes needs neither, so a fully
    /// invested account can always get out.
    fn funds_needed(
        &self,
        order: &PaperOrder,
        account: &PaperAccount,
    ) -> Result<(f64, f64), PaperTradingError> {
        if order.role != PaperOrderRole::Entry {
            return Ok((0.0, 0.0));
        }
        let price = order.instrument.funding_price(
            self.reference_price(order)?,
            order.side,
            order.kind,
            account.settings.slippage_ticks,
        );
        let increase = order
            .instrument
            .snap_quantity(order.remaining_quantity() - self.reducible_quantity(order))
            .max(0.0);
        let margin = increase * price * order.instrument.contract_multiplier
            / Self::leverage(account, &order.instrument);
        if increase == 0.0 {
            return Ok((margin, margin));
        }
        let fee =
            account
                .settings
                .commission
                .of(order.remaining_quantity(), price, &order.instrument);
        Ok((margin, margin + fee))
    }

    /// Funds free for one order: equity less position margin and every other order's reservation.
    fn available_excluding(&self, account_id: u64, order_id: u64) -> f64 {
        let metrics = self.metrics(account_id);
        let own = self
            .snapshot
            .orders
            .iter()
            .find(|order| order.id == order_id && order.status.is_working())
            .map_or(0.0, |order| order.reserved_margin);
        (metrics.equity - metrics.position_margin - (metrics.orders_margin - own)).max(0.0)
    }

    /// The last check before a fill: the order was reserved at its limit or stop, but fills at the
    /// executable price, plus slippage and commission. A fill that adds exposure the account
    /// cannot carry is refused rather than booked into a deficit.
    fn check_fill_funds(
        &self,
        order: &PaperOrder,
        account: &PaperAccount,
        quantity: f64,
        price: f64,
    ) -> Result<(), PaperTradingError> {
        if order.role != PaperOrderRole::Entry {
            return Ok(());
        }
        let increase = order
            .instrument
            .snap_quantity(quantity - self.closable_quantity(order))
            .max(0.0);
        if increase == 0.0 {
            return Ok(());
        }
        let margin = increase * price * order.instrument.contract_multiplier
            / Self::leverage(account, &order.instrument);
        let needed = margin
            + account
                .settings
                .commission
                .of(quantity, price, &order.instrument);
        let available = self.available_excluding(account.id, order.id);
        // A fill within a cent of the funds is not a deficit worth refusing over.
        if needed > available + 0.005 {
            return Err(PaperTradingError::InsufficientFunds {
                required: needed,
                available,
            });
        }
        Ok(())
    }

    fn liquidation_price(&self, position: &PaperPosition) -> Option<f64> {
        let quote = self.snapshot.quotes.get(&position.instrument.key)?;
        if position.signed_quantity >= 0.0 {
            quote.bid.or(quote.last)
        } else {
            quote.ask.or(quote.last)
        }
    }

    fn account(&self, id: u64) -> Result<PaperAccount, PaperTradingError> {
        self.snapshot
            .accounts
            .iter()
            .find(|account| account.id == id)
            .cloned()
            .ok_or(PaperTradingError::AccountNotFound)
    }

    fn account_index(&self, id: u64) -> Option<usize> {
        self.snapshot
            .accounts
            .iter()
            .position(|account| account.id == id)
    }

    fn replace(&mut self, order: PaperOrder) {
        if let Some(index) = self
            .snapshot
            .orders
            .iter()
            .position(|candidate| candidate.id == order.id)
        {
            self.snapshot.orders[index] = order;
        }
    }

    fn event(
        &mut self,
        order: PaperOrder,
        kind: PaperOrderEventKind,
        message: String,
        note: PaperNote,
    ) {
        let account_id = order.account_id;
        let event_id = self.mint();
        self.snapshot.order_events.push(PaperOrderEvent {
            id: event_id,
            order_id: order.id,
            account_id,
            kind,
            timestamp: now_ms(),
            message: message.clone(),
            note: Some(note.clone()),
            order,
        });
        self.journal(account_id, message, note);
    }

    fn journal(&mut self, account_id: u64, message: String, note: PaperNote) {
        let entry_id = self.mint();
        self.snapshot.journal.push(PaperJournalEntry {
            id: entry_id,
            account_id,
            timestamp: now_ms(),
            message,
            note: Some(note),
        });
    }

    fn mint(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

// MARK: Pure helpers

fn side_label(side: PaperOrderSide) -> &'static str {
    match side {
        PaperOrderSide::Buy => "BUY",
        PaperOrderSide::Sell => "SELL",
    }
}

/// The order with each of its prices read as its market reads a given one
/// ([`PaperInstrument::typed_price`]).
fn with_typed_prices(mut request: PaperOrderRequest) -> PaperOrderRequest {
    for price in [
        &mut request.limit_price,
        &mut request.stop_price,
        &mut request.take_profit,
        &mut request.stop_loss,
    ]
    .into_iter()
    .flatten()
    {
        *price = request.instrument.typed_price(*price);
    }
    request
}

fn validate_price(value: f64, instrument: &PaperInstrument) -> Result<(), PaperTradingError> {
    if value <= 0.0 {
        return Err(PaperTradingError::InvalidPrice(
            "Price must be greater than zero.".to_owned(),
        ));
    }
    validate_step(value, instrument.tick_size, true)
}

fn validate_step(value: f64, increment: f64, is_price: bool) -> Result<(), PaperTradingError> {
    if increment <= 0.0 {
        return Ok(());
    }
    if !crate::model::paper::ticket::is_aligned(value, increment) {
        return if is_price {
            Err(PaperTradingError::InvalidPrice(format!(
                "Price must align to tick size {increment}."
            )))
        } else {
            Err(PaperTradingError::InvalidQuantity(format!(
                "Quantity must align to increment {increment}."
            )))
        };
    }
    Ok(())
}

/// Whether an account can carry `instrument` as it is stored: in its own money, at the market's
/// point value.
fn bookable(account: &PaperAccount, instrument: &PaperInstrument) -> bool {
    account.check_currency(instrument).is_ok() && instrument.point_value_is_current()
}

fn stop_eligible(order: &PaperOrder, executable: f64) -> bool {
    order.stop_price.is_some_and(|stop| {
        if order.side == PaperOrderSide::Buy {
            executable >= stop
        } else {
            executable <= stop
        }
    })
}

fn limit_eligible(order: &PaperOrder, executable: f64) -> bool {
    order.limit_price.is_some_and(|limit| {
        if order.side == PaperOrderSide::Buy {
            executable <= limit
        } else {
            executable >= limit
        }
    })
}

fn better_price(order: &PaperOrder, executable: f64) -> f64 {
    match order.limit_price {
        Some(limit) if order.side == PaperOrderSide::Buy => executable.min(limit),
        Some(limit) => executable.max(limit),
        None => executable,
    }
}

#[cfg(test)]
mod step_tests {
    use super::*;

    #[test]
    fn a_large_price_on_a_tiny_tick_is_on_the_tick() {
        // The default crypto tick: 83,105.43 is 8.3 trillion steps, and its float noise is not a
        // fraction of a step.
        for price in [83_105.43, 118_150.99, 67_432.19] {
            assert!(validate_step(price, 0.000_000_01, true).is_ok(), "{price}");
        }
        assert!(matches!(
            validate_step(83_105.000_000_001, 0.000_000_01, true),
            Err(PaperTradingError::InvalidPrice(_))
        ));
        assert!(matches!(
            validate_step(0.0015, 0.001, false),
            Err(PaperTradingError::InvalidQuantity(_))
        ));
        assert!(validate_step(0.5, 0.000_000_01, false).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::paper::PaperCommissionConfiguration;

    fn instrument(symbol: &str) -> PaperInstrument {
        PaperInstrument::chart(symbol, symbol, degenview_market_core::DataSource::Binance)
    }

    fn quote(key: &str, last: f64) -> PaperQuote {
        PaperQuote {
            instrument_key: key.to_owned(),
            bid: Some(last - 0.5),
            ask: Some(last + 0.5),
            last: Some(last),
            timestamp: now_ms(),
            is_market_open: true,
        }
    }

    fn request(account_id: u64, kind: PaperOrderType, quantity: f64) -> PaperOrderRequest {
        PaperOrderRequest {
            account_id,
            instrument: instrument("BTCUSDT"),
            side: PaperOrderSide::Buy,
            kind,
            quantity,
            limit_price: (kind == PaperOrderType::Limit).then_some(100.0),
            stop_price: None,
            time_in_force: PaperTimeInForce::GoodTilCanceled,
            take_profit: None,
            stop_loss: None,
        }
    }

    fn engine_with_account() -> (PaperTradingEngine, u64) {
        let mut engine = PaperTradingEngine::new(PaperTradingSnapshot::default());
        let id = engine
            .create_account(
                "Test",
                PaperCurrency::Usd,
                100_000.0,
                PaperAccountSettings::default(),
            )
            .unwrap();
        (engine, id)
    }

    /// Its limit was allowed before futures had the exchange's tick, and it says which step it was
    /// placed on.
    #[test]
    fn a_future_is_priced_in_the_exchanges_tick_and_an_order_kept_from_before_in_its_own() {
        let (mut engine, account) = engine_with_account();
        let mut order = request(account, PaperOrderType::Limit, 1.0);
        order.instrument =
            PaperInstrument::chart("ES=F", "ES", degenview_market_core::DataSource::Yahoo);
        order.limit_price = Some(50.01);
        assert!(matches!(
            engine.submit(order.clone()),
            Err(PaperTradingError::InvalidPrice(_))
        ));
        order.limit_price = Some(50.25);
        assert!(engine.submit(order.clone()).is_ok());

        order.instrument.tick_size = 0.01;
        order.limit_price = Some(50.01);
        let kept = engine.submit(order).expect("the old step");
        let mut engine = PaperTradingEngine::new(engine.snapshot().clone());
        let change = |price| PaperOrderChanges {
            limit_price: Some(price),
            ..PaperOrderChanges::default()
        };
        assert!(engine.modify(kept, change(50.02)).is_ok());
        assert!(engine.modify(kept, change(50.25)).is_ok());
    }

    #[test]
    fn what_the_account_says_of_a_market_writes_its_name_not_its_id() {
        let (mut engine, account) = engine_with_account();
        let mut order = request(account, PaperOrderType::Limit, 1.0);
        order.instrument = PaperInstrument::chart(
            "eurusd",
            "EURUSD",
            degenview_market_core::DataSource::Tiingo,
        );
        engine.submit(order).unwrap();
        let said =
            engine
                .snapshot()
                .order_events
                .iter()
                .find_map(|event| match event.note.as_ref()? {
                    PaperNote::OrderSubmitted { symbol, .. } => Some(symbol.clone()),
                    _ => None,
                });
        assert_eq!(said.as_deref(), Some("EURUSD"));
    }

    #[test]
    fn a_currency_pair_is_counted_in_the_places_it_is_quoted_in() {
        let tick = |symbol, source| PaperInstrument::chart(symbol, symbol, source).tick_size;
        use degenview_market_core::DataSource::{Binance, Tiingo};
        assert_eq!(tick("eurusd", Tiingo), 0.000_01);
        assert_eq!(tick("usdjpy", Tiingo), 0.001);
        assert_eq!(tick("BTCUSDT", Binance), 0.000_000_01);
    }

    #[test]
    fn counter_ignores_ids_that_arrived_from_another_mac() {
        let (engine, _) = engine_with_account();
        let mut snapshot = engine.snapshot().clone();
        snapshot.accounts[0].id = crate::model::ids::GLOBAL_BASE | (7 << 24) | 3;
        let mut engine = PaperTradingEngine::new(snapshot);
        let local = engine
            .create_account(
                "Local",
                PaperCurrency::Usd,
                1_000.0,
                PaperAccountSettings::default(),
            )
            .unwrap();
        assert!(local < crate::model::ids::LEGACY_LIMIT, "minted {local}");
    }

    /// A price given as the app writes it (a client over MCP sends no ticket's) is its step, on a
    /// new order, its exits and a change to it; any other price off the step is refused.
    #[test]
    fn a_treasury_price_given_as_it_is_written_is_its_step() {
        let mut engine = PaperTradingEngine::new(PaperTradingSnapshot::default());
        let account = engine
            .create_account(
                "Test",
                PaperCurrency::Usd,
                1_000_000.0,
                PaperAccountSettings::default(),
            )
            .unwrap();
        let note = PaperInstrument::chart("ZN=F", "ZN", degenview_market_core::DataSource::Yahoo);
        engine.process(quote(&note.key, 112.5)).unwrap();

        // Exits, on an entry that fills at once.
        engine
            .submit(PaperOrderRequest {
                instrument: note.clone(),
                take_profit: Some(113.015_62),
                stop_loss: Some(111.015_62),
                ..request(account, PaperOrderType::Market, 1.0)
            })
            .unwrap();
        let exits: Vec<_> = working_protection(&engine)
            .iter()
            .filter_map(|o| o.limit_price.or(o.stop_price))
            .collect();
        assert_eq!(exits, [113.015_625, 111.015_625]);

        let order = PaperOrderRequest {
            instrument: note,
            limit_price: Some(112.015_62),
            ..request(account, PaperOrderType::Limit, 1.0)
        };
        let off = PaperOrderRequest {
            limit_price: Some(112.0156),
            ..order.clone()
        };
        assert!(matches!(
            engine.submit(off),
            Err(PaperTradingError::InvalidPrice(_))
        ));

        let id = engine.submit(order).unwrap();
        let limit = |engine: &PaperTradingEngine| {
            let orders = &engine.snapshot().orders;
            orders.iter().find(|o| o.id == id).unwrap().limit_price
        };
        assert_eq!(limit(&engine), Some(112.015_625));

        let change = |price| PaperOrderChanges {
            limit_price: Some(price),
            ..PaperOrderChanges::default()
        };
        assert!(engine.modify(id, change(112.0469)).is_err());
        engine.modify(id, change(112.046_87)).unwrap();
        assert_eq!(limit(&engine), Some(112.046_875));
    }

    #[test]
    fn market_order_fills_at_quote_price() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        let order_id = engine
            .submit(request(account, PaperOrderType::Market, 1.0))
            .unwrap();

        let order = engine
            .snapshot()
            .orders
            .iter()
            .find(|o| o.id == order_id)
            .unwrap();
        assert_eq!(order.status, PaperOrderStatus::Filled);
        assert_eq!(order.filled_quantity, 1.0);
        assert_eq!(order.average_fill_price, Some(100.5)); // ask, not last
        let position = engine
            .snapshot()
            .positions
            .iter()
            .find(|p| p.instrument.key == "Binance:BTCUSDT")
            .unwrap();
        assert_eq!(position.signed_quantity, 1.0);
    }

    #[test]
    fn limit_order_waits_for_a_crossing_price() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 110.0)).unwrap();
        // Buy limit at 100; executable 110.5 is above the limit → no fill.
        let order_id = engine
            .submit(request(account, PaperOrderType::Limit, 1.0))
            .unwrap();
        assert_eq!(
            engine
                .snapshot()
                .orders
                .iter()
                .find(|o| o.id == order_id)
                .unwrap()
                .status,
            PaperOrderStatus::Working
        );

        // Price drops to 99 → executable 99.5 crosses the buy limit → fills at 99.5.
        engine.process(quote("Binance:BTCUSDT", 99.0)).unwrap();
        let order = engine
            .snapshot()
            .orders
            .iter()
            .find(|o| o.id == order_id)
            .unwrap();
        assert_eq!(order.status, PaperOrderStatus::Filled);
        assert_eq!(order.average_fill_price, Some(99.5));
    }

    #[test]
    fn buy_then_sell_realizes_pnl() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine
            .submit(request(account, PaperOrderType::Market, 2.0))
            .unwrap();
        engine.process(quote("Binance:BTCUSDT", 150.0)).unwrap();
        engine
            .submit(PaperOrderRequest {
                side: PaperOrderSide::Sell,
                ..request(account, PaperOrderType::Market, 1.0)
            })
            .unwrap();

        let account = engine
            .snapshot()
            .accounts
            .iter()
            .find(|a| a.id == account)
            .unwrap();
        // Sold 1 at bid 149.5 (entry avg 100.5) → gross 49.0, no commission.
        assert!((account.realized_pnl - 49.0).abs() < 1e-9);
        let position = engine
            .snapshot()
            .positions
            .iter()
            .find(|p| p.instrument.key == "Binance:BTCUSDT")
            .unwrap();
        assert_eq!(position.signed_quantity, 1.0);
    }

    #[test]
    fn insufficient_funds_rejects_the_order() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        let result = engine.submit(request(account, PaperOrderType::Market, 10_000.0));
        assert!(matches!(
            result,
            Err(PaperTradingError::InsufficientFunds { .. })
        ));
        assert!(
            engine.snapshot().orders.is_empty()
                || engine.snapshot().orders[0].status == PaperOrderStatus::Rejected
        );
    }

    #[test]
    fn cancel_only_works_on_a_live_order() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 110.0)).unwrap();
        let order_id = engine
            .submit(request(account, PaperOrderType::Limit, 1.0))
            .unwrap();
        engine.cancel(order_id).unwrap();
        assert_eq!(
            engine
                .snapshot()
                .orders
                .iter()
                .find(|o| o.id == order_id)
                .unwrap()
                .status,
            PaperOrderStatus::Canceled
        );
        assert!(matches!(
            engine.cancel(order_id),
            Err(PaperTradingError::InvalidTransition)
        ));
    }

    #[test]
    fn market_order_without_a_quote_is_rejected() {
        let (mut engine, account) = engine_with_account();
        assert!(matches!(
            engine.submit(request(account, PaperOrderType::Market, 1.0)),
            Err(PaperTradingError::NoMarketData)
        ));
    }

    // MARK: Funds and protection

    fn find(engine: &PaperTradingEngine, id: u64) -> &PaperOrder {
        engine
            .snapshot()
            .orders
            .iter()
            .find(|order| order.id == id)
            .unwrap()
    }

    fn sell_limit(account_id: u64, quantity: f64) -> PaperOrderRequest {
        PaperOrderRequest {
            side: PaperOrderSide::Sell,
            limit_price: Some(200.0),
            ..request(account_id, PaperOrderType::Limit, quantity)
        }
    }

    fn bracketed_buy(account_id: u64, quantity: f64) -> PaperOrderRequest {
        PaperOrderRequest {
            take_profit: Some(120.0),
            stop_loss: Some(50.0),
            ..request(account_id, PaperOrderType::Market, quantity)
        }
    }

    fn working_protection(engine: &PaperTradingEngine) -> Vec<&PaperOrder> {
        engine
            .snapshot()
            .orders
            .iter()
            .filter(|order| order.role != PaperOrderRole::Entry && order.status.is_working())
            .collect()
    }

    fn small_engine(balance: f64, settings: PaperAccountSettings) -> (PaperTradingEngine, u64) {
        let mut engine = PaperTradingEngine::new(PaperTradingSnapshot::default());
        let id = engine
            .create_account("Small", PaperCurrency::Usd, balance, settings)
            .unwrap();
        (engine, id)
    }

    #[test]
    fn a_modification_cannot_grow_an_order_past_the_funds() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 110.0)).unwrap();
        let id = engine
            .submit(request(account, PaperOrderType::Limit, 1.0))
            .unwrap();
        let result = engine.modify(
            id,
            PaperOrderChanges {
                quantity: Some(2_000.0),
                ..PaperOrderChanges::default()
            },
        );
        assert!(matches!(
            result,
            Err(PaperTradingError::InsufficientFunds { .. })
        ));
        assert_eq!(find(&engine, id).original_quantity, 1.0);
        assert_eq!(find(&engine, id).reserved_margin, 100.0);
        // A modification that still fits goes through, and is not charged against itself.
        engine
            .modify(
                id,
                PaperOrderChanges {
                    quantity: Some(1_000.0),
                    ..PaperOrderChanges::default()
                },
            )
            .unwrap();
        assert_eq!(find(&engine, id).reserved_margin, 100_000.0);
    }

    #[test]
    fn exits_beyond_the_position_reserve_margin_for_the_short_they_could_open() {
        let (mut engine, account) = small_engine(1_000.0, PaperAccountSettings::default());
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine
            .submit(request(account, PaperOrderType::Market, 5.0))
            .unwrap();
        let first = engine.submit(sell_limit(account, 5.0)).unwrap();
        assert_eq!(find(&engine, first).reserved_margin, 0.0);
        // The position is already spoken for by the first exit, so a second one opens a short.
        let second = engine.submit(sell_limit(account, 5.0));
        assert!(matches!(
            second,
            Err(PaperTradingError::InsufficientFunds { .. })
        ));
    }

    #[test]
    fn overlapping_exits_on_a_funded_account_each_reserve_what_they_could_open() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine
            .submit(request(account, PaperOrderType::Market, 1.0))
            .unwrap();
        let first = engine.submit(sell_limit(account, 1.0)).unwrap();
        let second = engine.submit(sell_limit(account, 1.0)).unwrap();
        let third = engine.submit(sell_limit(account, 1.0)).unwrap();
        assert_eq!(find(&engine, first).reserved_margin, 0.0);
        assert_eq!(find(&engine, second).reserved_margin, 200.0);
        assert_eq!(find(&engine, third).reserved_margin, 200.0);
    }

    #[test]
    fn a_fill_that_gaps_past_the_reserved_price_is_refused() {
        let (mut engine, account) = small_engine(1_000.0, PaperAccountSettings::default());
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        let id = engine
            .submit(PaperOrderRequest {
                stop_price: Some(101.0),
                ..request(account, PaperOrderType::Stop, 9.0)
            })
            .unwrap();
        assert_eq!(find(&engine, id).status, PaperOrderStatus::Working);

        // The stop reserved 9 x 101; the market gaps to 200.5 and the fill would cost twice that.
        engine.process(quote("Binance:BTCUSDT", 200.0)).unwrap();
        let order = find(&engine, id);
        assert_eq!(order.status, PaperOrderStatus::Rejected);
        assert!(order.rejection_reason.is_some());
        assert!(engine.snapshot().positions.is_empty());
        assert!(
            engine
                .snapshot()
                .order_events
                .iter()
                .any(|event| event.order_id == id && event.kind == PaperOrderEventKind::Rejected)
        );
    }

    #[test]
    fn commission_counts_toward_the_funds_an_opening_order_needs() {
        let settings = PaperAccountSettings {
            commission: PaperCommissionConfiguration::FixedPerOrder { value: 50.0 },
            ..PaperAccountSettings::default()
        };
        let (mut engine, account) = small_engine(1_000.0, settings);
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        // 9.9 x 100.5 = 994.95 fits 1,000 alone; with the 50 fee it does not.
        let result = engine.submit(request(account, PaperOrderType::Market, 9.9));
        assert!(matches!(
            result,
            Err(PaperTradingError::InsufficientFunds { .. })
        ));
    }

    #[test]
    fn closing_is_never_refused_for_its_commission() {
        let settings = PaperAccountSettings {
            commission: PaperCommissionConfiguration::FixedPerOrder { value: 50.0 },
            ..PaperAccountSettings::default()
        };
        let (mut engine, account) = small_engine(1_000.0, settings);
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine
            .submit(request(account, PaperOrderType::Market, 9.0))
            .unwrap();
        engine
            .submit(PaperOrderRequest {
                side: PaperOrderSide::Sell,
                ..request(account, PaperOrderType::Market, 9.0)
            })
            .unwrap();
        assert!(engine.snapshot().positions.is_empty());
    }

    #[test]
    fn reversing_a_position_cancels_the_protection_that_would_now_add_to_it() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine.submit(bracketed_buy(account, 1.0)).unwrap();
        assert_eq!(working_protection(&engine).len(), 2);

        engine
            .submit(PaperOrderRequest {
                side: PaperOrderSide::Sell,
                ..request(account, PaperOrderType::Market, 2.0)
            })
            .unwrap();
        assert_eq!(engine.snapshot().positions[0].signed_quantity, -1.0);
        assert!(working_protection(&engine).is_empty());
        let canceled = engine
            .snapshot()
            .order_events
            .iter()
            .filter(|event| {
                event.kind == PaperOrderEventKind::Canceled && event.message.contains("reversed")
            })
            .count();
        assert_eq!(canceled, 2, "both exits are audited");
    }

    #[test]
    fn a_stop_loss_cannot_be_grown_past_the_position_it_closes() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine.submit(bracketed_buy(account, 1.0)).unwrap();
        let stop = working_protection(&engine)
            .into_iter()
            .find(|order| order.role == PaperOrderRole::StopLoss)
            .unwrap()
            .id;
        let grow = |quantity| PaperOrderChanges {
            quantity: Some(quantity),
            ..PaperOrderChanges::default()
        };
        assert!(matches!(
            engine.modify(stop, grow(10.0)),
            Err(PaperTradingError::InvalidQuantity(_))
        ));
        assert_eq!(find(&engine, stop).original_quantity, 1.0);
        engine.modify(stop, grow(0.5)).unwrap();
        assert_eq!(find(&engine, stop).original_quantity, 0.5);
    }

    #[test]
    fn a_stop_loss_can_be_given_the_size_it_has() {
        // 0.7 is 70,000,000 steps of 0.00000001, which multiply back to a hair more than 0.7.
        for quantity in [0.03, 0.35, 0.7, 0.82] {
            let (mut engine, account) = engine_with_account();
            engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
            engine.submit(bracketed_buy(account, quantity)).unwrap();
            let stop = working_protection(&engine)[1].id;
            let same = PaperOrderChanges {
                quantity: Some(quantity),
                ..PaperOrderChanges::default()
            };
            assert_eq!(engine.modify(stop, same), Ok(()), "{quantity}");
        }
    }

    #[test]
    fn an_entry_cannot_be_placed_or_moved_past_its_own_exits() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 110.0)).unwrap();
        let long = PaperOrderRequest {
            take_profit: Some(120.0),
            stop_loss: Some(90.0),
            ..request(account, PaperOrderType::Limit, 1.0)
        };
        let short = PaperOrderRequest {
            side: PaperOrderSide::Sell,
            limit_price: Some(130.0),
            take_profit: Some(120.0),
            stop_loss: Some(140.0),
            ..long.clone()
        };
        for (order, past_the_stop, still_inside) in [(long, 80.0, 95.0), (short, 150.0, 135.0)] {
            let id = engine.submit(order.clone()).unwrap();
            let to = |price| PaperOrderChanges {
                limit_price: Some(price),
                ..PaperOrderChanges::default()
            };
            assert!(matches!(
                engine.modify(id, to(past_the_stop)),
                Err(PaperTradingError::InvalidPrice(_))
            ));
            assert_eq!(find(&engine, id).limit_price, order.limit_price);
            engine.modify(id, to(still_inside)).unwrap();

            let swapped = PaperOrderRequest {
                take_profit: order.stop_loss,
                stop_loss: order.take_profit,
                ..order
            };
            assert!(matches!(
                engine.submit(swapped),
                Err(PaperTradingError::InvalidPrice(_))
            ));
        }
    }

    /// The other account may be one another Mac runs, which only that Mac changes.
    #[test]
    fn changing_an_order_whose_day_is_over_leaves_the_other_accounts_alone() {
        let (mut engine, account) = engine_with_account();
        let other = engine
            .create_account(
                "Other",
                PaperCurrency::Usd,
                100_000.0,
                PaperAccountSettings::default(),
            )
            .unwrap();
        engine.process(quote("Binance:BTCUSDT", 110.0)).unwrap();
        let [own, theirs] = [account, other].map(|account| {
            engine
                .submit(PaperOrderRequest {
                    time_in_force: PaperTimeInForce::Day,
                    ..request(account, PaperOrderType::Limit, 1.0)
                })
                .unwrap()
        });
        for order in &mut engine.snapshot.orders {
            order.created_at -= 2 * 86_400_000;
        }
        let change = PaperOrderChanges {
            limit_price: Some(99.0),
            ..PaperOrderChanges::default()
        };
        assert!(engine.modify(own, change).is_err());
        assert_eq!(find(&engine, own).status, PaperOrderStatus::Expired);
        assert_eq!(find(&engine, theirs).status, PaperOrderStatus::Working);
    }

    #[test]
    fn slippage_never_fills_a_limit_worse_than_its_price() {
        let (mut engine, account) = small_engine(
            100_000.0,
            PaperAccountSettings {
                slippage_ticks: 2.0,
                ..PaperAccountSettings::default()
            },
        );
        engine.process(quote("Binance:BTCUSDT", 110.0)).unwrap();
        engine
            .submit(request(account, PaperOrderType::Limit, 1.0))
            .unwrap();
        // The ask reaches the limit exactly.
        engine.process(quote("Binance:BTCUSDT", 99.5)).unwrap();
        assert_eq!(engine.snapshot().fills[0].price, 100.0);
    }

    #[test]
    fn fills_that_add_up_to_nothing_leave_no_position_behind() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine
            .submit(request(account, PaperOrderType::Market, 0.3))
            .unwrap();
        for _ in 0..3 {
            engine
                .submit(PaperOrderRequest {
                    side: PaperOrderSide::Sell,
                    ..request(account, PaperOrderType::Market, 0.1)
                })
                .unwrap();
        }
        // 0.3 - 0.1 - 0.1 - 0.1 is not 0 in binary floating point: the last sell closes, it
        // does not reverse into a short of 1e-17.
        assert!(engine.snapshot().positions.is_empty());
        assert_eq!(engine.snapshot().closed_trades.len(), 3);
    }

    #[test]
    fn quantities_added_up_are_held_on_the_markets_size_steps() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        for quantity in [0.1, 0.2] {
            engine
                .submit(request(account, PaperOrderType::Market, quantity))
                .unwrap();
        }
        // 0.1 + 0.2 is not 0.3 in binary floating point.
        assert_eq!(engine.snapshot().positions[0].signed_quantity, 0.3);
    }

    #[test]
    fn an_order_that_closes_what_is_left_needs_no_funds() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine
            .submit(request(account, PaperOrderType::Market, 0.3))
            .unwrap();
        let sell = |quantity, price| PaperOrderRequest {
            side: PaperOrderSide::Sell,
            limit_price: Some(price),
            ..request(account, PaperOrderType::Limit, quantity)
        };
        engine.submit(sell(0.1, 500.0)).unwrap();
        // Deep under water, so that any margin at all would be refused.
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine.snapshot.accounts[0].cash_balance = 0.0;
        // 0.3 - 0.1 is a hair under the 0.2 left to close.
        let id = engine.submit(sell(0.2, 600.0)).unwrap();
        assert_eq!(find(&engine, id).reserved_margin, 0.0);
    }

    #[test]
    fn stops_that_close_three_entries_leave_the_market_flat() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        for _ in 0..3 {
            engine.submit(bracketed_buy(account, 0.1)).unwrap();
        }
        engine.process(quote("Binance:BTCUSDT", 40.0)).unwrap();
        assert!(engine.snapshot().positions.is_empty());
        assert!(working_protection(&engine).is_empty());
    }

    #[test]
    fn a_day_order_expires_when_its_day_ends_and_never_fills() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 110.0)).unwrap();
        let id = engine
            .submit(PaperOrderRequest {
                time_in_force: PaperTimeInForce::Day,
                ..request(account, PaperOrderType::Limit, 1.0)
            })
            .unwrap();
        let created_at = find(&engine, id).created_at;
        let end = find(&engine, id).instrument.day_order_end(created_at);

        engine
            .process(PaperQuote {
                timestamp: end,
                ..quote("Binance:BTCUSDT", 99.0)
            })
            .unwrap();
        assert_eq!(find(&engine, id).status, PaperOrderStatus::Expired);
        assert_eq!(find(&engine, id).reserved_margin, 0.0);
        assert!(engine.snapshot().positions.is_empty());
        assert!(
            engine
                .snapshot()
                .order_events
                .iter()
                .any(|event| event.order_id == id && event.kind == PaperOrderEventKind::Expired)
        );
    }

    #[test]
    fn a_day_order_whose_day_is_over_cannot_be_changed_into_a_fill() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 110.0)).unwrap();
        let id = engine
            .submit(PaperOrderRequest {
                time_in_force: PaperTimeInForce::Day,
                ..request(account, PaperOrderType::Limit, 1.0)
            })
            .unwrap();
        // Placed two days ago, and no quote since.
        engine
            .snapshot
            .orders
            .iter_mut()
            .find(|order| order.id == id)
            .unwrap()
            .created_at -= 2 * 86_400_000;
        let through_the_market = PaperOrderChanges {
            limit_price: Some(120.0),
            ..PaperOrderChanges::default()
        };
        assert_eq!(
            engine.modify(id, through_the_market),
            Err(PaperTradingError::InvalidTransition)
        );
        assert_eq!(find(&engine, id).status, PaperOrderStatus::Expired);
        assert!(engine.snapshot().positions.is_empty());
    }

    #[test]
    fn an_entry_that_waits_for_its_price_arms_its_bracket_when_it_fills() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 110.0)).unwrap();
        engine
            .submit(PaperOrderRequest {
                take_profit: Some(120.0),
                stop_loss: Some(90.0),
                ..request(account, PaperOrderType::Limit, 1.0)
            })
            .unwrap();
        assert!(working_protection(&engine).is_empty());

        engine.process(quote("Binance:BTCUSDT", 99.0)).unwrap();
        assert_eq!(engine.snapshot().positions[0].signed_quantity, 1.0);
        let protection: Vec<(PaperOrderRole, Option<f64>, Option<f64>, f64)> =
            working_protection(&engine)
                .iter()
                .map(|order| {
                    (
                        order.role,
                        order.limit_price,
                        order.stop_price,
                        order.original_quantity,
                    )
                })
                .collect();
        assert_eq!(
            protection,
            [
                (PaperOrderRole::TakeProfit, Some(120.0), None, 1.0),
                (PaperOrderRole::StopLoss, None, Some(90.0), 1.0),
            ]
        );
    }

    #[test]
    fn a_take_profit_fill_audits_the_cancel_of_its_stop() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine.submit(bracketed_buy(account, 1.0)).unwrap();
        let stop = engine
            .snapshot()
            .orders
            .iter()
            .find(|order| order.role == PaperOrderRole::StopLoss)
            .unwrap()
            .id;

        engine.process(quote("Binance:BTCUSDT", 125.0)).unwrap();
        assert!(engine.snapshot().positions.is_empty());
        assert_eq!(find(&engine, stop).status, PaperOrderStatus::Canceled);
        assert!(
            engine
                .snapshot()
                .order_events
                .iter()
                .any(|event| event.order_id == stop && event.kind == PaperOrderEventKind::Canceled)
        );
    }

    #[test]
    fn a_partial_close_shrinks_protection_to_what_is_left() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine.submit(bracketed_buy(account, 2.0)).unwrap();
        engine
            .submit(PaperOrderRequest {
                side: PaperOrderSide::Sell,
                ..request(account, PaperOrderType::Market, 1.0)
            })
            .unwrap();
        let protection = working_protection(&engine);
        assert_eq!(protection.len(), 2);
        assert!(
            protection
                .iter()
                .all(|order| order.original_quantity == 1.0)
        );
    }

    #[test]
    fn an_entry_that_only_reduces_arms_no_protection() {
        let (mut engine, account) = engine_with_account();
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine
            .submit(request(account, PaperOrderType::Market, 1.0))
            .unwrap();
        engine
            .submit(PaperOrderRequest {
                side: PaperOrderSide::Sell,
                take_profit: Some(90.0),
                stop_loss: Some(150.0),
                ..request(account, PaperOrderType::Market, 1.0)
            })
            .unwrap();
        assert!(engine.snapshot().positions.is_empty());
        assert!(working_protection(&engine).is_empty());
    }
    /// The table writes each line from its note, so the note must say what the stored English
    /// sentence says: a sentence and its note that drift apart would show two different stories.
    #[test]
    fn every_line_of_the_history_has_a_note_that_says_what_the_sentence_says() {
        let (mut engine, account) = small_engine(1_000.0, PaperAccountSettings::default());
        engine.process(quote("Binance:BTCUSDT", 100.0)).unwrap();
        engine
            .submit(PaperOrderRequest {
                take_profit: Some(120.0),
                stop_loss: Some(90.0),
                ..request(account, PaperOrderType::Market, 1.0)
            })
            .unwrap();
        let resting = engine.submit(sell_limit(account, 1.0)).unwrap();
        engine.cancel(resting).unwrap();
        // Too big for the account: refused, and the refusal is a line too.
        assert!(
            engine
                .submit(request(account, PaperOrderType::Market, 500.0))
                .is_err()
        );
        // The market takes the position out through its take-profit.
        engine.process(quote("Binance:BTCUSDT", 130.0)).unwrap();

        let snapshot = engine.snapshot();
        assert!(
            snapshot.order_events.len() >= 6,
            "the scenario writes lines"
        );
        for event in &snapshot.order_events {
            let note = event.note.as_ref().expect("every event has a note");
            assert_eq!(note.text(), event.message, "{:?}", event.kind);
        }
        for entry in &snapshot.journal {
            let note = entry.note.as_ref().expect("every journal line has a note");
            assert_eq!(note.text(), entry.message);
        }
    }

    #[test]
    fn a_line_written_before_notes_existed_shows_its_sentence() {
        let old = r#"{"id":1,"account_id":1,"timestamp":5,"message":"PAPER account created with 1000 Usd"}"#;
        let entry: PaperJournalEntry = serde_json::from_str(old).expect("old rows still read");
        assert_eq!(entry.note, None);
        assert_eq!(entry.text(), "PAPER account created with 1000 Usd");
        // A new line stores its note, and an old build skips what it does not know.
        let written = serde_json::to_value(PaperJournalEntry {
            note: Some(PaperNote::OrderAccepted),
            ..entry
        })
        .unwrap();
        assert_eq!(written["note"]["note"], "order_accepted");
    }
}
