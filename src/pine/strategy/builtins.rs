//! `strategy.entry`/`.order`/`.exit`/`.close`/`.close_all`/`.cancel`/`.cancel_all`, ported from
//! `PineRuntimeSession+Strategy.swift`. Each call places (or cancels) an order on the per-bar broker
//! held in `RuntimeState`; the broker emulator fills them as the bars advance. `strategy.risk.*`
//! limits are stated on the broker, which enforces them (`Broker::check_risk`). The `strategy.*` *identifiers*
//! (`strategy.position_size`, …) are read through [`strategy_value`], which the session's
//! identifier resolver calls — they are not function calls.

use super::broker::{Broker, OcaKind, Order, OrderKind, RiskLimit};
use crate::pine::language::ExitLevels;
use crate::pine::outputs::drawings::{Arg, bind};
use crate::pine::runtime::state::RuntimeState;
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

/// Every `strategy.*` function this module handles, which the editor offers.
pub const NAMES: [&str; 14] = [
    "strategy.entry",
    "strategy.order",
    "strategy.exit",
    "strategy.close",
    "strategy.close_all",
    "strategy.cancel",
    "strategy.cancel_all",
    "strategy.default_entry_qty",
    "strategy.risk.allow_entry_in",
    "strategy.risk.max_position_size",
    "strategy.risk.max_drawdown",
    "strategy.risk.max_intraday_loss",
    "strategy.risk.max_intraday_filled_orders",
    "strategy.risk.max_cons_loss_days",
];

/// Whether `name` is a `strategy.*` function this module handles.
pub fn handles(name: &str) -> bool {
    NAMES.contains(&name)
}

/// Where v5's deprecated forms have `when`, counted among the positional arguments.
const WHEN_POSITIONS: [(&str, usize); 7] = [
    ("strategy.entry", 8),
    ("strategy.order", 8),
    ("strategy.exit", 13),
    ("strategy.close", 1),
    ("strategy.close_all", 0),
    ("strategy.cancel", 1),
    ("strategy.cancel_all", 0),
];

/// Where `name`'s deprecated form has `when`, among its positional arguments.
pub fn when_position(name: &str) -> Option<usize> {
    WHEN_POSITIONS
        .iter()
        .find(|(function, _)| *function == name)
        .map(|(_, position)| *position)
}

/// v5's `when`: the call's other arguments, and whether it is to run at all. It is named, or the
/// `bool` written where the deprecated form had it; v6 has no such argument.
pub fn take_when(name: &str, args: &mut Vec<Arg>) -> bool {
    let named = args
        .iter()
        .position(|arg| arg.name.as_deref() == Some("when"));
    let found = named.or_else(|| {
        let position = when_position(name)?;
        let arg = args.get(position)?;
        (arg.name.is_none() && matches!(arg.value, RuntimeValue::Bool(_))).then_some(position)
    });
    // An `na` condition is false.
    found.is_none_or(|index| matches!(args.remove(index).value, RuntimeValue::Bool(true)))
}

/// Runs one `strategy.*` call. `is_strategy` is the session's `is_strategy()` flag.
pub fn call(
    name: &str,
    args: &[Arg],
    state: &mut RuntimeState,
    is_strategy: bool,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    if !is_strategy {
        return Err(runtime_error(
            "PINE4015",
            format!("{name} is only available in strategy() scripts."),
            range,
        ));
    }
    match name {
        "strategy.entry" | "strategy.order" => place_entry(name, args, state),
        "strategy.exit" => place_exit(args, state, range),
        "strategy.close" => place_close(args, state),
        "strategy.close_all" => {
            let mut placed = order(OrderKind::CloseAll, "Close position order".to_owned());
            placed.comment =
                comment_of(bind(args, &["comment"]).get("comment")).unwrap_or_default();
            state.broker.place(placed);
            Ok(RuntimeValue::Void)
        }
        "strategy.cancel" => {
            if let Some(id) = bind(args, &["id"])
                .get("id")
                .and_then(RuntimeValue::text_value)
            {
                state.broker.cancel(id);
            }
            Ok(RuntimeValue::Void)
        }
        "strategy.cancel_all" => {
            state.broker.cancel_all();
            Ok(RuntimeValue::Void)
        }
        "strategy.default_entry_qty" => {
            let price = bind(args, &["fill_price"])
                .get("fill_price")
                .and_then(RuntimeValue::number);
            Ok(price.map_or(RuntimeValue::Na, |price| {
                RuntimeValue::Float(state.broker.default_quantity(price))
            }))
        }
        _ if name.starts_with("strategy.risk.") => Ok(set_risk_rule(name, args, state)),
        _ => Err(runtime_error(
            "PINE4007",
            format!("Unknown or unsupported function '{name}'."),
            range,
        )),
    }
}

