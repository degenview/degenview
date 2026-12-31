//! What the type checker knows about builtin identifiers and functions, ported from
//! `PineBuiltinTypes.swift`. Anything unlisted is `unknown`, which the checker lets through.

use super::type_checker::Inferred;
use super::types::Ty;
use crate::ValueType;
use crate::syntax::ast::{Argument, Qualifier};

// MARK: Identifiers

const FLOAT_SERIES: &[&str] = &[
    "open",
    "high",
    "low",
    "close",
    "volume",
    "hl2",
    "hlc3",
    "ohlc4",
    "hlcc4",
    "ta.tr",
    "ta.vwap",
    "strategy.position_size",
    "strategy.position_avg_price",
    "strategy.equity",
    "strategy.netprofit",
    "strategy.openprofit",
    "strategy.initial_capital",
    "strategy.grossprofit",
    "strategy.grossloss",
    "strategy.avg_trade",
    "strategy.avg_trade_percent",
    "strategy.avg_winning_trade",
    "strategy.avg_winning_trade_percent",
    "strategy.avg_losing_trade",
    "strategy.avg_losing_trade_percent",
    "strategy.grossprofit_percent",
    "strategy.netprofit_percent",
    "strategy.grossloss_percent",
    "strategy.openprofit_percent",
    "strategy.max_drawdown",
    "strategy.max_drawdown_percent",
    "strategy.max_runup",
    "strategy.max_runup_percent",
    "strategy.max_contracts_held_all",
    "strategy.max_contracts_held_long",
    "strategy.max_contracts_held_short",
    "strategy.margin_liquidation_price",
    "strategy.opentrades.capital_held",
    "ta.obv",
    "ta.accdist",
    "ta.iii",
    "ta.nvi",
    "ta.pvi",
    "ta.pvt",
    "ta.wad",
    "ta.wvad",
];

const INT_SERIES: &[&str] = &[
    "time",
    "time_close",
    "bar_index",
    "last_bar_index",
    "last_bar_time",
    "timenow",
    "time_tradingday",
    "year",
    "month",
    "dayofmonth",
    "hour",
    "minute",
    "second",
    "dayofweek",
    "strategy.closedtrades",
    "strategy.opentrades",
    "strategy.wintrades",
    "strategy.losstrades",
    "weekofyear",
    "strategy.eventrades",
    "strategy.closedtrades.first_index",
];

const SIMPLE_STRINGS: &[&str] = &[
    "syminfo.ticker",
    "syminfo.tickerid",
    "syminfo.currency",
    "syminfo.type",
    "syminfo.root",
    "syminfo.prefix",
    "syminfo.timezone",
    "syminfo.basecurrency",
    "syminfo.session",
    "syminfo.main_tickerid",
    "syminfo.current_contract",
    "syminfo.description",
    "syminfo.volumetype",
    "timeframe.period",
    "timeframe.main_period",
    "strategy.account_currency",
    "runtime.calculation.mode",
];

const SIMPLE_FLOATS: &[&str] = &[
    "syminfo.mintick",
    "syminfo.pointvalue",
    "syminfo.mincontract",
];
const SERIES_STRINGS: &[&str] = &["strategy.position_entry_name"];

const SIMPLE_INTS: &[&str] = &[
    "timeframe.multiplier",
    "syminfo.minmove",
    "syminfo.pricescale",
    "syminfo.expiration_date",
];

// TradingView rates these `input`: the visible range is picked, not read from a bar.
const INPUT_INTS: &[&str] = &[
    "chart.left_visible_bar_time",
    "chart.right_visible_bar_time",
];

// TradingView takes these where nothing above `input` goes (`hline(color =)`).
const INPUT_COLORS: &[&str] = &["chart.fg_color", "chart.bg_color"];

