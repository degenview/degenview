//! A connected broker, as a trading venue.
//!
//! Reads the `degenview-brokers` crate's snapshots through [`BrokerHost`] and turns them into the
//! venue vocabulary. It names no broker: what a broker is comes from its descriptor.

use std::sync::Arc;

use degenview_brokers::model::orders::{
    CancelOutcome, EditOutcome, EditPreview, EditWorld, FillFilter, HistoryFilter, OrderChange,
    OrderFingerprint,
};
use degenview_brokers::model::position::MarginSummary;
use degenview_brokers::model::reducer::{OrderView, OverlayKind};
use degenview_brokers::model::valuation;
use degenview_brokers::{
    AccountId, Approved, Broker, BrokerError, BrokerRuntime, BrokerSnapshot, Capabilities,
    ClientOrderId, Closes, Decimal, ErrorKind, LiveFill, LiveOrder, LookedUp, MarginMode,
    MarketRef, OrderDraft, OrderId, OrderKind, OrderSize, OrderStatus, OrderType, Pending,
    PendingState, PendingView, Position, PositionSide, ProductId, ProductResolution, ProductSpec,
    Quote, Side, Status, TifKind, TriggerRole,
};

use super::commands::{Answer, BrokerCommands, CancelReport, HistoryChoice, cancel_report};
use crate::host::broker::{BrokerHost, Connection};
use crate::i18n::{tr, tr_c, tr_n};
use crate::model::broker;
use crate::model::broker::chart::ChartTrading;
use crate::model::broker::ticket::{self as rules, PriceStep, StatusTone};
use crate::model::broker::venue::TradingVenue;
use crate::trading::backend::TradingBackend;
use crate::trading::draft::{
    CancelResult, DraftCheck, DraftField, DraftIssue, Estimate, PreviewResult, SubmitResult,
    Submitted, TradeDraft, floor_to_increment,
};
use crate::trading::edit::EditVenue;
use crate::trading::model::{
    AccountStats, AccountStrip, Amount, BackendState, BalanceRow, Binding, ChartLines, ChartOrder,
    ChartPosition, FillRow, Hero, HeroNote, MarketAccess, MarketRules, Note, OrderClass, OrderRow,
    Page, PositionRow, Protection, QuoteView, RowStatus, StatCell, StatTone, TicketCaps,
    TimeInForce, Tone, Trend, Unavailable, UnavailableKind, VenueInfo, VenueKind,
};
use crate::trading::money;
use crate::trading::position::PositionVenue;
use crate::trading::task::Task;
use degenview_brokers::edit_session::EditSource;
use degenview_brokers::model::ticket::{
    TicketContext, TicketDraft, TicketField, TicketKind, TicketTif,
};

/// Rows asked for at a time when a list is read from the broker.
const PAGE: u32 = 100;

/// A request to the broker's runtime, as a task the screens poll.
pub(super) fn answer<T, U>(pending: Pending<T>, map: impl Fn(T) -> U + Send + 'static) -> Answer<U>
where
    T: Send + 'static,
    U: Clone + Send + 'static,
{
    Task::new(move || {
        pending
            .poll()
            .map(|answer| answer.map(&map).map_err(|error| error.to_string()))
    })
}

fn not_connected_text() -> &'static str {
    tr!("The broker is not connected.")
}

pub struct BrokerBackend {
    host: Arc<BrokerHost>,
    broker: &'static dyn Broker,
}

impl BrokerBackend {
    pub fn new(host: Arc<BrokerHost>, broker: &'static dyn Broker) -> Self {
        Self { host, broker }
    }

    fn id(&self) -> degenview_brokers::BrokerId {
        self.broker.descriptor().id
    }

    pub(super) fn snapshot(&self) -> Option<Arc<BrokerSnapshot>> {
        self.host.snapshot(self.id())
    }

    /// The connection, for a question about the venue rather than an order.
    pub(super) fn runtime(&self) -> Result<Arc<degenview_brokers::BrokerRuntime>, String> {
        self.host
            .runtime(self.id())
            .ok_or_else(|| not_connected_text().to_owned())
    }

    /// The connection `binding` names, if it is still the one running. The crate's worker checks
    /// the account again on its own thread: this refuses early and says why.
    pub(super) fn runtime_for(
        &self,
        binding: &Binding,
    ) -> Result<Arc<degenview_brokers::BrokerRuntime>, String> {
        let runtime = self.runtime()?;
        if binding.account.is_empty()
            || runtime.generation() != binding.generation
            || runtime.snapshot().connected != binding.connected
        {
            return Err(tr!("The connection changed since the order was set up. Nothing was sent. Check the order again.").to_owned());
        }
        Ok(runtime)
    }

    pub(super) fn market_of(&self, market: &MarketRef) -> Option<Market> {
        self.market_for(&self.product(market)?)
    }

    pub(super) fn market_for(&self, product: &ProductId) -> Option<Market> {
        let snapshot = self.snapshot()?;
        let spec = snapshot.product(product)?.clone();
        let caps = snapshot.capabilities_of(product)?.clone();
        let quote = self.host.quote(self.id(), product);
        Some(Market {
            snapshot,
            spec,
            caps,
            quote,
        })
    }

    pub(super) fn product(&self, market: &MarketRef) -> Option<ProductId> {
        match self.broker.resolve_market(market) {
            ProductResolution::Market(product) => Some(product),
            _ => None,
        }
    }
}

impl EditSource for BrokerBackend {
    fn preview_edit(&self, order: OrderId, change: OrderChange) -> Pending<EditPreview> {
        match self.host.runtime(self.id()) {
            Some(runtime) => runtime.preview_edit(order, change),
            None => Pending::ready(Err(not_connected())),
        }
    }

    fn amend(
        &self,
        order: OrderId,
        change: OrderChange,
        base: OrderFingerprint,
    ) -> Pending<EditOutcome> {
        match self.host.runtime(self.id()) {
            Some(runtime) => runtime.amend(order, change, base),
            None => Pending::ready(Err(not_connected())),
        }
    }
}

impl EditVenue for BrokerBackend {
    fn world(&self, order: &OrderId) -> EditWorld {
        self.snapshot()
            .map_or_else(EditWorld::default, |snapshot| snapshot.edit_world(order))
    }
}

fn not_connected() -> BrokerError {
    BrokerError::new(ErrorKind::Invalid, not_connected_text())
}

impl BrokerCommands for BrokerBackend {
    fn broker_name(&self) -> String {
        self.info().name
    }

    fn look_up(&self, id: &str) -> Answer<LookedUp> {
        let account = self
            .snapshot()
            .and_then(|snapshot| snapshot.account.as_ref().map(|account| account.id.clone()));
        match (self.host.runtime(self.id()), account) {
            (Some(runtime), Some(account)) => {
                let found = runtime.look_up(ClientOrderId(id.to_owned()), account);
                answer(found, |found| found)
            }
            _ => Task::ready(Err(not_connected_text().to_owned())),
        }
    }

    fn cancel(&self, orders: Vec<String>) -> Answer<CancelReport> {
        match self.host.runtime(self.id()) {
            Some(runtime) => answer(
                runtime.cancel(orders.into_iter().map(OrderId::new).collect()),
                |results| cancel_report(&results),
            ),
            None => Task::ready(Err(not_connected_text().to_owned())),
        }
    }

    fn history(&self, choice: HistoryChoice, cursor: Option<String>) -> Answer<Page<OrderRow>> {
        let Some(runtime) = self.host.runtime(self.id()) else {
            return Task::ready(Err(not_connected_text().to_owned()));
        };
        let source = source_of(self.id());
        let snapshot = self.snapshot();
        answer(
            runtime.history(
                HistoryFilter {
                    statuses: statuses_of(choice),
                    limit: PAGE,
                    ..HistoryFilter::default()
                },
                cursor,
            ),
            move |page| Page {
                items: page
                    .items
                    .iter()
                    .map(|order| history_row(order, snapshot.as_deref(), source))
                    .collect(),
                next: page.next_cursor,
            },
        )
    }