/// A `strategy.risk.*` call: states the rule from now on, replacing what an earlier call set. A call
/// with an argument that is missing or out of range leaves the rule as it was.
fn set_risk_rule(name: &str, args: &[Arg], state: &mut RuntimeState) -> RuntimeValue {
    let rules = &mut state.broker.risk;
    let limit = |args: &[Arg]| {
        let b = bind(args, &["value", "type"]);
        let value = b.get("value").and_then(RuntimeValue::number)?;
        if !value.is_finite() || value < 0.0 {
            return None;
        }
        match b.get("type").and_then(RuntimeValue::text_value)? {
            "strategy.cash" => Some(RiskLimit::Cash(value)),
            "strategy.percent_of_equity" if value <= 100.0 => {
                Some(RiskLimit::PercentOfEquity(value))
            }
            _ => None,
        }
    };
    let count = |args: &[Arg]| {
        let count = bind(args, &["count"]).get("count")?.int_value()?;
        usize::try_from(count).ok()
    };
    match name {
        "strategy.risk.allow_entry_in" => {
            match bind(args, &["value"])
                .get("value")
                .and_then(RuntimeValue::text_value)
            {
                Some("strategy.direction.long") => rules.allowed_direction = Some(true),
                Some("strategy.direction.short") => rules.allowed_direction = Some(false),
                Some("strategy.direction.all") => rules.allowed_direction = None,
                _ => {}
            }
        }
        "strategy.risk.max_position_size" => {
            if let Some(contracts) = positive(bind(args, &["contracts"]).get("contracts")) {
                rules.max_position_size = Some(contracts);
            }
        }
        "strategy.risk.max_drawdown" => {
            if let Some(limit) = limit(args) {
                rules.max_drawdown = Some(limit);
            }
        }
        "strategy.risk.max_intraday_loss" => {
            if let Some(limit) = limit(args) {
                rules.max_intraday_loss = Some(limit);
            }
        }
        "strategy.risk.max_intraday_filled_orders" => {
            if let Some(count) = count(args) {
                rules.max_intraday_filled_orders = Some(count);
            }
        }
        "strategy.risk.max_cons_loss_days" => {
            if let Some(count) = count(args) {
                rules.max_consecutive_loss_days = Some(count);
            }
        }
        _ => {}
    }
    RuntimeValue::Void
}

/// The `strategy.closedtrades.<property>(n)` functions, which `trade_property` answers.
pub const CLOSED_TRADE_PROPERTIES: [&str; 18] = [
    "entry_bar_index",
    "entry_id",
    "entry_price",
    "entry_time",
    "exit_bar_index",
    "exit_id",
    "exit_price",
    "exit_time",
    "size",
    "profit",
    "profit_percent",
    "commission",
    "entry_comment",
    "exit_comment",
    "max_runup",
    "max_runup_percent",
    "max_drawdown",
    "max_drawdown_percent",
];

/// The `strategy.opentrades.<property>(n)` functions, which `trade_property` answers.
pub const OPEN_TRADE_PROPERTIES: [&str; 13] = [
    "entry_bar_index",
    "entry_id",
    "entry_price",
    "entry_time",
    "size",
    "profit",
    "profit_percent",
    "commission",
    "entry_comment",
    "max_runup",
    "max_runup_percent",
    "max_drawdown",
    "max_drawdown_percent",
];