const INT_CONSTANTS: &[&str] = &[
    "display.none",
    "display.pane",
    "display.data_window",
    "display.price_scale",
    "display.status_line",
    "display.all",
    "dayofweek.sunday",
    "dayofweek.monday",
    "dayofweek.tuesday",
    "dayofweek.wednesday",
    "dayofweek.thursday",
    "dayofweek.friday",
    "dayofweek.saturday",
];

const FLOAT_CONSTANTS: &[&str] = &["math.pi", "math.e", "math.phi", "math.rphi"];

const STRING_CONSTANTS: &[&str] = &[
    "strategy.long",
    "strategy.short",
    "strategy.cash",
    "strategy.fixed",
    "strategy.percent_of_equity",
    "strategy.commission.percent",
    "strategy.commission.cash_per_order",
    "strategy.commission.cash_per_contract",
    "strategy.oca.none",
    "strategy.oca.cancel",
    "strategy.oca.reduce",
    "format.inherit",
    "format.price",
    "format.volume",
    "format.percent",
    "format.mintick",
    "order.ascending",
    "order.descending",
    "strategy.direction.long",
    "strategy.direction.short",
    "strategy.direction.all",
    "alert.freq_all",
    "alert.freq_once_per_bar",
    "alert.freq_once_per_bar_close",
    "plot.linestyle_solid",
    "plot.linestyle_dashed",
    "plot.linestyle_dotted",
];

/// The namespaces of the named choices an output is drawn with, each a constant.
const CHOICE_PREFIXES: &[&str] = &[
    "plot.style_",
    "hline.style_",
    "shape.",
    "location.",
    "size.",
];

const COLOR_CONSTANTS: &[&str] = &[
    "color.aqua",
    "color.black",
    "color.blue",
    "color.fuchsia",
    "color.gray",
    "color.green",
    "color.lime",
    "color.maroon",
    "color.navy",
    "color.olive",
    "color.orange",
    "color.purple",
    "color.red",
    "color.silver",
    "color.teal",
    "color.white",
    "color.yellow",
];

pub fn identifier(name: &str) -> Inferred {
    if INT_CONSTANTS.contains(&name) {
        return Inferred::Known(ValueType::Int, Some(Qualifier::Constant));
    }
    if FLOAT_CONSTANTS.contains(&name) {
        return Inferred::Known(ValueType::Float, Some(Qualifier::Constant));
    }
    if STRING_CONSTANTS.contains(&name)
        || CHOICE_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    {
        return Inferred::Known(ValueType::String, Some(Qualifier::Constant));
    }
    if COLOR_CONSTANTS.contains(&name) {
        return Inferred::Known(ValueType::Color, Some(Qualifier::Constant));
    }
    if FLOAT_SERIES.contains(&name) {
        return Inferred::Known(ValueType::Float, Some(Qualifier::Series));
    }
    if INT_SERIES.contains(&name) {
        return Inferred::Known(ValueType::Int, Some(Qualifier::Series));
    }
    if SERIES_STRINGS.contains(&name) {
        return Inferred::Known(ValueType::String, Some(Qualifier::Series));
    }
    if SIMPLE_INTS.contains(&name) {
        return Inferred::Known(ValueType::Int, Some(Qualifier::Simple));
    }
    if INPUT_INTS.contains(&name) {
        return Inferred::Known(ValueType::Int, Some(Qualifier::Input));
    }
    if SIMPLE_STRINGS.contains(&name) {
        return Inferred::Known(ValueType::String, Some(Qualifier::Simple));
    }
    if SIMPLE_FLOATS.contains(&name) {
        return Inferred::Known(ValueType::Float, Some(Qualifier::Simple));
    }
    if INPUT_COLORS.contains(&name) {
        return Inferred::Known(ValueType::Color, Some(Qualifier::Input));
    }
    // The flags. A chart's own timeframe and style are fixed for a run; bars and sessions are not.
    let flag = name
        .split_once('.')
        .and_then(|(namespace, member)| match namespace {
            "barstate" => Some(Qualifier::Series),
            "session" if member.starts_with("is") => Some(Qualifier::Series),
            "timeframe" | "chart" if member.starts_with("is") => Some(Qualifier::Simple),
            _ => None,
        });
    if let Some(qualifier) = flag {
        return Inferred::Known(ValueType::Bool, Some(qualifier));
    }
    Inferred::Unknown
}

