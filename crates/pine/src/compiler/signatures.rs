//! The parameters and result of the builtin functions, by name: what the editor shows as signature
//! help and what the checker needs to tell which parameter a positional argument fills. The engine's
//! own families keep their parameter lists next to their code (`array::parameters`, `ta::call`,
//! `drawings::parameters`); this adds the table of the functions that have none.

use crate::builtins::{array, map, matrix, ta::call};
use crate::outputs::drawings;

/// `(name, "param, param", returns)`. A trailing `…` marks a variadic tail.
const SIGNATURES: &[(&str, &str, &str)] = &[
    (
        "indicator",
        "title, shorttitle, overlay, format, precision, scale, max_bars_back, timeframe, timeframe_gaps, explicit_plot_zorder, max_lines_count, max_labels_count, max_boxes_count, calc_bars_count, max_polylines_count, dynamic_requests, behind_chart",
        "",
    ),
    (
        "strategy",
        "title, shorttitle, overlay, format, precision, scale, pyramiding, calc_on_order_fills, calc_on_every_tick, max_bars_back, backtest_fill_limits_assumption, default_qty_type, default_qty_value, initial_capital, currency, slippage, commission_type, commission_value, process_orders_on_close, close_entries_rule, margin_long, margin_short, explicit_plot_zorder, max_lines_count, max_labels_count, max_boxes_count, calc_bars_count, risk_free_rate, use_bar_magnifier, fill_orders_on_standard_ohlc, max_polylines_count, dynamic_requests, behind_chart, calc_on_every_history_tick",
        "",
    ),
    (
        "plot",
        "series, title, color, linewidth, style, trackprice, histbase, offset, join, editable, show_last, display, format, precision, force_overlay, linestyle",
        "plot",
    ),
    (
        "hline",
        "price, title, color, linestyle, linewidth, editable, display",
        "hline",
    ),
    (
        "plotshape",
        "series, title, style, location, color, offset, text, textcolor, editable, size, show_last, display, format, precision, force_overlay",
        "",
    ),
    (
        "plotchar",
        "series, title, char, location, color, offset, text, textcolor, editable, size, show_last, display, format, precision, force_overlay",
        "",
    ),
    (
        "ta.pivot_point_levels",
        "type, anchor, developing",
        "array<float>",
    ),
    (
        "plotarrow",
        "series, title, colorup, colordown, offset, minheight, maxheight, editable, show_last, display, format, precision, force_overlay",
        "",
    ),
    (
        "plotcandle",
        "open, high, low, close, title, color, wickcolor, editable, show_last, bordercolor, display, format, precision, force_overlay",
        "",
    ),
    (
        "plotbar",
        "open, high, low, close, title, color, editable, show_last, display, format, precision, force_overlay",
        "",
    ),
    (
        "bgcolor",
        "color, offset, editable, show_last, title, display, force_overlay",
        "",
    ),
    (
        "barcolor",
        "color, offset, editable, show_last, title, display",
        "",
    ),
    (
        "fill",
        "plot1, plot2, color, title, editable, show_last, fillgaps, display",
        "",
    ),
    ("alert", "message, freq", ""),
    ("alertcondition", "condition, title, message", ""),
    (
        "input.int",
        "defval, title, minval, maxval, step, tooltip, inline, group, confirm, display, active",
        "input int",
    ),
    (
        "input.float",
        "defval, title, minval, maxval, step, tooltip, inline, group, confirm, display, active",
        "input float",
    ),
    (
        "input.bool",
        "defval, title, tooltip, inline, group, confirm, display, active",
        "input bool",
    ),
    (
        "input.string",
        "defval, title, options, tooltip, inline, group, confirm, display, active",
        "input string",
    ),
    (
        "input.color",
        "defval, title, tooltip, inline, group, confirm, display, active",
        "input color",
    ),
    (
        "input.source",
        "defval, title, tooltip, inline, group, display, active, confirm",
        "series float",
    ),
    (
        "input.time",
        "defval, title, tooltip, inline, group, confirm, display, active",
        "input int",
    ),
    (
        "input.price",
        "defval, title, tooltip, inline, group, confirm, display, active",
        "input float",
    ),
    (
        "input.symbol",
        "defval, title, tooltip, inline, group, confirm, display, active",
        "input string",
    ),
    (
        "input.timeframe",
        "defval, title, options, tooltip, inline, group, confirm, display, active",
        "input string",
    ),
    (
        "input.session",
        "defval, title, options, tooltip, inline, group, confirm, display, active",
        "input string",
    ),
    (
        "input.text_area",
        "defval, title, tooltip, group, confirm, display, active",
        "input string",
    ),
    (
        "input.enum",
        "defval, title, options, tooltip, inline, group, confirm, display, active",
        "input enum",
    ),
    ("nz", "source, replacement", "series float"),
    ("na", "x", "bool"),
    ("fixnan", "source", "series float"),
    ("ta.sma", "source, length", "series float"),
    ("ta.ema", "source, length", "series float"),
    ("ta.rma", "source, length", "series float"),
    ("ta.wma", "source, length", "series float"),
    ("ta.hma", "source, length", "series float"),
    ("ta.rsi", "source, length", "series float"),
    ("ta.stdev", "source, length, biased", "series float"),
    ("ta.variance", "source, length, biased", "series float"),
    ("ta.median", "source, length", "series float"),
    ("ta.highest", "source, length", "series float"),
    ("ta.lowest", "source, length", "series float"),
    ("ta.change", "source, length", "series float"),
    ("ta.mom", "source, length", "series float"),
    ("ta.roc", "source, length", "series float"),
    ("ta.cci", "source, length", "series float"),
    ("ta.linreg", "source, length, offset", "series float"),
    ("ta.crossover", "source1, source2", "series bool"),
    ("ta.crossunder", "source1, source2", "series bool"),
    ("ta.cross", "source1, source2", "series bool"),
    ("ta.rising", "source, length", "series bool"),
    ("ta.falling", "source, length", "series bool"),
    ("ta.atr", "length", "series float"),
    ("ta.tr", "handle_na", "series float"),
    (
        "ta.bb",
        "series, length, mult",
        "[series float, series float, series float]",
    ),
    (
        "ta.macd",
        "source, fastlen, slowlen, siglen",
        "[series float, series float, series float]",
    ),
    (
        "ta.dmi",
        "diLength, adxSmoothing",
        "[series float, series float, series float]",
    ),
    (
        "ta.pivothigh",
        "source, leftbars, rightbars",
        "series float",
    ),
    ("ta.pivotlow", "source, leftbars, rightbars", "series float"),
    ("ta.cum", "source", "series float"),
    ("ta.correlation", "source1, source2, length", "series float"),
    ("ta.barssince", "condition", "series int"),
    ("ta.vwap", "source, anchor, stdev_mult", "series float"),
    ("ta.sar", "start, inc, max", "series float"),
    (
        "ta.supertrend",
        "factor, atrPeriod",
        "[series float, series int]",
    ),
    ("math.abs", "number", "series float"),
    ("math.sqrt", "number", "series float"),
    ("math.pow", "base, exponent", "series float"),
    ("math.round", "number, precision", "series float"),
    ("math.floor", "number", "series int"),
    ("math.ceil", "number", "series int"),
    ("math.max", "number0, number1, …", "series float"),
    ("math.min", "number0, number1, …", "series float"),
    ("math.avg", "number0, number1, …", "series float"),
    ("math.sum", "source, length", "series float"),
    ("math.log", "number", "series float"),
    ("math.exp", "number", "series float"),
    ("str.tostring", "value, format", "series string"),
    ("str.tonumber", "string", "series float"),
    ("str.format", "formatString, arg0, …", "series string"),
    ("str.format_time", "time, format, timezone", "series string"),
    ("str.contains", "source, str", "series bool"),
    ("str.length", "string", "series int"),
    ("str.upper", "source", "series string"),
    ("str.lower", "source", "series string"),
    (
        "str.substring",
        "source, begin_pos, end_pos",
        "series string",
    ),
    (
        "str.replace_all",
        "source, target, replacement",
        "series string",
    ),
    ("str.split", "string, separator", "array<string>"),
    (
        "str.replace",
        "source, target, replacement, occurrence",
        "series string",
    ),
    ("str.pos", "source, str", "series int"),
    ("max_bars_back", "var, num", ""),
    (
        "ticker.new",
        "prefix, ticker, session, adjustment, backadjustment, settlement_as_close",
        "simple string",
    ),
    ("ticker.standard", "symbol", "simple string"),
    (
        "ticker.modify",
        "tickerid, session, adjustment, backadjustment, settlement_as_close",
        "simple string",
    ),
    ("ticker.inherit", "from_tickerid, symbol", "simple string"),
    ("log.info", "formatString, arg0, …", ""),
    ("log.warning", "formatString, arg0, …", ""),
    ("log.error", "formatString, arg0, …", ""),
    (
        "request.currency_rate",
        "from, to, ignore_invalid_currency",
        "series float",
    ),
    (
        "request.footprint",
        "ticks_per_row, va_percent, imbalance_percent",
        "series footprint",
    ),
    ("footprint.buy_volume", "id", "series float"),
    ("footprint.sell_volume", "id", "series float"),
    ("footprint.total_volume", "id", "series float"),
    ("footprint.delta", "id", "series float"),
    ("footprint.poc", "id", "volume_row"),
    ("footprint.vah", "id", "volume_row"),
    ("footprint.val", "id", "volume_row"),
    ("footprint.rows", "id", "array<volume_row>"),
    ("footprint.get_row_by_price", "id, price", "volume_row"),
    ("volume_row.up_price", "id", "series float"),
    ("volume_row.down_price", "id", "series float"),
    ("volume_row.buy_volume", "id", "series float"),
    ("volume_row.sell_volume", "id", "series float"),
    ("volume_row.total_volume", "id", "series float"),
    ("volume_row.delta", "id", "series float"),
    ("volume_row.has_buy_imbalance", "id", "series bool"),
    ("volume_row.has_sell_imbalance", "id", "series bool"),
    ("color.new", "color, transp", "series color"),
    ("color.rgb", "red, green, blue, transp", "series color"),
    (
        "color.from_gradient",
        "value, bottom_value, top_value, bottom_color, top_color",
        "series color",
    ),
    ("color.r", "color", "series float"),
    ("color.g", "color", "series float"),
    ("color.b", "color", "series float"),
    ("color.t", "color", "series float"),
    ("timeframe.in_seconds", "timeframe", "series int"),
    ("timeframe.change", "timeframe", "series bool"),
    ("timeframe.from_seconds", "seconds", "series string"),
    (
        "request.security",
        "symbol, timeframe, expression, gaps, lookahead, ignore_invalid_symbol, currency, calc_bars_count",
        "series",
    ),
    (
        "strategy.entry",
        "id, direction, qty, limit, stop, oca_name, oca_type, comment, alert_message, disable_alert",
        "",
    ),
    (
        "strategy.close",
        "id, comment, qty, qty_percent, alert_message, immediately, disable_alert",
        "",
    ),
    (
        "strategy.exit",
        "id, from_entry, qty, qty_percent, profit, limit, loss, stop, trail_price, trail_points, trail_offset, oca_name, comment, comment_profit, comment_loss, comment_trailing, alert_message, alert_profit, alert_loss, alert_trailing, disable_alert",
        "",
    ),
    ("runtime.error", "message", ""),
    ("bool", "x", "const bool"),
    ("dayofmonth", "time, timezone", "series int"),
    ("dayofweek", "time, timezone", "series int"),
    ("float", "x", "const float"),
    ("hour", "time, timezone", "series int"),
    (
        "input",
        "defval, title, tooltip, inline, group, display, active",
        "input color",
    ),
    ("int", "x", "const int"),
    ("library", "title, overlay, dynamic_requests", ""),
    ("minute", "time, timezone", "series int"),
    ("month", "time, timezone", "series int"),
    ("second", "time, timezone", "series int"),
    ("string", "x", "const string"),
    (
        "timestamp",
        "year, month, day, hour, minute, second",
        "series int",
    ),
    ("weekofyear", "time, timezone", "series int"),
    ("year", "time, timezone", "series int"),
    ("color", "x", "const color"),
    ("box", "x", "series box"),
    ("label", "x", "series label"),
    ("line", "x", "series line"),
    ("table", "x", "series table"),
    ("math.acos", "angle", "const float"),
    ("math.asin", "angle", "const float"),
    ("math.atan", "angle", "const float"),
    ("math.cos", "angle", "const float"),
    ("math.log10", "number", "const float"),
    ("math.random", "min, max, seed", "series float"),
    ("math.round_to_mintick", "number", "simple float"),
    ("math.sign", "number", "const float"),
    ("math.sin", "angle", "const float"),
    ("math.tan", "angle", "const float"),
    ("math.todegrees", "radians", "series float"),
    ("math.toradians", "degrees", "series float"),
    (
        "request.security_lower_tf",
        "symbol, timeframe, expression, ignore_invalid_symbol, currency, ignore_invalid_timeframe, calc_bars_count",
        "array<type>",
    ),
    ("str.endswith", "source, str", "const bool"),
    ("str.match", "source, regex", "simple string"),
    ("str.repeat", "source, repeat, separator", "const string"),
    ("str.startswith", "source, str", "const bool"),
    ("str.trim", "source", "const string"),
    ("strategy.cancel", "id", ""),
    (
        "strategy.close_all",
        "comment, alert_message, immediately, disable_alert",
        "",
    ),
    ("strategy.default_entry_qty", "fill_price", "series float"),
    (
        "strategy.order",
        "id, direction, qty, limit, stop, oca_name, oca_type, comment, alert_message, disable_alert",
        "",
    ),
    ("strategy.risk.allow_entry_in", "value", ""),
    (
        "strategy.risk.max_cons_loss_days",
        "count, alert_message",
        "",
    ),
    (
        "strategy.risk.max_drawdown",
        "value, type, alert_message",
        "",
    ),
    (
        "strategy.risk.max_intraday_filled_orders",
        "count, alert_message",
        "",
    ),
    (
        "strategy.risk.max_intraday_loss",
        "value, type, alert_message",
        "",
    ),
    ("strategy.risk.max_position_size", "contracts", ""),
    ("syminfo.prefix", "symbol", "simple string"),
    ("syminfo.ticker", "symbol", "simple string"),
    ("ta.cmo", "series, length", "series float"),
    ("ta.dev", "source, length", "series float"),
    ("ta.highestbars", "source, length", "series int"),
    ("ta.lowestbars", "source, length", "series int"),
    ("ta.max", "source", "series float"),
    ("ta.min", "source", "series float"),
    ("ta.percentrank", "source, length", "series float"),
    ("ta.range", "source, length", "series int"),
    ("ta.swma", "source", "series float"),
    ("ticker.heikinashi", "symbol", "simple string"),
    ("ticker.kagi", "symbol, reversal", "simple string"),
    (
        "ticker.linebreak",
        "symbol, number_of_lines",
        "simple string",
    ),
    (
        "ticker.pointfigure",
        "symbol, source, style, param, reversal",
        "simple string",
    ),
    (
        "ticker.renko",
        "symbol, style, param, request_wicks, source",
        "simple string",
    ),
    (
        "time",
        "timeframe, session, bars_back, timeframe_bars_back",
        "series int",
    ),
    (
        "time_close",
        "timeframe, session, bars_back, timeframe_bars_back",
        "series int",
    ),
    (
        "strategy.closedtrades.commission",
        "trade_num",
        "series float",
    ),
    (
        "strategy.closedtrades.entry_bar_index",
        "trade_num",
        "series int",
    ),
    (
        "strategy.closedtrades.entry_comment",
        "trade_num",
        "series string",
    ),
    (
        "strategy.closedtrades.entry_id",
        "trade_num",
        "series string",
    ),
    (
        "strategy.closedtrades.entry_price",
        "trade_num",
        "series float",
    ),
    (
        "strategy.closedtrades.entry_time",
        "trade_num",
        "series int",
    ),
    (
        "strategy.closedtrades.exit_bar_index",
        "trade_num",
        "series int",
    ),
    (
        "strategy.closedtrades.exit_comment",
        "trade_num",
        "series string",
    ),
    (
        "strategy.closedtrades.exit_id",
        "trade_num",
        "series string",
    ),
    (
        "strategy.closedtrades.exit_price",
        "trade_num",
        "series float",
    ),
    ("strategy.closedtrades.exit_time", "trade_num", "series int"),
    (
        "strategy.closedtrades.max_drawdown",
        "trade_num",
        "series float",
    ),
    (
        "strategy.closedtrades.max_drawdown_percent",
        "trade_num",
        "series float",
    ),
    (
        "strategy.closedtrades.max_runup",
        "trade_num",
        "series float",
    ),
    (
        "strategy.closedtrades.max_runup_percent",
        "trade_num",
        "series float",
    ),
    ("strategy.closedtrades.profit", "trade_num", "series float"),
    (
        "strategy.closedtrades.profit_percent",
        "trade_num",
        "series float",
    ),
    ("strategy.closedtrades.size", "trade_num", "series float"),
    (
        "strategy.opentrades.commission",
        "trade_num",
        "series float",
    ),
    (
        "strategy.opentrades.entry_bar_index",
        "trade_num",
        "series int",
    ),
    (
        "strategy.opentrades.entry_comment",
        "trade_num",
        "series string",
    ),
    ("strategy.opentrades.entry_id", "trade_num", "series string"),
    (
        "strategy.opentrades.entry_price",
        "trade_num",
        "series float",
    ),
    ("strategy.opentrades.entry_time", "trade_num", "series int"),
    (
        "strategy.opentrades.max_drawdown",
        "trade_num",
        "series float",
    ),
    (
        "strategy.opentrades.max_drawdown_percent",
        "trade_num",
        "series float",
    ),
    ("strategy.opentrades.max_runup", "trade_num", "series float"),
    (
        "strategy.opentrades.max_runup_percent",
        "trade_num",
        "series float",
    ),
    ("strategy.opentrades.profit", "trade_num", "series float"),
    (
        "strategy.opentrades.profit_percent",
        "trade_num",
        "series float",
    ),
    ("strategy.opentrades.size", "trade_num", "series float"),
    ("array.from", "arg0, arg1, …", "array<type>"),
    ("array.new", "size, initial_value", "array<type>"),
];