/// `strategy.closedtrades.exit_price(n)`, `strategy.opentrades.profit(n)`, …: one property of the
/// `trade_number`th trade (0 is the oldest). `na` for a trade that does not exist. None when `name`
/// is not a property this engine tracks (per-trade run-up and drawdown are not).
pub fn trade_property(
    name: &str,
    trade_number: Option<i64>,
    broker: &Broker,
    close: f64,
) -> Option<RuntimeValue> {
    let closed = name.strip_prefix("strategy.closedtrades.");
    let open = name.strip_prefix("strategy.opentrades.");
    let index = trade_number.and_then(|n| usize::try_from(n).ok());
    let float = |value: f64| RuntimeValue::Float(value);
    let signed = |is_long: bool, quantity: f64| if is_long { quantity } else { -quantity };
    let percent = |profit: f64, price: f64, quantity: f64| {
        profit_percent(profit, price, quantity).map_or(RuntimeValue::Na, float)
    };
    if let Some(property) = closed {
        let known = CLOSED_TRADE_PROPERTIES.contains(&property);
        if !known {
            return None;
        }
        let Some(trade) = index
            .filter(|i| *i >= broker.first_trade_index())
            .and_then(|i| broker.closed_trades.get(i))
        else {
            return Some(RuntimeValue::Na);
        };
        return Some(match property {
            "entry_bar_index" => RuntimeValue::Int(trade.entry_bar as i64),
            "entry_id" => RuntimeValue::String(trade.entry_id.clone()),
            "entry_price" => float(trade.entry_price),
            "entry_time" => RuntimeValue::Int(trade.entry_time),
            "exit_bar_index" => RuntimeValue::Int(trade.exit_bar as i64),
            "exit_id" => RuntimeValue::String(trade.exit_id.clone()),
            "exit_price" => float(trade.exit_price),
            "exit_time" => RuntimeValue::Int(trade.exit_time),
            "size" => float(signed(trade.is_long, trade.quantity)),
            "profit" => float(trade.profit),
            "profit_percent" => percent(trade.profit, trade.entry_price, trade.quantity),
            "entry_comment" => RuntimeValue::String(trade.entry_comment.clone()),
            "exit_comment" => RuntimeValue::String(trade.exit_comment.clone()),
            "max_runup" => float(trade.max_runup),
            "max_runup_percent" => percent(trade.max_runup, trade.entry_price, trade.quantity),
            "max_drawdown" => float(trade.max_drawdown),
            "max_drawdown_percent" => {
                percent(trade.max_drawdown, trade.entry_price, trade.quantity)
            }
            _ => float(trade.commission),
        });
    }
    let property = open?;
    if !OPEN_TRADE_PROPERTIES.contains(&property) {
        return None;
    }
    let Some(trade) = index.and_then(|i| broker.open_trades.get(i)) else {
        return Some(RuntimeValue::Na);
    };
    let profit =
        if trade.is_long { 1.0 } else { -1.0 } * (close - trade.entry_price) * trade.quantity;
    Some(match property {
        "entry_bar_index" => RuntimeValue::Int(trade.entry_bar as i64),
        "entry_id" => RuntimeValue::String(trade.entry_id.clone()),
        "entry_price" => float(trade.entry_price),
        "entry_time" => RuntimeValue::Int(trade.entry_time),
        "size" => float(signed(trade.is_long, trade.quantity)),
        "profit" => float(profit),
        "profit_percent" => percent(profit, trade.entry_price, trade.quantity),
        "entry_comment" => RuntimeValue::String(trade.entry_comment.clone()),
        "max_runup" | "max_runup_percent" | "max_drawdown" | "max_drawdown_percent" => {
            let (runup, drawdown) = trade.excursions();
            let amount = if property.contains("runup") {
                runup
            } else {
                drawdown
            };
            if property.ends_with("percent") {
                percent(amount, trade.entry_price, trade.quantity)
            } else {
                float(amount)
            }
        }
        _ => float(trade.entry_commission),
    })
}

