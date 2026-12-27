//! Backtest broker for `strategy()` scripts, ported from `PineBrokerEmulator*.swift`. A plain
//! value type the runtime keeps inside its per-bar state.

use super::entry_ids::EntryIds;
use super::{OpenTrade, StrategyReport, StrategySettings, Trade, total};
use crate::runtime::rewind::Log;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

pub const EPSILON: f64 = 1e-12;
const MAX_FILLS_PER_SEGMENT: usize = 64;
/// The exit id and comment of a forced liquidation.
const MARGIN_CALL: &str = "Margin call";
/// The exit id of every close the script did not name: `close_all`, a risk rule, a margin call.
pub(crate) const CLOSE_POSITION: &str = "Close position order";

/// The position on one side, oldest first, as `(entry id, quantity)`: the open `trades`, and the
/// entries with contracts left for their own `close` and `exit`. A close naming one entry takes
/// the oldest trades but that entry's contracts, so the two can differ in number.
struct Book<'a> {
    is_long: bool,
    trades: Vec<(&'a str, f64)>,
    entries: Vec<(&'a str, f64)>,
}

impl<'a> Book<'a> {
    fn size(&self) -> f64 {
        self.trades.iter().map(|(_, quantity)| quantity).sum()
    }

    fn position(&self) -> f64 {
        if self.is_long {
            self.size()
        } else {
            -self.size()
        }
    }

    /// What is held against an order of this side.
    fn opposite(&self, is_long: bool) -> f64 {
        if self.is_long == is_long {
            0.0
        } else {
            self.size()
        }
    }

    /// How many entries `pyramiding` counts on one side.
    fn count(&self, is_long: bool) -> usize {
        if self.is_long == is_long {
            self.entries.len()
        } else {
            0
        }
    }

    fn held(&self, is_long: bool) -> f64 {
        if self.is_long == is_long {
            self.size()
        } else {
            0.0
        }
    }

    /// Takes `quantity` off the oldest trades, or only those of `entry`, and off the contracts of
    /// the entry `closed` names, then of the oldest. Returns what no trade was there for.
    fn take(&mut self, quantity: f64, entry: Option<&str>, closed: Option<&str>) -> f64 {
        let left = take_from(&mut self.trades, entry, quantity);
        let beyond = match closed {
            Some(closed) => take_from(&mut self.entries, Some(closed), quantity),
            None => quantity,
        };
        take_from(&mut self.entries, None, beyond);
        if self.trades.is_empty() {
            self.entries.clear();
        }
        left
    }

    fn clear(&mut self) {
        self.trades.clear();
        self.entries.clear();
    }

    /// Fills an order: the other side first, and what is left opens a trade.
    fn trade(&mut self, is_long: bool, entry: &'a str, mut quantity: f64) {
        if self.is_long != is_long {
            quantity = self.take(quantity, None, None);
        }
        if quantity > EPSILON {
            self.is_long = is_long;
            self.trades.push((entry, quantity));
            self.entries.push((entry, quantity));
        }
    }
}

/// Takes `quantity` off `list`, the oldest first, or only off what `entry` holds. Returns what
/// there was nothing to take from.
fn take_from(list: &mut Vec<(&str, f64)>, entry: Option<&str>, mut quantity: f64) -> f64 {
    for (id, held) in list.iter_mut() {
        if entry.is_none_or(|entry| entry == *id) {
            let taken = held.min(quantity);
            *held -= taken;
            quantity -= taken;
        }
    }
    list.retain(|(_, held)| *held > EPSILON);
    quantity
}

/// One fill of a `strategy.exit`.
struct ExitFill {
    /// The entry it is for, which may be closed already.
    lot: usize,
    /// The side it closes.
    is_long: bool,
    quantity: f64,
    via_stop: bool,
    /// Whether it sells all of `quantity` even where its entry no longer holds that much, as a stop
    /// filled beside an entry's does ([`Broker::stops_beside`]).
    in_full: bool,
}

/// What an order that closes trades fills with.
struct CloseFill<'a> {
    price: f64,
    /// What the same order opens besides closing.
    opening: f64,
    exit_id: &'a str,
    exit_comment: &'a str,
}

/// What a waiting `close` or `close_all` of the `is_long` side trades where `held` of that side
/// is open and `opposite` of the other. It closes what it can of the size it was placed with.
/// Where the fills `earlier` have taken the rest, it opens the other side by as much as the
/// entries called before it and still to fill (`later`) will take back.
fn close_trade(
    order: &Order,
    held: f64,
    opposite: f64,
    entries: usize,
    earlier: &[&Order],
    later: &[&Order],
    any: bool,
) -> (f64, f64) {
    let Some(is_long) = order.covered_side else {
        return (0.0, 0.0);
    };
    let asked = order.quantity.unwrap_or(held);
    // Where calls made before it have left only what calls made after it bought, it sells
    // nothing, but under `ANY`.
    let bought_later: f64 = earlier
        .iter()
        .filter(|earlier| earlier.kind.is_entry_like() && earlier.is_long == is_long)
        .filter(|earlier| earlier.called > order.called)
        .map(|earlier| earlier.quantity.unwrap_or(0.0) + earlier.reversal)
        .sum();
    let sold_before = earlier.iter().any(|earlier| {
        earlier.sequence < order.sequence
            && match earlier.kind {
                OrderKind::Close | OrderKind::CloseAll => earlier.covered_side == Some(is_long),
                _ => earlier.kind.is_entry_like() && earlier.is_long != is_long,
            }
    });
    let held = if !any && sold_before && bought_later > 0.0 && held <= bought_later + EPSILON {
        0.0
    } else {
        held
    };
    // Under `ANY` a `close_all` takes all that is held as it fills, what was bought after the
    // call too.
    let closing = if any && order.kind == OrderKind::CloseAll {
        held
    } else {
        asked.min(held)
    };
    let left = (asked - closing).max(0.0);
    let took = |kind: OrderKind| {
        earlier
            .iter()
            .any(|order| order.kind == kind && order.is_long != is_long)
    };
    // With the side already gone, a reversing entry having taken it leaves nothing to open. A
    // `close_all` opens nothing either once a reversal or an order has taken a position of
    // several entries, though it does for a position of one.
    let gone = held <= EPSILON
        && match order.kind {
            OrderKind::CloseAll => {
                entries > 1 && (took(OrderKind::Entry) || took(OrderKind::Order))
            }
            _ => took(OrderKind::Entry),
        };
    // `ANY` matches a `close` to its own entry's trades and opens nothing.
    if gone || any && order.kind == OrderKind::Close {
        return (closing, 0.0);
    }
    let adding: f64 = later
        .iter()
        .filter(|later| later.kind.is_entry_like() && later.is_long == is_long)
        .filter(|later| later.sequence < order.sequence)
        .filter_map(|later| match later.kind {
            // An order first closes what is open against it.
            OrderKind::Order => later
                .quantity
                .map(|quantity| (quantity - opposite).max(0.0)),
            _ => later.quantity,
        })
        .sum();
    (closing, left.min(adding))
}

/// Takes `quantity` out of `lots` as a close does: from the entries `closing` names, and what they
/// do not have from the oldest.
fn spend_lots(lots: &mut [Lot], closing: Closing, quantity: f64) {
    let mut take = |closing: Closing, mut quantity: f64| {
        for lot in lots.iter_mut() {
            let named = match closing {
                Closing::Oldest => true,
                Closing::Entry(id) => lot.entry_id == id,
                Closing::Lot(number) => lot.number == number,
            };
            if named {
                let taken = lot.quantity.min(quantity);
                lot.quantity -= taken;
                quantity -= taken;
            }
        }
        quantity
    };
    let left = take(closing, quantity);
    take(Closing::Oldest, left);
}

/// Which way [`on_tick`] takes a price that lies between two ticks.
#[derive(Clone, Copy)]
enum Tick {
    /// What the market traded at: a bar's prices.
    Nearest,
    /// A buy limit and a sell stop: a level the price has to fall to.
    Down,
    /// A sell limit and a buy stop: a level the price has to rise to.
    Up,
}

impl Tick {
    /// The way a level's price has to come: a level the market must rise to goes up.
    fn reached_from(rising: bool) -> Self {
        if rising { Self::Up } else { Self::Down }
    }
}

/// `price` on the market's ticks, where TradingView's broker fills. Unchanged without a tick.
fn on_tick(price: f64, mintick: f64, toward: Tick) -> f64 {
    if mintick <= 0.0 || !mintick.is_finite() || !price.is_finite() {
        return price;
    }
    let ticks = price / mintick;
    let nearest = ticks.round();
    // A level written on a tick is often a float a hair off it.
    let count = match toward {
        Tick::Nearest => nearest,
        _ if (ticks - nearest).abs() < 1e-7 => nearest,
        Tick::Down => ticks.floor(),
        Tick::Up => ticks.ceil(),
    };
    // Dividing by `1 / mintick` gives the float nearest the decimal, as for `0.01`.
    if mintick < 1.0 {
        count / mintick.recip()
    } else {
        count * mintick
    }
}

/// The account an entry has to be affordable against: the one it was placed in, whatever fills
/// before it does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The close of the bar the order was placed on.
    pub price: f64,
    pub equity: f64,
    /// The quantity then open on the order's side.
    pub held: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrderKind {
    Entry,
    Order,
    Exit,
    Close,
    CloseAll,
}

/// How an order in an OCA group (the orders sharing an `oca_name`) reacts when another of them fills.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcaKind {
    /// The other orders of the group are cancelled.
    Cancel,
    /// The other orders of the group shrink by the quantity that filled, and go when none is left.
    Reduce,
}

/// A limit a risk rule measures, in money or as a percentage of the equity it is measured from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RiskLimit {
    Cash(f64),
    PercentOfEquity(f64),
}

impl RiskLimit {
    /// Whether a fall of `loss` from an equity of `peak` has reached the limit.
    fn reached(self, loss: f64, peak: f64) -> bool {
        match self {
            Self::Cash(amount) => loss >= amount - EPSILON,
            Self::PercentOfEquity(percent) => {
                peak > 0.0 && loss / peak * 100.0 >= percent - EPSILON
            }
        }
    }
}

/// What the script's `strategy.risk.*` calls set. Each call states its rule afresh, so the values
/// are simply the latest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RiskRules {
    /// `allow_entry_in`: Some(true) allows only long entries, Some(false) only short ones.
    pub allowed_direction: Option<bool>,
    /// `max_position_size`: the most contracts a position may hold.
    pub max_position_size: Option<f64>,
    pub max_drawdown: Option<RiskLimit>,
    pub max_intraday_loss: Option<RiskLimit>,
    pub max_intraday_filled_orders: Option<usize>,
    pub max_consecutive_loss_days: Option<usize>,
}

/// Whether a risk rule has stopped the strategy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Halt {
    Running,
    /// Until the day ends (`max_intraday_loss`, `max_intraday_filled_orders`).
    ForTheDay,
    /// For good (`max_drawdown`, `max_cons_loss_days`).
    Forever,
}

/// What the broker keeps of the trading day a risk rule measures.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Day {
    number: i64,
    start_equity: f64,
    peak_equity: f64,
    last_equity: f64,
    fills: usize,
}

impl OrderKind {
    pub fn is_entry_like(self) -> bool {
        matches!(self, Self::Entry | Self::Order)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub kind: OrderKind,
    pub id: String,
    pub is_long: bool,
    pub quantity: Option<f64>,
    pub quantity_percent: Option<f64>,
    /// An entry's: what it trades besides `quantity` to reverse the position it was placed
    /// against. [`Broker::place`] sets it.
    pub reversal: f64,
    /// What of `reversal` was still waiting to fill as it was placed, where the account has to
    /// afford it with the order's own quantity.
    pub waiting: f64,
    pub limit: Option<f64>,
    pub stop: Option<f64>,
    /// `strategy.exit`: the entry this exit protects; None protects every open trade.
    pub from_entry: Option<String>,
    pub profit_ticks: Option<f64>,
    pub loss_ticks: Option<f64>,
    pub sequence: usize,
    /// The `sequence` it counts as called at: of the first of the pending entries or orders it
    /// replaced, or of the latest `close_all` call made while it waits. Else its own, which for an
    /// exit is that of the latest call that changed it, where `sequence` is its turn (see
    /// `place_exit`).
    pub called: usize,
    /// `comment`: shown with the order's trade; an exit's `comment_profit` and `comment_loss` take
    /// its place when the profit or the loss level fills it.
    pub comment: String,
    pub comment_profit: Option<String>,
    pub comment_loss: Option<String>,
    /// The OCA group the order belongs to, and how it reacts to a fill of another member.
    pub oca: Option<(String, OcaKind)>,
    /// An entry's: the account as it was placed. [`Broker::place`] sets it.
    pub placed: Option<Placement>,
    /// The side of the trades it closes, long or not. A close's is the one open as it was placed.
    /// An exit's is the one it has covered: one that has covered none waits, also for an entry that
    /// is cancelled and placed again, and one that has ends with the last of them.
    /// [`Broker::place`] sets it.
    pub covered_side: Option<bool>,
    /// An exit for every entry: the entries a later call with its id and their `from_entry` has
    /// taken from it.
    pub overridden: Vec<String>,
    /// A close with `immediately`: it fills at the close of the bar it was placed on.
    pub immediately: bool,
    /// An exit's: the entries it covered at the call `called` stands for, by number, in the order
    /// it fills on them. [`Broker::place`] sets it.
    pub legs: Vec<usize>,
}

impl Order {
    /// Fills at the next opportunity price instead of waiting for a level.
    /// Whether filling it buys. A close buys when what it was placed to close is short.
    fn buys(&self) -> bool {
        match self.kind {
            OrderKind::Close | OrderKind::CloseAll => self.covered_side == Some(false),
            OrderKind::Entry | OrderKind::Order | OrderKind::Exit => self.is_long,
        }
    }

    pub fn is_market(&self) -> bool {
        match self.kind {
            OrderKind::Entry | OrderKind::Order => self.limit.is_none() && self.stop.is_none(),
            OrderKind::Close | OrderKind::CloseAll => true,
            OrderKind::Exit => false,
        }
    }

    /// Whether this exit order covers the trade opened by `entry_id`.
    pub fn protects(&self, entry_id: &str) -> bool {
        match &self.from_entry {
            Some(id) => id == entry_id,
            None => !self.overridden.iter().any(|id| id == entry_id),
        }
    }

