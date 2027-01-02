//! The running terminal, over its local pipe. The market-data methods read only. The trading
//! methods check and submit explicitly reviewed tickets to the already signed-in account.

use super::history::{Deal, DealBook, Entry};
use super::pending::{Change, Terms};
use super::positions::{Account, Checked, Completion, Execution, PositionChange, Positions};
use super::trading::{Failure, Order, Preview, Receipt};
use super::{Fault, Raw, RawBar, RawSymbol, RawTick};
use crate::model::metatrader::{
    AccountCurrency, ExecutionPoint, PendingAction, PendingAmendment, PendingDraft, PendingKind,
    Position, PositionAction, Protection, WorkingOrder,
};
use degenview_brokers::{Decimal, Side};
use degenview_market_core::{TimeUnit, Timeframe};
use metatrader5::client::{Client, ClientError};
use metatrader5::constants::{
    OrderFilling, OrderTime, OrderType, Timeframe as Period, TradeAction,
};
use metatrader5::pipe::PipeTransport;
use metatrader5::structs::{
    AccountInfo, SymbolInfo, TerminalInfo, TradeDeal, TradeOrder, TradePosition,
};
use metatrader5::terminals::find_running_terminals;
use metatrader5::trade::TradeRequest;
use metatrader5::types::MqlRates;
use std::time::Duration;

/// The longest the terminal is waited for, connecting or answering. Asked for history it does not
/// hold, it downloads it before answering, and answers nothing else meanwhile: decades of weekly
/// bars took a minute and a half. Giving up sooner frees nothing and loses the answer.
const ANSWER_WITHIN: Duration = Duration::from_secs(180);
/// Windows' `ERROR_SEM_TIMEOUT`: the wait for a pipe the terminal is too busy to take ran out.
const PIPE_STAYED_BUSY: i32 = 121;

struct Mt5(Client<PipeTransport>);

pub fn running() -> bool {
    find_running_terminals().is_ok_and(|running| !running.is_empty())
}

/// Connects to the running terminal at `path`, or to the only one when `path` is empty. The pipe's
/// server is checked to be that terminal, run by this user.
pub fn connect(path: &str) -> Result<Box<dyn Raw>, Fault> {
    let running = find_running_terminals().map_err(|error| Fault::Failed(error.to_string()))?;
    let chosen = if path.is_empty() {
        match running.as_slice() {
            [] => return Err(Fault::NotRunning),
            [only] => only,
            several => {
                let paths = several.iter().map(|one| one.exe_path.clone()).collect();
                return Err(Fault::Several(paths));
            }
        }
    } else {
        running
            .iter()
            .find(|one| one.exe_path.eq_ignore_ascii_case(path))
            .ok_or(Fault::NotRunning)?
    };
    let mut client = Client::connect_to_terminal(&chosen.exe_path, ANSWER_WITHIN).map_err(
        |error| match error {
            // A terminal that has started opens its pipe only once it has loaded.
            ClientError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Fault::NotReady
            }
            other => said(other),
        },
    )?;
    client.handshake().map_err(said)?;
    Ok(Box::new(Mt5(client)))
}

fn said(error: ClientError) -> Fault {
    match &error {
        ClientError::Io(io)
            if io.kind() == std::io::ErrorKind::TimedOut
                || io.raw_os_error() == Some(PIPE_STAYED_BUSY) =>
        {
            Fault::Busy
        }
        _ => Fault::Failed(error.to_string()),
    }
}

/// `answer`, with `otherwise` in place of a refusal: the pipe is fine, the question had no answer.
fn unless_refused<T>(answer: Result<T, ClientError>, otherwise: T) -> Result<T, Fault> {
    match answer {
        Ok(answer) => Ok(answer),
        Err(ClientError::Refused { .. }) => Ok(otherwise),
        Err(error) => Err(said(error)),
    }
}