/// A trade's profit as a percentage of what it put in (entry price × quantity); None when that is 0.
fn profit_percent(profit: f64, price: f64, quantity: f64) -> Option<f64> {
    // Of the entry's size, so a gain on a spread below zero stays a gain.
    let basis = price.abs() * quantity;
    (basis != 0.0).then(|| profit / basis * 100.0)
}

/// The mean of `values`, `na` when there are none.
fn mean(values: impl Iterator<Item = f64>) -> RuntimeValue {
    let (sum, count) = values.fold((0.0, 0_usize), |(sum, count), value| {
        (sum + value, count + 1)
    });
    if count == 0 {
        RuntimeValue::Na
    } else {
        RuntimeValue::Float(sum / count as f64)
    }
}

/// `value` as a percentage of `whole`, `na` when `whole` is not positive.
fn share(value: f64, whole: f64) -> RuntimeValue {
    if whole > 0.0 {
        RuntimeValue::Float(value / whole * 100.0)
    } else {
        RuntimeValue::Na
    }
}

/// The statistics over the closed trades and the equity curve. `na` where there is nothing to
/// average. Losses are negative numbers, so the average losing trade is negative while
/// `strategy.grossloss` is a positive total (inferred; the reference does not give the sign).
fn statistic(name: &str, broker: &Broker, close: f64) -> Option<RuntimeValue> {
    let trades = &broker.closed_trades;
    let wins = || trades.iter().filter(|trade| trade.profit > 0.0);
    let losses = || trades.iter().filter(|trade| trade.profit < 0.0);
    let percent =
        |trade: &super::Trade| profit_percent(trade.profit, trade.entry_price, trade.quantity);
    let initial = broker.settings.initial_capital;
    Some(match name {
        "strategy.avg_trade" => mean(trades.iter().map(|trade| trade.profit)),
        "strategy.avg_trade_percent" => mean(trades.iter().filter_map(percent)),
        "strategy.avg_winning_trade" => mean(wins().map(|trade| trade.profit)),
        "strategy.avg_winning_trade_percent" => mean(wins().filter_map(percent)),
        "strategy.avg_losing_trade" => mean(losses().map(|trade| trade.profit)),
        "strategy.avg_losing_trade_percent" => mean(losses().filter_map(percent)),
        "strategy.eventrades" => {
            RuntimeValue::Int(trades.iter().filter(|trade| trade.profit == 0.0).count() as i64)
        }
        "strategy.grossprofit_percent" => share(wins().map(|trade| trade.profit).sum(), initial),
        "strategy.netprofit_percent" => share(broker.net_profit, initial),
        "strategy.grossloss_percent" => {
            share(-losses().map(|trade| trade.profit).sum::<f64>(), initial)
        }
        // Unrealized profit against the equity the closed trades have realized.
        "strategy.openprofit_percent" => {
            share(broker.open_profit(close), initial + broker.net_profit)
        }
        "strategy.max_drawdown" => RuntimeValue::Float(broker.equity_extremes(close).max_drawdown),
        "strategy.max_drawdown_percent" => {
            RuntimeValue::Float(broker.equity_extremes(close).max_drawdown_percent)
        }
        "strategy.max_runup" => RuntimeValue::Float(broker.equity_extremes(close).max_runup),
        "strategy.max_runup_percent" => {
            RuntimeValue::Float(broker.equity_extremes(close).max_runup_percent)
        }
        // The largest single trade, closed or still open.
        "strategy.max_contracts_held_all"
        | "strategy.max_contracts_held_long"
        | "strategy.max_contracts_held_short" => {
            let wanted = |is_long: bool| match name {
                "strategy.max_contracts_held_long" => is_long,
                "strategy.max_contracts_held_short" => !is_long,
                _ => true,
            };
            RuntimeValue::Float(
                trades
                    .iter()
                    .map(|trade| (trade.is_long, trade.quantity))
                    .chain(
                        broker
                            .open_trades
                            .iter()
                            .map(|trade| (trade.is_long, trade.quantity)),
                    )
                    .filter(|(is_long, _)| wanted(*is_long))
                    .fold(0.0, |most, (_, quantity)| f64::max(most, quantity)),
            )
        }
        // The order that opened the position is the oldest of its open trades; "" when flat.
        "strategy.position_entry_name" => RuntimeValue::String(
            broker
                .open_trades
                .first()
                .map(|trade| trade.entry_id.clone())
                .unwrap_or_default(),
        ),
        // Every closed trade is kept, so the oldest is trade 0.
        "strategy.closedtrades.first_index" => RuntimeValue::Int(broker.first_trade_index() as i64),
        // What the open trades put in; there is no margin, so none of it is borrowed.
        "strategy.opentrades.capital_held" => RuntimeValue::Float(
            broker
                .open_trades
                .iter()
                .map(|trade| trade.entry_price * trade.quantity)
                .sum(),
        ),
        _ => return None,
    })
}