    /// Whether this exit order and `other` are one order: a call with the same id for another
    /// entry is an order of its own.
    fn same_exit(&self, other: &Order) -> bool {
        self.id == other.id && self.from_entry == other.from_entry
    }

    /// Whether `other`, placed with the same id, asks for the same at the same ticks. Such a call
    /// changes nothing on TradingView: the order keeps its place among those that fill at one
    /// price. One that asks for something else takes the place of a new order.
    fn same_terms(&self, other: &Order, mintick: f64) -> bool {
        // An entry's levels are on ticks already, an exit's where they are used.
        let levels = |order: &Order| match self.covered_side {
            Some(is_long) if self.kind == OrderKind::Exit => {
                exit_ticks(is_long, order.stop, order.limit, mintick)
            }
            _ => (order.stop, order.limit),
        };
        self.kind == other.kind
            && self.is_long == other.is_long
            && self.quantity == other.quantity
            && self.quantity_percent == other.quantity_percent
            && levels(self) == levels(other)
            && self.profit_ticks == other.profit_ticks
            && self.loss_ticks == other.loss_ticks
    }

    /// Whether this exit order can close the open entry `lot`.
    fn covers(&self, lot: &Lot) -> bool {
        self.protects(&lot.entry_id) && self.covered_side.is_none_or(|long| long == lot.is_long)
    }

    /// Where this exit order stands among what fills at one price: when the call was made that it
    /// counts from, and the entries it covered then.
    fn placing(&self) -> (usize, Vec<usize>) {
        (self.called, self.legs.clone())
    }

    /// Where its fill on `lot` stands: the turn it counts from, and its place among the fills of
    /// the same call. On an entry that opened after the call it counts from that opening, as if it
    /// were placed then: after the stops called in between, and with several such exits in the
    /// order they are listed in.
    fn place_on(&self, lot: &Lot) -> (usize, usize) {
        match self.legs.iter().position(|number| *number == lot.number) {
            Some(place) => (self.called, place),
            None => (self.called.max(lot.opened), 0),
        }
    }

    /// Whether the position `lot` is part of still holds something this exit order was for. One
    /// for every entry outlives the entries taken from it.
    fn lives_on(&self, lot: &Lot) -> bool {
        self.from_entry
            .as_ref()
            .is_none_or(|id| *id == lot.entry_id)
            && self.covered_side.is_none_or(|long| long == lot.is_long)
    }
}

/// The bar an order is being processed against.
#[derive(Clone, Debug)]
pub struct BarContext {
    pub bar: Kline,
    pub bar_index: usize,
    pub mintick: f64,
}

#[derive(Clone, Debug)]
pub enum TriggerAction {
    FillEntry(Order, bool),
    /// A stop-limit entry's stop was crossed; it becomes a plain limit order.
    Activate(Order),
    Exit(Order, usize, bool),
}

#[derive(Clone, Debug)]
pub struct Trigger {
    pub action: TriggerAction,
    pub price: f64,
    pub distance: f64,
    /// How far the price is already past the level, as at an open that jumped it.
    pub gap: f64,
    pub buys: bool,
    pub sequence: usize,
    /// An exit's: its place among the entries it fills on ([`Order::place_on`]).
    pub leg: usize,
}

impl Trigger {
    /// What fills first, lowest first: what the price reaches first. Of those at one price, stops go
    /// before limits, then buys before sells, then the level the price is least far past, then the
    /// order called earlier. One called again counts from there if the call changed it
    /// ([`Order::same_terms`]). Last comes the order in which one exit fills on its entries.
    fn rank(&self) -> (f64, bool, bool, f64, usize, usize) {
        let stop = match self.action {
            TriggerAction::FillEntry(_, stop) | TriggerAction::Exit(_, _, stop) => stop,
            TriggerAction::Activate(_) => true,
        };
        (
            self.distance,
            !stop,
            !self.buys,
            self.gap,
            self.sequence,
            self.leg,
        )
    }

    /// Whether it fills an order at its stop.
    fn is_stop_fill(&self) -> bool {
        matches!(
            self.action,
            TriggerAction::FillEntry(_, true) | TriggerAction::Exit(_, _, true)
        )
    }

    fn is_buy_stop(&self) -> bool {
        self.buys && self.is_stop_fill()
    }
}

/// What an entry still has to be closed under its id. With FIFO closing, the contracts a close
/// takes are the oldest trades', whosever they are, so this is counted apart from the open trades;
/// a reduction that names no entry spends the oldest first.
#[derive(Clone, Debug)]
struct Lot {
    /// The order that opened it.
    number: usize,
    /// When it opened, counted with the `sequence` of the orders.
    opened: usize,
    entry_id: String,
    is_long: bool,
    /// What `profit` and `loss` ticks are counted from.
    entry_price: f64,
    opened_quantity: f64,
    quantity: f64,
    /// The `strategy.exit` ids that have filled on it. Each closes an entry once.
    exits_filled: Vec<String>,
    /// The exits an ignored `close_all` took from it, until the script calls one again.
    exits_cancelled: Vec<String>,
}

/// Whose quantity a close spends.
#[derive(Clone, Copy)]
enum Closing<'a> {
    /// No entry in particular: `close_all`, a reversal, `strategy.order`, a margin call.
    Oldest,
    /// `strategy.close`.
    Entry(&'a str),
    /// An exit, on one entry.
    Lot(usize),
}

#[derive(Clone, Debug)]
pub struct Broker {
    pub settings: StrategySettings,
    /// What one point of the price is worth on one contract, in the account's currency.
    pub point_value: f64,
    /// The smallest quantity the market trades (`syminfo.mincontract`); None where it is unknown,
    /// and quantities stay as computed.
    pub quantity_step: Option<f64>,
    pub open_trades: Vec<OpenTrade>,
    /// One per open entry, oldest first.
    lots: Vec<Lot>,
    /// Every id that has opened a trade, for the order in which an exit fills on its entries.
    entry_ids: EntryIds,
    pub closed_trades: Log<Trade>,
    /// The profit of the closed trades.
    realized: f64,
    pub orders: Vec<Order>,
    equity_curve: Log<f64>,
    extremes: super::EquityExtremes,
    daily: super::risk::DailyEquity,
    last_close: f64,
    /// The close of the bar being run: what an order placed on it is sized and checked against.
    mark: f64,
    mintick: f64,
    next_sequence: usize,
    /// The contracts a forced liquidation is to close: set by the last fill that left the account
    /// short, made once every order filling at that price has filled.
    called: Option<f64>,
    pub risk: RiskRules,
    halt: Halt,
    day: Option<Day>,
    consecutive_loss_days: usize,
    /// Where the chart's candles are cut, which says what the trading days of the risk rules are.
    pub grid: Grid,
    /// The `time` of the bar being filled, set by [`Broker::process`].
    bar_time: i64,
}

impl Broker {
    pub fn new(settings: StrategySettings) -> Self {
        let extremes = super::EquityExtremes::starting_at(settings.initial_capital);
        let daily = super::risk::DailyEquity::starting_at(settings.initial_capital);
        Self {
            settings,
            point_value: 1.0,
            quantity_step: None,
            open_trades: Vec::new(),
            lots: Vec::new(),
            entry_ids: EntryIds::default(),
            closed_trades: Log::default(),
            realized: 0.0,
            orders: Vec::new(),
            equity_curve: Log::default(),
            extremes,
            daily,
            last_close: 0.0,
            mark: 0.0,
            mintick: 0.0,
            called: None,
            next_sequence: 0,
            risk: RiskRules::default(),
            halt: Halt::Running,
            day: None,
            consecutive_loss_days: 0,
            grid: Grid::Utc,
            bar_time: 0,
        }
    }

    // MARK: Rollback

    /// Marks the trade list and the equity curve, which grow with the chart, and returns a copy of
    /// the rest for `rewind` (see `runtime::rewind`).
    pub(crate) fn checkpoint(&mut self) -> Self {
        self.closed_trades.checkpoint();
        self.equity_curve.checkpoint();
        let trades = std::mem::take(&mut self.closed_trades);
        let curve = std::mem::take(&mut self.equity_curve);
        let rest = self.clone();
        self.closed_trades = trades;
        self.equity_curve = curve;
        rest
    }

    /// Puts back what `checkpoint` found, given what it returned.
    pub(crate) fn rewind(&mut self, mut mark: Self) {
        self.closed_trades.rewind();
        self.equity_curve.rewind();
        mark.closed_trades = std::mem::take(&mut self.closed_trades);
        mark.equity_curve = std::mem::take(&mut self.equity_curve);
        *self = mark;
    }

    /// Keeps what happened since the newest checkpoint.
    pub(crate) fn release(&mut self) {
        self.closed_trades.release();
        self.equity_curve.release();
    }

    // MARK: Position and equity

    /// Signed contracts: positive long, negative short.
    pub fn position_size(&self) -> f64 {
        total(self.open_trades.iter().map(|trade| {
            if trade.is_long {
                trade.quantity
            } else {
                -trade.quantity
            }
        }))
    }

    pub fn average_price(&self) -> f64 {
        let total: f64 = self.open_trades.iter().map(|trade| trade.quantity).sum();
        if total <= 0.0 {
            return 0.0;
        }
        self.open_trades
            .iter()
            .map(|trade| trade.entry_price * trade.quantity)
            .sum::<f64>()
            / total
    }

    fn open_entry_commission(&self) -> f64 {
        total(self.open_trades.iter().map(|trade| trade.entry_commission))
    }

    /// Gross unrealized P&L of the open trades at `price`.
    pub fn open_profit(&self, price: f64) -> f64 {
        total(self.open_trades.iter().map(|trade| {
            let direction = if trade.is_long { 1.0 } else { -1.0 };
            direction * (price - trade.entry_price) * trade.quantity * self.point_value
        }))
    }

    /// `strategy.netprofit`: the profit of the closed trades, less what the open ones paid to get
    /// in.
    pub fn net_profit(&self) -> f64 {
        self.realized - self.open_entry_commission()
    }

    /// `strategy.grossprofit`: what the winning trades made.
    pub fn gross_profit(&self) -> f64 {
        total(
            self.closed_trades
                .iter()
                .map(|trade| trade.profit)
                .filter(|&profit| profit > 0.0),
        )
    }

    /// `strategy.grossloss`: what the losing trades lost, and what the open ones paid to get in,
    /// which is where TradingView counts it: net profit stays gross profit less gross loss.
    pub fn gross_loss(&self) -> f64 {
        let closed: f64 = self
            .closed_trades
            .iter()
            .filter(|trade| trade.profit < 0.0)
            .map(|trade| trade.profit)
            .sum();
        self.open_entry_commission() - closed
    }

    pub fn equity(&self, price: f64) -> f64 {
        self.settings.initial_capital + self.net_profit() + self.open_profit(price)
    }

    /// Records the equity at the bar's `close`; `until` is when that bar ends, or how far it has got.
    pub fn record_equity(&mut self, close: f64, until: i64) {
        let close = on_tick(close, self.mintick, Tick::Nearest);
        self.last_close = close;
        let equity = self.equity(close);
        self.equity_curve.push(equity);
        self.extremes.include(equity);
        self.daily.include(self.bar_time, until, equity);
    }

    /// The equity curve's extremes up to the bar being run, whose equity at `price` is not recorded
    /// until the bar ends.
    pub fn equity_extremes(&self, price: f64) -> super::EquityExtremes {
        let mut extremes = self.extremes;
        extremes.include(self.equity(price));
        extremes
    }

    pub fn report(&self) -> StrategyReport {
        let gross_open_profit = self.open_profit(self.last_close);
        let open_profit = gross_open_profit - self.open_entry_commission();
        let first_entry =
            super::performance::first_entry(self.closed_trades.iter(), &self.open_trades);
        let ratios = super::performance::return_ratios(
            &self.settings,
            self.closed_trades.iter(),
            &self.open_trades,
            gross_open_profit,
            self.bar_time,
        );
        StrategyReport {
            settings: self.settings.clone(),
            trades: self.closed_trades.to_vec(),
            open_trades: self.open_trades.clone(),
            equity: self.equity_curve.to_vec(),
            open_profit,
            sharpe_ratio: ratios.sharpe,
            risk: self.daily.figures(ratios.sortino),
            buy_and_hold_return: first_entry
                .and_then(|(_, price)| (price > 0.0).then(|| self.last_close / price - 1.0)),
            chart: degenview_bars::ChartKind::Standard,
        }
    }

    // MARK: Risk rules

    /// Starts a new trading day when the bar opens in one: the last day's result counts towards the
    /// run of losing days, and a halt that lasted the day is lifted.
    fn roll_day(&mut self, open_time: i64) {
        let number = self.grid.trading_day(open_time);
        if self.day.is_some_and(|day| day.number == number) {
            return;
        }
        let start_equity = match self.day {
            Some(previous) => {
                if previous.last_equity < previous.start_equity - EPSILON {
                    self.consecutive_loss_days += 1;
                } else {
                    self.consecutive_loss_days = 0;
                }
                previous.last_equity
            }
            None => self.settings.initial_capital,
        };
        self.day = Some(Day {
            number,
            start_equity,
            peak_equity: start_equity,
            last_equity: start_equity,
            fills: 0,
        });
        if self.halt == Halt::ForTheDay {
            self.halt = Halt::Running;
        }
    }

    /// Counts a filled order against the day's limit.
    fn note_fill(&mut self) {
        if let Some(day) = self.day.as_mut() {
            day.fills += 1;
        }
    }

    /// After the bar's equity is known: stops the strategy when a risk rule's limit has been reached.
    /// Stopping cancels every pending order and closes every open trade at the bar's close.
    pub fn check_risk(&mut self, bar: &Kline, bar_index: usize, mintick: f64) {
        let equity = self.equity(bar.close);
        let Some(day) = self.day.as_mut() else {
            return;
        };
        day.peak_equity = day.peak_equity.max(equity);
        day.last_equity = equity;
        let day = *day;
        if self.halt == Halt::Forever {
            return;
        }
        let drawdown = self.extremes.peak() - equity;
        let forever = self
            .risk
            .max_drawdown
            .is_some_and(|limit| limit.reached(drawdown, self.extremes.peak()))
            || self.risk.max_consecutive_loss_days.is_some_and(|days| {
                // Today counts when it is a loss so far.
                let today = usize::from(equity < day.start_equity - EPSILON);
                days > 0 && self.consecutive_loss_days + today >= days
            });
        let for_the_day = self.halt == Halt::Running
            && (self
                .risk
                .max_intraday_loss
                .is_some_and(|limit| limit.reached(day.peak_equity - equity, day.peak_equity))
                || self
                    .risk
                    .max_intraday_filled_orders
                    .is_some_and(|count| day.fills >= count));
        let halt = if forever {
            Halt::Forever
        } else if for_the_day {
            Halt::ForTheDay
        } else {
            return;
        };
        self.orders.clear();
        let context = BarContext {
            bar: bar.clone(),
            bar_index,
            mintick,
        };
        let _ = self.close(
            Closing::Oldest,
            None,
            CloseFill {
                price: bar.close,
                opening: 0.0,
                exit_id: CLOSE_POSITION,
                exit_comment: "",
            },
            &context,
        );
        self.halt = halt;
    }