/// The terminal's period of a length it serves itself (`DataSource::MetaTrader.natives`).
fn period(length: Timeframe) -> Result<Period, Fault> {
    let count = length.count();
    Ok(match (length.unit(), count) {
        (TimeUnit::Minute, 1) => Period::M1,
        (TimeUnit::Minute, 2) => Period::M2,
        (TimeUnit::Minute, 3) => Period::M3,
        (TimeUnit::Minute, 4) => Period::M4,
        (TimeUnit::Minute, 5) => Period::M5,
        (TimeUnit::Minute, 6) => Period::M6,
        (TimeUnit::Minute, 10) => Period::M10,
        (TimeUnit::Minute, 12) => Period::M12,
        (TimeUnit::Minute, 15) => Period::M15,
        (TimeUnit::Minute, 20) => Period::M20,
        (TimeUnit::Minute, 30) => Period::M30,
        (TimeUnit::Hour, 1) => Period::H1,
        (TimeUnit::Hour, 2) => Period::H2,
        (TimeUnit::Hour, 3) => Period::H3,
        (TimeUnit::Hour, 4) => Period::H4,
        (TimeUnit::Hour, 6) => Period::H6,
        (TimeUnit::Hour, 8) => Period::H8,
        (TimeUnit::Hour, 12) => Period::H12,
        (TimeUnit::Day, 1) => Period::D1,
        (TimeUnit::Week, 1) => Period::W1,
        (TimeUnit::Month, 1) => Period::Mn1,
        _ => return Err(Fault::Failed(format!("MetaTrader has no {length} bars"))),
    })
}

fn bars(rates: Result<Vec<MqlRates>, ClientError>) -> Result<Vec<RawBar>, Fault> {
    Ok(unless_refused(rates, Vec::new())?
        .into_iter()
        .map(|rate| RawBar {
            time: rate.time,
            open: rate.open,
            high: rate.high,
            low: rate.low,
            close: rate.close,
            tick_volume: rate.tick_volume,
            real_volume: rate.real_volume,
        })
        .collect())
}

/// The most bars one question asks for.
fn capped(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX).min(100_000)
}

impl Raw for Mt5 {
    fn check_pending(&mut self, change: &Change) -> Result<Terms, Failure> {
        let request = self.pending_request(change)?;
        self.check_request(&request)?;
        Ok(Terms {
            time: request.type_time as u32,
        })
    }

    fn send_pending(
        &mut self,
        change: &Change,
        terms: Terms,
        still_valid: &dyn Fn() -> bool,
    ) -> Result<(), Failure> {
        let request = self.pending_request(change)?;
        if request.type_time as u32 != terms.time {
            return Err(Failure::PositionChanged);
        }
        self.check_request(&request)?;
        self.check_pending_target(change)?;
        if !still_valid() {
            return Err(Failure::PositionChanged);
        }
        let receipt = self.submit_request(&request)?;
        match (&change.action, receipt.code) {
            (PendingAction::Place(_), 10008 | 10009) if receipt.order != 0 => Ok(()),
            (PendingAction::Amend { .. } | PendingAction::Cancel(_), 10009) => Ok(()),
            (_, 10008..=10010) => Err(Failure::Unknown),
            (_, code) => Err(Failure::Rejected(format!("{} ({code})", receipt.comment))),
        }
    }

    fn positions(&mut self) -> Result<Positions, Failure> {
        let terminal = self.0.terminal_info().map_err(trade_error)?;
        if !terminal.connected {
            return Err(Failure::Unavailable);
        }
        let account = self.0.account_info().map_err(trade_error)?;
        let binding = account_binding(&account);
        let mut floating = std::collections::HashMap::new();
        let positions = self
            .0
            .positions_get()
            .map_err(trade_error)?
            .into_iter()
            .filter_map(|raw| {
                let profit = decimal(raw.profit);
                let position = open_position(raw)?;
                if let Some(profit) = profit {
                    floating.insert(position.ticket, profit);
                }
                Some(position)
            })
            .collect();
        let orders = self.working_orders()?;
        let after = self.0.account_info().map_err(trade_error)?;
        if binding != account_binding(&after) {
            return Err(Failure::PositionChanged);
        }
        Ok(Positions {
            account: binding,
            editable: trade_allowed(&terminal, &account) && trade_allowed(&terminal, &after),
            positions,
            currency: AccountCurrency {
                code: account.currency,
                digits: account.currency_digits,
            },
            totals: crate::model::metatrader::AccountTotals {
                balance: decimal(after.balance),
                equity: decimal(after.equity),
                floating: decimal(after.profit),
            },
            floating,
            orders,
        })
    }

    fn estimate_position_profit(
        &mut self,
        expected: &Account,
        position: &Position,
        level: Decimal,
    ) -> Result<Option<Decimal>, Failure> {
        let number = |value: Decimal| value.to_string().parse::<f64>().ok();
        let (Some(lots), Some(entry), Some(level)) =
            (number(position.lots), number(position.entry), number(level))
        else {
            return Ok(None);
        };
        let side = if position.side == Side::Buy {
            OrderType::Buy
        } else {
            OrderType::Sell
        };
        let value = match self
            .0
            .order_calc_profit(side, &position.symbol, lots, entry, level)
        {
            Ok(amount) => decimal(amount),
            Err(ClientError::Refused { .. } | ClientError::PayloadSize { .. }) => None,
            Err(error) => return Err(trade_error(error)),
        };
        if account_binding(&self.0.account_info().map_err(trade_error)?) != *expected {
            return Err(Failure::PositionChanged);
        }
        Ok(value)
    }