/// The value a `strategy.*` identifier reads, or None when `name` is not one of them.
pub fn strategy_value(name: &str, broker: &Broker, close: f64) -> Option<RuntimeValue> {
    if let Some(value) = statistic(name, broker, close) {
        return Some(value);
    }
    match name {
        "strategy.position_size" => Some(RuntimeValue::Float(broker.position_size())),
        "strategy.position_avg_price" => {
            if broker.position_size() == 0.0 {
                Some(RuntimeValue::Na)
            } else {
                Some(RuntimeValue::Float(broker.average_price()))
            }
        }
        "strategy.equity" => Some(RuntimeValue::Float(broker.equity(close))),
        "strategy.netprofit" => Some(RuntimeValue::Float(broker.net_profit)),
        "strategy.openprofit" => Some(RuntimeValue::Float(broker.open_profit(close))),
        "strategy.initial_capital" => Some(RuntimeValue::Float(broker.settings.initial_capital)),
        "strategy.closedtrades" => Some(RuntimeValue::Int(broker.closed_trades.len() as i64)),
        "strategy.opentrades" => Some(RuntimeValue::Int(broker.open_trades.len() as i64)),
        "strategy.wintrades" => Some(RuntimeValue::Int(
            broker
                .closed_trades
                .iter()
                .filter(|trade| trade.profit > 0.0)
                .count() as i64,
        )),
        "strategy.losstrades" => Some(RuntimeValue::Int(
            broker
                .closed_trades
                .iter()
                .filter(|trade| trade.profit < 0.0)
                .count() as i64,
        )),
        "strategy.grossprofit" => Some(RuntimeValue::Float(
            broker
                .closed_trades
                .iter()
                .filter(|trade| trade.profit > 0.0)
                .map(|trade| trade.profit)
                .sum(),
        )),
        "strategy.grossloss" => Some(RuntimeValue::Float(
            -broker
                .closed_trades
                .iter()
                .filter(|trade| trade.profit < 0.0)
                .map(|trade| trade.profit)
                .sum::<f64>(),
        )),
        _ => None,
    }
}

fn runtime_error(code: &str, message: String, range: SourceRange) -> Diagnostic {
    Diagnostic::error(code, DiagnosticCategory::Runtime, message, range)
}

/// A quantity argument: finite and positive, else None.
fn positive(value: Option<&RuntimeValue>) -> Option<f64> {
    let number = value.and_then(RuntimeValue::number)?;
    (number.is_finite() && number > 0.0).then_some(number)
}

fn order(kind: OrderKind, id: String) -> Order {
    Order {
        kind,
        id,
        is_long: false,
        quantity: None,
        quantity_percent: None,
        limit: None,
        stop: None,
        from_entry: None,
        profit_ticks: None,
        loss_ticks: None,
        sequence: 0,
        comment: String::new(),
        comment_profit: None,
        comment_loss: None,
        oca: None,
    }
}

/// The OCA group of an entry: its name and, unless the type is `strategy.oca.none` (the default), how
/// the group reacts to a fill.
fn oca_of(name: Option<&RuntimeValue>, kind: Option<&RuntimeValue>) -> Option<(String, OcaKind)> {
    let name = name?.text_value().filter(|name| !name.is_empty())?;
    let kind = match kind?.text_value()? {
        "strategy.oca.cancel" => OcaKind::Cancel,
        "strategy.oca.reduce" => OcaKind::Reduce,
        _ => return None,
    };
    Some((name.to_owned(), kind))
}