/// Rows like those of [`SIGNATURES`] for functions the editor does not offer: the engine takes the
/// call but has nothing to answer it with.
const UNOFFERED: &[(&str, &str, &str)] = &[
    ("linefill", "x", "series linefill"),
    (
        "request.dividends",
        "ticker, field, gaps, lookahead, ignore_invalid_symbol, currency",
        "series float",
    ),
    (
        "request.earnings",
        "ticker, field, gaps, lookahead, ignore_invalid_symbol, currency",
        "series float",
    ),
    (
        "request.economic",
        "country_code, field, gaps, ignore_invalid_symbol",
        "series float",
    ),
    (
        "request.financial",
        "symbol, financial_id, period, gaps, ignore_invalid_symbol, currency",
        "series float",
    ),
    (
        "request.quandl",
        "ticker, gaps, index, ignore_invalid_symbol",
        "series float",
    ),
    (
        "request.seed",
        "source, symbol, expression, ignore_invalid_symbol, calc_bars_count",
        "series <type>",
    ),
    (
        "request.splits",
        "ticker, field, gaps, lookahead, ignore_invalid_symbol",
        "series float",
    ),
    ("strategy.convert_to_account", "value", "series float"),
    ("strategy.convert_to_symbol", "value", "series float"),
];

/// The names in the table, for the editor's check that each one is offered.
#[cfg(any(test, feature = "test-support"))]
pub fn tabled_names() -> impl Iterator<Item = &'static str> {
    SIGNATURES.iter().map(|(name, _, _)| *name)
}