    fn check_position_change(&mut self, change: &PositionChange) -> Result<Checked, Failure> {
        let (request, checked) = self.position_request(change, None)?;
        self.check_request(&request)?;
        Ok(checked)
    }

    fn send_position_change(
        &mut self,
        change: &PositionChange,
        reviewed: Checked,
        still_valid: &dyn Fn() -> bool,
    ) -> Result<Execution, Failure> {
        let (request, _) = self.position_request(change, Some(reviewed))?;
        self.check_request(&request)?;
        self.ensure_position(change)?;
        if !still_valid() {
            return Err(Failure::PositionChanged);
        }
        let receipt = self.submit_request(&request)?;
        let completion = position_completion(reviewed, &receipt)?;
        Ok(Execution {
            receipt: (completion != Completion::Protection).then_some(receipt),
            completion,
        })
    }

    fn deals(&mut self, from: i64, to: i64) -> Result<DealBook, Failure> {
        let account = self.0.account_info().map_err(trade_error)?;
        let deals = self.0.history_deals(from, to).map_err(|error| {
            if matches!(error, ClientError::Refused { .. }) {
                Failure::Unavailable
            } else {
                trade_error(error)
            }
        })?;
        let identity = account_binding(&account);
        if account_binding(&self.0.account_info().map_err(trade_error)?) != identity {
            return Err(Failure::PositionChanged);
        }
        Ok(DealBook {
            account: identity,
            currency: AccountCurrency {
                code: account.currency,
                digits: account.currency_digits,
            },
            deals: deals.into_iter().filter_map(execution_deal).collect(),
        })
    }

    fn check_trade(&mut self, order: &Order) -> Result<Preview, Failure> {
        let account = self.trading_account()?;
        let (symbol, volume, filling) = self.trade_rules(order)?;
        let tick = self
            .0
            .symbol_info_tick(&order.symbol)
            .map_err(trade_error)?;
        let price = match order.side {
            Side::Buy => tick.ask,
            Side::Sell => tick.bid,
        };
        if !price.is_finite() || price <= 0.0 || tick.time <= 0 {
            return Err(Failure::Unavailable);
        }
        let request = market_request(order, volume, price, symbol.trade_exemode, filling);
        self.check_request(&request)?;
        Ok(Preview::new(
            order.clone(),
            account.server,
            account.login,
            account.trade_mode == 0,
            price,
            symbol.trade_exemode,
            filling as u32,
        ))
    }

    fn send_trade(
        &mut self,
        review: &Preview,
        still_valid: &dyn Fn() -> bool,
    ) -> Result<Receipt, Failure> {
        let (symbol, volume, filling) = self.trade_rules(&review.order)?;
        if symbol.trade_exemode != review.execution || filling as u32 != review.filling {
            return Err(Failure::Expired);
        }
        let request = market_request(
            &review.order,
            volume,
            review.price,
            review.execution,
            filling,
        );
        self.check_request(&request)?;
        let account = self.trading_account()?;
        if account.login != review.account
            || account.server != review.server
            || (account.trade_mode == 0) != review.demo
            || !still_valid()
        {
            return Err(Failure::Expired);
        }
        self.submit_request(&request)
    }
    fn online(&mut self) -> Result<bool, Fault> {
        Ok(self.0.terminal_info().map_err(said)?.connected)
    }

    fn server(&mut self) -> Result<String, Fault> {
        // Only the server's name is taken: the account's number, owner and balance are not read
        // out of the answer.
        Ok(self.0.account_info().map_err(said)?.server)
    }

    fn symbols(&mut self) -> Result<Vec<RawSymbol>, Fault> {
        Ok(self
            .0
            .symbols_get()
            .map_err(said)?
            .into_iter()
            .map(|symbol| RawSymbol {
                tick_size: if symbol.trade_tick_size > 0.0 {
                    symbol.trade_tick_size
                } else {
                    symbol.point
                },
                point: symbol.point,
                name: symbol.name,
                description: symbol.description,
                path: symbol.path,
                base: symbol.currency_base,
                currency: symbol.currency_profit,
                digits: symbol.digits,
                visible: symbol.visible,
            })
            .collect())
    }

    fn select(&mut self, name: &str) -> Result<bool, Fault> {
        unless_refused(self.0.symbol_select(name, true).map(|()| true), false)
    }