/// A comment argument: its text, or None when the script gave none.
fn comment_of(value: Option<&RuntimeValue>) -> Option<String> {
    value.and_then(RuntimeValue::text_value).map(str::to_owned)
}

fn place_entry(
    name: &str,
    args: &[Arg],
    state: &mut RuntimeState,
) -> Result<RuntimeValue, Diagnostic> {
    let b = bind(
        args,
        &[
            "id",
            "direction",
            "qty",
            "limit",
            "stop",
            "oca_name",
            "oca_type",
            "comment",
            "alert_message",
        ],
    );
    let Some(id) = b
        .get("id")
        .and_then(RuntimeValue::text_value)
        .map(str::to_owned)
    else {
        return Ok(RuntimeValue::Void);
    };
    let Some(direction) = b.get("direction").and_then(RuntimeValue::text_value) else {
        return Ok(RuntimeValue::Void);
    };
    let mut placed = order(
        if name == "strategy.entry" {
            OrderKind::Entry
        } else {
            OrderKind::Order
        },
        id,
    );
    placed.is_long = direction == "strategy.long";
    placed.comment = comment_of(b.get("comment")).unwrap_or_default();
    placed.oca = oca_of(b.get("oca_name"), b.get("oca_type"));
    placed.quantity = positive(b.get("qty"));
    placed.limit = b.get("limit").and_then(RuntimeValue::number);
    placed.stop = b.get("stop").and_then(RuntimeValue::number);
    state.broker.place(placed);
    Ok(RuntimeValue::Void)
}

fn place_exit(
    args: &[Arg],
    state: &mut RuntimeState,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let b = bind(
        args,
        &[
            "id",
            "from_entry",
            "qty",
            "qty_percent",
            "profit",
            "limit",
            "loss",
            "stop",
            "trail_price",
            "trail_points",
            "trail_offset",
            "oca_name",
            "comment",
            "comment_profit",
            "comment_loss",
            "comment_trailing",
        ],
    );
    if b.get("trail_price")
        .and_then(RuntimeValue::number)
        .is_some()
        || b.get("trail_points")
            .and_then(RuntimeValue::number)
            .is_some()
    {
        return Err(Diagnostic::error(
            "PINE9005",
            DiagnosticCategory::Unsupported,
            "strategy.exit trailing stops are not supported yet.",
            range,
        ));
    }
    let Some(id) = b
        .get("id")
        .and_then(RuntimeValue::text_value)
        .map(str::to_owned)
    else {
        return Ok(RuntimeValue::Void);
    };
    let mut placed = order(OrderKind::Exit, id);
    placed.quantity = positive(b.get("qty"));
    placed.quantity_percent = positive(b.get("qty_percent"));
    placed.limit = b.get("limit").and_then(RuntimeValue::number);
    placed.stop = b.get("stop").and_then(RuntimeValue::number);
    placed.from_entry = b
        .get("from_entry")
        .and_then(RuntimeValue::text_value)
        .map(str::to_owned);
    // v6 compares a distance of 0 with the price beside it; v5 has the price win either way.
    let zero_counts =
        state.broker.settings.language.rules().exit_levels == ExitLevels::FirstReached;
    let distance = |value: Option<&RuntimeValue>, beside: Option<f64>| {
        positive(value).or_else(|| {
            (zero_counts && beside.is_some() && value.and_then(RuntimeValue::number) == Some(0.0))
                .then_some(0.0)
        })
    };
    placed.profit_ticks = distance(b.get("profit"), placed.limit);
    placed.loss_ticks = distance(b.get("loss"), placed.stop);
    placed.comment = comment_of(b.get("comment")).unwrap_or_default();
    placed.comment_profit = comment_of(b.get("comment_profit"));
    placed.comment_loss = comment_of(b.get("comment_loss"));
    state.broker.place(placed);
    Ok(RuntimeValue::Void)
}