    // MARK: Order book

    /// Placing an order with the id of a pending one of the same family replaces it.
    pub fn place(&mut self, mut order: Order) {
        // A risk rule has stopped the strategy: it can place nothing until the rule lets it.
        if self.halt != Halt::Running {
            return;
        }
        order.sequence = self.next_sequence;
        order.called = order.sequence;
        self.next_sequence += 1;
        if order.kind.is_entry_like() {
            order.called = self
                .orders
                .iter()
                .find(|other| other.kind.is_entry_like() && other.id == order.id)
                .map_or(order.sequence, |other| other.called);
            let mintick = self.mintick;
            order.limit = order
                .limit
                .map(|price| on_tick(price, mintick, Tick::reached_from(!order.is_long)));
            order.stop = order
                .stop
                .map(|price| on_tick(price, mintick, Tick::reached_from(order.is_long)));
            self.size(&mut order);
        }
        if order.kind == OrderKind::Entry && order.is_market() {
            order.waiting = self.waiting_reversal(&order);
        }
        let admitted = match order.kind {
            OrderKind::Entry => self.admit(&mut order) && self.payable(&order),
            OrderKind::Order => self.payable(&order),
            OrderKind::Exit | OrderKind::Close | OrderKind::CloseAll => true,
        };
        match order.kind {
            OrderKind::Exit => return self.place_exit(order),
            OrderKind::Close => return self.place_close(order),
            OrderKind::CloseAll => return self.place_close_all(order),
            OrderKind::Entry | OrderKind::Order => {}
        }
        let replaced = |other: &&Order| other.kind.is_entry_like() && other.id == order.id;
        if !order.is_market()
            && let Some(replaced) = self.orders.iter().find(replaced)
            && order.same_terms(replaced, self.mintick)
        {
            order.sequence = replaced.sequence;
        }
        // `retain` keeps what is true: drop the pending entry or order this one replaces, and
        // nothing else.
        self.orders
            .retain(|other| !(other.kind.is_entry_like() && other.id == order.id));
        // A refused order still takes the one it was to replace with it.
        if admitted {
            self.orders.push(order);
        }
    }

    /// Fits a `strategy.entry` to the position as it will be when it fills, and says whether it
    /// may be placed at all. Nothing of this is checked again at the fill.
    fn admit(&self, order: &mut Order) -> bool {
        // Before the order it replaces goes: a market order placed twice on one bar finds the
        // first still pending, and gets no reversal quantity, as on TradingView.
        order.reversal = self.projected(None).opposite(order.is_long);
        // The limits count what the pending market orders will leave open.
        // A market order is not counted against the one it replaces; a price order is.
        let book = self.projected(order.is_market().then_some(order.id.as_str()));
        if self.full(&book, order.is_long) {
            return false;
        }
        // `max_position_size`: what the order adds of its own may not grow the position past it.
        if let Some(most) = self.risk.max_position_size {
            let room = (most - book.held(order.is_long)).max(0.0);
            order.quantity = order
                .quantity
                .map(|quantity| self.whole_steps(quantity.min(room)));
            return order
                .quantity
                .is_some_and(|quantity| quantity + order.reversal > EPSILON);
        }
        true
    }

    /// What a market entry's reversal takes from orders still waiting, not from what is open,
    /// where it has to be affordable with the entry's own quantity. One whose own quantity is
    /// too much is placed to close only, and a price order from flat is held to its whole
    /// reversal in [`Self::payable`].
    fn waiting_reversal(&self, order: &Order) -> f64 {
        let open: f64 = self
            .open_trades
            .iter()
            .filter(|trade| trade.is_long != order.is_long)
            .map(|trade| trade.quantity)
            .sum();
        let waiting = self.projected(None).opposite(order.is_long) - open;
        let affordable = order
            .quantity
            .is_some_and(|own| self.affords(order, own, self.mark));
        if affordable { waiting.max(0.0) } else { 0.0 }
    }

    /// Whether an order is worth placing. One that is not is never placed, so that what fills
    /// before it frees it no margin and gives it nothing to close. As on TradingView, only what
    /// is open as it is placed counts, not what pending orders will open or close.
    ///
    /// A `strategy.order` has to afford what it would open past the other side, or it does not
    /// even close that. A market `strategy.entry` that can afford its own quantity has to afford
    /// with it what it reverses of entries still waiting to fill; reversing what is open is free.
    /// Past that, one with another side to close is placed whatever it can afford. With none
    /// open, a market one has to afford its own quantity or have a pending
    /// side to close; a price one that can afford its own quantity has to afford its reversal
    /// with it.
    fn payable(&self, order: &Order) -> bool {
        let Some(own) = order.quantity else {
            return true;
        };
        let opposite: f64 = self
            .open_trades
            .iter()
            .filter(|trade| trade.is_long != order.is_long)
            .map(|trade| trade.quantity)
            .sum();
        let needed = match order.kind {
            OrderKind::Order => own - opposite,
            _ if order.waiting > EPSILON
                && !self.affords(order, own + order.waiting, self.mark) =>
            {
                return false;
            }
            _ if order.is_market() => {
                if self.projected(None).opposite(order.is_long) > EPSILON {
                    return true;
                }
                own
            }
            // One whose own quantity is too much is placed to close only.
            _ if opposite > EPSILON || !self.affords(order, own, self.mark) => return true,
            _ => own + order.reversal,
        };
        needed <= EPSILON || self.affords(order, needed, self.mark)
    }

    /// The pending market orders as they fill at one price: every buy before any sell, each in
    /// the order they were placed.
    fn market_orders(&self) -> Vec<&Order> {
        let mut market: Vec<&Order> = self.orders.iter().filter(|o| o.is_market()).collect();
        market.sort_by_key(|order| (!order.buys(), order.sequence));
        market
    }

    /// The open trades as they will be once the market orders already pending have filled,
    /// without the one `replaced` names.
    fn projected(&self, replaced: Option<&str>) -> Book<'_> {
        let mut book = Book {
            is_long: self.open_trades.first().is_some_and(|trade| trade.is_long),
            trades: self
                .open_trades
                .iter()
                .map(|trade| (trade.entry_id.as_str(), trade.quantity))
                .collect(),
            entries: self
                .lots
                .iter()
                .map(|lot| (lot.entry_id.as_str(), lot.quantity))
                .collect(),
        };
        let mut market = self.market_orders();
        market.retain(|order| !(order.kind.is_entry_like() && replaced == Some(order.id.as_str())));
        let entries = self.lots.len();
        for (index, &order) in market.iter().enumerate() {
            let quantity = order.quantity.unwrap_or(0.0);
            match order.kind {
                OrderKind::Entry => {
                    let forbidden = self
                        .risk
                        .allowed_direction
                        .is_some_and(|long| long != order.is_long);
                    if forbidden {
                        if book.opposite(order.is_long) > EPSILON {
                            book.clear();
                        }
                    } else {
                        let traded = self.will_trade(order, book.position(), quantity);
                        book.trade(order.is_long, &order.id, traded);
                    }
                }
                OrderKind::Order => {
                    let traded = self.will_trade(order, book.position(), quantity);
                    book.trade(order.is_long, &order.id, traded);
                }
                OrderKind::Close | OrderKind::CloseAll => {
                    let Some(is_long) = order.covered_side else {
                        continue;
                    };
                    let any = self.settings.close_any_entry;
                    let (closing, opening) = close_trade(
                        order,
                        book.held(is_long),
                        book.held(!is_long),
                        entries,
                        &market[..index],
                        &market[index + 1..],
                        any,
                    );
                    if closing > EPSILON {
                        let closed = (order.kind == OrderKind::Close).then_some(order.id.as_str());
                        book.take(closing, closed.filter(|_| any), closed);
                    }
                    if opening > EPSILON {
                        book.trade(!is_long, &order.id, opening);
                    }
                }
                OrderKind::Exit => {}
            }
        }
        book
    }

    /// Whether `book` already holds as many entries on one side as `pyramiding` allows.
    fn full(&self, book: &Book<'_>, is_long: bool) -> bool {
        book.count(is_long) >= self.settings.pyramiding.max(1)
    }

    /// How much a pending order asking for `own` will trade against `position`: its quantity and
    /// reversal, less what the account could not afford as the order was placed.
    fn will_trade(&self, order: &Order, position: f64, own: f64) -> f64 {
        let total = own + order.reversal;
        let opposes = position * if order.is_long { 1.0 } else { -1.0 } < -EPSILON;
        let closing = if opposes {
            position.abs().min(total)
        } else {
            0.0
        };
        let price = order.placed.map_or(self.mark, |account| account.price);
        closing + self.affordable(order, own, total - closing, price)
    }

    /// Places a `strategy.close` for what its entry holds now; with nothing open it is ignored.
    /// Each call is an order of its own, so two for half an entry close all of it.
    fn place_close(&mut self, mut order: Order) {
        let lots = || self.lots.iter().filter(|lot| lot.entry_id == order.id);
        let open: f64 = lots().map(|lot| lot.quantity).sum();
        let Some(side) = lots().next().map(|lot| lot.is_long) else {
            return;
        };
        let asked = order
            .quantity
            .or_else(|| order.quantity_percent.map(|percent| open * percent / 100.0));
        order.quantity = Some(asked.map_or(open, |asked| self.closing_steps(asked).min(open)));
        order.quantity_percent = None;
        order.covered_side = Some(side);
        self.push_close(order, side);
    }

    /// Adds a close of the `side` position. An immediate one fills ahead of the pending market
    /// orders, so it takes only what they will leave of that side, and is dropped if nothing.
    fn push_close(&mut self, mut order: Order, side: bool) {
        if order.immediately {
            let left = self.projected(None).held(side);
            let quantity = order.quantity.map_or(left, |quantity| quantity.min(left));
            if quantity <= EPSILON {
                return;
            }
            order.quantity = Some(quantity);
        }
        self.orders.push(order);
    }

    /// Places a `strategy.close_all` for the position as it stands. The call is ignored when flat,
    /// with one already waiting to fill, and where [`Self::uses_up_an_entry`].
    fn place_close_all(&mut self, mut order: Order) {
        let position = self.position_size();
        if position.abs() <= EPSILON {
            return;
        }
        let mut waiting = self.orders.iter_mut();
        if let Some(waiting) = waiting.find(|other| other.kind == OrderKind::CloseAll) {
            waiting.called = order.sequence;
            return;
        }
        if let Some(untouched) = self.uses_up_an_entry(position > 0.0) {
            self.cancel_exits(&untouched);
            return;
        }
        let Some(size) = self.close_all_size(position) else {
            return;
        };
        order.quantity = Some(size);
        order.covered_side = Some(position > 0.0);
        self.push_close(order, position > 0.0);
    }

    /// Takes the pending exits from the `lots` numbered. TradingView does this with an ignored
    /// `close_all`, to the entries the orders beside it leave whole.
    fn cancel_exits(&mut self, lots: &[usize]) {
        for lot in &mut self.lots {
            if !lots.contains(&lot.number) {
                continue;
            }
            for order in &self.orders {
                if order.kind == OrderKind::Exit && order.covers(lot) {
                    lot.exits_cancelled.push(order.id.clone());
                }
            }
        }
    }

    /// The size of a `close_all` placed on `position`, or None where TradingView places none:
    /// waiting `close` calls or a reversal taking a position of several entries already sell all
    /// of it, whatever else waits to buy it back; so does a reversal of the one entry, where
    /// nothing was bought back after it. A `strategy.order` selling the rest does not count
    /// towards that; then, as where the one entry's own `close` takes it, the size is the whole
    /// position. Else it is what the waiting orders leave of the position and buy, at most the
    /// whole of it.
    fn close_all_size(&self, position: f64) -> Option<f64> {
        let is_long = position > 0.0;
        let (mut bought, mut sold, mut ordered) = (0.0, 0.0, 0.0);
        // The turn of the latest reversal that nothing bought back after.
        let mut reversed = None::<usize>;
        for order in self.market_orders() {
            let own = order.quantity.unwrap_or(0.0);
            match order.kind {
                OrderKind::Entry | OrderKind::Order => {
                    let traded = self.will_trade(order, position, own);
                    if order.is_long == is_long {
                        bought += traded;
                    } else if order.kind == OrderKind::Order {
                        ordered += traded;
                    } else {
                        sold += traded;
                        if traded > EPSILON {
                            reversed = reversed.max(Some(order.sequence));
                        }
                    }
                }
                OrderKind::Close if order.covered_side == Some(is_long) => sold += own,
                _ => {}
            }
        }
        let whole = position.abs();
        if whole - sold <= EPSILON
            && (self.lots.len() > 1
                || reversed.is_some_and(|reversal| {
                    !self.market_orders().iter().any(|order| {
                        order.kind.is_entry_like()
                            && order.is_long == is_long
                            && order.sequence > reversal
                    })
                }))
        {
            return None;
        }
        let left = whole - sold - ordered;
        Some(if left > EPSILON {
            whole.min(left + bought)
        } else {
            whole
        })
    }

    /// Whether the market orders waiting to fill close all that some entry order bought, none of
    /// them adding to the position: TradingView places no `close_all` then. The entries they
    /// leave whole, by number.
    fn uses_up_an_entry(&self, is_long: bool) -> Option<Vec<usize>> {
        let waiting = self.market_orders();
        // An entry cut to no whole contract adds none.
        let adds = |order: &&Order| {
            order.kind.is_entry_like()
                && order.is_long == is_long
                && order.quantity.unwrap_or(0.0) > EPSILON
        };
        if waiting.iter().any(adds) {
            return None;
        }
        let mut lots = self.lots.clone();
        for order in waiting {
            let closing = match order.kind {
                OrderKind::Close if order.covered_side == Some(is_long) => {
                    Closing::Entry(&order.id)
                }
                // None adds, so each takes from the position.
                OrderKind::Order => Closing::Oldest,
                _ => continue,
            };
            spend_lots(&mut lots, closing, order.quantity.unwrap_or(0.0));
        }
        if !lots.iter().any(|lot| lot.quantity <= EPSILON) {
            return None;
        }
        Some(
            lots.iter()
                .zip(&self.lots)
                .filter(|(after, before)| after.quantity >= before.quantity - EPSILON)
                .map(|(after, _)| after.number)
                .collect(),
        )
    }