    fn fills(&self, cursor: Option<String>) -> Answer<Page<FillRow>> {
        let Some(runtime) = self.host.runtime(self.id()) else {
            return Task::ready(Err(not_connected_text().to_owned()));
        };
        let host = Arc::clone(&self.host);
        let id = self.id();
        answer(
            runtime.fills(
                FillFilter {
                    limit: PAGE,
                    ..FillFilter::default()
                },
                cursor,
            ),
            move |page| {
                let snapshot = host.snapshot(id);
                Page {
                    items: page
                        .items
                        .iter()
                        .map(|fill| fill_row(fill, snapshot.as_deref()))
                        .collect(),
                    next: page.next_cursor,
                }
            },
        )
    }
}

/// The finished orders a History filter lists.
fn statuses_of(choice: HistoryChoice) -> Vec<OrderStatus> {
    match choice {
        HistoryChoice::All => vec![
            OrderStatus::Filled,
            OrderStatus::Cancelled,
            OrderStatus::Expired,
            OrderStatus::Failed,
        ],
        HistoryChoice::Filled => vec![OrderStatus::Filled],
        HistoryChoice::Cancelled => vec![OrderStatus::Cancelled],
        HistoryChoice::Expired => vec![OrderStatus::Expired],
        HistoryChoice::Rejected => vec![OrderStatus::Failed],
    }
}

/// A finished order as the History tab shows it: its price is what it filled at, if it did.
fn history_row(
    order: &LiveOrder,
    snapshot: Option<&BrokerSnapshot>,
    source: Option<degenview_market_core::DataSource>,
) -> OrderRow {
    let (size, spend) = rules::base_and_spend(order.size);
    let (label, status_tone) = rules::status_label(order.status);
    OrderRow {
        id: order.id.as_str().to_owned(),
        market: order.product.as_str().to_owned(),
        name: snapshot.map_or_else(
            || order.product.as_str().to_owned(),
            |snapshot| name_in(snapshot, &order.product),
        ),
        side: order.side,
        kind: rules::type_label(order),
        market_order: order.order_type == OrderType::Market,
        triggers: order.stop_price.is_some() && !order.stop_triggered,
        price: order.average_price.or(order.limit_price),
        trigger: None,
        filled: order.filled_size,
        size,
        spend,
        status: RowStatus {
            label,
            tone: tone(status_tone),
        },
        created_ms: order.created_ms,
        working: false,
        can_cancel: false,
        can_edit: false,
        note: order.reason.clone(),
        edit_hint: None,
        cancel_hint: None,
        source,
        tag: None,
        unconfirmed: false,
        pending: false,
        fees: order.fees,
    }
}

fn fill_row(fill: &LiveFill, snapshot: Option<&BrokerSnapshot>) -> FillRow {
    FillRow {
        id: fill.id.clone(),
        time_ms: fill.time_ms,
        market: snapshot.map_or_else(
            || fill.product.as_str().to_owned(),
            |snapshot| name_in(snapshot, &fill.product),
        ),
        side: fill.side,
        price: snapshot
            .and_then(|snapshot| snapshot.product(&fill.product))
            .map_or_else(
                || rules::display(fill.price),
                |spec| rules::price_display(fill.price, spec),
            ),
        size: fill.size,
        fee: fill.fee,
        order: fill.order_id.as_str().to_owned(),
    }
}

/// Said when the journal holds unconfirmed orders that are not this account's.
fn held_elsewhere_text(count: usize) -> String {
    tr_n!(
        count,
        "{count} unconfirmed order belongs to a different account. It is left untouched here and checked when that account is connected.",
        "{count} unconfirmed orders belong to a different account. They are left untouched here and checked when that account is connected."
    )
}

fn tone(tone: StatusTone) -> Tone {
    match tone {
        StatusTone::Good => Tone::Good,
        StatusTone::Warning => Tone::Warning,
        StatusTone::Bad => Tone::Bad,
        StatusTone::Neutral => Tone::Neutral,
    }
}

fn reading_again(reason: &str) -> String {
    tr!(
        "Reconnecting ({reason}). What is shown may be out of date.",
        reason = reason
    )
}

fn state_of(snapshot: &BrokerSnapshot) -> BackendState {
    match &snapshot.status {
        Status::Connecting | Status::Syncing => BackendState::Connecting,
        Status::Live if snapshot.journal_error.is_some() => BackendState::Paused(
            broker::chart::Unavailable::JournalUnreadable
                .text()
                .to_owned(),
        ),
        Status::Live => BackendState::Ready,
        // A venue that is only read has no orders to pause.
        Status::Reconnecting { reason, .. } if is_read_only(snapshot.broker) => {
            BackendState::Paused(reading_again(reason))
        }
        Status::Reconnecting { reason, .. } => BackendState::Paused(tr!(
            "Reconnecting ({reason}). New orders are paused.",
            reason = reason
        )),
        Status::Failed(error) => BackendState::NeedsAttention(error.to_string()),
        Status::Stopped => BackendState::NotConnected,
    }
}

fn unavailable(reason: broker::chart::Unavailable) -> Unavailable {
    use broker::chart::Unavailable as Why;
    let kind = match reason {
        Why::NotAMarket | Why::OtherSource | Why::UnknownMarket | Why::MarketNotOffered => {
            UnavailableKind::NotThisVenue
        }
        Why::NotConnected | Why::NotLive | Why::RulesNotRead => UnavailableKind::Waiting,
        _ => UnavailableKind::Blocked,
    };
    Unavailable {
        kind,
        text: reason.text().to_owned(),
    }
}

/// The broker's times in force as the sheet names them. Good-til-date needs a date the sheet does
/// not ask for, so it is not offered.
fn times_in_force(kinds: &[TifKind]) -> Vec<TimeInForce> {
    kinds
        .iter()
        .filter_map(|tif| match tif {
            TifKind::Day => Some(TimeInForce::Day),
            TifKind::GoodTilCancelled => Some(TimeInForce::GoodTilCancelled),
            TifKind::ImmediateOrCancel => Some(TimeInForce::ImmediateOrCancel),
            TifKind::FillOrKill => Some(TimeInForce::FillOrKill),
            TifKind::GoodTilDate => None,
        })
        .collect()
}

fn caps_of(caps: &Capabilities) -> TicketCaps {
    TicketCaps {
        order_classes: caps
            .order_types
            .iter()
            .filter_map(|kind| match kind {
                OrderType::Market => Some(OrderClass::Market),
                OrderType::Limit => Some(OrderClass::Limit),
                OrderType::StopLimit => Some(OrderClass::StopLimit),
                // Kinds of orders only listed, or offered on a position and not in the sheet.
                OrderType::StopMarket
                | OrderType::TakeProfit
                | OrderType::TakeProfitMarket
                | OrderType::Other => None,
            })
            .collect(),
        time_in_force: times_in_force(&caps.tif),
        stop_limit_time_in_force: times_in_force(&caps.stop_limit_tif),
        post_only: caps.post_only,
        reduce_only: caps.allows_reduce_only(),
        margin: caps.margin.is_some(),
        brackets: caps.brackets,
        quote_sized_market: caps.quote_sized_market,
        // On margin a sell opens a short; nothing has to be held.
        shorting: caps.margin.is_some(),
        edit_in_place: caps.native_edit || caps.atomic_replace,
    }
}

