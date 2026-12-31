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
];

const INT_SERIES: &[&str] = &[
    "time",
    "time_close",
    "bar_index",
    "last_bar_index",
    "last_bar_time",
    "timenow",
    "time_tradingday",
    "chart.left_visible_bar_time",
    "chart.right_visible_bar_time",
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
];

const SIMPLE_FLOATS: &[&str] = &[
    "syminfo.mintick",
    "syminfo.pointvalue",
    "syminfo.mincontract",
];
const SIMPLE_COLORS: &[&str] = &["chart.fg_color", "chart.bg_color"];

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
    if STRING_CONSTANTS.contains(&name) {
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
    if SIMPLE_STRINGS.contains(&name) {
        return Inferred::Known(ValueType::String, Some(Qualifier::Simple));
    }
    if SIMPLE_FLOATS.contains(&name) {
        return Inferred::Known(ValueType::Float, Some(Qualifier::Simple));
    }
    if SIMPLE_COLORS.contains(&name) {
        return Inferred::Known(ValueType::Color, Some(Qualifier::Simple));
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

fn series_result(name: &str) -> Option<ValueType> {
    match name {
        "line.new" => Some(ValueType::Line),
        "label.new" => Some(ValueType::Label),
        "box.new" => Some(ValueType::Box),
        "table.new" => Some(ValueType::Table),
        "linefill.new" => Some(ValueType::Linefill),
        "polyline.new" => Some(ValueType::Polyline),
        "map.contains" | "array.includes" | "array.every" | "array.some" => Some(ValueType::Bool),
        _ if name.starts_with("matrix.is_") => Some(ValueType::Bool),
        "array.from" | "array.copy" | "array.slice" | "str.split" | "ta.pivot_point_levels" => {
            Some(ValueType::Array)
        }
        _ if is_ta_float(name) => Some(ValueType::Float),
        _ if is_ta_bool(name) => Some(ValueType::Bool),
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

fn is_ta_float(name: &str) -> bool {
    matches!(
        name,
        "ta.sma"
            | "ta.ema"
            | "ta.rma"
            | "ta.wma"
            | "ta.rsi"
            | "ta.atr"
            | "ta.tr"
            | "ta.stdev"
            | "ta.highest"
            | "ta.lowest"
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
            | "ta.correlation"
            | "ta.linreg"
            | "ta.rci"
    )
}

fn is_ta_bool(name: &str) -> bool {
    matches!(
        name,
        "ta.cross"
            | "ta.crossover"
            | "ta.crossunder"
            | "ta.rising"
            | "ta.falling"
            | "timeframe.change"
    )
}

fn propagating_result(name: &str) -> Option<ValueType> {
    match name {
        "int" | "timestamp" => Some(ValueType::Int),
        "float" => Some(ValueType::Float),
        "bool" | "na" => Some(ValueType::Bool),
        "color.new" | "color.rgb" | "color.from_gradient" => Some(ValueType::Color),
        "color.r" | "color.g" | "color.b" | "color.t" => Some(ValueType::Float),
        "str.length" | "str.pos" => Some(ValueType::Int),
        "str.tonumber" => Some(ValueType::Float),
        "math.floor" | "math.ceil" => Some(ValueType::Int),
        "str.tostring"
        | "timeframe.from_seconds"
        | "str.format"
        | "str.upper"
        | "str.lower"
        | "str.trim"
        | "str.replace_all"
        | "str.substring" => Some(ValueType::String),
        "str.contains" | "str.startswith" | "str.endswith" => Some(ValueType::Bool),
        "math.sqrt"
        | "math.pow"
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
        | "math.todegrees"
        | "math.toradians"
        | "math.round_to_mintick" => Some(ValueType::Float),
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

/// Result of calling `name`, given the inferred argument types and their combined qualifier.
pub fn call(
    name: &str,
    arguments: &[Argument],
    values: &[Inferred],
    qualifier: Option<Qualifier>,
) -> Inferred {
    if gives_int(name, arguments, values) {
        return Inferred::Known(ValueType::Int, Some(Qualifier::Series));
    }
    if let Some(kind) = series_result(name) {
        return Inferred::Known(kind, Some(Qualifier::Series));
    }
    if let Some(kind) = propagating_result(name) {
        return Inferred::Known(kind, qualifier);
    }
    // The parts of a symbol are fixed only once the chart's is known, `simple` even for a constant
    // one, and series for a series one (TradingView, `translate_light`, 2026-12-31).
    if matches!(name, "syminfo.prefix" | "syminfo.ticker") {
        let qualifier = qualifier.map(|given| given.max(Qualifier::Simple));
        return Inferred::Known(ValueType::String, qualifier);
    }
    // These hand a bool source on as a bool.
    let source = match name {
        "ta.change" => given(arguments, values, "source", 0),
        "ta.valuewhen" => given(arguments, values, "source", 1),
        _ => None,
    };
    if source.and_then(|value| value.kind()) == Some(ValueType::Bool) {
        return Inferred::Known(ValueType::Bool, Some(Qualifier::Series));
    }
    match name {
        // Either of `nz`'s two may make it a float, in whichever order they are written
        // (TradingView, measured 2026-12-27).
        "nz" => {
            let kind_of = |parameter, position| {
                given(arguments, values, parameter, position).and_then(|value| value.kind())
            };
            match (kind_of("source", 0), kind_of("replacement", 1)) {
                (Some(ValueType::Float), _) | (_, Some(ValueType::Float)) => {
                    Inferred::Known(ValueType::Float, qualifier)
                }
                (Some(ValueType::Int), _) => Inferred::Known(ValueType::Int, qualifier),
                _ => Inferred::Unknown,
            }
        }
        "math.abs" => {
            if let Some(kind) = values.first().and_then(|value| value.kind())
                && matches!(kind, ValueType::Int | ValueType::Float)
            {
                return Inferred::Known(kind, qualifier);
            }
            Inferred::Unknown
        }
        "math.round" => {
            let kind = if arguments.len() > 1 {
                ValueType::Float
            } else {
                ValueType::Int
            };
            Inferred::Known(kind, qualifier)
        }
        "math.max" | "math.min" => {
            let kinds: Vec<ValueType> = values.iter().filter_map(|value| value.kind()).collect();
            if kinds.len() == values.len() && !kinds.is_empty() && kinds.iter().all(is_numeric) {
                let kind = if kinds.iter().all(|k| *k == ValueType::Int) {
                    ValueType::Int
                } else {
                    ValueType::Float
                };
                Inferred::Known(kind, qualifier)
            } else {
                Inferred::Unknown
            }
        }
        _ if name.starts_with("array.new_") => {
            Inferred::Known(ValueType::Array, Some(Qualifier::Series))
        }
        _ => Inferred::Unknown,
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