    fn tick(&mut self, name: &str) -> Result<Option<RawTick>, Fault> {
        let tick = unless_refused(self.0.symbol_info_tick(name).map(Some), None)?;
        Ok(tick
            .filter(|tick| tick.time > 0)
            .map(|tick| RawTick {
                time: tick.time,
                // Exchange instruments have a last trade; currencies only quotes.
                price: if tick.last > 0.0 { tick.last } else { tick.bid },
                bid: tick.bid,
                ask: tick.ask,
            })
            .filter(|tick| tick.price > 0.0))
    }

    fn newest(
        &mut self,
        name: &str,
        length: Timeframe,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        let period = period(length)?;
        bars(self.0.copy_rates_from_pos(name, period, 0, capped(count)))
    }

    fn up_to(
        &mut self,
        name: &str,
        length: Timeframe,
        time: i64,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        let period = period(length)?;
        bars(self.0.copy_rates_from(name, period, time, capped(count)))
    }
}

fn trade_error(error: ClientError) -> Failure {
    Failure::Terminal(error.to_string())
}

fn account_binding(account: &AccountInfo) -> Account {
    Account {
        server: account.server.clone(),
        login: account.login,
        mode: account.trade_mode,
    }
}

fn trade_allowed(terminal: &TerminalInfo, account: &AccountInfo) -> bool {
    terminal.connected
        && !terminal.tradeapi_disabled
        && terminal.trade_allowed
        && account.trade_allowed
        && account.trade_expert
        && account.login > 0
        && !account.server.is_empty()
}

fn decimal(value: f64) -> Option<Decimal> {
    value.to_string().parse().ok()
}

fn execution_deal(raw: TradeDeal) -> Option<Deal> {
    let side = match raw.deal_type {
        0 => Side::Buy,
        1 => Side::Sell,
        _ => return None,
    };
    let entry = match raw.entry {
        0 => Entry::Open,
        1 | 3 => Entry::Close,
        2 => Entry::Reverse,
        _ => return None,
    };
    let volume = decimal(raw.volume)?;
    let time_ms = if raw.time_msc > 0 {
        raw.time_msc
    } else {
        raw.time.checked_mul(1_000)?
    };
    if raw.ticket == 0
        || raw.position_id == 0
        || raw.symbol.is_empty()
        || time_ms <= 0
        || volume <= Decimal::ZERO
        || !raw.price.is_finite()
    {
        return None;
    }
    let net = [raw.profit, raw.commission, raw.swap, raw.fee]
        .into_iter()
        .try_fold(Decimal::ZERO, |sum, component| {
            sum.checked_add(decimal(component)?)
        });
    Some(Deal {
        ticket: raw.ticket,
        order: raw.order,
        position: raw.position_id,
        symbol: raw.symbol,
        point: ExecutionPoint {
            time_ms,
            price: raw.price,
            side,
        },
        volume,
        entry,
        net,
    })
}

fn pending_kind(native: u32) -> Option<PendingKind> {
    match OrderType::from_u32(native)? {
        OrderType::BuyLimit => Some(PendingKind::BuyLimit),
        OrderType::SellLimit => Some(PendingKind::SellLimit),
        OrderType::BuyStop => Some(PendingKind::BuyStop),
        OrderType::SellStop => Some(PendingKind::SellStop),
        _ => None,
    }
}

fn native_pending(kind: PendingKind) -> OrderType {
    match kind {
        PendingKind::BuyLimit => OrderType::BuyLimit,
        PendingKind::SellLimit => OrderType::SellLimit,
        PendingKind::BuyStop => OrderType::BuyStop,
        PendingKind::SellStop => OrderType::SellStop,
    }
}

fn working_order(raw: TradeOrder) -> Option<WorkingOrder> {
    Some(WorkingOrder {
        ticket: raw.ticket,
        time: raw.type_time,
        expiration: raw.time_expiration,
        state: raw.state,
        draft: PendingDraft {
            symbol: raw.symbol,
            kind: pending_kind(raw.order_type)?,
            lots: decimal(raw.volume_current)?,
            price: decimal(raw.price_open)?,
            sl: optional_level(raw.sl)?,
            tp: optional_level(raw.tp)?,
        },
    })
}

fn optional_level(value: f64) -> Option<Option<Decimal>> {
    if value == 0.0 {
        Some(None)
    } else {
        decimal(value).map(Some)
    }
}

fn open_position(raw: TradePosition) -> Option<Position> {
    let side = match raw.position_type {
        0 => Side::Buy,
        1 => Side::Sell,
        _ => return None,
    };
    Some(Position {
        ticket: raw.ticket,
        identifier: raw.identifier,
        symbol: raw.symbol,
        side,
        lots: decimal(raw.volume)?,
        entry: decimal(raw.price_open)?,
        sl: optional_level(raw.sl)?,
        tp: optional_level(raw.tp)?,
    })
}