/// The data source whose logo the broker's markets wear.
fn source_of(broker: degenview_brokers::BrokerId) -> Option<degenview_market_core::DataSource> {
    let slug = degenview_brokers::registry::by_id(broker)?
        .descriptor()
        .market_source;
    degenview_market_core::DataSource::from_watchlist_slug(slug)
}

fn order_row(view: &OrderView, snapshot: &BrokerSnapshot) -> OrderRow {
    let order = &view.order;
    let working = order.status.is_working();
    let (label, status_tone) = match view.overlay.map(|overlay| overlay.kind) {
        Some(OverlayKind::CancelRequested) if working => {
            (tr!("Cancel requested"), StatusTone::Warning)
        }
        Some(OverlayKind::EditRequested { .. }) if working => {
            (tr!("Edit requested"), StatusTone::Warning)
        }
        _ => rules::status_label(order.status),
    };
    let caps = snapshot.capabilities_of(&order.product);
    let (size, spend) = rules::base_and_spend(order.size);
    // One that can be asked for changes: it works, and the venue is not only read.
    let is_ours = working && !is_read_only(snapshot.broker);
    let can_cancel = is_ours
        && view.overlay.is_none()
        && order.status != degenview_brokers::OrderStatus::CancelQueued;
    OrderRow {
        id: order.id.as_str().to_owned(),
        market: order.product.as_str().to_owned(),
        name: name_in(snapshot, &order.product),
        side: order.side,
        kind: rules::type_label(order),
        market_order: order.order_type == OrderType::Market,
        triggers: order.stop_price.is_some() && !order.stop_triggered,
        price: order.limit_price.or(order.stop_price),
        trigger: order.limit_price.and(order.stop_price),
        filled: order.filled_size,
        size,
        spend,
        status: RowStatus {
            label,
            tone: tone(status_tone),
        },
        created_ms: order.created_ms,
        working,
        can_cancel,
        can_edit: !is_read_only(snapshot.broker)
            && rules::edit_blocker(order, caps, view.overlay.is_some()).is_none(),
        note: order.reason.clone(),
        edit_hint: rules::request_in_progress(view)
            .or_else(|| rules::edit_blocker(order, caps, false))
            .filter(|_| is_ours)
            .map(str::to_owned),
        cancel_hint: rules::request_in_progress(view)
            .filter(|_| is_ours && !can_cancel)
            .map(str::to_owned),
        source: source_of(snapshot.broker),
        tag: None,
        unconfirmed: false,
        pending: false,
        fees: order.fees,
    }
}

/// Positions read longer ago than this say how old they are.
const POSITIONS_STALE_MS: i64 = 30_000;

/// Whether the venue is only read.
fn is_read_only(broker: degenview_brokers::BrokerId) -> bool {
    degenview_brokers::registry::by_id(broker).is_some_and(|b| b.descriptor().read_only)
}

fn pnl_figure(pnl: Decimal, asset: &str) -> (String, StatTone) {
    let tone = match pnl.cmp(&Decimal::ZERO) {
        std::cmp::Ordering::Greater => StatTone::Profit,
        std::cmp::Ordering::Less => StatTone::Loss,
        std::cmp::Ordering::Equal => StatTone::Neutral,
    };
    let sign = if pnl > Decimal::ZERO { "+" } else { "" };
    (format!("{sign}{}", money::money(pnl, asset)), tone)
}

/// A position's own prices (its average entry, its mark, its liquidation price) with the digits its
/// market has, or as the venue wrote them when the market's rules are not read.
fn position_price(snapshot: &BrokerSnapshot, position: &Position, price: Decimal) -> String {
    snapshot.product(&position.product).map_or_else(
        || rules::display(price),
        |spec| rules::worked_out_price_display(price, spec),
    )
}

/// What `order` does for a position it would close, when it waits for a price to do it.
fn role_of(order: &LiveOrder) -> Option<TriggerRole> {
    match order.order_type {
        OrderType::StopMarket | OrderType::StopLimit => Some(TriggerRole::StopLoss),
        OrderType::TakeProfit | OrderType::TakeProfitMarket => Some(TriggerRole::TakeProfit),
        _ => None,
    }
}

/// The short type on an order's line. A stop is called a stop loss only where the venue says that it
/// can do nothing but close a position held: in hedge mode one on the same side may open another.
pub(crate) fn chart_tag(order: &LiveOrder, positions: &[Position]) -> &'static str {
    let protects = || {
        let closes = |held| order.closes(held) == Closes::Yes;
        positions.iter().any(closes)
    };
    match order.order_type {
        OrderType::StopLimit if protects() => "SL-LMT",
        OrderType::StopLimit => "STP-LMT",
        OrderType::StopMarket if protects() => "SL",
        OrderType::StopMarket => "STP",
        OrderType::TakeProfit => "TP-LMT",
        OrderType::TakeProfitMarket => "TP",
        OrderType::Market => "MKT",
        _ => "LMT",
    }
}

pub(crate) fn position_rows(snapshot: &BrokerSnapshot) -> Vec<PositionRow> {
    snapshot
        .positions
        .iter()
        .map(|position| {
            let price = |price| position_price(snapshot, position, price);
            PositionRow {
                product: position.product.as_str().to_owned(),
                market: name_in(snapshot, &position.product),
                source: source_of(snapshot.broker),
                long: position.side == PositionSide::Long,
                size: position.size,
                entry: price(position.entry_price),
                mark: position.mark_price.map(price),
                liquidation: position.liquidation_price.map(price),
                leverage: position.leverage,
                isolated: position
                    .margin_mode
                    .map(|mode| mode == MarginMode::Isolated),
                margin: position
                    .margin
                    .map(|margin| money::money(margin, &position.settle_asset)),
                pnl: position
                    .unrealized_pnl
                    .map(|pnl| pnl_figure(pnl, &position.settle_asset)),
                stop_loss: protection(snapshot, position, TriggerRole::StopLoss),
                take_profit: protection(snapshot, position, TriggerRole::TakeProfit),
                protect_hint: protect_blocker(snapshot, position).map(str::to_owned),
            }
        })
        .collect()
}

/// Why no stop loss or take profit can be placed on `position`, or `None` when one can.
fn protect_blocker(snapshot: &BrokerSnapshot, position: &Position) -> Option<&'static str> {
    match snapshot.capabilities_of(&position.product) {
        None => Some(not_read_text()),
        Some(caps) if !caps.order_types.contains(&OrderType::StopMarket) => {
            Some(tr!("This broker takes no stop loss or take profit here."))
        }
        Some(_) => None,
    }
}

/// What of `role` waits at the venue for `position`: only orders it lists as open, never one that
/// was typed or is on its way.
fn protection(
    snapshot: &BrokerSnapshot,
    position: &Position,
    role: TriggerRole,
) -> Option<Protection> {
    // Before the first list of orders nothing is known about them.
    snapshot.last_sync_ms?;
    let orders = snapshot.orders.iter().map(|view| &view.order);
    let spec = snapshot.product(&position.product);
    Some(protection_by(orders, position, role, spec))
}