/// The parameter names of `name` in Pine's order, or None for a function without a list.
pub fn parameters(name: &str) -> Option<Vec<&'static str>> {
    if let Some((_, parameters, _)) = SIGNATURES
        .iter()
        .chain(UNOFFERED)
        .find(|(n, _, _)| *n == name)
    {
        return Some(parameters.split(", ").collect());
    }
    if let Some(parameters) = call::parameters(name) {
        return Some(parameters.to_vec());
    }
    let collection = if array::handles(name) {
        array::parameters(name)
    } else if map::handles(name) {
        map::parameters(name)
    } else if matrix::handles(name) {
        matrix::parameters(name)
    } else {
        drawings::parameters(name)
    };
    (!collection.is_empty()).then(|| collection.to_vec())
}

/// The names a function takes beyond the list above: those of its other forms (`label.new()` also
/// takes a `chart.point`, `timestamp()` a date string) and those TradingView's compiler accepts
/// though its reference does not list them.
const OTHER_FORMS: &[(&str, &str)] = &[
    ("box.new", "top_left, bottom_right"),
    (
        "fill",
        "hline1, hline2, top_value, bottom_value, top_color, bottom_color",
    ),
    ("indicator", "symbol"),
    ("input.float", "options"),
    ("input.int", "options"),
    ("label.new", "point"),
    ("line.new", "first_point, second_point"),
    ("log.error", "message"),
    ("log.info", "message"),
    ("log.warning", "message"),
    ("strategy", "alert_message"),
    ("ticker.kagi", "param, style"),
    ("time", "timezone"),
    ("time_close", "timezone"),
    ("timestamp", "dateString, timezone"),
];