fn protection_price(
    position: &Position,
    kind: Protection,
    price: Option<Decimal>,
    quote: Decimal,
    step: Decimal,
    minimum: Decimal,
    freeze: Decimal,
) -> Result<(), Failure> {
    let below = matches!(
        (position.side, kind),
        (Side::Buy, Protection::StopLoss) | (Side::Sell, Protection::TakeProfit)
    );
    let old = position.level(kind);
    let frozen = old.is_some_and(|price| freeze > Decimal::ZERO && (quote - price).abs() <= freeze);
    if frozen || old == price {
        return Err(Failure::InvalidProtection);
    }
    if let Some(price) = price {
        let distance = if below { quote - price } else { price - quote };
        if price <= Decimal::ZERO
            || step <= Decimal::ZERO
            || price.checked_rem(step) != Some(Decimal::ZERO)
            || distance <= Decimal::ZERO
            || distance < minimum
            || distance <= freeze
        {
            return Err(Failure::InvalidProtection);
        }
    }
    Ok(())
}

fn position_completion(checked: Checked, receipt: &Receipt) -> Result<Completion, Failure> {
    match (checked, receipt.code) {
        (Checked::Protection, 10009) => Ok(Completion::Protection),
        (Checked::Close { .. }, 10009) => Ok(Completion::Closed),
        (Checked::Close { filling, .. }, 10010) if filling == OrderFilling::Ioc as u32 => {
            Ok(Completion::PartialClose)
        }
        (_, 10008 | 10010) => Err(Failure::Unknown),
        (_, code) => Err(Failure::Rejected(format!("{} ({code})", receipt.comment))),
    }
}

impl Mt5 {
    fn working_orders(&mut self) -> Result<Option<Vec<WorkingOrder>>, Failure> {
        match self.0.orders_get() {
            Ok(orders) => Ok(Some(orders.into_iter().filter_map(working_order).collect())),
            Err(ClientError::Refused { .. }) => Ok(None),
            Err(error) => Err(trade_error(error)),
        }
    }

    fn check_pending_target(&mut self, change: &Change) -> Result<(), Failure> {
        let target_still_open = if let Some(target) = change.action.target() {
            target.editable()
                && self
                    .working_orders()?
                    .ok_or(Failure::Unavailable)?
                    .contains(target)
        } else {
            true
        };
        if account_binding(&self.trading_account()?) != change.account || !target_still_open {
            return Err(Failure::PositionChanged);
        }
        Ok(())
    }

    fn pending_request(&mut self, change: &Change) -> Result<TradeRequest, Failure> {
        self.check_pending_target(change)?;
        let action = &change.action;
        let draft = action.requested();
        let mut request = TradeRequest {
            symbol: draft.symbol.clone(),
            ..Default::default()
        };
        if let PendingAction::Cancel(order) = action {
            request.action = TradeAction::Remove;
            request.order = order.ticket;
            return Ok(request);
        }
        let symbol = self.0.symbol_info(&draft.symbol).map_err(trade_error)?;
        let tick = self
            .0
            .symbol_info_tick(&draft.symbol)
            .map_err(trade_error)?;
        let mode = match draft.kind {
            PendingKind::BuyLimit | PendingKind::SellLimit => 2,
            _ => 4,
        };
        if symbol.name != draft.symbol || symbol.order_mode & mode == 0 || tick.time <= 0 {
            return Err(Failure::InvalidPending);
        }
        let read = |value| decimal(value).ok_or(Failure::InvalidPending);
        let point = read(symbol.point)?;
        let step = if symbol.trade_tick_size > 0.0 {
            read(symbol.trade_tick_size)?
        } else {
            point
        };
        let quote = if draft.kind.side() == Side::Buy {
            read(tick.ask)?
        } else {
            read(tick.bid)?
        };
        let minimum = point * Decimal::from(symbol.trade_stops_level);
        pending_price(&draft, draft.price, quote, step, minimum)?;
        let wire_price = |value: Decimal| {
            value
                .to_string()
                .parse()
                .map_err(|_| Failure::InvalidPending)
        };
        request.price = wire_price(draft.price)?;
        request.sl = wire_price(draft.sl.unwrap_or_default())?;
        request.tp = wire_price(draft.tp.unwrap_or_default())?;
        request.order_type = native_pending(draft.kind);
        request.type_filling = OrderFilling::Return;
        match action {
            PendingAction::Place(_) => {
                request.action = TradeAction::Pending;
                request.volume = checked_volume(&symbol, draft.lots)?;
                request.type_time = if symbol.expiration_mode & 1 != 0 {
                    OrderTime::Gtc
                } else if symbol.expiration_mode & 2 != 0 {
                    OrderTime::Day
                } else {
                    return Err(Failure::InvalidPending);
                };
                request.comment = "DegenView".to_owned();
            }
            PendingAction::Amend { order, edit } => {
                let freeze = point * Decimal::from(symbol.trade_freeze_level);
                if !order.editable()
                    || draft.as_ref() == &order.draft
                    || (matches!(edit, PendingAmendment::Level(..)) && !draft.kind.is_limit())
                    || (freeze > Decimal::ZERO && (quote - order.draft.price).abs() <= freeze)
                {
                    return Err(Failure::InvalidPending);
                }
                request.action = TradeAction::Modify;
                request.order = order.ticket;
                request.type_time =
                    OrderTime::from_u32(order.time).ok_or(Failure::InvalidPending)?;
                request.expiration = order.expiration;
            }
            PendingAction::Cancel(_) => unreachable!("handled before pricing"),
        }
        Ok(request)
    }
    fn submit_request(&mut self, request: &TradeRequest) -> Result<Receipt, Failure> {
        let result = self.0.order_send(request).map_err(|_| Failure::Unknown)?;
        if matches!(result.retcode, 10012 | 10031) {
            return Err(Failure::Unknown);
        }
        Ok(Receipt {
            code: result.retcode,
            order: result.order,
            deal: result.deal,
            volume: result.volume,
            comment: result.comment,
        })
    }