/// The same from the `orders` listed. One that the venue does not say enough of is not counted: it is
/// told apart, so that the position reads neither as protected nor as if nothing waited.
fn protection_by<'a>(
    orders: impl Iterator<Item = &'a LiveOrder>,
    position: &Position,
    role: TriggerRole,
    spec: Option<&ProductSpec>,
) -> Protection {
    let (mut waiting, mut unclear) = (Vec::new(), Vec::new());
    for order in orders {
        let waits = role_of(order) == Some(role)
            && order.status == OrderStatus::Open
            && !order.stop_triggered;
        // One without a size of its own is for the whole position.
        let size = order
            .size
            .map_or(Some(position.size), |_| order.remaining_base());
        let (Some(price), Some(size)) = (order.stop_price.filter(|_| waits), size) else {
            continue;
        };
        match order.closes(position) {
            Closes::Yes => waiting.push((price, size)),
            Closes::NotKnown => unclear.push((price, size)),
            Closes::No => {}
        }
    }
    // A long loses as the price falls and gains as it rises, a short the other way round.
    let falling = (position.side == PositionSide::Long) == (role == TriggerRole::StopLoss);
    for orders in [&mut waiting, &mut unclear] {
        orders.sort();
        if falling {
            orders.reverse();
        }
    }
    // Prices the user set: as they are, to the last digit.
    let exactly = |(price, _): &(Decimal, Decimal)| {
        spec.map_or_else(
            || rules::display(*price),
            |spec| rules::price_display(*price, spec),
        )
    };
    let covered: Decimal = waiting.iter().map(|(_, size)| *size).sum();
    Protection {
        triggers: waiting.iter().map(exactly).collect(),
        unclear: unclear.iter().map(exactly).collect(),
        covered: covered.min(position.size),
        size: position.size,
    }
}

/// The account's margin, the asset holding the most first: a venue lists them in no stated order.
fn margins(snapshot: &BrokerSnapshot) -> Vec<&MarginSummary> {
    let mut margins: Vec<&MarginSummary> = snapshot.margin.iter().collect();
    margins.sort_by_key(|margin| std::cmp::Reverse(margin.equity.unwrap_or_default()));
    margins
}

/// Whether what was last read about positions can no longer be taken for current.
fn positions_stale(snapshot: &BrokerSnapshot) -> bool {
    snapshot.status != Status::Live
        || positions_age_ms(snapshot).is_some_and(|age| age > POSITIONS_STALE_MS)
}

fn positions_age_ms(snapshot: &BrokerSnapshot) -> Option<i64> {
    snapshot
        .positions_ms
        .map(|read| degenview_brokers::Clock::now_ms(&degenview_brokers::SystemClock) - read)
}

/// The strip of a venue with positions: the venue's own margin figures.
pub(crate) fn margin_stats(snapshot: &BrokerSnapshot) -> AccountStats {
    let margins = margins(snapshot);
    let margin = margins.first().copied();
    let figure = |value: Option<Decimal>| {
        margin.zip(value).map_or_else(
            || "—".to_owned(),
            |(margin, value)| money::money(value, &margin.asset),
        )
    };
    // Where the venue states it for each position alone, the total is their sum.
    let summed = |asset: &str| -> Option<Decimal> {
        let of_asset = |position: &&Position| position.settle_asset == asset;
        let positions: Vec<&Position> = snapshot.positions.iter().filter(of_asset).collect();
        if positions.is_empty() {
            return None;
        }
        positions
            .into_iter()
            .map(|position| position.unrealized_pnl)
            .sum()
    };
    let pnl = margin.and_then(|m| {
        m.unrealized_pnl
            .or_else(|| summed(&m.asset))
            .map(|pnl| pnl_figure(pnl, m.asset.as_str()))
    });
    let cell = |title: String, value: String, tone, help: String| StatCell {
        title,
        value,
        tone,
        help,
    };
    let mut cells = vec![
        cell(
            tr!("Available margin").to_owned(),
            figure(margin.and_then(|m| m.available_margin)),
            StatTone::Neutral,
            tr!("Free to open new positions").to_owned(),
        ),
        cell(
            tr!("Used margin").to_owned(),
            figure(margin.and_then(|m| m.used_margin)),
            StatTone::Neutral,
            tr!("Held by open positions and orders").to_owned(),
        ),
        cell(
            tr!("Unrealized P&L").to_owned(),
            pnl.as_ref()
                .map_or_else(|| "—".to_owned(), |(text, _)| text.clone()),
            pnl.map_or(StatTone::Neutral, |(_, tone)| tone),
            tr!("Profit or loss of the open positions at the mark price").to_owned(),
        ),
        cell(
            tr!("Positions").to_owned(),
            if snapshot.positions_ms.is_some() {
                snapshot.positions.len().to_string()
            } else {
                "—".to_owned()
            },
            StatTone::Neutral,
            tr!("Open positions").to_owned(),
        ),
    ];
    // Money of another kind is stated apart: adding the two would invent a rate between them.
    for other in margins.iter().skip(1) {
        let stated = |value: Option<Decimal>| {
            value.map_or_else(|| "—".to_owned(), |v| money::money(v, &other.asset))
        };
        if other.equity.is_some_and(|equity| !equity.is_zero()) {
            cells.push(cell(
                tr!("{asset} equity", asset = other.asset),
                stated(other.equity),
                StatTone::Neutral,
                tr!(
                    "Available {available}, used {used}",
                    available = stated(other.available_margin),
                    used = stated(other.used_margin)
                ),
            ));
        }
    }
    if let Some(fees) = &snapshot.fees
        && let (Some(maker), Some(taker)) = (fees.maker_rate, fees.taker_rate)
    {
        cells.push(cell(
            tr!("Fees").to_owned(),
            format!("{} / {}", money::percent(maker), money::percent(taker)),
            StatTone::Neutral,
            tr!("Maker / taker").to_owned(),
        ));
    }
    AccountStats {
        hero: Hero {
            title: tr!("Equity").to_owned(),
            value: figure(margin.and_then(|m| m.equity)),
            help: None,
            note: None,
        },
        cells,
    }
}

/// Every order the broker knows of: those being sent first, then the rest newest first.
pub(crate) fn order_rows(snapshot: &BrokerSnapshot) -> Vec<OrderRow> {
    let mut rows: Vec<OrderRow> = snapshot
        .pending
        .iter()
        .map(|pending| pending_row(pending, snapshot))
        .collect();
    let mut orders: Vec<OrderRow> = snapshot
        .orders
        .iter()
        .map(|view| order_row(view, snapshot))
        .collect();
    orders.sort_by_key(|row| std::cmp::Reverse(row.created_ms));
    rows.extend(orders);
    rows
}

fn pending_row(pending: &PendingView, snapshot: &BrokerSnapshot) -> OrderRow {
    let draft = &pending.draft;
    let (kind, price, trigger, size, spend) = match &draft.kind {
        OrderKind::Market {
            size: OrderSize::Base(size),
        } => (tr_c!("order type", "Market"), None, None, Some(*size), None),
        OrderKind::Market {
            size: OrderSize::Quote(amount),
        } => (
            tr_c!("order type", "Market"),
            None,
            None,
            None,
            Some(*amount),
        ),
        OrderKind::Limit {
            base_size, price, ..
        } => (
            tr_c!("order type", "Limit"),
            Some(*price),
            None,
            Some(*base_size),
            None,
        ),
        OrderKind::StopLimit {
            base_size,
            limit_price,
            stop_price,
            ..
        } => (
            tr_c!("order type", "Stop-limit"),
            Some(*limit_price),
            Some(*stop_price),
            Some(*base_size),
            None,
        ),
        OrderKind::Trigger {
            base_size,
            trigger_price,
            role,
        } => (
            match role {
                TriggerRole::StopLoss => tr!("Stop loss"),
                TriggerRole::TakeProfit => tr!("Take profit"),
            },
            Some(*trigger_price),
            None,
            Some(*base_size),
            None,
        ),
    };
    let unconfirmed = pending.state == PendingState::Unknown;
    let waits_for = if unconfirmed {
        tr!("The order is not confirmed yet. Check it in the orders panel first.")
    } else {
        tr!("The order is still being sent.")
    };
    OrderRow {
        id: pending.client_id.0.clone(),
        market: draft.product.as_str().to_owned(),
        name: name_in(snapshot, &draft.product),
        side: draft.side,
        kind: kind.to_owned(),
        market_order: matches!(draft.kind, OrderKind::Market { .. }),
        triggers: matches!(
            draft.kind,
            OrderKind::StopLimit { .. } | OrderKind::Trigger { .. }
        ),
        price,
        trigger,
        filled: Decimal::ZERO,
        size,
        spend,
        status: if unconfirmed {
            RowStatus {
                label: tr_c!("order status", "Unconfirmed"),
                tone: Tone::Warning,
            }
        } else {
            RowStatus {
                label: tr_c!("order status", "Sending…"),
                tone: Tone::Neutral,
            }
        },
        created_ms: Some(pending.created_ms),
        working: true,
        can_cancel: false,
        can_edit: false,
        note: None,
        edit_hint: Some(waits_for.to_owned()),
        cancel_hint: Some(waits_for.to_owned()),
        source: source_of(snapshot.broker),
        tag: None,
        unconfirmed,
        pending: true,
        fees: Decimal::ZERO,
    }
}