/// What a builtin variable that holds a collection is: `line.all` and its likes, which
/// [`identifier`] cannot say, as a [`ValueType`] does not name the elements. A script calls array
/// methods on them (`table.all.size()`) and drawing methods on what they hold.
pub fn collection(name: &str) -> Option<Ty> {
    let element = match name {
        "line.all" => ValueType::Line,
        "label.all" => ValueType::Label,
        "box.all" => ValueType::Box,
        "table.all" => ValueType::Table,
        "linefill.all" => ValueType::Linefill,
        "polyline.all" => ValueType::Polyline,
        _ => return None,
    };
    Some(Ty::Array(Box::new(Ty::Scalar(element))))
}

// MARK: Functions

/// The type `input.*` returns, or None for functions that are not typed inputs.
pub fn input_result(name: &str) -> Option<ValueType> {
    match name {
        "input.int" | "input.time" => Some(ValueType::Int),
        "input.float" | "input.source" | "input.price" => Some(ValueType::Float),
        "input.bool" => Some(ValueType::Bool),
        "input.string" | "input.session" | "input.symbol" | "input.timeframe"
        | "input.text_area" => Some(ValueType::String),
        "input.color" => Some(ValueType::Color),
        _ => None,
    }
}

/// How many values a builtin returns when it returns a tuple (`ta.macd` gives three), None for the
/// rest. The runtime builds each of these as a `RuntimeValue::Tuple` of that length.
pub fn tuple_arity(name: &str) -> Option<usize> {
    match name {
        "ta.supertrend" => Some(2),
        "ta.macd" | "ta.dmi" | "ta.bb" | "ta.kc" => Some(3),
        _ => None,
    }
}

/// Whether this call of a series builtin gives an int (TradingView, `translate_light`, 2026-12-30):
/// the ones that count bars always do, the ones that hand on or pick out a value of their source
/// where that source is an int. `ta.highest`, `ta.sma`, `math.sum` and the like give a float even
/// then.
fn gives_int(name: &str, arguments: &[Argument], values: &[Inferred]) -> bool {
    let source = match name {
        "ta.barssince" | "ta.highestbars" | "ta.lowestbars" => return true,
        "ta.valuewhen" => given(arguments, values, "source", 1),
        "ta.change" | "ta.median" | "ta.mode" | "ta.range" | "fixnan" => {
            given(arguments, values, "source", 0)
        }
        _ => None,
    };
    source.and_then(|value| value.kind()) == Some(ValueType::Int)
}

/// How a builtin's result takes its qualifier from its arguments', measured on TradingView
/// (2026-12-28) by giving each function `const`, `input`, `simple` and `series` arguments.
#[derive(Clone, Copy)]
enum Rule {
    /// The highest of the arguments'.
    Passes,
    /// The same, but at least `simple`.
    Simple,
    /// `const` of `const` arguments, else at least `simple`.
    SimpleUnlessConstant,
    /// `series` whatever it is given: it reads the bar, or keeps state across bars.
    Series,
}

impl Rule {
    fn apply(self, given: Option<Qualifier>) -> Option<Qualifier> {
        let at_least_simple = || given.map(|given| given.max(Qualifier::Simple));
        match self {
            Self::Passes => given,
            Self::Simple => at_least_simple(),
            Self::SimpleUnlessConstant if given == Some(Qualifier::Constant) => given,
            Self::SimpleUnlessConstant => at_least_simple(),
            Self::Series => Some(Qualifier::Series),
        }
    }
}

