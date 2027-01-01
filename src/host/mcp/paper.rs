use crate::host::mcp::confirmation;
use crate::host::paper::quotes::book_quote;
use crate::host::paper::{PaperHost, PaperHostError, owner_text};
use crate::mcp::bridge::{McpError, McpReply};
use crate::mcp::confirm::Summary;
use crate::mcp::paper::{
    self, PaperAccountDetail, PaperAccountInfo, PaperAccountsResult, PaperChangeResult,
    PaperCommand, PaperFillsResult, PaperHeld, PaperOrderResult, PaperTradesResult,
};
use crate::model::paper::engine::QUOTE_MAX_AGE_MS;
use crate::model::paper::{
    PaperInstrument, PaperOrderRequest, PaperOrderType, PaperPosition, PaperPositionSide,
    PaperTradingError,
};
use crate::service::watchlist_quotes::WatchlistQuoteBook;
use degenview_market_core::InstrumentId;
use eframe::egui;
use std::sync::{Mutex, MutexGuard};

fn paper_unavailable() -> McpError {
    McpError::AppUnavailable("Paper trading is unavailable right now".into())
}

fn lock(paper: &Mutex<PaperHost>) -> Result<MutexGuard<'_, PaperHost>, McpError> {
    paper.lock().map_err(|_| paper_unavailable())
}