/// What a draft needs to be read against one market at this broker.
pub(super) struct Market {
    snapshot: Arc<BrokerSnapshot>,
    pub(super) spec: ProductSpec,
    pub(super) caps: Capabilities,
    quote: Option<Quote>,
}

impl Market {
    pub(super) fn context(&self) -> TicketContext<'_> {
        TicketContext {
            spec: &self.spec,
            caps: &self.caps,
            quote: self.quote.as_ref(),
            balances: &self.snapshot.balances,
            positions: &self.snapshot.positions,
            fees: self.snapshot.fees.as_ref(),
            now_ms: crate::clock::now_ms(),
        }
    }
}

fn ticket_of(draft: &TradeDraft) -> TicketDraft {
    TicketDraft {
        side: draft.side,
        kind: match draft.class {
            OrderClass::Market => TicketKind::Market,
            OrderClass::Limit | OrderClass::Stop => TicketKind::Limit,
            OrderClass::StopLimit => TicketKind::StopLimit,
        },
        size_text: draft.size_text.clone(),
        spend_in_quote: draft.spend_in_quote,
        price_text: draft.price_text.clone(),
        stop_text: draft.stop_text.clone(),
        tif: match draft.tif {
            TimeInForce::Day => TicketTif::Day,
            TimeInForce::ImmediateOrCancel => TicketTif::ImmediateOrCancel,
            TimeInForce::FillOrKill => TicketTif::FillOrKill,
            TimeInForce::GoodTilCancelled => TicketTif::GoodTilCancelled,
        },
        post_only: draft.post_only,
        reduce_only: draft.reduce_only,
    }
}

fn name_in(snapshot: &BrokerSnapshot, product: &ProductId) -> String {
    rules::market_name(product, snapshot.product(product))
}

pub(super) fn not_read_text() -> &'static str {
    tr!("The market's rules have not been read yet.")
}

/// What is wrong with a ticket and what it would come to. A field left empty is not yet a fault;
/// the ticket reports it as one, so it is dropped.
pub(super) fn check_ticket(
    ticket: &TicketDraft,
    missing: Vec<DraftField>,
    context: &TicketContext,
) -> DraftCheck {
    let issues = ticket
        .issues(context)
        .into_iter()
        .map(|issue| DraftIssue::new(field_of(issue.field), rules::issue_text(&issue)))
        .filter(|issue| !missing.contains(&issue.field))
        .collect();
    let estimate = ticket.estimate(context);
    let reduce_only = ticket.only_reduces(context);
    let by_itself = TicketDraft {
        reduce_only: None,
        ..ticket.clone()
    };
    DraftCheck {
        reduce_only,
        may_turn_round: ticket.kind == TicketKind::Limit
            && ticket.tif == TicketTif::GoodTilCancelled
            && !reduce_only
            && by_itself.only_reduces(context),
        issues,
        missing,
        estimate: Estimate {
            reference: estimate.reference,
            notional: estimate.notional,
            fee: estimate.fee,
            margin: None,
        },
    }
}

fn order_of(ticket: &TicketDraft, market: &Market) -> Result<OrderDraft, String> {
    ticket.build(&market.context()).map_err(|issues| {
        issues.first().map_or_else(
            || "The order is not complete.".to_owned(),
            rules::issue_text,
        )
    })
}

/// Asks the venue what an order would do.
pub(super) fn ask_preview(
    runtime: &BrokerRuntime,
    ticket: &TicketDraft,
    market: &Market,
    binding: &Binding,
) -> Task<Result<PreviewResult, String>> {
    let order = match order_of(ticket, market) {
        Ok(order) => order,
        Err(text) => return Task::ready(Err(text)),
    };
    let pending = runtime.preview(order, AccountId::new(binding.account.as_str()));
    answer(pending, |preview| PreviewResult {
        accepted: preview.is_acceptable(),
        total: preview.order_total,
        fee: preview.fees,
        average_price: preview.estimated_average_price,
        problems: preview.problems.iter().map(|p| p.text.clone()).collect(),
        approves: preview.approved(),
        warnings: preview.warnings,
        position: preview.position,
    })
}

/// Sends an order with what the user approved of it, to the connection it was reviewed against.
pub(super) fn send_order(
    runtime: &BrokerRuntime,
    ticket: &TicketDraft,
    approved: Approved,
    market: &Market,
    binding: &Binding,
) -> Task<SubmitResult> {
    let order = match order_of(ticket, market) {
        Ok(order) => OrderDraft { approved, ..order },
        Err(text) => return Task::ready(Err(text)),
    };
    let pending = runtime.submit(order, AccountId::new(binding.account.as_str()));
    answer(pending, |placed| Submitted {
        id: placed.order_id.as_str().to_owned(),
    })
}

fn field_of(field: TicketField) -> DraftField {
    match field {
        TicketField::Size => DraftField::Size,
        TicketField::Price | TicketField::LimitPrice => DraftField::Price,
        TicketField::StopPrice => DraftField::StopPrice,
        TicketField::TimeInForce => DraftField::TimeInForce,
        TicketField::Type => DraftField::Order,
    }
}

fn no_stop() -> &'static str {
    tr!("This broker has no plain stop order. Use a stop limit.")
}

fn cancel_text(outcome: CancelOutcome) -> CancelResult {
    match outcome {
        CancelOutcome::Requested => Ok(()),
        CancelOutcome::AlreadyFilled => Err(tr!("It filled before the cancel arrived.").to_owned()),
        CancelOutcome::NotFound => {
            Err(tr!("The broker does not know this order any more.").to_owned())
        }
        CancelOutcome::BeingReplaced => {
            Err(tr!("The order is being changed. Try again in a moment.").to_owned())
        }
        CancelOutcome::Rejected(text) => Err(text),
        CancelOutcome::Unknown(_) => Err(tr!(
            "The cancel was sent but the answer was lost. The order is being checked."
        )
        .to_owned()),
    }
}

impl TradingBackend for BrokerBackend {
    fn info(&self) -> VenueInfo {
        let descriptor = self.broker.descriptor();
        let kind = if descriptor.real_money {
            VenueKind::Live
        } else {
            VenueKind::Test
        };
        VenueInfo {
            venue: TradingVenue::Broker(descriptor.id),
            name: descriptor.display_name.to_owned(),
            kind,
            summary: if descriptor.read_only {
                tr!(
                    "Experimental: reads your {broker} account. Orders are not placed from here.",
                    broker = descriptor.display_name
                )
            } else if descriptor.real_money && descriptor.experimental {
                tr!(
                    "Experimental: real orders on your {broker} account. Not yet checked with a real key.",
                    broker = descriptor.display_name
                )
            } else if descriptor.real_money {
                tr!(
                    "Real orders on your {broker} account.",
                    broker = descriptor.display_name
                )
            } else {
                tr!(
                    "Practice orders on {broker}'s test environment. No real money.",
                    broker = descriptor.display_name
                )
            },
            needs_no_credentials: descriptor.credential_fields.is_empty(),
        }
    }