fn rule(name: &str) -> Rule {
    match name {
        "math.avg"
        | "math.round_to_mintick"
        | "na"
        | "nz"
        | "str.format"
        | "str.tostring"
        | "str.match"
        | "str.replace_all"
        | "syminfo.prefix"
        | "syminfo.ticker"
        | "timeframe.from_seconds"
        | "timeframe.in_seconds"
        | "timestamp" => Rule::Simple,
        "str.contains" | "str.startswith" | "str.endswith" | "str.length" | "str.pos"
        | "str.lower" | "str.upper" | "str.replace" | "str.substring" => Rule::SimpleUnlessConstant,
        "fixnan"
        | "math.random"
        | "math.sum"
        | "math.todegrees"
        | "math.toradians"
        | "color.from_gradient"
        | "str.format_time"
        | "time"
        | "time_close"
        | "year"
        | "month"
        | "weekofyear"
        | "dayofmonth"
        | "dayofweek"
        | "hour"
        | "minute"
        | "second"
        | "array.size"
        | "timeframe.change" => Rule::Series,
        _ if name.starts_with("ta.") => Rule::Series,
        _ if name.starts_with("ticker.") => Rule::Simple,
        _ => Rule::Passes,
    }
}

/// Result of calling `name`, given the inferred argument types and their combined qualifier.
pub fn call(
    name: &str,
    arguments: &[Argument],
    values: &[Inferred],
    qualifier: Option<Qualifier>,
) -> Inferred {
    if let Some(kind) = series_result(name) {
        return Inferred::Known(kind, Some(Qualifier::Series));
    }
    let kind_of = |parameter, position| {
        given(arguments, values, parameter, position).and_then(|value| value.kind())
    };
    // What `ta.change`, `ta.valuewhen` and the like hand on: a bool source stays a bool.
    let source = match name {
        "ta.valuewhen" => kind_of("source", 1),
        _ => kind_of("source", 0),
    };
    let kind = match name {
        _ if gives_int(name, arguments, values) => Some(ValueType::Int),
        "ta.change" | "ta.valuewhen" if source == Some(ValueType::Bool) => source,
        "ta.valuewhen" | "fixnan" if source == Some(ValueType::Color) => source,
        // Either of `nz`'s two may make it a float, in whichever order they are written
        // (TradingView, measured 2026-12-27).
        "nz" => match (kind_of("source", 0), kind_of("replacement", 1)) {
            (Some(ValueType::Float), _) | (_, Some(ValueType::Float)) => Some(ValueType::Float),
            (Some(ValueType::Int), _) => Some(ValueType::Int),
            (Some(ValueType::Color), _) => Some(ValueType::Color),
            _ => None,
        },
        "ta.change" | "ta.valuewhen" | "ta.mode" | "fixnan" | "math.abs" => source
            .or_else(|| values.first().and_then(|value| value.kind()))
            .filter(is_numeric),
        "math.round" if arguments.len() > 1 => Some(ValueType::Float),
        "math.round" => Some(ValueType::Int),
        "math.max" | "math.min" => {
            let kinds: Vec<ValueType> = values.iter().filter_map(|value| value.kind()).collect();
            (kinds.len() == values.len() && !kinds.is_empty() && kinds.iter().all(is_numeric)).then(
                || {
                    if kinds.iter().all(|kind| *kind == ValueType::Int) {
                        ValueType::Int
                    } else {
                        ValueType::Float
                    }
                },
            )
        }
        // `input()` gives what its default is, and reads a series default bar by bar.
        "input" => {
            let default = given(arguments, values, "defval", 0).copied();
            return match default {
                Some(Inferred::Known(kind, Some(Qualifier::Series))) => {
                    Inferred::Known(kind, Some(Qualifier::Series))
                }
                Some(Inferred::Known(kind, _)) => Inferred::Known(kind, Some(Qualifier::Input)),
                _ => Inferred::Unknown,
            };
        }
        _ => fixed_result(name),
    };
    let Some(kind) = kind else {
        return Inferred::Unknown;
    };
    let qualifier = match name {
        // TradingView calls `bool()` of a number `const` unless the number is `series`.
        "bool" if source.filter(is_numeric).is_some() && qualifier != Some(Qualifier::Series) => {
            Some(Qualifier::Constant)
        }
        // A date written as text is the one `timestamp()` that stays `const`.
        "timestamp" if arguments.len() == 1 => qualifier,
        // `math.round`'s precision raises nothing unless it changes bar to bar.
        "math.round"
            if arguments.len() > 1
                && given(arguments, values, "precision", 1)
                    .and_then(|value| value.qualifier())
                    .is_some_and(|precision| precision < Qualifier::Series) =>
        {
            given(arguments, values, "number", 0).and_then(|value| value.qualifier())
        }
        // So does the title of a constant enum member; a number, bool or text does not.
        "str.tostring"
            if kind_of("value", 0).is_none() && qualifier == Some(Qualifier::Constant) =>
        {
            qualifier
        }
        _ => rule(name).apply(qualifier),
    };
    Inferred::Known(kind, qualifier)
}