/// Runs a paper-trading command on the app thread. `orders` remembers the orders placed by
/// `request_id`, so a retried call places nothing twice, and those that wait for a price.
/// `quotes` is the app's quote feed: it prices the market of an order that no chart on screen
/// prices.
pub fn run(
    command: PaperCommand,
    paper: &Mutex<PaperHost>,
    orders: &Mutex<OrderMemory>,
    quotes: &WatchlistQuoteBook,
    ctx: &egui::Context,
) -> Result<McpReply, McpError> {
    match command {
        PaperCommand::ListAccounts => {
            list_paper_accounts(&*lock(paper)?).map(McpReply::PaperAccounts)
        }
        PaperCommand::GetAccount { account_id } => get_paper_account(&*lock(paper)?, account_id)
            .map(|detail| McpReply::PaperAccount(Box::new(detail))),
        PaperCommand::ListHistory {
            account_id,
            closed_trades,
            offset,
            limit,
        } => {
            let host = lock(paper)?;
            if closed_trades {
                paper_trades(&host, account_id, offset, limit)
                    .map(|result| McpReply::PaperTrades(Box::new(result)))
            } else {
                paper_fills(&host, account_id, offset, limit)
                    .map(|result| McpReply::PaperFills(Box::new(result)))
            }
        }
        PaperCommand::PlaceOrder {
            request,
            dry_run,
            request_id,
        } => {
            let mut host = lock(paper)?;
            let mut memory = orders.lock().map_err(|_| paper_unavailable())?;
            let now_ms = crate::clock::now_ms();
            host.price_now(&request.instrument, quotes, now_ms);
            let is_placed = request_id
                .as_deref()
                .is_some_and(|id| memory.has_placed(&host, request.account_id, id));
            if !dry_run && !is_placed && waits_for_price(&host, &request, now_ms) {
                let instrument = &request.instrument;
                let market = InstrumentId::new(instrument.source, instrument.symbol.as_str());
                let held = Held::Order {
                    request,
                    request_id,
                };
                return Ok(McpReply::PaperHeld(memory.hold(
                    vec![market],
                    held,
                    now_ms,
                    None,
                )));
            }
            // A dry run never has the feed asked: the last price will do while an order may use it.
            let max_age_ms = if dry_run {
                QUOTE_MAX_AGE_MS
            } else {
                host.judged_within(&request.instrument.key, now_ms)
            };
            let id = request_id.as_deref();
            let result =
                place_paper_order(&mut host, &mut memory, *request, dry_run, id, max_age_ms)?;
            ctx.request_repaint();
            Ok(McpReply::PaperOrder(Box::new(result)))
        }
        PaperCommand::RunHeld { ticket } => {
            let mut host = lock(paper)?;
            let mut memory = orders.lock().map_err(|_| paper_unavailable())?;
            let now_ms = crate::clock::now_ms();
            let (held, held_ms) = memory.take_held(ticket, now_ms).ok_or_else(|| {
                McpError::Conflict("The price came too late, so nothing was placed".into())
            })?;
            let is_priced = |host: &PaperHost, instrument: &PaperInstrument| {
                !host.lacks_new_price(&instrument.key, now_ms)
                    || came_since(quotes, instrument, held_ms, now_ms)
            };
            let reply = match held {
                Held::Order {
                    request,
                    request_id,
                } => {
                    host.price_now(&request.instrument, quotes, now_ms);
                    let mut max_age_ms = QUOTE_MAX_AGE_MS;
                    let id = request_id.as_deref();
                    // One placed meanwhile by a retry of the same call is answered as placed.
                    let is_placed =
                        id.is_some_and(|id| memory.has_placed(&host, request.account_id, id));
                    if !is_placed && !is_priced(&host, &request.instrument) {
                        unpriced_refusal(&request)?;
                        max_age_ms = host.judged_within(&request.instrument.key, now_ms);
                    }
                    place_paper_order(&mut host, &mut memory, *request, false, id, max_age_ms)
                        .map(|result| McpReply::PaperOrder(Box::new(result)))
                }
                Held::Close {
                    account_id,
                    positions,
                } => {
                    let (positions, mut failures) =
                        price_positions(&mut host, positions, quotes, now_ms);
                    let (priced, unpriced): (Vec<_>, Vec<_>) = positions
                        .into_iter()
                        .partition(|held| is_priced(&host, &held.instrument));
                    let no_price =
                        |held: &HeldPosition| format!("{}: no new price came", held.key());
                    failures.extend(unpriced.iter().map(no_price));
                    if priced.is_empty() {
                        let why = failures.join("; ");
                        return Err(McpError::Conflict(format!("Not closed: {why}")));
                    }
                    close_positions(&mut host, account_id, &priced, failures)
                        .map(|result| McpReply::PaperChange(Box::new(result)))
                }
            };
            ctx.request_repaint();
            reply
        }
        PaperCommand::ModifyOrder { order_id, changes } => {
            let now_ms = crate::clock::now_ms();
            let result = modify_paper_order(&mut *lock(paper)?, order_id, changes, now_ms)?;
            ctx.request_repaint();
            Ok(McpReply::PaperChange(Box::new(result)))
        }
        PaperCommand::CancelOrders {
            account_id,
            order_ids,
        } => {
            let result = cancel_paper_orders(&mut *lock(paper)?, account_id, order_ids.as_deref())?;
            ctx.request_repaint();
            Ok(McpReply::PaperChange(Box::new(result)))
        }
        PaperCommand::ClosePositions {
            account_id,
            instrument_key,
        } => {
            let mut host = lock(paper)?;
            let positions = positions_to_close(&host, account_id, instrument_key.as_deref())?;
            let now_ms = crate::clock::now_ms();
            let (positions, failures) = price_positions(&mut host, positions, quotes, now_ms);
            let (waiting, priced): (Vec<_>, Vec<_>) = positions
                .into_iter()
                .partition(|held| host.lacks_new_price(held.key(), now_ms));
            // Those with a price are closed at it: it may be too old once the others have one.
            let result = close_positions(&mut host, account_id, &priced, failures)?;
            ctx.request_repaint();
            if waiting.is_empty() {
                return Ok(McpReply::PaperChange(Box::new(result)));
            }
            let is_begun = !priced.is_empty() || !result.failures.is_empty();
            let closed = is_begun.then(|| Box::new(result));
            let markets = waiting.iter().map(HeldPosition::market).collect();
            let held = Held::Close {
                account_id,
                positions: waiting,
            };
            let mut memory = orders.lock().map_err(|_| paper_unavailable())?;
            Ok(McpReply::PaperHeld(
                memory.hold(markets, held, now_ms, closed),
            ))
        }
    }
}