fn place_close(args: &[Arg], state: &mut RuntimeState) -> Result<RuntimeValue, Diagnostic> {
    let b = bind(args, &["id", "comment", "qty", "qty_percent"]);
    let Some(id) = b
        .get("id")
        .and_then(RuntimeValue::text_value)
        .map(str::to_owned)
    else {
        return Ok(RuntimeValue::Void);
    };
    let mut placed = order(OrderKind::Close, id);
    placed.comment = comment_of(b.get("comment")).unwrap_or_default();
    placed.quantity = positive(b.get("qty"));
    placed.quantity_percent = positive(b.get("qty_percent"));
    state.broker.place(placed);
    Ok(RuntimeValue::Void)
}

#[cfg(test)]
mod tests {
    use super::*;
    use RuntimeValue::{Float, Na, String as Str};

    #[test]
    fn a_gain_below_zero_is_a_positive_percentage() {
        assert_eq!(profit_percent(5.0, -100.0, 1.0), Some(5.0));
        assert_eq!(profit_percent(-5.0, -100.0, 1.0), Some(-5.0));
    }

    fn arg(value: RuntimeValue) -> Arg {
        Arg { name: None, value }
    }

    fn run(
        state: &mut RuntimeState,
        name: &str,
        args: &[Arg],
        is_strategy: bool,
    ) -> Result<RuntimeValue, Diagnostic> {
        call(name, args, state, is_strategy, SourceRange::ZERO)
    }

    fn s(text: &str) -> RuntimeValue {
        Str(text.to_owned())
    }

    #[test]
    fn entry_places_a_long_order() {
        let mut state = RuntimeState::default();
        run(
            &mut state,
            "strategy.entry",
            &[arg(s("Long")), arg(s("strategy.long")), arg(Float(2.0))],
            true,
        )
        .unwrap();
        let placed = &state.broker.orders[0];
        assert_eq!(placed.kind, OrderKind::Entry);
        assert!(placed.is_long);
        assert_eq!(placed.quantity, Some(2.0));
    }

    #[test]
    fn outside_a_strategy_is_pine4015() {
        let mut state = RuntimeState::default();
        let error = run(&mut state, "strategy.entry", &[arg(s("L"))], false).unwrap_err();
        assert_eq!(error.code, "PINE4015");
    }

    #[test]
    fn trailing_stop_is_unsupported() {
        let mut state = RuntimeState::default();
        let error = run(
            &mut state,
            "strategy.exit",
            &[
                arg(s("x")),
                Arg {
                    name: Some("trail_price".to_owned()),
                    value: Float(1.0),
                },
            ],
            true,
        )
        .unwrap_err();
        assert_eq!(error.code, "PINE9005");
    }

    #[test]
    fn close_all_and_cancel() {
        let mut state = RuntimeState::default();
        run(&mut state, "strategy.close_all", &[], true).unwrap();
        assert_eq!(state.broker.orders[0].kind, OrderKind::CloseAll);
        run(
            &mut state,
            "strategy.entry",
            &[arg(s("E")), arg(s("strategy.long"))],
            true,
        )
        .unwrap();
        run(&mut state, "strategy.cancel", &[arg(s("E"))], true).unwrap();
        assert!(
            state
                .broker
                .orders
                .iter()
                .all(|o| o.kind != OrderKind::Entry)
        );
    }

    #[test]
    fn strategy_values_read_the_broker() {
        let broker = RuntimeState::default().broker;
        assert_eq!(
            strategy_value("strategy.initial_capital", &broker, 0.0),
            Some(Float(1_000_000.0))
        );
        assert_eq!(
            strategy_value("strategy.closedtrades", &broker, 0.0),
            Some(RuntimeValue::Int(0))
        );
        assert_eq!(
            strategy_value("strategy.position_avg_price", &broker, 0.0),
            Some(Na)
        );
        assert_eq!(strategy_value("strategy.nope", &broker, 0.0), None);
        assert!(handles("strategy.entry") && handles("strategy.risk.max_position_size"));
        assert!(!handles("strategy.position_size") && !handles("plot"));
    }
}