    fn state(&self) -> BackendState {
        match self.host.connection(self.id()) {
            Connection::NotConfigured => BackendState::NotConnected,
            Connection::Saved => BackendState::Connecting,
            Connection::Running(snapshot) => state_of(&snapshot),
        }
    }

    fn account(&self) -> Option<AccountStrip> {
        let snapshot = self.snapshot()?;
        let account = snapshot
            .session
            .as_ref()
            .and_then(|session| session.accounts.first())?;
        Some(AccountStrip {
            id: account.id.as_str().to_owned(),
            label: account_label(&account.label, account.id.as_str()),
            equity: margins(&snapshot).first().and_then(|margin| {
                margin
                    .equity
                    .map(|equity| Amount::new(equity, margin.asset.clone()))
            }),
        })
    }

    fn stats(&self) -> Option<AccountStats> {
        let snapshot = self.snapshot()?;
        if self.holds_positions() {
            // The margin in the strip comes with the positions: both stay fresh while it shows.
            if let Some(runtime) = self.host.runtime(self.id()) {
                runtime.want_positions();
            }
            return Some(margin_stats(&snapshot));
        }
        let currency = valuation::valuation_currency(&snapshot.balances);
        // Prices come from the market that pairs the asset with the valuation currency. Asking is
        // cheap and only done while the strip is drawn, and only for assets actually held.
        let valuation = valuation::value(&snapshot.balances, &currency, |asset| {
            let spec = snapshot
                .products
                .iter()
                .find(|spec| spec.base == asset && spec.quote == currency)?;
            self.host.want_quote(self.id(), &spec.id);
            self.host.quote(self.id(), &spec.id)?.mark()
        });
        let money = |value| money::money(value, &currency);
        let working = snapshot
            .orders
            .iter()
            .filter(|view| view.order.status.is_working())
            .count()
            + snapshot.pending.len();
        let note = if valuation.assets == 0 {
            None
        } else {
            let assets = tr_n!(valuation.assets, "{count} asset", "{count} assets");
            Some(HeroNote {
                trend: Trend::Flat,
                text: if valuation.unpriced.is_empty() {
                    assets
                } else {
                    tr!(
                        "{assets} · {unpriced} unpriced",
                        assets = assets,
                        unpriced = valuation.unpriced.len()
                    )
                },
                tone: if valuation.unpriced.is_empty() {
                    StatTone::Neutral
                } else {
                    StatTone::Thin
                },
                label: String::new(),
            })
        };
        let mut cells = vec![
            StatCell {
                title: tr!("Cash").to_owned(),
                value: money(valuation.cash),
                tone: StatTone::Neutral,
                help: tr!("{currency} free to spend", currency = currency),
            },
            StatCell {
                title: tr!("On hold").to_owned(),
                value: money(valuation.on_hold),
                tone: StatTone::Neutral,
                help: tr!("Committed to open orders").to_owned(),
            },
            StatCell {
                title: tr!("Holdings").to_owned(),
                value: money(valuation.holdings),
                tone: StatTone::Neutral,
                help: tr!(
                    "Everything held except {currency}, at the latest prices",
                    currency = currency
                ),
            },
            StatCell {
                title: tr!("Open orders").to_owned(),
                value: working.to_string(),
                tone: StatTone::Neutral,
                help: tr!("Orders resting at the broker or being sent").to_owned(),
            },
        ];
        if let Some(fees) = &snapshot.fees
            && let (Some(maker), Some(taker)) = (fees.maker_rate, fees.taker_rate)
        {
            cells.push(StatCell {
                title: tr!("Fees").to_owned(),
                value: format!("{} / {}", money::percent(maker), money::percent(taker)),
                tone: StatTone::Neutral,
                help: tr!("Maker / taker, {tier}", tier = fees.tier),
            });
        }
        let help = (!valuation.unpriced.is_empty()).then(|| {
            tr!(
                "An estimate: {assets} could not be priced and is left out.",
                assets = valuation.unpriced.join(", ")
            )
        });
        Some(AccountStats {
            hero: Hero {
                title: tr!("Equity").to_owned(),
                value: if valuation.assets == 0 {
                    "—".to_owned()
                } else {
                    format!("≈ {}", money(valuation.equity))
                },
                help,
                note,
            },
            cells,
        })
    }

    fn available(&self, market: &MarketRef, side: Side) -> Option<Amount> {
        let snapshot = self.snapshot().filter(|_| !self.holds_positions())?;
        let product = self.product(market)?;
        let spec = snapshot.product(&product)?;
        let asset = match side {
            Side::Buy => &spec.quote,
            Side::Sell => &spec.base,
        };
        let available = snapshot
            .balances
            .iter()
            .filter(|balance| &balance.asset == asset)
            .map(|balance| balance.available)
            .sum::<Decimal>();
        Some(Amount::new(available, asset.clone()))
    }

    fn market(&self, market: &MarketRef) -> MarketAccess {
        let snapshot = self.snapshot();
        match broker::chart::chart_trading(self.broker, Some(market), snapshot.as_deref(), false) {
            ChartTrading::Unavailable(reason) => MarketAccess::Unavailable(unavailable(reason)),
            ChartTrading::Ready { product } => {
                let ready = snapshot.as_deref().and_then(|snapshot| {
                    let spec = snapshot.product(&product)?;
                    let caps = snapshot.capabilities_of(&product)?;
                    Some(MarketRules {
                        name: spec.display_name.clone(),
                        base_asset: spec.base.clone(),
                        quote_asset: spec.quote.clone(),
                        price_unit: spec.quote.clone(),
                        price_step: PriceStep::of(spec),
                        price_precision: spec.price_increment,
                        size_increment: spec.base_increment,
                        min_size: spec.base_min,
                        min_notional: spec.quote_min,
                        caps: caps_of(caps),
                    })
                });
                match ready {
                    Some(rules) => MarketAccess::Ready(Box::new(rules)),
                    None => MarketAccess::Unavailable(unavailable(
                        broker::chart::Unavailable::RulesNotRead,
                    )),
                }
            }
        }
    }

    fn quote(&self, market: &MarketRef) -> Option<QuoteView> {
        let product = self.product(market)?;
        self.host.want_quote(self.id(), &product);
        let quote = self.host.quote(self.id(), &product)?;
        Some(QuoteView {
            bid: quote.bid,
            ask: quote.ask,
            last: quote.last,
        })
    }

    fn orders(&self) -> Vec<OrderRow> {
        self.snapshot()
            .map_or_else(Vec::new, |snapshot| order_rows(&snapshot))
    }

    fn check(&self, market: &MarketRef, draft: &TradeDraft) -> DraftCheck {
        let missing = draft.missing();
        let Some(found) = self.market_of(market) else {
            return DraftCheck {
                issues: vec![DraftIssue::new(DraftField::Order, not_read_text())],
                missing,
                ..DraftCheck::default()
            };
        };
        if draft.class == OrderClass::Stop {
            return DraftCheck {
                issues: vec![DraftIssue::new(DraftField::Order, no_stop())],
                missing,
                ..DraftCheck::default()
            };
        }
        check_ticket(&ticket_of(draft), missing, &found.context())
    }