/// Gives `positions` the price their markets have now, and leaves out those that are no longer open,
/// saying so: a new price may reach their stop.
fn price_positions(
    host: &mut PaperHost,
    positions: Vec<HeldPosition>,
    quotes: &WatchlistQuoteBook,
    now_ms: i64,
) -> (Vec<HeldPosition>, Vec<String>) {
    for held in &positions {
        host.price_now(&held.instrument, quotes, now_ms);
    }
    let (open, gone): (Vec<_>, Vec<_>) = positions.into_iter().partition(|held| held.is_open(host));
    let changed = |held: &HeldPosition| format!("{}: the position changed meanwhile", held.key());
    (open, gone.iter().map(changed).collect())
}

/// Refuses an order that waited in vain and cannot simply rest: a market order, and one that would
/// lose the exits it asks for.
fn unpriced_refusal(request: &PaperOrderRequest) -> Result<(), McpError> {
    let why = if request.kind == PaperOrderType::Market {
        "nothing was placed; try again later"
    } else if request.take_profit.is_some() || request.stop_loss.is_some() {
        "nothing was placed: an order that rests before it fills loses its take-profit and \
         stop-loss. Try again later, or place it without them"
    } else {
        return Ok(());
    };
    Err(McpError::Conflict(format!(
        "No new price of this market came, so {why}"
    )))
}

/// Whether the feed was given a price of `instrument` since `since_ms` that can be traded on. Its
/// own time may be older where a source sends the time of its last tick: it is the newest there is
/// all the same, and the engine judges its age.
fn came_since(
    quotes: &WatchlistQuoteBook,
    instrument: &PaperInstrument,
    since_ms: i64,
    now_ms: i64,
) -> bool {
    let market = InstrumentId::new(instrument.source, instrument.symbol.as_str());
    quotes
        .received_ms(&market)
        .is_some_and(|received_ms| received_ms >= since_ms)
        && book_quote(instrument.key.clone(), &market, quotes, now_ms).is_some()
}

/// Whether a new order should wait for its market's next price. A market order, unless the engine
/// refuses it whatever the price is (its account, quantity or market). A resting one where the last
/// price, however old, would fill or trigger it, and one with exits also where there is none: if it
/// should fill now, resting first would lose them.
fn waits_for_price(host: &PaperHost, request: &PaperOrderRequest, now_ms: i64) -> bool {
    let key = &request.instrument.key;
    if !host.lacks_new_price(key, now_ms) || tradable_account(host, request.account_id).is_err() {
        return false;
    }
    let is_market = request.kind == PaperOrderType::Market;
    let has_exits = request.take_profit.is_some() || request.stop_loss.is_some();
    match host.tried(i64::MAX, request.clone()) {
        Ok(fills_at_once) => {
            let is_unpriced = !host.snapshot().quotes.contains_key(key);
            is_market || fills_at_once || (has_exits && is_unpriced)
        }
        Err(PaperHostError::Engine(error)) => {
            is_market
                && matches!(
                    error,
                    PaperTradingError::NoMarketData | PaperTradingError::InsufficientFunds { .. }
                )
        }
        Err(_) => false,
    }
}

/// What a paper-trading command the user is asked about would do (see [`confirmation`]).
pub fn describe(command: &PaperCommand, paper: &Mutex<PaperHost>) -> Result<Summary, McpError> {
    match command {
        PaperCommand::PlaceOrder { request, .. } => {
            confirmation::place_order(&*lock(paper)?, request)
        }
        PaperCommand::ModifyOrder { order_id, changes } => {
            confirmation::modify_order(&*lock(paper)?, *order_id, changes)
        }
        PaperCommand::CancelOrders {
            account_id,
            order_ids,
        } => confirmation::cancel_orders(&*lock(paper)?, *account_id, order_ids.as_deref()),
        PaperCommand::ClosePositions {
            account_id,
            instrument_key,
        } => confirmation::close_positions(&*lock(paper)?, *account_id, instrument_key.as_deref()),
        _ => confirmation::plainly(command),
    }
}