    fn position_list(&mut self) -> Result<Vec<Position>, Failure> {
        Ok(self
            .0
            .positions_get()
            .map_err(trade_error)?
            .into_iter()
            .filter_map(open_position)
            .collect())
    }

    fn ensure_position(&mut self, change: &PositionChange) -> Result<(), Failure> {
        let positions = self.position_list()?;
        if account_binding(&self.trading_account()?) != change.account
            || !positions.contains(&change.position)
        {
            return Err(Failure::PositionChanged);
        }
        Ok(())
    }

    fn position_request(
        &mut self,
        change: &PositionChange,
        reviewed: Option<Checked>,
    ) -> Result<(TradeRequest, Checked), Failure> {
        self.ensure_position(change)?;
        match change.action {
            PositionAction::Close => self.close_request(change, reviewed),
            PositionAction::Protection { kind, price } => {
                if matches!(reviewed, Some(Checked::Close { .. })) {
                    return Err(Failure::PositionChanged);
                }
                Ok((
                    self.protection_request(&change.position, kind, price)?,
                    Checked::Protection,
                ))
            }
        }
    }

    fn close_request(
        &mut self,
        change: &PositionChange,
        reviewed: Option<Checked>,
    ) -> Result<(TradeRequest, Checked), Failure> {
        let position = &change.position;
        let side = if position.side == Side::Buy {
            Side::Sell
        } else {
            Side::Buy
        };
        let order = Order {
            symbol: position.symbol.clone(),
            side,
            lots: position.lots,
        };
        let order_type = if side == Side::Buy {
            OrderType::Buy
        } else {
            OrderType::Sell
        };
        let working = self.0.orders_get().map_err(trade_error)?;
        if working.iter().any(|order| {
            order.symbol == position.symbol
                && order.order_type == order_type as u32
                && (order.position_id == 0
                    || order.position_id == position.identifier
                    || order.position_id == position.ticket)
        }) {
            return Err(Failure::CloseWorking);
        }
        let (symbol, volume, filling) = self.trade_rules(&order)?;
        let execution = symbol.trade_exemode;
        let reference = match reviewed {
            Some(Checked::Close {
                reference,
                execution: expected,
                filling: old_filling,
            }) if execution == expected && filling as u32 == old_filling => reference,
            Some(_) => return Err(Failure::PositionChanged),
            None => {
                let tick = self
                    .0
                    .symbol_info_tick(&position.symbol)
                    .map_err(trade_error)?;
                let quote = if side == Side::Buy {
                    tick.ask
                } else {
                    tick.bid
                };
                decimal(quote)
                    .filter(|price| tick.time > 0 && *price > Decimal::ZERO)
                    .ok_or(Failure::Unavailable)?
            }
        };
        let price = if matches!(execution, 0 | 1) {
            reference
                .to_string()
                .parse()
                .map_err(|_| Failure::Unavailable)?
        } else {
            0.0
        };
        let mut request =
            TradeRequest::close(&position.symbol, position.ticket, order_type, volume, price);
        request.type_filling = filling;
        request.comment = "DegenView".to_owned();
        Ok((
            request,
            Checked::Close {
                reference,
                execution,
                filling: filling as u32,
            },
        ))
    }