/// What a builtin gives that is `series` whatever it is given: a reference, or a value read from
/// the bar, a drawing, a matrix or a strategy's trades.
pub fn series_result(name: &str) -> Option<ValueType> {
    if let Some(field) = name
        .strip_prefix("strategy.closedtrades.")
        .or_else(|| name.strip_prefix("strategy.opentrades."))
    {
        return Some(match field {
            "entry_bar_index" | "exit_bar_index" | "entry_time" | "exit_time" => ValueType::Int,
            "entry_id" | "entry_comment" | "exit_id" | "exit_comment" => ValueType::String,
            _ => ValueType::Float,
        });
    }
    match name {
        "line.new" | "linefill.get_line1" | "linefill.get_line2" => Some(ValueType::Line),
        "label.new" => Some(ValueType::Label),
        "box.new" => Some(ValueType::Box),
        "table.new" => Some(ValueType::Table),
        "linefill.new" => Some(ValueType::Linefill),
        "polyline.new" => Some(ValueType::Polyline),
        "label.get_x"
        | "line.get_x1"
        | "line.get_x2"
        | "box.get_left"
        | "box.get_right"
        | "matrix.rows"
        | "matrix.columns"
        | "matrix.elements_count" => Some(ValueType::Int),
        "label.get_y"
        | "line.get_y1"
        | "line.get_y2"
        | "line.get_price"
        | "box.get_top"
        | "box.get_bottom"
        | "strategy.convert_to_account"
        | "strategy.convert_to_symbol"
        | "strategy.default_entry_qty"
        | "request.currency_rate"
        | "request.dividends"
        | "request.earnings"
        | "request.economic"
        | "request.financial"
        | "request.quandl"
        | "request.splits"
        | "footprint.buy_volume"
        | "footprint.sell_volume"
        | "footprint.total_volume"
        | "footprint.delta"
        | "volume_row.up_price"
        | "volume_row.down_price"
        | "volume_row.buy_volume"
        | "volume_row.sell_volume"
        | "volume_row.total_volume"
        | "volume_row.delta" => Some(ValueType::Float),
        "label.get_text" => Some(ValueType::String),
        "volume_row.has_buy_imbalance" | "volume_row.has_sell_imbalance" => Some(ValueType::Bool),
        "map.contains" | "array.includes" | "array.every" | "array.some" => Some(ValueType::Bool),
        _ if name.starts_with("matrix.is_") => Some(ValueType::Bool),
        "array.from" | "array.copy" | "array.slice" | "str.split" | "ta.pivot_point_levels" => {
            Some(ValueType::Array)
        }
        _ if name.starts_with("array.new_") => Some(ValueType::Array),
        _ => None,
    }
}