fn paper_account(
    host: &PaperHost,
    account_id: u64,
) -> Result<&crate::model::paper::PaperAccount, McpError> {
    if host.load_failed() {
        return Err(McpError::AppUnavailable(
            "Paper-trading data could not be read, so it is unavailable".into(),
        ));
    }
    host.snapshot()
        .accounts
        .iter()
        .find(|account| account.id == account_id)
        .ok_or_else(|| {
            McpError::NotFound(
                "No such paper account: use an account_id from degenview_list_paper_accounts"
                    .into(),
            )
        })
}

fn paper_account_info(
    host: &PaperHost,
    account: &crate::model::paper::PaperAccount,
) -> PaperAccountInfo {
    paper::account_info(
        account,
        &host.metrics(account.id),
        host.snapshot().selected_account_id == Some(account.id),
        host.owned_elsewhere(account.id).map(owner_text),
    )
}

pub fn list_paper_accounts(host: &PaperHost) -> Result<PaperAccountsResult, McpError> {
    if host.load_failed() {
        return Err(McpError::AppUnavailable(
            "Paper-trading data could not be read, so it is unavailable".into(),
        ));
    }
    Ok(PaperAccountsResult {
        accounts: host
            .snapshot()
            .accounts
            .iter()
            .map(|account| paper_account_info(host, account))
            .collect(),
    })
}

pub fn get_paper_account(
    host: &PaperHost,
    account_id: u64,
) -> Result<PaperAccountDetail, McpError> {
    let account = paper_account(host, account_id)?;
    let snapshot = host.snapshot();
    Ok(PaperAccountDetail {
        account: paper_account_info(host, account),
        positions: snapshot
            .positions
            .iter()
            .filter(|position| position.account_id == account_id && position.signed_quantity != 0.0)
            .map(|position| {
                paper::position_info(
                    position,
                    host.mark(position),
                    host.unrealized_pnl(position),
                    host.return_ratio(position),
                )
            })
            .collect(),
        open_orders: snapshot
            .orders
            .iter()
            .filter(|order| order.account_id == account_id && paper::is_open(order))
            .map(paper::order_info)
            .collect(),
    })
}

pub fn paper_fills(
    host: &PaperHost,
    account_id: u64,
    offset: usize,
    limit: usize,
) -> Result<PaperFillsResult, McpError> {
    paper_account(host, account_id)?;
    let fills: Vec<_> = host
        .snapshot()
        .fills
        .iter()
        .filter(|fill| fill.account_id == account_id)
        .collect();
    Ok(paper::fills_result(account_id, &fills, offset, limit))
}

pub fn paper_trades(
    host: &PaperHost,
    account_id: u64,
    offset: usize,
    limit: usize,
) -> Result<PaperTradesResult, McpError> {
    paper_account(host, account_id)?;
    let trades: Vec<_> = host
        .snapshot()
        .closed_trades
        .iter()
        .filter(|trade| trade.account_id == account_id)
        .collect();
    Ok(paper::trades_result(account_id, &trades, offset, limit))
}

/// What waits for a price: an order, or the closing of the positions the account had open when it
/// was asked for.
enum Held {
    Order {
        request: Box<PaperOrderRequest>,
        request_id: Option<String>,
    },
    Close {
        account_id: u64,
        positions: Vec<HeldPosition>,
    },
}

/// A position as it was when its close was asked for. One closed and opened again, or turned to the
/// other side, is another: nobody asked to close that.
struct HeldPosition {
    account_id: u64,
    instrument: PaperInstrument,
    side: PaperPositionSide,
    opened_at: i64,
}

impl HeldPosition {
    fn of(position: &PaperPosition) -> Self {
        Self {
            account_id: position.account_id,
            instrument: position.instrument.clone(),
            side: position.side(),
            opened_at: position.opened_at,
        }
    }

    fn key(&self) -> &str {
        &self.instrument.key
    }

    fn market(&self) -> InstrumentId {
        InstrumentId::new(self.instrument.source, self.instrument.symbol.as_str())
    }

    /// Whether this very position is still open.
    fn is_open(&self, host: &PaperHost) -> bool {
        host.snapshot().positions.iter().any(|position| {
            position.account_id == self.account_id
                && position.instrument.key == self.instrument.key
                && position.side() == self.side
                && position.opened_at == self.opened_at
                && position.signed_quantity != 0.0
        })
    }
}