    /// Places or changes an exit. A call with nothing open or waiting for it to close is ignored,
    /// as TradingView ignores one made before its entry.
    fn place_exit(&mut self, mut order: Order) {
        let pending =
            |other: &Order, order: &Order| other.kind == OrderKind::Exit && other.same_exit(order);
        // An exit with no level at all cancels the previous one.
        if order.stop.is_none()
            && order.limit.is_none()
            && order.profit_ticks.is_none()
            && order.loss_ticks.is_none()
        {
            self.orders.retain(|other| !pending(other, &order));
            return;
        }
        let has_target = self.lots.iter().any(|lot| order.protects(&lot.entry_id))
            || self
                .orders
                .iter()
                .any(|other| other.kind.is_entry_like() && order.protects(&other.id));
        if !has_target {
            return;
        }
        // Called again, an exit covers what an ignored `close_all` had taken it from.
        for lot in &mut self.lots {
            if order.protects(&lot.entry_id) {
                lot.exits_cancelled.retain(|id| *id != order.id);
            }
        }
        order.covered_side = self
            .orders
            .iter()
            .find(|other| pending(other, &order))
            .and_then(|other| other.covered_side)
            .or_else(|| {
                // At once, so that a reversal waiting to fill ends it.
                let covered = self.lots.iter().find(|lot| order.protects(&lot.entry_id));
                covered.map(|lot| lot.is_long)
            });
        // With the same id, a call for one entry takes it from the one for every entry, and a
        // call for every entry takes them all back. It inherits the earliest turn it takes over.
        // Taken over as it was, it also keeps its place among what fills at one price.
        let mintick = self.mintick;
        let mut unchanged: Option<(usize, Vec<usize>)> = None;
        let mut turn: Option<usize> = None;
        let mut take_turn = |sequence: usize| {
            turn = Some(turn.map_or(sequence, |turn| turn.min(sequence)));
        };
        match order.from_entry.clone() {
            None => self.orders.retain(|other| {
                let taken_back = other.kind == OrderKind::Exit
                    && other.id == order.id
                    && other.from_entry.is_some();
                if taken_back {
                    take_turn(other.sequence);
                    if order.same_terms(other, mintick) {
                        unchanged = Some(other.placing());
                    }
                }
                !taken_back
            }),
            Some(entry) => {
                for other in &mut self.orders {
                    if other.kind == OrderKind::Exit
                        && other.id == order.id
                        && other.from_entry.is_none()
                        && !other.overridden.contains(&entry)
                    {
                        other.overridden.push(entry.clone());
                        take_turn(other.sequence);
                        if order.same_terms(other, mintick) {
                            unchanged = Some(other.placing());
                        }
                    }
                }
            }
        }
        let existing = self.orders.iter().position(|other| pending(other, &order));
        // A changed exit keeps its turn at the quantity it reserves (see `exit_quantity`).
        if let Some(index) = existing {
            let waiting = &self.orders[index];
            take_turn(waiting.sequence);
            unchanged = order
                .same_terms(waiting, mintick)
                .then(|| waiting.placing());
        }
        (order.called, order.legs) = unchanged.unwrap_or_else(|| (order.called, self.legs(&order)));
        order.sequence = turn.unwrap_or(order.sequence);
        match existing {
            Some(index) => self.orders[index] = order,
            None => self.orders.push(order),
        }
    }

    /// The entries open now that `exit` covers, by number, in the order it fills on them: that of
    /// their ids in [`EntryIds`], and the oldest first of those with one id.
    fn legs(&self, exit: &Order) -> Vec<usize> {
        let mut lots: Vec<&Lot> = self.lots.iter().filter(|lot| exit.covers(lot)).collect();
        if lots.len() > 1 {
            lots.sort_by_cached_key(|lot| self.entry_ids.place(&lot.entry_id));
        }
        lots.iter().map(|lot| lot.number).collect()
    }

    /// Fixes an entry's quantity as it is placed: what the script asked for, else the default at
    /// [`Self::expected_price`]. Whole steps only.
    fn size(&mut self, order: &mut Order) {
        order.placed = Some(self.account(order.is_long, self.mark));
        let quantity = order
            .quantity
            .unwrap_or_else(|| self.sizing(self.expected_price(order), self.mark));
        order.quantity = Some(self.whole_steps(quantity));
    }

    /// The price an entry can be expected to fill at, seen from this bar's close: its stop, or the
    /// close where the market is already past it, and no worse than its limit. A fill that is not a
    /// limit's is slipped.
    fn expected_price(&self, order: &Order) -> f64 {
        let (long, mark) = (order.is_long, self.mark);
        let trigger = order.stop.map_or(
            mark,
            |stop| {
                if long { stop.max(mark) } else { stop.min(mark) }
            },
        );
        match order.limit {
            Some(limit) if long => limit.min(trigger),
            Some(limit) => limit.max(trigger),
            None => self.slipped(trigger, long, self.mintick),
        }
    }

    pub fn cancel(&mut self, id: &str) {
        self.orders.retain(|order| order.id != id);
    }

    pub fn cancel_all(&mut self) {
        self.orders.clear();
    }

    // MARK: Filling

    /// Lets every open trade see the highest and lowest prices of `bar`.
    fn touch_bar(&mut self, bar: &Kline) {
        self.touch(bar.high);
        self.touch(bar.low);
    }

    /// Records that the market reached `price` for every open trade, for its run-up and drawdown.
    fn touch(&mut self, price: f64) {
        for trade in &mut self.open_trades {
            trade.highest_price = trade.highest_price.max(price);
            trade.lowest_price = trade.lowest_price.min(price);
        }
    }

    /// Fills what `bar` reaches. `time` is the bar's `time`, which a fill on it is dated at.
    pub fn process(&mut self, bar: Kline, time: i64, bar_index: usize, mintick: f64) {
        self.bar_time = time;
        self.roll_day(bar.open_time);
        let bar = bar_on_ticks(bar, mintick);
        self.mark = bar.close;
        self.mintick = mintick;
        if self.orders.is_empty() && !self.can_be_called() {
            self.touch_bar(&bar);
            return;
        }
        let open = bar.open;
        let context = BarContext {
            bar,
            bar_index,
            mintick,
        };
        self.touch(open);
        self.fill_market_orders(open, true, &context);
        // The price orders the open has already passed fill there too, before the margin check.
        self.fill_between(open, open, false, &context);
        self.margin_call(open, &context);
        let path = Self::price_path(&context.bar);
        for index in 0..path.len().saturating_sub(1) {
            let end = path[index + 1];
            self.fill_between(path[index], end, false, &context);
            self.touch(end);
            self.margin_call(end, &context);
        }
        self.cull_exits();
    }

    /// Fills what the price reaches on its way from `start` to `end`, nearest first.
    fn fill_between(
        &mut self,
        mut start: f64,
        end: f64,
        buy_stops_only: bool,
        context: &BarContext,
    ) {
        // As at the open: what fills here fills together.
        let one_price = start == end;
        for _ in 0..MAX_FILLS_PER_SEGMENT {
            let Some(trigger) = self.next_trigger(start, end, context.mintick, buy_stops_only)
            else {
                return;
            };
            let beside = self.stops_beside(&trigger, start, end, buy_stops_only, context);
            start = trigger.price;
            // The trades open now have been this far; one this trigger opens starts here.
            self.touch(start);
            self.apply(trigger, context);
            self.cull_exits();
            if one_price {
                self.note_shortfall(start);
            }
            for (trigger, quantity) in beside {
                self.apply_beside(trigger, quantity, context);
                self.cull_exits();
                if one_price {
                    self.note_shortfall(start);
                }
            }
        }
    }