/// Every name an argument of `name` may be given, over all of its forms, or None for a function
/// without a list. Held against TradingView's reference by `lists_match_tradingview`.
pub fn accepted(name: &str) -> Option<Vec<&'static str>> {
    let mut names = parameters(name)?;
    if let Some((_, others)) = OTHER_FORMS.iter().find(|(n, _)| *n == name) {
        names.extend(others.split(", "));
    }
    Some(names)
}

/// What `name` returns, as the editor writes it; empty for a function that returns nothing or has
/// no description of its result.
pub fn returns(name: &str) -> &'static str {
    if let Some((_, _, returns)) = SIGNATURES.iter().find(|(n, _, _)| *n == name) {
        return returns;
    }
    if call::parameters(name).is_some() {
        return if name == "ta.kc" {
            "[series float, series float, series float]"
        } else {
            "series float"
        };
    }
    drawing_returns(name)
}

fn drawing_returns(name: &str) -> &'static str {
    match name {
        "chart.point"
        | "chart.point.new"
        | "chart.point.from_index"
        | "chart.point.from_time"
        | "chart.point.now"
        | "chart.point.copy" => "chart.point",
        "line.new" | "line.copy" | "linefill.get_line1" | "linefill.get_line2" => "series line",
        "label.new" | "label.copy" => "series label",
        "box.new" | "box.copy" => "series box",
        "linefill.new" => "series linefill",
        "polyline.new" => "series polyline",
        "table.new" => "series table",
        "line.get_price" | "line.get_y1" | "line.get_y2" | "label.get_y" | "box.get_top"
        | "box.get_bottom" => "series float",
        "line.get_x1" | "line.get_x2" | "label.get_x" | "box.get_left" | "box.get_right" => {
            "series int"
        }
        "label.get_text" => "series string",
        _ => "",
    }
}