struct HeldEntry {
    ticket: u64,
    /// When it was held: a price is new when it came after.
    held_ms: i64,
    held: Held,
}

/// Placed orders by `request_id`, so a retry of a call that timed out does not place a second
/// order. Held in memory only and bounded: it is a guard against an agent's retry, not a ledger.
/// A record keeps the request it was made for, so the same id with another order is a conflict
/// rather than a silent answer with the first one.
///
/// Beside them, by ticket, the orders and closes that wait for a price.
#[derive(Default)]
pub struct OrderMemory {
    entries: std::collections::VecDeque<(String, crate::model::paper::PaperOrderRequest, u64)>,
    held: Vec<HeldEntry>,
    last_ticket: u64,
}

impl OrderMemory {
    const CAPACITY: usize = 512;
    /// How long a held order can still be run: past the longest wait for a price, and short enough
    /// that a call that was given up on places nothing later.
    const HELD_FOR_MS: i64 = 30_000;

    fn hold(
        &mut self,
        markets: Vec<InstrumentId>,
        held: Held,
        held_ms: i64,
        closed: Option<Box<PaperChangeResult>>,
    ) -> PaperHeld {
        self.held
            .retain(|entry| held_ms - entry.held_ms < Self::HELD_FOR_MS);
        self.last_ticket += 1;
        self.held.push(HeldEntry {
            ticket: self.last_ticket,
            held_ms,
            held,
        });
        PaperHeld {
            ticket: self.last_ticket,
            markets,
            closed,
        }
    }

    /// What was held under `ticket`, once, and when.
    fn take_held(&mut self, ticket: u64, now_ms: i64) -> Option<(Held, i64)> {
        let index = self.held.iter().position(|entry| entry.ticket == ticket)?;
        let entry = self.held.swap_remove(index);
        (now_ms - entry.held_ms < Self::HELD_FOR_MS).then_some((entry.held, entry.held_ms))
    }

    /// Whether `request_id` names an order the account still has.
    fn has_placed(&self, host: &PaperHost, account_id: u64, request_id: &str) -> bool {
        self.recall(account_id, request_id)
            .is_some_and(|(_, order_id)| {
                let orders = &host.snapshot().orders;
                orders.iter().any(|order| order.id == order_id)
            })
    }

    fn key(account_id: u64, request_id: &str) -> String {
        format!("{account_id}:{request_id}")
    }

    /// The request and order id recorded for `request_id` on `account_id`.
    pub fn recall(
        &self,
        account_id: u64,
        request_id: &str,
    ) -> Option<(&crate::model::paper::PaperOrderRequest, u64)> {
        let key = Self::key(account_id, request_id);
        self.entries
            .iter()
            .find(|(known, _, _)| *known == key)
            .map(|(_, request, order_id)| (request, *order_id))
    }

    /// Drops the record, when the order it names no longer exists.
    pub fn forget(&mut self, account_id: u64, request_id: &str) {
        let key = Self::key(account_id, request_id);
        self.entries.retain(|(known, _, _)| *known != key);
    }

    /// Records `order_id`, replacing any earlier record of the same id.
    pub fn remember(
        &mut self,
        account_id: u64,
        request_id: &str,
        request: &crate::model::paper::PaperOrderRequest,
        order_id: u64,
    ) {
        self.forget(account_id, request_id);
        if self.entries.len() >= Self::CAPACITY {
            self.entries.pop_front();
        }
        self.entries
            .push_back((Self::key(account_id, request_id), request.clone(), order_id));
    }
}

fn paper_error(error: PaperHostError) -> McpError {
    use crate::model::paper::PaperTradingError as E;
    let message = error.to_string();
    match error {
        PaperHostError::Engine(E::AccountNotFound | E::OrderNotFound) => {
            McpError::NotFound(message)
        }
        PaperHostError::Engine(
            E::InvalidQuantity(_)
            | E::InvalidPrice(_)
            | E::UnsupportedSymbol
            | E::CurrencyMismatch { .. },
        ) => McpError::InvalidArgument(message),
        PaperHostError::Engine(_) => McpError::Conflict(message),
        _ => McpError::AppUnavailable(message),
    }
}