    fn protection_request(
        &mut self,
        position: &Position,
        kind: Protection,
        price: Option<Decimal>,
    ) -> Result<TradeRequest, Failure> {
        let name = &position.symbol;
        let symbol = self.0.symbol_info(name).map_err(trade_error)?;
        let tick = self.0.symbol_info_tick(name).map_err(trade_error)?;
        let quote = match position.side {
            Side::Buy => tick.bid,
            Side::Sell => tick.ask,
        };
        if symbol.name != *name || tick.time <= 0 || quote <= 0.0 {
            return Err(Failure::Unavailable);
        }
        let read = |value| decimal(value).ok_or(Failure::InvalidProtection);
        let point = read(symbol.point)?;
        let step = if symbol.trade_tick_size > 0.0 {
            read(symbol.trade_tick_size)?
        } else {
            point
        };
        protection_price(
            position,
            kind,
            price,
            read(quote)?,
            step,
            point * Decimal::from(symbol.trade_stops_level),
            point * Decimal::from(symbol.trade_freeze_level),
        )?;
        let (sl, tp) = position.changed_levels(kind, price);
        let wire_price = |level: Option<Decimal>| -> Result<f64, Failure> {
            level
                .unwrap_or_default()
                .to_string()
                .parse()
                .map_err(|_| Failure::InvalidProtection)
        };
        Ok(TradeRequest {
            action: TradeAction::Sltp,
            position: position.ticket,
            symbol: name.clone(),
            sl: wire_price(sl)?,
            tp: wire_price(tp)?,
            ..Default::default()
        })
    }

    fn trading_account(&mut self) -> Result<AccountInfo, Failure> {
        let terminal = self.0.terminal_info().map_err(trade_error)?;
        if !terminal.connected {
            return Err(Failure::Unavailable);
        }
        let account = self.0.account_info().map_err(trade_error)?;
        if !trade_allowed(&terminal, &account) {
            return Err(Failure::Permission);
        }
        Ok(account)
    }

    fn trade_rules(&mut self, order: &Order) -> Result<(SymbolInfo, f64, OrderFilling), Failure> {
        let symbol = self.0.symbol_info(&order.symbol).map_err(trade_error)?;
        if symbol.name != order.symbol {
            return Err(Failure::Unavailable);
        }
        let volume = checked_volume(&symbol, order.lots)?;
        let filling = match symbol.trade_exemode {
            0 | 1 => OrderFilling::Fok,
            2 | 3 if symbol.filling_mode & 1 != 0 => OrderFilling::Fok,
            2 | 3 if symbol.filling_mode & 2 != 0 => OrderFilling::Ioc,
            3 => OrderFilling::Return,
            _ => return Err(Failure::Unavailable),
        };
        Ok((symbol, volume, filling))
    }

    fn check_request(&mut self, request: &TradeRequest) -> Result<(), Failure> {
        let check = self.0.order_check(request).map_err(trade_error)?;
        if check.is_valid() {
            Ok(())
        } else {
            Err(Failure::Rejected(format!(
                "{} ({})",
                check.comment, check.retcode
            )))
        }
    }
}

fn checked_volume(symbol: &SymbolInfo, lots: Decimal) -> Result<f64, Failure> {
    let read = |value| decimal(value).ok_or(Failure::Volume);
    let step = read(symbol.volume_step)?;
    if step <= Decimal::ZERO
        || lots < read(symbol.volume_min)?
        || lots > read(symbol.volume_max)?
        || lots.checked_rem(step) != Some(Decimal::ZERO)
    {
        return Err(Failure::Volume);
    }
    lots.to_string().parse().map_err(|_| Failure::Volume)
}

fn pending_price(
    draft: &PendingDraft,
    price: Decimal,
    quote: Decimal,
    step: Decimal,
    minimum: Decimal,
) -> Result<(), Failure> {
    let on_step =
        |price: Decimal| price > Decimal::ZERO && price.checked_rem(step) == Some(Decimal::ZERO);
    let far_enough = |distance: Decimal| distance > Decimal::ZERO && distance >= minimum;
    let below = matches!(draft.kind, PendingKind::BuyLimit | PendingKind::SellStop);
    let buy = draft.kind.side() == Side::Buy;
    if step <= Decimal::ZERO
        || quote <= Decimal::ZERO
        || !on_step(price)
        || !far_enough(if below { quote - price } else { price - quote })
        || draft.sl.is_some_and(|sl| {
            !on_step(sl) || !far_enough(if buy { price - sl } else { sl - price })
        })
        || draft.tp.is_some_and(|tp| {
            !on_step(tp) || !far_enough(if buy { tp - price } else { price - tp })
        })
    {
        return Err(Failure::InvalidPending);
    }
    Ok(())
}