/// The parameters and return type of `name`, for signature help.
pub fn signature_of(name: &str) -> Option<(Vec<String>, &'static str)> {
    let parameters = parameters(name)?;
    Some((
        parameters.iter().map(|p| (*p).to_owned()).collect(),
        returns(name),
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{SIGNATURES, UNOFFERED, accepted};

    /// Each function's parameter lists as TradingView's v6 reference gives them (`a|b` for two
    /// forms), checked against its compiler. The form signature help shows first is written first.
    const TRADINGVIEW: &str = include_str!("tradingview_parameters.txt");

    /// A variadic tail (`…`, `...`, `arg0`) names no parameter of its own.
    fn named<'a>(parameters: impl Iterator<Item = &'a str>) -> BTreeSet<&'a str> {
        parameters
            .filter(|p| !p.is_empty() && !matches!(*p, "…" | "...") && !p.starts_with("arg"))
            .filter(|p| !p.starts_with("number0") && !p.starts_with("number1"))
            .collect()
    }

    #[test]
    fn every_described_function_is_declared() {
        // Pine has these two as functions of a symbol as well; the engine has only the variables.
        let not_run = ["syminfo.prefix", "syminfo.ticker"];
        for (name, _, _) in SIGNATURES.iter().chain(UNOFFERED) {
            let declared = crate::compiler::registry::is_callable(name);
            assert_eq!(declared, !not_run.contains(name), "{name}");
        }
    }

    #[test]
    fn lists_match_tradingview() {
        let mut wrong = Vec::new();
        for line in TRADINGVIEW.lines() {
            let (name, forms) = line.split_once(':').unwrap();
            let name = name.split('<').next().unwrap();
            // Pine Screener only; the engine has none of them.
            if name.starts_with("tile.") {
                continue;
            }
            let mut theirs = named(forms.split(['|', ',']));
            // The compiler takes these two; the reference lists neither.
            match name {
                "indicator" => theirs.insert("symbol"),
                "strategy" => theirs.insert("alert_message"),
                _ => false,
            };
            let ours = named(accepted(name).unwrap_or_default().into_iter());
            if theirs != ours {
                let missing: Vec<_> = theirs.difference(&ours).collect();
                let extra: Vec<_> = ours.difference(&theirs).collect();
                wrong.push(format!(
                    "{name} missing={missing:?} extra={extra:?} :: {forms}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