    fn max_size(&self, market: &MarketRef, side: Side, price: Option<Decimal>) -> Option<Decimal> {
        // On margin the size is not bounded by a balance, and the venue's preview says what is.
        let found = self
            .market_of(market)
            .filter(|found| found.caps.margin.is_none())?;
        let available = |asset: &str| -> Decimal {
            found
                .snapshot
                .balances
                .iter()
                .filter(|balance| balance.asset == asset)
                .map(|balance| balance.available)
                .sum()
        };
        let size = match side {
            Side::Sell => available(&found.spec.base),
            Side::Buy => {
                let price = price
                    .or_else(|| {
                        found
                            .quote
                            .as_ref()
                            .and_then(|quote| quote.ask.or(quote.last))
                    })
                    .filter(|price| *price > Decimal::ZERO)?;
                available(&found.spec.quote) / price
            }
        };
        let size = floor_to_increment(size, found.spec.base_increment);
        (size >= found.spec.base_min && size > Decimal::ZERO).then_some(size)
    }

    fn binding(&self) -> Binding {
        self.snapshot()
            .and_then(|snapshot| {
                snapshot.account.as_ref().map(|account| Binding {
                    account: account.id.as_str().to_owned(),
                    generation: snapshot.generation,
                    connected: snapshot.connected,
                })
            })
            .unwrap_or_default()
    }

    fn preview(
        &self,
        market: &MarketRef,
        draft: &TradeDraft,
        binding: &Binding,
    ) -> Task<Result<PreviewResult, String>> {
        let Some(found) = self.market_of(market) else {
            return Task::ready(Err(not_read_text().to_owned()));
        };
        let runtime = match self.runtime_for(binding) {
            Ok(runtime) => runtime,
            Err(text) => return Task::ready(Err(text)),
        };
        ask_preview(&runtime, &ticket_of(draft), &found, binding)
    }

    fn submit(
        &self,
        market: &MarketRef,
        draft: &TradeDraft,
        binding: &Binding,
    ) -> Task<SubmitResult> {
        let Some(found) = self.market_of(market) else {
            return Task::ready(Err(not_read_text().to_owned()));
        };
        // The runtime the order was reviewed against, or none: never "whatever is connected now".
        let runtime = match self.runtime_for(binding) {
            Ok(runtime) => runtime,
            Err(text) => return Task::ready(Err(text)),
        };
        send_order(&runtime, &ticket_of(draft), draft.approved, &found, binding)
    }

    fn notes(&self) -> Vec<Note> {
        let Some(snapshot) = self.snapshot() else {
            return Vec::new();
        };
        let note = |text: String, error: bool| Note { text, error };
        match &snapshot.status {
            Status::Failed(error) => {
                vec![note(
                    format!("{error} Open Settings to enter a new key."),
                    true,
                )]
            }
            Status::Reconnecting { reason, .. } if is_read_only(snapshot.broker) => {
                vec![note(reading_again(reason), false)]
            }
            Status::Reconnecting { reason, .. } => vec![note(
                format!(
                    "Reconnecting ({reason}) What is shown may be out of date, and new orders are paused."
                ),
                false,
            )],
            _ => {
                let mut notes = Vec::new();
                let read_only = is_read_only(snapshot.broker);
                if read_only {
                    notes.push(note(
                        tr!("This connection only reads. Orders are not placed from here.")
                            .to_owned(),
                        false,
                    ));
                }
                if self.holds_positions()
                    && let Some(age) =
                        positions_age_ms(&snapshot).filter(|age| *age > POSITIONS_STALE_MS)
                {
                    notes.push(note(
                        tr_n!(
                            age / 1000,
                            "Positions were last read {count} second ago.",
                            "Positions were last read {count} seconds ago."
                        ),
                        true,
                    ));
                }
                if !read_only
                    && snapshot
                        .session
                        .as_ref()
                        .is_some_and(|session| !session.permissions.can_trade)
                {
                    notes.push(note(
                        "This key can view but not trade. Create a key with the Trade permission to place orders."
                            .to_owned(),
                        false,
                    ));
                }
                if let Some(error) = &snapshot.journal_error {
                    notes.push(note(error.to_string(), true));
                }
                if snapshot.held_elsewhere > 0 {
                    notes.push(note(held_elsewhere_text(snapshot.held_elsewhere), false));
                }
                if let Some(error) = &snapshot.last_error {
                    notes.push(note(error.clone(), true));
                }
                notes
            }
        }
    }

    fn can_order(&self) -> bool {
        self.snapshot().is_some_and(|snapshot| {
            !is_read_only(snapshot.broker)
                && snapshot.can_send_orders()
                && snapshot
                    .session
                    .as_ref()
                    .is_some_and(|session| session.permissions.can_trade)
        })
    }

    fn recent_fills(&self) -> Vec<FillRow> {
        self.snapshot().map_or_else(Vec::new, |snapshot| {
            snapshot
                .fills
                .iter()
                .map(|fill| fill_row(fill, Some(&snapshot)))
                .collect()
        })
    }

    fn balances(&self) -> Vec<BalanceRow> {
        let Some(snapshot) = self.snapshot() else {
            return Vec::new();
        };
        let mut rows: Vec<BalanceRow> = snapshot
            .balances
            .iter()
            .filter(|balance| !balance.total().is_zero())
            .map(|balance| BalanceRow {
                asset: balance.asset.clone(),
                available: balance.available,
                held: balance.held,
            })
            .collect();
        rows.sort_by(|a, b| a.asset.cmp(&b.asset));
        rows
    }

    fn holds_positions(&self) -> bool {
        self.broker.descriptor().positions
    }

    fn read_only(&self) -> bool {
        self.broker.descriptor().read_only
    }

    fn position_venue(&self) -> Option<&dyn PositionVenue> {
        (self.holds_positions() && !self.read_only()).then_some(self as &dyn PositionVenue)
    }

    fn positions(&self) -> Option<Vec<PositionRow>> {
        if let Some(runtime) = self.host.runtime(self.id()) {
            runtime.want_positions();
        }
        self.snapshot()
            .filter(|snapshot| snapshot.positions_ms.is_some())
            .map(|snapshot| position_rows(&snapshot))
    }

    fn chart_unavailable(
        &self,
        market: Option<&MarketRef>,
        replay: bool,
    ) -> Option<broker::chart::Unavailable> {
        broker::chart::chart_trading(self.broker, market, self.snapshot().as_deref(), replay)
            .reason()
    }

    fn chart_lines(&self, market: &MarketRef) -> Option<ChartLines> {
        let snapshot = self.snapshot()?;
        let product = self.product(market)?;
        let spec = snapshot.product(&product);
        let format = |price: Decimal| {
            spec.map_or_else(
                || rules::display(price),
                |spec| rules::price_display(price, spec),
            )
        };
        let orders = snapshot
            .orders
            .iter()
            .filter(|view| view.order.product == product && view.order.status.is_working())
            .filter_map(|view| {
                let order = &view.order;
                let price = order.marker_price()?;
                let caps = snapshot.capabilities_of(&order.product);
                let note = match (view.overlay.map(|overlay| overlay.kind), order.status) {
                    (Some(OverlayKind::CancelRequested), _) | (_, OrderStatus::CancelQueued) => {
                        Some(tr!("cancel requested"))
                    }
                    (Some(_), _) | (_, OrderStatus::EditQueued) => Some(tr!("edit requested")),
                    _ => None,
                };
                Some(ChartOrder {
                    id: order.id.as_str().to_owned(),
                    side: order.side,
                    tag: chart_tag(order, &snapshot.positions),
                    price,
                    price_text: format(price),
                    remaining_text: order
                        .remaining_base()
                        .map_or_else(|| "—".to_owned(), rules::display),
                    note,
                    can_edit: !self.read_only()
                        && rules::edit_blocker(order, caps, view.overlay.is_some()).is_none(),
                    can_cancel: !self.read_only()
                        && view.overlay.is_none()
                        && order.status != OrderStatus::CancelQueued,
                })
            })
            .collect();
        let stale = positions_stale(&snapshot);
        let positions: Vec<ChartPosition> = snapshot
            .positions
            .iter()
            .filter(|position| position.product == product)
            .map(|position| ChartPosition {
                id: format!("{product}:{:?}", position.side),
                long: position.side == PositionSide::Long,
                size_text: rules::display(position.size),
                entry: position.entry_price,
                entry_text: position_price(&snapshot, position, position.entry_price),
                liquidation: position
                    .liquidation_price
                    .map(|price| (price, position_price(&snapshot, position, price))),
                pnl: position
                    .unrealized_pnl
                    .map(|pnl| pnl_figure(pnl, &position.settle_asset)),
                stale,
            })
            .collect();
        if self.holds_positions()
            && let Some(runtime) = self.host.runtime(self.id())
        {
            runtime.want_positions();
        }
        Some(ChartLines {
            positions,
            price_step: spec.map(PriceStep::of),
            orders,
        })
    }