/// The type of a builtin whose result has one whatever it is given.
fn fixed_result(name: &str) -> Option<ValueType> {
    match name {
        "int"
        | "timestamp"
        | "math.floor"
        | "math.ceil"
        | "str.length"
        | "str.pos"
        | "time"
        | "time_close"
        | "year"
        | "month"
        | "weekofyear"
        | "dayofmonth"
        | "dayofweek"
        | "hour"
        | "minute"
        | "second"
        | "array.size"
        | "timeframe.in_seconds"
        | "ta.barssince"
        | "ta.highestbars"
        | "ta.lowestbars" => Some(ValueType::Int),
        "bool" | "na" | "str.contains" | "str.startswith" | "str.endswith" | "ta.cross"
        | "ta.crossover" | "ta.crossunder" | "ta.rising" | "ta.falling" | "timeframe.change" => {
            Some(ValueType::Bool)
        }
        "color" | "color.new" | "color.rgb" | "color.from_gradient" => Some(ValueType::Color),
        "string"
        | "str.tostring"
        | "str.format"
        | "str.format_time"
        | "str.upper"
        | "str.lower"
        | "str.trim"
        | "str.match"
        | "str.repeat"
        | "str.replace"
        | "str.replace_all"
        | "str.substring"
        | "syminfo.prefix"
        | "syminfo.ticker"
        | "timeframe.from_seconds" => Some(ValueType::String),
        _ if name.starts_with("ticker.") => Some(ValueType::String),
        "float"
        | "color.r"
        | "color.g"
        | "color.b"
        | "color.t"
        | "str.tonumber"
        | "math.sqrt"
        | "math.pow"
        | "math.sign"
        | "math.log"
        | "math.log10"
        | "math.exp"
        | "math.sin"
        | "math.cos"
        | "math.tan"
        | "math.asin"
        | "math.acos"
        | "math.atan"
        | "math.avg"
        | "math.random"
        | "math.sum"
        | "math.todegrees"
        | "math.toradians"
        | "math.round_to_mintick"
        | "ta.sma"
        | "ta.ema"
        | "ta.rma"
        | "ta.wma"
        | "ta.vwma"
        | "ta.alma"
        | "ta.rsi"
        | "ta.atr"
        | "ta.tr"
        | "ta.stdev"
        | "ta.highest"
        | "ta.lowest"
        | "ta.max"
        | "ta.min"
        | "ta.mom"
        | "ta.roc"
        | "ta.cum"
        | "ta.pivothigh"
        | "ta.pivotlow"
        | "ta.median"
        | "ta.range"
        | "ta.variance"
        | "ta.dev"
        | "ta.swma"
        | "ta.cmo"
        | "ta.cci"
        | "ta.hma"
        | "ta.percentrank"
        | "ta.percentile_linear_interpolation"
        | "ta.percentile_nearest_rank"
        | "ta.correlation"
        | "ta.linreg"
        | "ta.rci"
        | "ta.cog"
        | "ta.mfi"
        | "ta.tsi"
        | "ta.stoch"
        | "ta.wpr"
        | "ta.bbw"
        | "ta.kcw"
        | "ta.sar"
        | "ta.vwap" => Some(ValueType::Float),
        _ => None,
    }
}

/// The value of the argument for parameter `name`, at `position` when it is not labelled.
pub fn given<'v>(
    arguments: &[Argument],
    values: &'v [Inferred],
    name: &str,
    position: usize,
) -> Option<&'v Inferred> {
    let at = arguments
        .iter()
        .position(|argument| argument.name.as_deref() == Some(name))
        .or_else(|| {
            arguments
                .get(position)
                .filter(|argument| argument.name.is_none())
                .map(|_| position)
        })?;
    values.get(at)
}

fn is_numeric(kind: &ValueType) -> bool {
    matches!(kind, ValueType::Int | ValueType::Float)
}

/// The source-spelling of a value type, for diagnostics (`int`, `float`, …).
pub fn value_type_name(kind: ValueType) -> &'static str {
    kind.name()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_drawing_collection_has_a_type() {
        for name in crate::compiler::registry::DRAWING_COLLECTIONS {
            assert!(collection(name).is_some(), "{name}");
        }
    }
}