    /// The other stops on the side of `trigger` that its price reaches, where `trigger` is the
    /// stop of an entry or order: a stop reached is a market order, and none of them is made
    /// smaller by one that fills before it. In the order they fill, an exit with the quantity it
    /// closes.
    fn stops_beside(
        &self,
        trigger: &Trigger,
        from: f64,
        to: f64,
        buy_stops_only: bool,
        context: &BarContext,
    ) -> Vec<(Trigger, f64)> {
        let TriggerAction::FillEntry(entry, true) = &trigger.action else {
            return Vec::new();
        };
        let mut beside = Vec::new();
        self.each_trigger(from, to, context.mintick, buy_stops_only, &mut |other| {
            let quantity = match &other.action {
                TriggerAction::Exit(exit, number, true) => self
                    .lots
                    .iter()
                    .find(|lot| lot.number == *number)
                    .map_or(0.0, |lot| self.exit_quantity(exit, lot)),
                TriggerAction::FillEntry(order, true) if order.sequence != entry.sequence => 0.0,
                _ => return,
            };
            if other.buys == trigger.buys && other.distance == trigger.distance {
                beside.push((other, quantity));
            }
        });
        // Alone, entries go one after another as they always do.
        if !beside.iter().any(|(_, quantity)| *quantity > 0.0) {
            return Vec::new();
        }
        beside.sort_by(|(a, _), (b, _)| {
            a.rank()
                .partial_cmp(&b.rank())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        beside
    }

    /// Fills a stop that [`Self::stops_beside`] found, an exit for all of its `quantity`.
    fn apply_beside(&mut self, trigger: Trigger, quantity: f64, context: &BarContext) {
        match trigger.action {
            TriggerAction::Exit(order, lot, _) => {
                let exit = ExitFill {
                    lot,
                    is_long: !trigger.buys,
                    quantity,
                    via_stop: true,
                    in_full: true,
                };
                self.apply_exit(order, exit, trigger.price, context);
            }
            TriggerAction::FillEntry(order, _) => {
                // As it is now: a fill before it can have cancelled or shrunk it.
                let waiting = self.orders.iter().find(|o| o.sequence == order.sequence);
                if let Some(order) = waiting.cloned() {
                    let action = TriggerAction::FillEntry(order, true);
                    self.apply(Trigger { action, ..trigger }, context);
                }
            }
            TriggerAction::Activate(_) => {}
        }
    }

    /// TradingView's intrabar assumption: price goes to the nearer extreme first.
    fn price_path(bar: &Kline) -> [f64; 4] {
        let toward_high_first = (bar.open - bar.high).abs() < (bar.open - bar.low).abs();
        if toward_high_first {
            [bar.open, bar.high, bar.low, bar.close]
        } else {
            [bar.open, bar.low, bar.high, bar.close]
        }
    }

    /// `process_orders_on_close`: the market orders, and the price orders the close has already
    /// passed, fill at it.
    pub fn fill_orders_at_close(&mut self, bar: Kline, bar_index: usize, mintick: f64) {
        let bar = bar_on_ticks(bar, mintick);
        let close = bar.close;
        let context = BarContext {
            bar,
            bar_index,
            mintick,
        };
        // Here the market orders all go first, unlike at an open.
        self.fill_market_orders(close, false, &context);
        self.fill_between(close, close, false, &context);
        self.margin_call(close, &context);
        self.cull_exits();
    }

    /// Fills the market orders at `price`, buys first. At an open the price has `passed` buy
    /// stops too, of entries, orders and exits, which fill before the first market sell. Passed
    /// limits wait until after it.
    /// The closes placed with `immediately`, in call order, at the close of their bar.
    pub fn fill_immediate_closes(&mut self, bar: Kline, bar_index: usize, mintick: f64) {
        if !self.orders.iter().any(|order| order.immediately) {
            return;
        }
        let bar = bar_on_ticks(bar, mintick);
        let price = bar.close;
        let context = BarContext {
            bar,
            bar_index,
            mintick,
        };
        let (now, pending) = std::mem::take(&mut self.orders)
            .into_iter()
            .partition(|order| order.immediately);
        self.orders = pending;
        let now: Vec<Order> = now;
        for order in &now {
            let entries = self.lots.len();
            self.execute_close(order, price, entries, &[], &[], &context);
            self.cull_exits();
        }
    }

    fn fill_market_orders(&mut self, price: f64, passed: bool, context: &BarContext) {
        let market: Vec<Order> = self.market_orders().into_iter().cloned().collect();
        if market.is_empty() {
            return;
        }
        self.orders.retain(|order| !order.is_market());
        let market: Vec<&Order> = market.iter().collect();
        // What the position was made of before any of them filled.
        let entries = self.lots.len();
        let first_sell = market.iter().position(|order| !order.buys());
        for (index, &order) in market.iter().enumerate() {
            if passed && first_sell == Some(index) {
                self.fill_between(price, price, true, context);
            }
            match order.kind {
                OrderKind::Entry | OrderKind::Order => {
                    self.execute_entry(order.clone(), price, true, context);
                }
                OrderKind::Close | OrderKind::CloseAll => {
                    let (earlier, later) = (&market[..index], &market[index + 1..]);
                    self.execute_close(order, price, entries, earlier, later, context);
                }
                OrderKind::Exit => {}
            }
            self.note_shortfall(price);
            // After each fill: an entry closed here and opened again by a later order of the batch
            // is a new one, which the old exit must not see.
            self.cull_exits();
        }
    }

    /// After fills: drops the exits whose trades are all closed, whatever is still waiting to
    /// fill, and ties each new one to the side it now covers.
    fn cull_exits(&mut self) {
        let lots = &self.lots;
        self.orders.retain_mut(|order| {
            if order.kind != OrderKind::Exit {
                return true;
            }
            match lots
                .iter()
                .find(|lot| order.covers(lot))
                .map(|lot| lot.is_long)
            {
                Some(side) => {
                    order.covered_side = Some(side);
                    true
                }
                None => order.covered_side.is_none() || lots.iter().any(|lot| order.lives_on(lot)),
            }
        });
    }

    // MARK: Sizing and commission

    fn slipped(&self, price: f64, buying: bool, mintick: f64) -> f64 {
        let amount = self.settings.slippage as f64 * mintick;
        if buying {
            price + amount
        } else {
            price - amount
        }
    }

    /// The quantity an entry gets when the script gives none, if it filled at `price`
    /// (`strategy.default_entry_qty`).
    pub fn default_quantity(&self, price: f64) -> f64 {
        self.whole_steps(self.sizing(price, price))
    }

    /// The default quantity at `price`, with the equity counted at `mark`, before it is cut to
    /// whole steps. A share of equity leaves room for the entry's commission; a sum of cash
    /// does not.
    fn sizing(&self, price: f64, mark: f64) -> f64 {
        let settings = &self.settings;
        match settings.quantity_type {
            // A number of contracts needs no price: a spread at or below zero still fills.
            super::QuantityType::Fixed => settings.quantity_value,
            // No sum of money buys a quantity of something priced at nothing or less.
            _ if price <= 0.0 => 0.0,
            super::QuantityType::Cash => settings.quantity_value / (price * self.point_value),
            super::QuantityType::PercentOfEquity => {
                let mut money = self.equity(mark) * settings.quantity_value / 100.0;
                let mut unit = price * self.point_value;
                match settings.commission_type {
                    super::CommissionType::Percent => {
                        unit *= 1.0 + settings.commission_value / 100.0;
                    }
                    super::CommissionType::CashPerContract => unit += settings.commission_value,
                    super::CommissionType::CashPerOrder => money -= settings.commission_value,
                }
                money.max(0.0) / unit
            }
        }
    }

    /// `quantity` cut down to whole steps of the market's smallest one.
    fn whole_steps(&self, quantity: f64) -> f64 {
        let Some(step) = self.quantity_step else {
            return quantity;
        };
        // The tolerance keeps a quantity that is a whole number of steps but for rounding.
        let steps = (quantity / step * (1.0 + 1e-12) + 1e-9).floor();
        // Dividing by the steps in one unit writes 0.03 as 0.03, not 0.030000000000000002.
        if step < 1.0 {
            steps / (1.0 / step).round()
        } else {
            steps * step
        }
    }

    /// The quantity a close or an exit takes for `requested`: whole steps, but never none of
    /// something asked for (33% of one contract closes it).
    fn closing_steps(&self, requested: f64) -> f64 {
        let whole = self.whole_steps(requested);
        match self.quantity_step {
            Some(step) if requested > EPSILON && whole <= EPSILON => step,
            _ => whole,
        }
    }

    // MARK: Margin

    /// The margin a position on this side needs, as a share of its value.
    fn margin(&self, is_long: bool) -> f64 {
        let percent = if is_long {
            self.settings.margin_long
        } else {
            self.settings.margin_short
        };
        percent / 100.0
    }

    fn can_be_called(&self) -> bool {
        self.open_trades
            .first()
            .is_some_and(|trade| self.margin(trade.is_long) > 0.0)
    }

    /// The account at `price`, as far as an order on this side depends on it.
    fn account(&self, is_long: bool, price: f64) -> Placement {
        Placement {
            price,
            equity: self.equity(price),
            held: self
                .open_trades
                .iter()
                .filter(|trade| trade.is_long == is_long)
                .map(|trade| trade.quantity)
                .sum(),
        }
    }

    /// Whether `account` covers the margin of what it holds plus `quantity` more bought at `cost`.
    /// The order's own commission is not counted.
    fn covers_margin(&self, is_long: bool, account: Placement, quantity: f64, cost: f64) -> bool {
        let value = account.held * account.price + quantity * cost;
        let required = value * self.point_value * self.margin(is_long);
        required <= account.equity + required * 1e-9
    }

    /// Whether an order can fill `quantity` at `price`: the account it was placed in has to
    /// afford it there and at the price it was placed at. Fills in between do not count against
    /// it; the margin call deals with what they leave.
    fn affords(&self, order: &Order, quantity: f64, price: f64) -> bool {
        if self.margin(order.is_long) <= 0.0 || price <= 0.0 {
            return true;
        }
        let account = order
            .placed
            .unwrap_or_else(|| self.account(order.is_long, price));
        self.covers_margin(order.is_long, account, quantity, price.max(account.price))
    }

    /// What of `opening` an order can open. Only its `own` quantity has to be affordable: a
    /// reversal left with less to close than it was placed for opens the rest regardless.
    fn affordable(&self, order: &Order, own: f64, opening: f64, price: f64) -> f64 {
        if !opening.is_finite() || opening <= EPSILON {
            return 0.0;
        }
        let checked = opening.min(own);
        if self.affords(order, checked, price) {
            opening
        } else {
            opening - checked
        }
    }

    /// Whether the price moved an order out of reach between its placing and its fill: affordable
    /// at the price it was placed at and not at `price`. Such an order does nothing, not even
    /// close the other side, while one unaffordable from the start still does.
    fn priced_out(&self, order: &Order, quantity: f64, price: f64) -> bool {
        let Some(account) = order.placed else {
            return false;
        };
        self.margin(order.is_long) > 0.0
            && quantity > EPSILON
            && self.covers_margin(order.is_long, account, quantity, account.price)
            && !self.covers_margin(order.is_long, account, quantity, price)
    }

    /// The contracts a forced liquidation would close with the account as it is at `price`: four
    /// times what would cover the shortfall. None while the equity covers the position's margin.
    fn shortfall(&self, price: f64) -> Option<f64> {
        let is_long = self.open_trades.first()?.is_long;
        let margin = self.margin(is_long);
        if margin <= 0.0 || price <= 0.0 {
            return None;
        }
        let unit = price * self.point_value;
        let required = self.position_size().abs() * unit * margin;
        let shortfall = required - self.equity(price);
        if shortfall <= required * 1e-9 {
            return None;
        }
        let cover = self.whole_steps(shortfall / margin / unit);
        Some(match self.quantity_step {
            // Less than one step short still costs a step.
            Some(step) if cover <= EPSILON => step,
            _ => cover * 4.0,
        })
    }

    /// After a fill: the liquidation it leaves the account owing, which a later fill at the same
    /// price does not take back.
    fn note_shortfall(&mut self, price: f64) {
        if let Some(quantity) = self.shortfall(price) {
            self.called = Some(quantity);
        }
    }

    /// TradingView's forced liquidation, oldest trades first: of what the account is short at
    /// `price`, or of what a fill there left it owing, from whatever is then open.
    fn margin_call(&mut self, price: f64, context: &BarContext) {
        self.note_shortfall(price);
        let Some(quantity) = self.called.take() else {
            return;
        };
        let Some(is_long) = self.open_trades.first().map(|trade| trade.is_long) else {
            return;
        };
        let size = self.position_size().abs();
        let exit_price = self.slipped(price, !is_long, context.mintick);
        self.close(
            Closing::Oldest,
            Some(quantity.min(size)),
            CloseFill {
                price: exit_price,
                opening: 0.0,
                exit_id: CLOSE_POSITION,
                exit_comment: MARGIN_CALL,
            },
            context,
        );
        self.cull_exits();
    }

    /// The price at which the open position would be called, rounded to a tick on the far side;
    /// None when flat, without margin, or for a long held in full, which no price calls.
    pub fn margin_liquidation_price(&self) -> Option<f64> {
        let is_long = self.open_trades.first()?.is_long;
        let margin = self.margin(is_long);
        let direction = if is_long { 1.0 } else { -1.0 };
        let size = self.position_size().abs();
        if margin <= 0.0 || margin == direction || size <= 0.0 {
            return None;
        }
        let cash = self.equity(self.mark) - self.open_profit(self.mark);
        let raw = (cash / (self.point_value * size) - direction * self.average_price())
            / (margin - direction);
        if self.mintick <= 0.0 {
            return Some(raw);
        }
        let ticks = raw / self.mintick;
        let ticks = if is_long {
            (ticks + 1e-9).floor()
        } else {
            (ticks - 1e-9).ceil()
        };
        Some(ticks * self.mintick)
    }

    /// The commission on `quantity` of an order that fills `traded` in all: a fee per order is
    /// shared among its trades by size.
    fn commission(&self, quantity: f64, price: f64, traded: f64) -> f64 {
        match self.settings.commission_type {
            // Of the trade's size: a spread below zero is charged, not paid for trading it.
            super::CommissionType::Percent => {
                quantity * price.abs() * self.point_value * self.settings.commission_value / 100.0
            }
            super::CommissionType::CashPerContract => quantity * self.settings.commission_value,
            super::CommissionType::CashPerOrder => {
                if traded > EPSILON {
                    self.settings.commission_value * quantity / traded
                } else {
                    0.0
                }
            }
        }
    }

    // MARK: Orders that open

    fn execute_entry(
        &mut self,
        order: Order,
        raw_price: f64,
        use_slippage: bool,
        context: &BarContext,
    ) {
        let price = if use_slippage {
            self.slipped(raw_price, order.is_long, context.mintick)
        } else {
            raw_price
        };
        let position = self.position_size();
        let opposes_position = if order.is_long {
            position < -EPSILON
        } else {
            position > EPSILON
        };

        let held_opposite = if opposes_position {
            position.abs()
        } else {
            0.0
        };

        match order.kind {
            OrderKind::Entry => {
                // `allow_entry_in`: an entry against the allowed direction has no size of its own. It
                // closes the other side, and sells what it was to reverse even if that is gone.
                let forbidden = self
                    .risk
                    .allowed_direction
                    .is_some_and(|long| long != order.is_long);
                let quantity = if forbidden {
                    0.0
                } else {
                    order
                        .quantity
                        .unwrap_or_else(|| self.default_quantity(price))
                };
                // The order trades its own size and the reversal it was placed with, the other
                // side first: what is left of it opens.
                let total = quantity + order.reversal;
                let closing = if forbidden {
                    held_opposite
                } else {
                    held_opposite.min(total)
                };
                let opening = (total - closing).max(0.0);
                if self.fill(&order, quantity, closing, opening, price, context) {
                    self.note_fill();
                    self.apply_oca(&order, quantity, price);
                }
            }
            OrderKind::Order => {
                let total = order
                    .quantity
                    .unwrap_or_else(|| self.default_quantity(price));
                let closing = total.min(held_opposite);
                if self.fill(&order, total, closing, total - closing, price, context) {
                    self.note_fill();
                    self.apply_oca(&order, total, price);
                }
            }
            OrderKind::Exit | OrderKind::Close | OrderKind::CloseAll => {}
        }
    }

    /// Fills an entry order: `closing` of the other side, then `opening` on its own side. `own`
    /// is what the order asked for besides its reversal. An order the gap priced out does
    /// neither. True when anything filled.
    fn fill(
        &mut self,
        order: &Order,
        own: f64,
        closing: f64,
        opening: f64,
        price: f64,
        context: &BarContext,
    ) -> bool {
        if closing > EPSILON && self.priced_out(order, opening.min(own), price) {
            return false;
        }
        // Buys fill first, so the entry it reverses may still be waiting.
        if order.waiting > EPSILON && !self.affords(order, own + order.waiting, price) {
            return false;
        }
        let opening = self.affordable(order, own, opening, price);
        let traded = closing + opening;
        let mut filled = closing > EPSILON
            && self.close(
                Closing::Oldest,
                Some(closing),
                CloseFill {
                    price,
                    opening,
                    exit_id: &order.id,
                    exit_comment: &order.comment,
                },
                context,
            );
        if opening > EPSILON {
            self.open(order, opening, traded, price, context);
            filled = true;
        }
        filled
    }

    /// Opens a trade with `quantity` of the `traded` its order fills.
    fn open(
        &mut self,
        order: &Order,
        quantity: f64,
        traded: f64,
        price: f64,
        context: &BarContext,
    ) {
        self.entry_ids.add(&order.id);
        let opened = self.next_sequence;
        self.next_sequence += 1;
        self.lots.push(Lot {
            number: order.sequence,
            opened,
            entry_id: order.id.clone(),
            is_long: order.is_long,
            entry_price: price,
            opened_quantity: quantity,
            quantity,
            exits_filled: Vec::new(),
            exits_cancelled: Vec::new(),
        });
        self.open_trades.push(OpenTrade {
            number: order.sequence,
            entry_id: order.id.clone(),
            entry_comment: order.comment.clone(),
            highest_price: price,
            lowest_price: price,
            is_long: order.is_long,
            quantity,
            entry_bar: context.bar_index,
            entry_time: self.bar_time,
            entry_price: price,
            entry_commission: self.commission(quantity, price, traded),
        });
    }

    /// When an order of an OCA group fills `filled` contracts at `price`: the group's other pending
    /// entries are cancelled, or (for the reducing kind) shrink by the quantity and go at zero.
    fn apply_oca(&mut self, order: &Order, filled: f64, price: f64) {
        let Some((name, kind)) = order.oca.as_ref() else {
            return;
        };
        let in_group = |other: &Order| {
            other.kind.is_entry_like() && other.oca.as_ref().is_some_and(|(n, _)| n == name)
        };
        match kind {
            OcaKind::Cancel => self.orders.retain(|other| !in_group(other)),
            OcaKind::Reduce => {
                let defaults: Vec<(usize, f64)> = self
                    .orders
                    .iter()
                    .filter(|other| in_group(other))
                    .map(|other| {
                        (
                            other.sequence,
                            other
                                .quantity
                                .unwrap_or_else(|| self.default_quantity(price)),
                        )
                    })
                    .collect();
                for (sequence, quantity) in defaults {
                    let left = quantity - filled;
                    if left <= EPSILON {
                        self.orders.retain(|other| other.sequence != sequence);
                    } else if let Some(other) = self
                        .orders
                        .iter_mut()
                        .find(|other| other.sequence == sequence)
                    {
                        other.quantity = Some(left);
                    }
                }
            }
        }
    }

    // MARK: Orders that close

    /// Fills a `close` or `close_all` by [`close_trade`]; `earlier` are the orders filled at
    /// this price before it, `later` those still to.
    fn execute_close(
        &mut self,
        order: &Order,
        price: f64,
        entries: usize,
        earlier: &[&Order],
        later: &[&Order],
        context: &BarContext,
    ) {
        let Some(is_long) = order.covered_side else {
            return;
        };
        let position = self.position_size();
        let (held, opposite) = if (position > 0.0) == is_long {
            (position.abs(), 0.0)
        } else {
            (0.0, position.abs())
        };
        let any = self.settings.close_any_entry;
        let (closing, opening) = close_trade(order, held, opposite, entries, earlier, later, any);
        let price = self.slipped(price, !is_long, context.mintick);
        let close_id;
        let (spent, exit_id) = if order.kind == OrderKind::Close {
            close_id = format!("Close entry(s) order {}", order.id);
            (Closing::Entry(&order.id), close_id.as_str())
        } else {
            (Closing::Oldest, order.id.as_str())
        };
        let closed = closing > EPSILON
            && self.close(
                spent,
                Some(closing),
                CloseFill {
                    price,
                    opening,
                    exit_id,
                    exit_comment: &order.comment,
                },
                context,
            );
        let opened = opening > EPSILON;
        if opened {
            let other_side = Order {
                id: exit_id.to_owned(),
                is_long: !is_long,
                ..order.clone()
            };
            self.open(&other_side, opening, closing + opening, price, context);
        }
        if closed || opened {
            self.note_fill();
        }
    }

    /// Closes up to `quantity` (None = everything), oldest trade first, and spends it from the
    /// entries `closing` names. Under `ANY` only their own trades go.
    fn close(
        &mut self,
        closing: Closing,
        quantity: Option<f64>,
        fill: CloseFill,
        context: &BarContext,
    ) -> bool {
        let CloseFill {
            price,
            opening,
            exit_id,
            exit_comment,
        } = fill;
        let any = self.settings.close_any_entry;
        let selects = |trade: &OpenTrade| match closing {
            Closing::Entry(id) if any => trade.entry_id == id,
            Closing::Lot(number) if any => trade.number == number,
            _ => true,
        };
        let mut remaining = quantity.unwrap_or(f64::INFINITY);
        let available: f64 = self
            .open_trades
            .iter()
            .filter(|trade| selects(trade))
            .map(|trade| trade.quantity)
            .sum();
        let traded = remaining.min(available) + opening;
        let mut spent = 0.0;
        let mut index = 0;
        while index < self.open_trades.len() && remaining > EPSILON {
            let mut trade = self.open_trades[index].clone();
            if !selects(&trade) {
                index += 1;
                continue;
            }
            // The price it closes at is one the trade has seen.
            trade.highest_price = trade.highest_price.max(price);
            trade.lowest_price = trade.lowest_price.min(price);
            let quantity_closed = trade.quantity.min(remaining);
            let entry_share = trade.entry_commission * (quantity_closed / trade.quantity);
            let exit_commission = self.commission(quantity_closed, price, traded);
            let direction = if trade.is_long { 1.0 } else { -1.0 };
            let value = quantity_closed * self.point_value;
            let profit =
                (price - trade.entry_price) * direction * value - entry_share - exit_commission;
            let (max_runup, max_drawdown) = super::excursions(
                trade.is_long,
                trade.entry_price,
                value,
                trade.highest_price,
                trade.lowest_price,
            );
            self.closed_trades.push(Trade {
                id: self.closed_trades.len() + 1,
                entry_id: trade.entry_id.clone(),
                entry_comment: trade.entry_comment.clone(),
                exit_comment: exit_comment.to_owned(),
                max_runup,
                max_drawdown,
                exit_id: exit_id.to_owned(),
                is_long: trade.is_long,
                quantity: quantity_closed,
                entry_bar: trade.entry_bar,
                entry_time: trade.entry_time,
                entry_price: trade.entry_price,
                exit_bar: context.bar_index,
                exit_time: self.bar_time,
                exit_price: price,
                commission: entry_share + exit_commission,
                profit,
            });
            self.realized += profit;
            remaining -= quantity_closed;
            spent += quantity_closed;
            if quantity_closed >= trade.quantity - EPSILON {
                self.open_trades.remove(index);
            } else {
                self.open_trades[index].quantity -= quantity_closed;
                self.open_trades[index].entry_commission -= entry_share;
                index += 1;
            }
        }
        self.spend(closing, spent);
        spent > 0.0
    }

    /// Spends `quantity` of what the entries `closing` names have left to be closed for.
    fn spend(&mut self, closing: Closing, quantity: f64) {
        spend_lots(&mut self.lots, closing, quantity);
        self.lots.retain(|lot| lot.quantity > EPSILON);
        // Rounding must not leave an entry with nothing open behind it.
        if self.open_trades.is_empty() {
            self.lots.clear();
        }
    }

    // MARK: Triggers

    pub fn next_trigger(
        &self,
        from: f64,
        to: f64,
        mintick: f64,
        buy_stops_only: bool,
    ) -> Option<Trigger> {
        let mut best: Option<Trigger> = None;
        self.each_trigger(from, to, mintick, buy_stops_only, &mut |trigger| {
            consider(&mut best, trigger);
        });
        best
    }

    /// Hands over everything the price reaches on its way.
    fn each_trigger(
        &self,
        from: f64,
        to: f64,
        mintick: f64,
        buy_stops_only: bool,
        found: &mut dyn FnMut(Trigger),
    ) {
        let wanted = |candidate: &Trigger| !buy_stops_only || candidate.is_buy_stop();
        for order in &self.orders {
            match order.kind {
                OrderKind::Entry | OrderKind::Order => {
                    let candidate = entry_trigger(order, from, to);
                    if let Some(candidate) = candidate.filter(wanted) {
                        found(candidate);
                    }
                }
                OrderKind::Exit => {
                    for lot in &self.lots {
                        if !order.covers(lot) || self.exit_quantity(order, lot) <= EPSILON {
                            continue;
                        }
                        let (stop, limit) = exit_levels(order, lot, mintick);
                        if let Some(stop) = stop
                            && !(buy_stops_only && lot.is_long)
                            && let Some(hit) = reach(stop, !lot.is_long, from, to)
                        {
                            let (sequence, leg) = order.place_on(lot);
                            found(Trigger {
                                action: TriggerAction::Exit(order.clone(), lot.number, true),
                                price: hit.0,
                                distance: hit.1,
                                gap: hit.2,
                                buys: !lot.is_long,
                                sequence,
                                leg,
                            });
                        }
                        if !buy_stops_only
                            && let Some(limit) = limit
                            && let Some(hit) = reach(limit, lot.is_long, from, to)
                        {
                            let (sequence, leg) = order.place_on(lot);
                            found(Trigger {
                                action: TriggerAction::Exit(order.clone(), lot.number, false),
                                price: hit.0,
                                distance: hit.1,
                                gap: hit.2,
                                buys: !lot.is_long,
                                sequence,
                                leg,
                            });
                        }
                    }
                }
                OrderKind::Close | OrderKind::CloseAll => {}
            }
        }
    }

    fn apply(&mut self, trigger: Trigger, context: &BarContext) {
        match trigger.action {
            TriggerAction::Activate(order) => {
                if let Some(index) = self
                    .orders
                    .iter()
                    .position(|o| o.sequence == order.sequence)
                {
                    self.orders[index].stop = None;
                }
            }
            TriggerAction::FillEntry(order, via_stop) => {
                self.orders.retain(|o| o.sequence != order.sequence);
                self.execute_entry(order, trigger.price, via_stop, context);
            }
            TriggerAction::Exit(order, number, via_stop) => {
                let Some(lot) = self.lots.iter().find(|lot| lot.number == number) else {
                    return;
                };
                let exit = ExitFill {
                    lot: number,
                    is_long: lot.is_long,
                    quantity: self.exit_quantity(&order, lot),
                    via_stop,
                    in_full: false,
                };
                self.apply_exit(order, exit, trigger.price, context);
            }
        }
    }

    /// How much of the entry `lot` the pending exit `exit` closes. Each exit order reserves its quantity
    /// on every entry it covers, in the order they were first placed, so a later one only has what
    /// the earlier ones left. One that has filled on an entry is done with it. `qty_percent` is of
    /// the size the entry opened with.
    fn exit_quantity(&self, exit: &Order, lot: &Lot) -> f64 {
        let claims = |order: &Order| {
            order.covers(lot)
                && !lot.exits_filled.contains(&order.id)
                && !lot.exits_cancelled.contains(&order.id)
        };
        if !claims(exit) {
            return 0.0;
        }
        let reserve = |order: &Order, left: f64| {
            order
                .quantity
                .or_else(|| {
                    order
                        .quantity_percent
                        .map(|percent| lot.opened_quantity * percent / 100.0)
                })
                .map_or(left, |asked| self.closing_steps(asked).min(left))
        };
        // Turns are the orders' sequences, not their places in the list: an exit that takes over
        // another's turn is listed after it.
        let left = self
            .orders
            .iter()
            .filter(|order| order.kind == OrderKind::Exit && order.sequence < exit.sequence)
            .filter(|order| claims(order))
            .fold(lot.quantity, |left, order| left - reserve(order, left));
        reserve(exit, left)
    }

    /// Fills `order` as `exit` says. One filled in full takes what its entry holds, then the oldest
    /// of what else is open on that side, also under `ANY`, and opens the other side with the rest
    /// under the exit's id.
    fn apply_exit(
        &mut self,
        order: Order,
        exit: ExitFill,
        trigger_price: f64,
        context: &BarContext,
    ) {
        let ExitFill {
            lot: number,
            is_long,
            quantity,
            via_stop,
            in_full,
        } = exit;
        // Its one fill on this entry: what the close leaves open is not this order's any more.
        if let Some(lot) = self.lots.iter_mut().find(|lot| lot.number == number) {
            lot.exits_filled.push(order.id.clone());
        }
        let price = if via_stop {
            self.slipped(trigger_price, !is_long, context.mintick)
        } else {
            trigger_price
        };
        // The level that filled the order picks the comment: the loss level is the stop.
        let specific = if via_stop {
            order.comment_loss.as_ref()
        } else {
            order.comment_profit.as_ref()
        };
        // An empty one is none.
        let comment = specific
            .filter(|comment| !comment.is_empty())
            .unwrap_or(&order.comment)
            .clone();
        let fill = |opening: f64| CloseFill {
            price,
            opening,
            exit_id: &order.id,
            exit_comment: &comment,
        };
        if !in_full {
            if self.close(Closing::Lot(number), Some(quantity), fill(0.0), context) {
                self.note_fill();
            }
            return;
        }
        let any = self.settings.close_any_entry;
        let held = |own: bool| -> f64 {
            self.open_trades
                .iter()
                .filter(|trade| trade.is_long == is_long)
                .filter(|trade| !any || (trade.number == number) == own)
                .map(|trade| trade.quantity)
                .sum()
        };
        // Without `ANY` every trade is anyone's to take, the oldest first.
        let from_own = quantity.min(held(true));
        let from_others = if any {
            (quantity - from_own).min(held(false))
        } else {
            0.0
        };
        let opening = quantity - from_own - from_others;
        for (closing, part) in [
            (Closing::Lot(number), from_own),
            (Closing::Oldest, from_others),
        ] {
            if part > EPSILON {
                self.close(closing, Some(part), fill(quantity - part), context);
            }
        }
        // More than what rounding leaves of the subtraction.
        if opening > EPSILON * quantity.max(1.0) {
            // Two of its fills can open a trade each, so each has a number of its own.
            let sequence = self.next_sequence;
            self.next_sequence += 1;
            let other_side = Order {
                is_long: !is_long,
                sequence,
                comment: comment.clone(),
                ..order.clone()
            };
            self.open(&other_side, opening, quantity, price, context);
        }
        self.note_fill();
    }
}

impl Default for Broker {
    fn default() -> Self {
        Self::new(StrategySettings::default())
    }
}

/// Keeps the trigger that fills first ([`Trigger::rank`]).
fn consider(best: &mut Option<Trigger>, candidate: Trigger) {
    if best
        .as_ref()
        .is_none_or(|current| candidate.rank() < current.rank())
    {
        *best = Some(candidate);
    }
}

/// The bar as the broker trades it, every price on a tick.
fn bar_on_ticks(mut bar: Kline, mintick: f64) -> Kline {
    for price in [&mut bar.open, &mut bar.high, &mut bar.low, &mut bar.close] {
        *price = on_tick(*price, mintick, Tick::Nearest);
    }
    bar
}

/// Where the price reaches `level` on its way from `p0` to `p1`: the price, how far away that is and
/// how far `p0` is past the level.
fn reach(level: f64, at_or_above: bool, p0: f64, p1: f64) -> Option<(f64, f64, f64)> {
    if at_or_above {
        if p0 >= level {
            return Some((p0, 0.0, p0 - level));
        }
        if p1 >= level {
            return Some((level, level - p0, 0.0));
        }
    } else {
        if p0 <= level {
            return Some((p0, 0.0, level - p0));
        }
        if p1 <= level {
            return Some((level, p0 - level, 0.0));
        }
    }
    None
}

fn entry_trigger(order: &Order, from: f64, to: f64) -> Option<Trigger> {
    if let Some(stop) = order.stop
        && let Some(hit) = reach(stop, order.is_long, from, to)
    {
        let action = if order.limit.is_none() {
            TriggerAction::FillEntry(order.clone(), true)
        } else {
            TriggerAction::Activate(order.clone())
        };
        return Some(Trigger {
            action,
            price: hit.0,
            distance: hit.1,
            gap: hit.2,
            buys: order.is_long,
            sequence: order.sequence,
            leg: 0,
        });
    }
    if order.stop.is_none()
        && let Some(limit) = order.limit
        && let Some(hit) = reach(limit, !order.is_long, from, to)
    {
        return Some(Trigger {
            action: TriggerAction::FillEntry(order.clone(), false),
            price: hit.0,
            distance: hit.1,
            gap: hit.2,
            buys: order.is_long,
            sequence: order.sequence,
            leg: 0,
        });
    }
    None
}

fn exit_levels(order: &Order, lot: &Lot, mintick: f64) -> (Option<f64>, Option<f64>) {
    let direction = if lot.is_long { 1.0 } else { -1.0 };
    let limit = order.limit.or_else(|| {
        order
            .profit_ticks
            .map(|ticks| lot.entry_price + direction * ticks * mintick)
    });
    let stop = order.stop.or_else(|| {
        order
            .loss_ticks
            .map(|ticks| lot.entry_price - direction * ticks * mintick)
    });
    exit_ticks(lot.is_long, stop, limit, mintick)
}

/// The stop and the limit of an exit from the `is_long` side, on ticks. Where the exit sells, the
/// limit is a level to rise to and the stop one to fall to.
fn exit_ticks(
    is_long: bool,
    stop: Option<f64>,
    limit: Option<f64>,
    mintick: f64,
) -> (Option<f64>, Option<f64>) {
    (
        stop.map(|price| on_tick(price, mintick, Tick::reached_from(!is_long))),
        limit.map(|price| on_tick(price, mintick, Tick::reached_from(is_long))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(open: f64, high: f64, low: f64, close: f64) -> Kline {
        Kline {
            open_time: 0,
            close_time: 0,
            open,
            high,
            low,
            close,
            volume: 0.0,
        }
    }

    fn order(kind: OrderKind, id: &str, is_long: bool, quantity: Option<f64>) -> Order {
        Order {
            kind,
            id: id.to_owned(),
            is_long,
            quantity,
            quantity_percent: None,
            reversal: 0.0,
            waiting: 0.0,
            limit: None,
            stop: None,
            from_entry: None,
            profit_ticks: None,
            loss_ticks: None,
            sequence: 0,
            called: 0,
            comment: String::new(),
            comment_profit: None,
            comment_loss: None,
            oca: None,
            placed: None,
            covered_side: None,
            overridden: Vec::new(),
            immediately: false,
            legs: Vec::new(),
        }
    }

    /// Settings that leave `pyramiding` out of the way.
    fn roomy() -> StrategySettings {
        StrategySettings {
            pyramiding: 5,
            ..settings()
        }
    }

    fn settings() -> StrategySettings {
        StrategySettings {
            commission_value: 0.0,
            slippage: 0,
            ..StrategySettings::default()
        }
    }

    const HOUR: i64 = 3_600_000;

    /// `hour` o'clock in New York, `day` days after Sunday 6 December 2026, when New York is five
    /// hours behind UTC.
    fn new_york(day: i64, hour: i64) -> i64 {
        (20_793 + day) * 24 * HOUR + (hour + 5) * HOUR
    }

    /// Which of the bars opening at `opens` begin a trading day of a market on `grid`.
    fn day_starts(grid: Grid, opens: &[i64]) -> Vec<i64> {
        let mut broker = Broker::new(settings());
        broker.grid = grid;
        let mut starts = Vec::new();
        for (index, &open_time) in opens.iter().enumerate() {
            let before = broker.day.map(|day| day.number);
            let candle = Kline {
                open_time,
                ..bar(10.0, 10.0, 10.0, 10.0)
            };
            broker.process(candle.clone(), candle.open_time, index, 1.0);
            if broker.day.map(|day| day.number) != before {
                starts.push(open_time);
            }
        }
        starts
    }

    #[test]
    fn a_stocks_night_counts_for_the_day_it_leads_into() {
        let opens = [new_york(2, 19), new_york(2, 21), new_york(3, 10)];
        assert_eq!(day_starts(Grid::Us24h, &opens), opens[..2]);
    }

    #[test]
    fn a_currency_pairs_trading_day_rolls_over_at_five_in_new_york() {
        // Sunday evening is Monday's, and UTC midnight (19:00 here) cuts nothing.
        let opens = [
            new_york(0, 17),
            new_york(0, 20),
            new_york(1, 16),
            new_york(1, 17),
            new_york(1, 20),
            new_york(2, 16),
        ];
        assert_eq!(day_starts(Grid::Forex, &opens), [opens[0], opens[3]]);
    }

    #[test]
    fn a_futures_evening_session_opens_the_next_trading_day() {
        for (grid, open) in [(Grid::Globex, 18), (Grid::Grains, 20)] {
            let opens = [
                new_york(0, open),
                new_york(1, 10),
                new_york(1, open),
                new_york(2, 10),
            ];
            assert_eq!(day_starts(grid, &opens), [opens[0], opens[2]], "{grid:?}");
        }
    }

    #[test]
    fn a_days_order_limit_holds_a_currency_pair_until_its_rollover() {
        let mut broker = Broker::new(settings());
        broker.grid = Grid::Forex;
        broker.risk.max_intraday_filled_orders = Some(1);
        let run = |broker: &mut Broker, index: usize, open_time: i64| {
            let candle = Kline {
                open_time,
                ..bar(10.0, 10.0, 10.0, 10.0)
            };
            broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
            broker.process(candle.clone(), candle.open_time, index, 1.0);
            broker.check_risk(&candle, index, 1.0);
            broker.closed_trades.len()
        };
        // Sunday's open fills the day's one order, and the rule closes it again.
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        assert_eq!(run(&mut broker, 0, new_york(0, 17)), 1);
        // Past UTC midnight it is still Monday's trading day.
        assert_eq!(run(&mut broker, 1, new_york(0, 20)), 1);
        assert_eq!(run(&mut broker, 2, new_york(1, 16)), 1);
        // The rollover lifts the halt: the next bar takes an order again.
        run(&mut broker, 3, new_york(1, 17));
        assert_eq!(run(&mut broker, 4, new_york(1, 18)), 2);
    }

    #[test]
    fn a_percentage_fee_is_a_cost_below_zero_too() {
        let broker = Broker::new(StrategySettings {
            commission_type: crate::strategy::CommissionType::Percent,
            commission_value: 1.0,
            ..settings()
        });
        assert_eq!(broker.commission(2.0, -500.0, 2.0), 10.0);
    }

    #[test]
    fn a_number_of_contracts_needs_no_price_above_zero() {
        let fixed = Broker::new(StrategySettings {
            quantity_type: crate::strategy::QuantityType::Fixed,
            quantity_value: 3.0,
            ..settings()
        });
        assert_eq!(fixed.default_quantity(-5.0), 3.0);
        let cash = Broker::new(StrategySettings {
            quantity_type: crate::strategy::QuantityType::Cash,
            ..settings()
        });
        assert_eq!(cash.default_quantity(-5.0), 0.0);
        assert_eq!(cash.default_quantity(0.0), 0.0);
    }

    #[test]
    fn entry_fills_at_open_and_close_realizes_profit() {
        let mut broker = Broker::new(settings());
        broker.place(order(OrderKind::Entry, "long1", true, Some(2.0)));
        broker.process(bar(100.0, 110.0, 90.0, 105.0), 0, 0, 0.01);
        assert_eq!(broker.position_size(), 2.0);
        assert_eq!(broker.open_trades[0].entry_price, 100.0);

        broker.place(order(OrderKind::CloseAll, "close", true, None));
        broker.process(bar(120.0, 130.0, 110.0, 125.0), 0, 1, 0.01);
        assert!(broker.open_trades.is_empty());
        assert_eq!(broker.closed_trades.len(), 1);
        assert!((broker.closed_trades[0].profit - 40.0).abs() < 1e-9);
        assert!((broker.net_profit() - 40.0).abs() < 1e-9);
    }

    /// First in, first out: the contracts are the oldest trade's, the level the named entry's.
    #[test]
    fn an_exits_ticks_count_from_its_own_entrys_price() {
        for (close_any_entry, closed) in [(false, ("A", 100.0)), (true, ("B", 110.0))] {
            let mut broker = Broker::new(StrategySettings {
                pyramiding: 2,
                close_any_entry,
                ..settings()
            });
            broker.place(order(OrderKind::Entry, "A", true, Some(1.0)));
            broker.process(bar(100.0, 100.0, 100.0, 100.0), 0, 0, 0.01);
            broker.place(order(OrderKind::Entry, "B", true, Some(1.0)));
            broker.process(bar(110.0, 110.0, 110.0, 110.0), 0, 1, 0.01);
            let mut exit = order(OrderKind::Exit, "x", true, None);
            exit.from_entry = Some("B".into());
            exit.loss_ticks = Some(500.0);
            broker.place(exit);
            broker.process(bar(108.0, 108.0, 102.0, 103.0), 0, 2, 0.01);
            let trade = broker.closed_trades.iter().next().unwrap();
            assert_eq!((trade.entry_id.as_str(), trade.entry_price), closed);
            assert_eq!(trade.exit_price, 105.0);
        }
    }

    fn protecting_exit(id: &str, from_entry: &str) -> Order {
        let mut exit = order(OrderKind::Exit, id, true, None);
        exit.from_entry = Some(from_entry.to_owned());
        exit.stop = Some(95.0);
        exit.limit = Some(110.0);
        exit
    }

    fn pending(broker: &Broker) -> Vec<(OrderKind, &str)> {
        broker
            .orders
            .iter()
            .map(|order| (order.kind, order.id.as_str()))
            .collect()
    }

    #[test]
    fn an_exit_placed_beside_a_pending_entry_does_not_cancel_it() {
        let mut broker = Broker::new(settings());
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        broker.place(protecting_exit("X", "L"));
        assert_eq!(
            pending(&broker),
            [(OrderKind::Entry, "L"), (OrderKind::Exit, "X")]
        );
        // The entry fills at the open and the exit then protects it on the same bar.
        broker.process(bar(100.0, 112.0, 99.0, 105.0), 0, 0, 0.01);
        assert_eq!(broker.closed_trades.len(), 1);
        assert_eq!(broker.closed_trades[0].exit_price, 110.0);
    }

    #[test]
    fn an_entry_placed_beside_a_pending_exit_or_close_does_not_cancel_them() {
        let mut broker = Broker::new(roomy());
        broker.place(order(OrderKind::Entry, "C", true, Some(1.0)));
        broker.process(bar(100.0, 100.0, 100.0, 100.0), 0, 0, 0.01);
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        broker.place(protecting_exit("X", "L"));
        broker.place(order(OrderKind::Close, "C", true, None));
        broker.place(order(OrderKind::Entry, "L", true, Some(2.0)));
        broker.place(order(OrderKind::Order, "O", true, Some(1.0)));
        assert_eq!(
            pending(&broker),
            [
                (OrderKind::Exit, "X"),
                (OrderKind::Close, "C"),
                (OrderKind::Entry, "L"),
                (OrderKind::Order, "O"),
            ]
        );
    }

    #[test]
    fn an_exit_with_nothing_to_cover_is_ignored() {
        let mut broker = Broker::new(settings());
        broker.place(protecting_exit("X", "L"));
        assert_eq!(pending(&broker), []);
    }

    #[test]
    fn placing_replaces_only_the_pending_order_of_the_same_kind_and_id() {
        let mut broker = Broker::new(roomy());
        broker.place(order(OrderKind::Entry, "A", true, Some(1.0)));
        broker.process(bar(100.0, 100.0, 100.0, 100.0), 0, 0, 0.01);
        broker.place(order(OrderKind::Entry, "A", true, Some(1.0)));
        broker.place(order(OrderKind::Entry, "B", true, Some(1.0)));
        broker.place(protecting_exit("X", "A"));
        broker.place(protecting_exit("Y", "B"));
        broker.place(order(OrderKind::Close, "A", true, None));
        // Same ids again: an entry and an exit replace their own, a close is one more order.
        broker.place(order(OrderKind::Entry, "A", true, Some(3.0)));
        broker.place(protecting_exit("X", "A"));
        broker.place(order(OrderKind::Close, "A", true, None));
        let mut kinds = pending(&broker);
        kinds.sort_by_key(|(kind, id)| (format!("{kind:?}"), id.to_owned()));
        assert_eq!(
            kinds,
            [
                (OrderKind::Close, "A"),
                (OrderKind::Close, "A"),
                (OrderKind::Entry, "A"),
                (OrderKind::Entry, "B"),
                (OrderKind::Exit, "X"),
                (OrderKind::Exit, "Y"),
            ]
        );
        let entry = broker
            .orders
            .iter()
            .find(|order| order.kind == OrderKind::Entry && order.id == "A")
            .expect("entry A");
        assert_eq!(entry.quantity, Some(3.0));
    }

    #[test]
    fn a_second_close_all_leaves_the_pending_one_and_the_entry() {
        let mut broker = Broker::new(roomy());
        broker.place(order(OrderKind::Entry, "A", true, Some(1.0)));
        broker.process(bar(100.0, 100.0, 100.0, 100.0), 0, 0, 0.01);
        broker.place(order(OrderKind::Entry, "A", true, Some(1.0)));
        broker.place(order(OrderKind::CloseAll, "x", true, None));
        broker.place(order(OrderKind::CloseAll, "y", true, None));
        assert_eq!(
            pending(&broker),
            [(OrderKind::Entry, "A"), (OrderKind::CloseAll, "x")]
        );
    }

    #[test]
    fn a_short_gains_when_price_falls() {
        let mut broker = Broker::new(settings());
        broker.place(order(OrderKind::Entry, "short1", false, Some(1.0)));
        broker.process(bar(100.0, 110.0, 90.0, 95.0), 0, 0, 0.01);
        assert_eq!(broker.position_size(), -1.0);

        broker.place(order(OrderKind::CloseAll, "close", false, None));
        broker.process(bar(80.0, 85.0, 75.0, 78.0), 0, 1, 0.01);
        assert!((broker.net_profit() - 20.0).abs() < 1e-9); // (100 - 80) * 1
    }

    #[test]
    fn a_limit_entry_waits_for_the_price_path() {
        let mut broker = Broker::new(settings());
        let mut entry = order(OrderKind::Entry, "limit1", true, Some(1.0));
        entry.limit = Some(90.0);
        broker.place(entry);
        broker.process(bar(100.0, 110.0, 95.0, 105.0), 0, 0, 0.01);
        assert_eq!(broker.position_size(), 0.0);
        broker.process(bar(95.0, 96.0, 88.0, 94.0), 0, 1, 0.01);
        assert_eq!(broker.position_size(), 1.0);
        assert_eq!(broker.open_trades[0].entry_price, 90.0);
    }

    #[test]
    fn a_trades_run_up_and_drawdown_follow_the_prices_it_saw() {
        let mut broker = Broker::new(settings());
        broker.place(order(OrderKind::Entry, "L", true, Some(2.0)));
        // Opened at the open of a bar that ranged 90 to 110.
        broker.process(bar(100.0, 110.0, 90.0, 105.0), 0, 0, 0.01);
        assert_eq!(broker.open_trades[0].excursions(1.0), (20.0, 20.0));
        // A bar with no orders pending still widens them: this one reached 120 and 85.
        broker.process(bar(105.0, 120.0, 85.0, 118.0), 0, 1, 0.01);
        assert_eq!(broker.open_trades[0].excursions(1.0), (40.0, 30.0));
        // Closed at the next open (112): the bar's own range is not counted, the close price is.
        broker.place(order(OrderKind::CloseAll, "close", true, None));
        broker.process(bar(112.0, 130.0, 60.0, 125.0), 0, 2, 0.01);
        let trade = &broker.closed_trades[0];
        assert_eq!((trade.max_runup, trade.max_drawdown), (40.0, 30.0));
        assert!((trade.profit - 24.0).abs() < 1e-9);
    }

    #[test]
    fn a_shorts_run_up_is_how_far_it_fell() {
        let mut broker = Broker::new(settings());
        broker.place(order(OrderKind::Entry, "S", false, Some(1.0)));
        broker.process(bar(100.0, 104.0, 92.0, 95.0), 0, 0, 0.01);
        assert_eq!(broker.open_trades[0].excursions(1.0), (8.0, 4.0));
    }

    #[test]
    fn a_partial_close_gives_each_part_its_own_size_of_the_excursions() {
        let mut broker = Broker::new(settings());
        broker.place(order(OrderKind::Entry, "L", true, Some(4.0)));
        broker.process(bar(100.0, 110.0, 90.0, 105.0), 0, 0, 0.01);
        let mut close = order(OrderKind::Close, "L", true, Some(1.0));
        close.quantity = Some(1.0);
        broker.place(close);
        broker.process(bar(105.0, 105.0, 105.0, 105.0), 0, 1, 0.01);
        let closed = &broker.closed_trades[0];
        assert_eq!(
            (closed.quantity, closed.max_runup, closed.max_drawdown),
            (1.0, 10.0, 10.0)
        );
        assert_eq!(broker.open_trades[0].excursions(1.0), (30.0, 30.0));
    }

    #[test]
    fn comments_travel_from_the_orders_to_the_trade() {
        let mut broker = Broker::new(settings());
        let mut entry = order(OrderKind::Entry, "L", true, Some(1.0));
        entry.comment = "breakout".to_owned();
        broker.place(entry);
        broker.process(bar(100.0, 101.0, 99.0, 100.0), 0, 0, 0.01);
        assert_eq!(broker.open_trades[0].entry_comment, "breakout");
        let mut exit = order(OrderKind::Exit, "X", true, None);
        exit.stop = Some(95.0);
        exit.limit = Some(110.0);
        exit.comment = "plain".to_owned();
        exit.comment_loss = Some("stopped out".to_owned());
        exit.comment_profit = Some("target hit".to_owned());
        broker.place(exit.clone());
        // Falls through the stop first.
        broker.process(bar(100.0, 100.0, 94.0, 96.0), 0, 1, 0.01);
        let trade = &broker.closed_trades[0];
        assert_eq!(trade.entry_comment, "breakout");
        assert_eq!(trade.exit_comment, "stopped out");
        assert_eq!(trade.comments(), "Entry: breakout\nExit: stopped out");
        // The same exit meets the limit on the next trade; without a specific comment it uses `comment`.
        let mut again = order(OrderKind::Entry, "L", true, Some(1.0));
        again.comment = String::new();
        broker.place(again);
        broker.process(bar(100.0, 101.0, 99.0, 100.0), 0, 2, 0.01);
        exit.comment_profit = None;
        broker.place(exit);
        broker.process(bar(100.0, 112.0, 99.0, 111.0), 0, 3, 0.01);
        assert_eq!(broker.closed_trades[1].exit_comment, "plain");
        assert_eq!(broker.closed_trades[1].comments(), "Exit: plain");
        // A close order and a close-all carry their own comments.
        let mut third = order(OrderKind::Entry, "L", true, Some(1.0));
        third.comment = "again".to_owned();
        broker.place(third);
        broker.process(bar(100.0, 101.0, 99.0, 100.0), 0, 4, 0.01);
        let mut close = order(OrderKind::Close, "L", true, None);
        close.comment = "flat".to_owned();
        broker.place(close);
        broker.process(bar(100.0, 101.0, 99.0, 100.0), 0, 5, 0.01);
        assert_eq!(broker.closed_trades[2].exit_comment, "flat");
        assert_eq!(broker.closed_trades[2].entry_comment, "again");
    }

    const DAY_MS: i64 = 86_400_000;

    /// A bar on day `day` (from 0) that opens, and closes, at `price`.
    fn day_bar(day: i64, price: f64) -> Kline {
        Kline {
            open_time: day * DAY_MS,
            close_time: day * DAY_MS + 3_599_999,
            ..bar(price, price, price, price)
        }
    }

    /// One bar the way a strategy run does it: orders fill, the equity is recorded, the rules are checked.
    fn step(broker: &mut Broker, bar: Kline, index: usize) {
        broker.process(bar.clone(), bar.open_time, index, 0.01);
        broker.record_equity(bar.close, bar.close_time);
        broker.check_risk(&bar, index, 0.01);
    }

    fn oca(name: &str, kind: OcaKind) -> Option<(String, OcaKind)> {
        Some((name.to_owned(), kind))
    }

    #[test]
    fn allow_entry_in_turns_the_other_side_into_a_close() {
        let mut broker = Broker::new(settings());
        broker.risk.allowed_direction = Some(true);
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        step(&mut broker, day_bar(0, 100.0), 0);
        assert_eq!(broker.position_size(), 1.0);
        // A short entry may not open a short: it only closes the long.
        broker.place(order(OrderKind::Entry, "S", false, Some(1.0)));
        step(&mut broker, day_bar(0, 110.0), 1);
        assert_eq!(broker.position_size(), 0.0);
        assert_eq!(broker.closed_trades.len(), 1);
        broker.place(order(OrderKind::Entry, "S", false, Some(1.0)));
        step(&mut broker, day_bar(0, 110.0), 2);
        assert_eq!(
            broker.position_size(),
            0.0,
            "and with nothing to close it does nothing"
        );
        // Short only is the mirror image; all lifts the rule.
        broker.risk.allowed_direction = Some(false);
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        step(&mut broker, day_bar(0, 110.0), 3);
        assert_eq!(broker.position_size(), 0.0);
        broker.risk.allowed_direction = None;
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        step(&mut broker, day_bar(0, 110.0), 4);
        assert_eq!(broker.position_size(), 1.0);
    }

    #[test]
    fn max_position_size_caps_what_an_entry_adds() {
        let mut broker = Broker::new(StrategySettings {
            pyramiding: 3,
            ..settings()
        });
        broker.risk.max_position_size = Some(5.0);
        broker.place(order(OrderKind::Entry, "A", true, Some(4.0)));
        step(&mut broker, day_bar(0, 100.0), 0);
        broker.place(order(OrderKind::Entry, "B", true, Some(4.0)));
        step(&mut broker, day_bar(0, 100.0), 1);
        assert_eq!(
            broker.position_size(),
            5.0,
            "the second entry is cut to what is left"
        );
        broker.place(order(OrderKind::Entry, "C", true, Some(1.0)));
        step(&mut broker, day_bar(0, 100.0), 2);
        assert_eq!(broker.position_size(), 5.0);
        assert_eq!(broker.open_trades.len(), 2, "no empty trade is opened");
    }

    #[test]
    fn an_oca_cancel_group_loses_its_other_orders_when_one_fills() {
        let mut broker = Broker::new(settings());
        let mut first = order(OrderKind::Entry, "A", true, Some(1.0));
        first.limit = Some(95.0);
        first.oca = oca("g", OcaKind::Cancel);
        let mut second = order(OrderKind::Entry, "B", false, Some(1.0));
        second.limit = Some(120.0);
        second.oca = oca("g", OcaKind::Cancel);
        let mut apart = order(OrderKind::Entry, "C", true, Some(1.0));
        apart.limit = Some(80.0);
        broker.place(first);
        broker.place(second);
        broker.place(apart);
        step(&mut broker, bar(100.0, 101.0, 94.0, 96.0), 0);
        assert_eq!(broker.open_trades.len(), 1);
        assert_eq!(broker.open_trades[0].entry_id, "A");
        let pending: Vec<&str> = broker.orders.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(
            pending,
            ["C"],
            "B went with A's fill, C was never in the group"
        );
    }

    #[test]
    fn an_oca_reduce_group_shrinks_by_what_filled() {
        let mut broker = Broker::new(StrategySettings {
            pyramiding: 3,
            ..settings()
        });
        let mut first = order(OrderKind::Entry, "A", true, Some(5.0));
        first.limit = Some(95.0);
        first.oca = oca("g", OcaKind::Reduce);
        let mut second = order(OrderKind::Entry, "B", true, Some(8.0));
        second.limit = Some(90.0);
        second.oca = oca("g", OcaKind::Reduce);
        let mut third = order(OrderKind::Entry, "C", true, Some(4.0));
        third.limit = Some(85.0);
        third.oca = oca("g", OcaKind::Reduce);
        broker.place(first);
        broker.place(second);
        broker.place(third);
        step(&mut broker, bar(100.0, 101.0, 94.0, 96.0), 0);
        let left: Vec<(&str, Option<f64>)> = broker
            .orders
            .iter()
            .map(|o| (o.id.as_str(), o.quantity))
            .collect();
        // A filled 5: B has 3 left, C (4) is used up.
        assert_eq!(left, [("B", Some(3.0))]);
        step(&mut broker, bar(96.0, 97.0, 89.0, 90.0), 1);
        let held: f64 = broker.open_trades.iter().map(|t| t.quantity).sum();
        assert_eq!(held, 8.0, "5 and then the 3 B had left");
        assert!(broker.orders.is_empty());
    }

    #[test]
    fn max_drawdown_stops_the_strategy_for_good() {
        // Room for a second entry, so one can be left waiting.
        let mut broker = Broker::new(StrategySettings {
            pyramiding: 2,
            ..settings()
        });
        broker.risk.max_drawdown = Some(RiskLimit::Cash(50.0));
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        step(&mut broker, day_bar(0, 100.0), 0);
        // A pending order that the halt cancels.
        let mut waiting = order(OrderKind::Entry, "W", true, Some(1.0));
        waiting.limit = Some(1.0);
        broker.place(waiting);
        step(&mut broker, day_bar(0, 70.0), 1);
        assert!(
            broker.open_trades.len() == 1 && broker.orders.len() == 1,
            "30 down: not yet"
        );
        step(&mut broker, day_bar(0, 40.0), 2);
        assert!(broker.open_trades.is_empty(), "60 down closes the position");
        assert!(broker.orders.is_empty(), "and cancels what was waiting");
        assert_eq!(broker.closed_trades.len(), 1);
        broker.place(order(OrderKind::Entry, "again", true, Some(1.0)));
        assert!(broker.orders.is_empty(), "nothing can be placed any more");
        // Not even on a later day.
        step(&mut broker, day_bar(5, 40.0), 3);
        broker.place(order(OrderKind::Entry, "later", true, Some(1.0)));
        assert!(broker.orders.is_empty());
    }

    #[test]
    fn max_drawdown_as_a_percentage_of_the_peak_equity() {
        let mut broker = Broker::new(StrategySettings {
            initial_capital: 1000.0,
            ..settings()
        });
        broker.risk.max_drawdown = Some(RiskLimit::PercentOfEquity(10.0));
        broker.place(order(OrderKind::Entry, "L", true, Some(10.0)));
        step(&mut broker, day_bar(0, 100.0), 0);
        step(&mut broker, day_bar(0, 110.0), 1); // equity 1100: the peak
        step(&mut broker, day_bar(0, 101.0), 2); // 1010: 90 down, 8.2 %
        assert_eq!(broker.open_trades.len(), 1);
        step(&mut broker, day_bar(0, 99.0), 3); // 990: 110 down, 10 % of 1100
        assert!(broker.open_trades.is_empty());
    }

    #[test]
    fn max_intraday_loss_is_measured_from_the_days_best_equity_and_a_new_day_lifts_it() {
        let mut broker = Broker::new(settings());
        broker.risk.max_intraday_loss = Some(RiskLimit::Cash(20.0));
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        step(&mut broker, day_bar(0, 100.0), 0);
        step(&mut broker, day_bar(0, 110.0), 1);
        step(&mut broker, day_bar(0, 95.0), 2);
        assert_eq!(broker.open_trades.len(), 1, "15 off the best, not yet");
        step(&mut broker, day_bar(0, 89.0), 3);
        assert!(broker.open_trades.is_empty(), "21 off the best: stopped");
        broker.place(order(OrderKind::Entry, "L2", true, Some(1.0)));
        assert!(broker.orders.is_empty(), "no new orders today");
        // The next day lifts the stop.
        step(&mut broker, day_bar(1, 89.0), 4);
        broker.place(order(OrderKind::Entry, "L3", true, Some(1.0)));
        assert_eq!(broker.orders.len(), 1);
    }

    #[test]
    fn max_intraday_filled_orders_counts_each_filled_order_once() {
        let mut broker = Broker::new(settings());
        broker.risk.max_intraday_filled_orders = Some(2);
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        step(&mut broker, day_bar(0, 100.0), 0); // one filled order
        broker.place(order(OrderKind::CloseAll, "close", true, None));
        step(&mut broker, day_bar(0, 100.0), 1); // two: the limit
        broker.place(order(OrderKind::Entry, "L2", true, Some(1.0)));
        assert!(broker.orders.is_empty(), "stopped for the day");
        step(&mut broker, day_bar(1, 100.0), 2);
        broker.place(order(OrderKind::Entry, "L3", true, Some(1.0)));
        assert_eq!(broker.orders.len(), 1, "a new day, a new count");
    }

    #[test]
    fn max_cons_loss_days_stops_the_strategy_after_that_many_losing_days() {
        let mut broker = Broker::new(settings());
        broker.risk.max_consecutive_loss_days = Some(2);
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        step(&mut broker, day_bar(0, 100.0), 0);
        step(&mut broker, day_bar(0, 98.0), 1);
        step(&mut broker, day_bar(1, 98.0), 2);
        step(&mut broker, day_bar(1, 96.0), 3);
        // Day 0 lost 2 and day 1 is losing 2 more: that is the second losing day.
        assert!(broker.open_trades.is_empty());
        broker.place(order(OrderKind::Entry, "again", true, Some(1.0)));
        assert!(broker.orders.is_empty());
    }

    #[test]
    fn a_winning_day_breaks_the_run_of_losing_days() {
        let mut broker = Broker::new(settings());
        broker.risk.max_consecutive_loss_days = Some(2);
        broker.place(order(OrderKind::Entry, "L", true, Some(1.0)));
        step(&mut broker, day_bar(0, 100.0), 0);
        step(&mut broker, day_bar(0, 98.0), 1); // day 0 loses
        step(&mut broker, day_bar(1, 98.0), 2);
        step(&mut broker, day_bar(1, 101.0), 3); // day 1 wins
        step(&mut broker, day_bar(2, 101.0), 4);
        step(&mut broker, day_bar(2, 100.0), 5); // day 2 loses: one day in a row
        assert_eq!(broker.open_trades.len(), 1);
    }

    #[test]
    fn the_default_entry_quantity_is_the_strategys_for_a_price() {
        let broker = Broker::new(StrategySettings {
            quantity_type: crate::strategy::QuantityType::Cash,
            quantity_value: 1000.0,
            ..settings()
        });
        assert_eq!(broker.default_quantity(50.0), 20.0);
        assert_eq!(broker.default_quantity(0.0), 0.0);
    }
}