    fn broker_commands(&self) -> Option<&dyn BrokerCommands> {
        Some(self)
    }

    fn cancel(&self, order_id: &str) -> Task<CancelResult> {
        let Some(runtime) = self.host.runtime(self.id()) else {
            return Task::ready(Err(not_connected_text().to_owned()));
        };
        let pending = runtime.cancel(vec![OrderId::new(order_id)]);
        Task::new(move || {
            pending.poll().map(|answer| match answer {
                Ok(results) => results.into_iter().next().map_or(
                    Err(tr!("The broker gave no answer for this order.").to_owned()),
                    |result| cancel_text(result.outcome),
                ),
                Err(error) => Err(error.to_string()),
            })
        })
    }
}

/// How an account is named: the venue's label, and for an id long enough to be an opaque uuid its
/// last characters, so two accounts with the same label (two default portfolios) read differently.
/// A label that ends with them already (a shortened address) says it by itself.
fn account_label(label: &str, id: &str) -> String {
    let count = id.chars().count();
    let last = |shown: usize| -> String { id.chars().skip(count - shown).collect() };
    if count <= 12 || label.ends_with(&last(4)) {
        label.to_owned()
    } else {
        format!("{label} · …{}", last(6))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_brokers::ActsOn;

    fn d(text: &str) -> Decimal {
        text.parse().expect("a number")
    }

    fn long() -> Position {
        Position {
            account: AccountId::new("a"),
            id: None,
            product: ProductId::new("BTC-USDT"),
            side: PositionSide::Long,
            size: d("2"),
            closable_size: None,
            entry_price: d("50000"),
            mark_price: None,
            liquidation_price: None,
            leverage: None,
            margin_mode: None,
            margin: None,
            unrealized_pnl: None,
            realized_pnl: None,
            settle_asset: "USDT".to_owned(),
        }
    }

    /// A stop that waits on the side that closes a long.
    fn sell_stop(price: &str, acts_on: ActsOn) -> LiveOrder {
        LiveOrder {
            id: OrderId::new(price),
            client_id: None,
            product: ProductId::new("BTC-USDT"),
            side: Side::Sell,
            order_type: OrderType::StopMarket,
            status: OrderStatus::Open,
            tif: None,
            size: Some(OrderSize::Base(d("1"))),
            limit_price: None,
            stop_price: Some(d(price)),
            stop_direction: None,
            post_only: false,
            filled_size: Decimal::ZERO,
            filled_value: Decimal::ZERO,
            average_price: None,
            fees: Decimal::ZERO,
            created_ms: None,
            updated_ms: None,
            reason: None,
            stop_triggered: false,
            acts_on,
        }
    }

    /// In hedge mode a stop to sell may open a short beside the long. It must not read as the long's
    /// protection, and neither may one of which the venue does not say what it acts on.
    #[test]
    fn a_stop_protects_a_position_only_where_the_venue_says_that_it_closes_it() {
        let its_own = sell_stop("47000", ActsOn::Leg(PositionSide::Long));
        let only_reduces = sell_stop("46000", ActsOn::Market { reduce_only: true });
        let of_a_short = sell_stop("48000", ActsOn::Leg(PositionSide::Short));
        let may_open = sell_stop("48500", ActsOn::Market { reduce_only: false });
        let not_said = sell_stop("49000", ActsOn::NotStated);
        let long = long();
        for (order, tag) in [
            (&its_own, "SL"),
            (&only_reduces, "SL"),
            (&of_a_short, "STP"),
            (&may_open, "STP"),
            (&not_said, "STP"),
        ] {
            assert_eq!(chart_tag(order, std::slice::from_ref(&long)), tag);
        }

        let of = |orders: &[&LiveOrder]| {
            let orders = orders.iter().copied();
            protection_by(orders, &long, TriggerRole::StopLoss, None)
        };
        let all = of(&[&only_reduces, &its_own, &of_a_short, &may_open, &not_said]);
        assert_eq!(all.triggers, ["47,000", "46,000"]);
        assert_eq!((all.covered, all.is_partial()), (d("2"), false));
        assert_eq!(all.unclear, ["49,000"]);
        let alone = of(&[&not_said]);
        assert!(alone.is_none() && alone.is_unclear());
        assert_eq!(alone.covered, Decimal::ZERO);
        let others = of(&[&of_a_short, &may_open]);
        assert!(others.is_none() && !others.is_unclear());
    }

    #[test]
    fn an_accounts_id_tells_two_of_one_name_apart_and_is_not_said_twice() {
        let id = "3f0c1b9e-1111-2222-3333-44445555abcd";
        assert_eq!(account_label("Default", id), "Default · …55abcd");
        assert_eq!(account_label("Main", "42"), "Main");
        let address = "0x00000000000000000000000000000000000000aa";
        let label = "Account 0x0000…00aa";
        assert_eq!(account_label(label, address), label);
    }

    #[test]
    fn history_filters_ask_for_finished_statuses_only() {
        for choice in [
            HistoryChoice::All,
            HistoryChoice::Filled,
            HistoryChoice::Cancelled,
            HistoryChoice::Expired,
            HistoryChoice::Rejected,
        ] {
            assert!(
                statuses_of(choice).iter().all(|s| s.is_terminal()),
                "{choice:?}"
            );
        }
        assert_eq!(
            statuses_of(HistoryChoice::Rejected),
            vec![OrderStatus::Failed]
        );
    }

    /// The sheet offered "Immediate or cancel" and the ticket built a good-til-cancelled order:
    /// every duration the venue offers reaches the order as chosen.
    #[test]
    fn every_duration_the_sheet_offers_reaches_the_ticket_as_chosen() {
        for (tif, expected) in [
            (TimeInForce::Day, TicketTif::Day),
            (TimeInForce::GoodTilCancelled, TicketTif::GoodTilCancelled),
            (TimeInForce::ImmediateOrCancel, TicketTif::ImmediateOrCancel),
            (TimeInForce::FillOrKill, TicketTif::FillOrKill),
        ] {
            let mut draft = TradeDraft::new(degenview_brokers::Side::Buy);
            draft.tif = tif;
            assert_eq!(ticket_of(&draft).tif, expected, "{tif:?}");
        }
        let caps = Capabilities {
            tif: vec![
                TifKind::Day,
                TifKind::GoodTilCancelled,
                TifKind::ImmediateOrCancel,
            ],
            stop_limit_tif: vec![TifKind::GoodTilCancelled, TifKind::GoodTilDate],
            ..Capabilities::blocked("")
        };
        assert_eq!(
            caps_of(&caps).time_in_force,
            vec![
                TimeInForce::Day,
                TimeInForce::GoodTilCancelled,
                TimeInForce::ImmediateOrCancel
            ]
        );
        // A stop-limit's list is its own, not the limit order's.
        assert_eq!(
            caps_of(&caps).stop_limit_time_in_force,
            vec![TimeInForce::GoodTilCancelled]
        );
    }
}