/// An account this Mac runs. One another Mac runs is not touched: acting on it from the GUI takes
/// it over, which an agent must not do silently.
fn tradable_account(host: &PaperHost, account_id: u64) -> Result<(), McpError> {
    paper_account(host, account_id)?;
    if let Some(elsewhere) = host.owned_elsewhere(account_id) {
        return Err(McpError::Conflict(format!(
            "{} Change it in DegenView to take it over; it is not changed over MCP.",
            owner_text(elsewhere)
        )));
    }
    Ok(())
}

/// The name of a paper account an agent may trade: it exists and this Mac runs it.
pub(super) fn tradable_paper_account(
    host: &PaperHost,
    account_id: u64,
) -> Result<String, McpError> {
    tradable_account(host, account_id)?;
    Ok(paper_account(host, account_id)?.name.clone())
}

fn account_after(host: &PaperHost, account_id: u64) -> Result<PaperAccountInfo, McpError> {
    paper_account(host, account_id).map(|account| paper_account_info(host, account))
}

fn fills_of(host: &PaperHost, order_ids: &[u64]) -> Vec<paper::PaperFillInfo> {
    host.snapshot()
        .fills
        .iter()
        .filter(|fill| order_ids.contains(&fill.order_id))
        .map(paper::fill_info)
        .collect()
}

fn orders_of(host: &PaperHost, order_ids: &[u64]) -> Vec<paper::PaperOrderInfo> {
    order_ids
        .iter()
        .filter_map(|id| host.snapshot().orders.iter().find(|order| order.id == *id))
        .map(paper::order_info)
        .collect()
}

pub fn place_paper_order(
    host: &mut PaperHost,
    memory: &mut OrderMemory,
    request: crate::model::paper::PaperOrderRequest,
    dry_run: bool,
    request_id: Option<&str>,
    max_age_ms: i64,
) -> Result<PaperOrderResult, McpError> {
    let account_id = request.account_id;
    let delay_minutes =
        crate::mcp::market::delay_minutes(request.instrument.source, &request.instrument.symbol);
    tradable_account(host, account_id)?;
    if let Some(request_id) = request_id
        && let Some((earlier, order_id)) = memory
            .recall(account_id, request_id)
            .map(|(earlier, order_id)| (earlier.clone(), order_id))
    {
        let ids = [order_id];
        if let Some(order) = orders_of(host, &ids).into_iter().next() {
            if earlier != request {
                return Err(McpError::Conflict(
                    "That request_id was used for a different order. Use a new request_id for a \
                     different order, or repeat the same order to get the first one back"
                        .into(),
                ));
            }
            return Ok(PaperOrderResult {
                status: "already_placed".into(),
                order: Some(order),
                bracket_orders: bracket_of(host, order_id),
                fills: fills_of(host, &ids),
                delay_minutes,
                account: Some(account_after(host, account_id)?),
            });
        }
        // The order is gone (the account was reset): the id is free again.
        memory.forget(account_id, request_id);
    }
    if dry_run {
        host.tried(max_age_ms, request).map_err(paper_error)?;
        return Ok(PaperOrderResult {
            status: "would_place".into(),
            order: None,
            bracket_orders: Vec::new(),
            fills: Vec::new(),
            delay_minutes,
            account: Some(account_after(host, account_id)?),
        });
    }
    let order_id = host
        .submit_within(max_age_ms, request.clone())
        .map_err(paper_error)?;
    if let Some(request_id) = request_id {
        memory.remember(account_id, request_id, &request, order_id);
    }
    Ok(PaperOrderResult {
        status: "placed".into(),
        order: orders_of(host, &[order_id]).into_iter().next(),
        bracket_orders: bracket_of(host, order_id),
        fills: fills_of(host, &[order_id]),
        delay_minutes,
        account: Some(account_after(host, account_id)?),
    })
}

/// The exit orders of a bracket, which are children of its entry order.
fn bracket_of(host: &PaperHost, entry_id: u64) -> Vec<paper::PaperOrderInfo> {
    host.snapshot()
        .orders
        .iter()
        .filter(|order| order.parent_order_id == Some(entry_id))
        .map(paper::order_info)
        .collect()
}