fn market_request(
    order: &Order,
    volume: f64,
    price: f64,
    execution: u32,
    filling: OrderFilling,
) -> TradeRequest {
    let side = match order.side {
        Side::Buy => OrderType::Buy,
        Side::Sell => OrderType::Sell,
    };
    let mut request = TradeRequest::market(
        &order.symbol,
        side,
        volume,
        if execution == 2 { 0.0 } else { price },
    );
    request.type_filling = filling;
    request.comment = "DegenView".to_owned();
    request
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metatrader_market_execution_leaves_price_unset_and_keeps_the_reviewed_side() {
        let order = Order {
            symbol: "EURUSD.a".to_owned(),
            side: Side::Sell,
            lots: Decimal::new(1, 2),
        };
        let market = market_request(&order, 0.01, 1.2, 2, OrderFilling::Ioc);
        assert_eq!(market.price, 0.0);
        assert_eq!(market.symbol, "EURUSD.a");
        assert_eq!(market.order_type, OrderType::Sell);
        assert_eq!(market.type_filling, OrderFilling::Ioc);
        let instant = market_request(&order, 0.01, 1.2, 1, OrderFilling::Fok);
        assert_eq!(instant.price, 1.2);
    }

    #[test]
    fn metatrader_protection_checks_direction_increment_and_freeze() {
        let d = |value| Decimal::new(value, 2);
        let mut position = Position {
            ticket: 3,
            identifier: 4,
            symbol: "EURUSD.a".into(),
            side: Side::Buy,
            lots: d(1),
            entry: d(110),
            sl: None,
            tp: Some(d(124)),
        };
        let valid = |position: &Position, price| {
            protection_price(
                position,
                Protection::StopLoss,
                price,
                d(120),
                d(2),
                d(4),
                d(3),
            )
            .is_ok()
        };
        assert!(valid(&position, Some(d(114))));
        assert!(!valid(&position, Some(d(115))));
        assert!(!valid(&position, Some(d(118))));
        assert!(!valid(&position, Some(d(126))));
        position.side = Side::Sell;
        assert!(valid(&position, Some(d(126))));
        position.sl = Some(d(122));
        assert!(!valid(&position, Some(d(126))));
        assert!(!valid(&position, None));
        position.sl = Some(d(128));
        assert!(valid(&position, None));
    }

    #[test]
    fn metatrader_close_treats_only_ioc_partial_fills_as_definitive() {
        let result = Receipt {
            code: 10010,
            order: 3,
            deal: 4,
            volume: 0.01,
            comment: String::new(),
        };
        let checked = |filling: OrderFilling| Checked::Close {
            reference: Decimal::from(100),
            execution: 3,
            filling: filling as u32,
        };
        assert_eq!(
            position_completion(checked(OrderFilling::Ioc), &result).unwrap(),
            Completion::PartialClose
        );
        assert!(matches!(
            position_completion(checked(OrderFilling::Return), &result),
            Err(Failure::Unknown)
        ));
    }

    #[test]
    fn metatrader_pending_prices_follow_the_bid_ask_side_and_tick_size() {
        let d = |value| Decimal::new(value, 2);
        for (kind, price) in [
            (PendingKind::BuyLimit, d(110)),
            (PendingKind::SellLimit, d(130)),
            (PendingKind::BuyStop, d(130)),
            (PendingKind::SellStop, d(110)),
        ] {
            let (sl, tp) = if kind.side() == Side::Buy {
                (price - d(4), price + d(4))
            } else {
                (price + d(4), price - d(4))
            };
            let mut draft = PendingDraft {
                symbol: "EURUSD.a".into(),
                kind,
                lots: d(1),
                price,
                sl: Some(sl),
                tp: Some(tp),
            };
            let valid = |draft: &PendingDraft, price| {
                pending_price(draft, price, d(120), d(2), d(4)).is_ok()
            };
            assert!(valid(&draft, price), "{kind:?}");
            assert!(!valid(&draft, d(240) - price));
            assert!(!valid(&draft, price + d(1)));
            assert!(!valid(&draft, d(120)));
            draft.sl = Some(tp);
            assert!(!valid(&draft, price));
        }
    }
}