pub fn modify_paper_order(
    host: &mut PaperHost,
    order_id: u64,
    changes: crate::model::paper::PaperOrderChanges,
    now_ms: i64,
) -> Result<PaperChangeResult, McpError> {
    let (account_id, max_age_ms) = host
        .snapshot()
        .orders
        .iter()
        .find(|order| order.id == order_id)
        .map(|order| {
            let max_age_ms = host.judged_within(&order.instrument.key, now_ms);
            (order.account_id, max_age_ms)
        })
        .ok_or_else(|| McpError::NotFound("No such paper order".into()))?;
    tradable_account(host, account_id)?;
    host.modify_within(max_age_ms, order_id, changes)
        .map_err(paper_error)?;
    Ok(PaperChangeResult {
        status: "modified".into(),
        orders: orders_of(host, &[order_id]),
        fills: fills_of(host, &[order_id]),
        failures: Vec::new(),
        account: Some(account_after(host, account_id)?),
    })
}

pub fn cancel_paper_orders(
    host: &mut PaperHost,
    account_id: u64,
    order_ids: Option<&[u64]>,
) -> Result<PaperChangeResult, McpError> {
    tradable_account(host, account_id)?;
    let working: Vec<u64> = host
        .snapshot()
        .orders
        .iter()
        .filter(|order| order.account_id == account_id && order.status.is_working())
        .map(|order| order.id)
        .collect();
    let targets: Vec<u64> = match order_ids {
        None => working.clone(),
        Some(ids) => ids.to_vec(),
    };
    let (mut done, mut failures) = (Vec::new(), Vec::new());
    for id in &targets {
        // Naming an order of another account is refused, not cancelled.
        let belongs = host
            .snapshot()
            .orders
            .iter()
            .any(|order| order.id == *id && order.account_id == account_id);
        if !belongs {
            failures.push(format!("Order {id}: not an order of this account"));
            continue;
        }
        match host.cancel(*id) {
            Ok(()) => done.push(*id),
            Err(error) => failures.push(format!("Order {id}: {error}")),
        }
    }
    Ok(PaperChangeResult {
        status: if done.is_empty() && failures.is_empty() {
            "nothing_to_do"
        } else {
            "canceled"
        }
        .into(),
        orders: orders_of(host, &done),
        fills: Vec::new(),
        failures,
        account: Some(account_after(host, account_id)?),
    })
}

/// The positions a close reaches: the one named, or all that are open.
fn positions_to_close(
    host: &PaperHost,
    account_id: u64,
    instrument_key: Option<&str>,
) -> Result<Vec<HeldPosition>, McpError> {
    tradable_account(host, account_id)?;
    let positions: Vec<HeldPosition> = host
        .snapshot()
        .positions
        .iter()
        .filter(|position| position.account_id == account_id && position.signed_quantity != 0.0)
        .filter(|position| instrument_key.is_none_or(|wanted| wanted == position.instrument.key))
        .map(HeldPosition::of)
        .collect();
    if positions.is_empty() && instrument_key.is_some() {
        return Err(McpError::NotFound(
            "That account has no open position in that market".into(),
        ));
    }
    Ok(positions)
}

/// Closes `positions` at the market. `failures` are those of the call so far.
fn close_positions(
    host: &mut PaperHost,
    account_id: u64,
    positions: &[HeldPosition],
    mut failures: Vec<String>,
) -> Result<PaperChangeResult, McpError> {
    tradable_account(host, account_id)?;
    let mut order_ids = Vec::new();
    for held in positions {
        match host.close_position(account_id, held.key()) {
            Ok(order_id) => order_ids.push(order_id),
            Err(error) => failures.push(format!("{}: {error}", held.key())),
        }
    }
    Ok(PaperChangeResult {
        status: if positions.is_empty() {
            "nothing_to_do"
        } else {
            "closed"
        }
        .into(),
        orders: orders_of(host, &order_ids),
        fills: fills_of(host, &order_ids),
        failures,
        account: Some(account_after(host, account_id)?),
    })
}
