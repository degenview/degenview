//! Warnings about TradingView features the engine accepts and then ignores, ported from
//! `PineIgnoredFeatureValidator.swift` + `PineIgnoredFeatures.swift`.

use std::collections::HashMap;

use crate::pine::compiler::signatures;
use crate::pine::outputs::drawings;
use crate::pine::outputs::visuals::FillForm;
use crate::pine::syntax::ast::{Argument, Expression, Literal, Statement};
use crate::pine::syntax::traversal::{
    for_each_call_site, for_each_identifier, for_each_string_literal,
};
use crate::pine::{Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourceRange};

/// Arguments, by function. A declaration (`indicator`, `strategy`, `library`) is keyed by its name.
fn ignored_arguments() -> HashMap<&'static str, HashMap<&'static str, &'static str>> {
    let mut table: HashMap<&'static str, HashMap<&'static str, &'static str>> = HashMap::new();
    table.insert("indicator", declaration());
    table.insert("library", declaration());
    let mut strategy = declaration();
    strategy.insert(
        "margin_long",
        "There is no margin model, so no margin call ever closes a position.",
    );
    strategy.insert(
        "margin_short",
        "There is no margin model, so no margin call ever closes a position.",
    );
    strategy.insert(
        "use_bar_magnifier",
        "Orders fill on the chart's own bars; intrabar data does not refine the fills.",
    );
    strategy.insert(
        "backtest_fill_limits_assumption",
        "A limit order fills as soon as price reaches it, with no extra ticks required.",
    );
    strategy.insert(
        "risk_free_rate",
        "The report's risk-adjusted ratios do not use a risk-free rate.",
    );
    strategy.insert(
        "calc_on_order_fills",
        "The script runs once per bar, so an order placed after a fill cannot fill again within that bar.",
    );
    strategy.insert(
        "close_entries_rule",
        "Trades are always closed in the order they were opened (FIFO).",
    );
    table.insert("strategy", strategy);
    table.insert("strategy.entry", entry());
    table.insert("strategy.order", entry());
    table.insert("strategy.exit", exit());
    table.insert("strategy.close", close());
    table.insert("strategy.close_all", close());
    table.insert("plot", plot());
    table.insert("plotarrow", plotarrow());
    for rule in [
        "strategy.risk.max_drawdown",
        "strategy.risk.max_intraday_loss",
        "strategy.risk.max_intraday_filled_orders",
        "strategy.risk.max_cons_loss_days",
    ] {
        table.insert(
            rule,
            HashMap::from([("alert_message", "Order fill alerts are not sent.")]),
        );
    }
    table.insert("hline", hline());
    table.insert("bgcolor", color_series());
    table.insert("barcolor", color_series());
    table.insert("fill", fill());
    table.insert("plotcandle", plotcandle());
    table.insert("box.new", box_new());
    table.insert("label.new", label_new());
    table.insert("table.cell", table_cell());
    table.insert("request.security", request());
    table.insert("request.security_lower_tf", request());
    table.insert("plotshape", marker());
    table.insert("plotchar", marker());
    table
}

fn table_cell() -> HashMap<&'static str, &'static str> {
    HashMap::from([(
        "text_formatting",
        "Cell text is never drawn bold or italic.",
    )])
}

fn declaration() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        (
            "explicit_plot_zorder",
            "Plots and drawings are painted in the app's own order.",
        ),
        (
            "scale",
            "The chart has one value axis, so the scale is not changed.",
        ),
        (
            "calc_bars_count",
            "The script always runs over the whole history.",
        ),
        (
            "timeframe",
            "The script always runs on the chart's own timeframe.",
        ),
        (
            "timeframe_gaps",
            "The script always runs on the chart's own timeframe.",
        ),
    ])
}

fn entry() -> HashMap<&'static str, &'static str> {
    HashMap::from([("alert_message", "Order fill alerts are not sent.")])
}

fn exit() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("alert_message", "Order fill alerts are not sent."),
        ("alert_profit", "Order fill alerts are not sent."),
        ("alert_loss", "Order fill alerts are not sent."),
        ("alert_trailing", "Order fill alerts are not sent."),
        (
            "oca_name",
            "Orders are never grouped; each fills on its own.",
        ),
    ])
}

fn close() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("alert_message", "Order fill alerts are not sent."),
        (
            "immediately",
            "The position closes on the next bar's open, as with any market order.",
        ),
    ])
}

fn plot() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        (
            "offset",
            "Partly. The plot is shifted, but values that land past the last bar are not drawn.",
        ),
        ("trackprice", "No price line is drawn across the chart."),
        ("join", "Isolated points are not connected."),
        ("editable", "Plot settings cannot be edited from the chart."),
        (
            "show_last",
            "The plot is drawn on every bar, not only the last ones.",
        ),
        ("format", "The value is formatted by the chart's own rules."),
        (
            "precision",
            "The value is formatted by the chart's own rules.",
        ),
        ("linestyle", "The line is always solid."),
    ])
}

fn plotarrow() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        (
            "offset",
            "Partly. The arrows are shifted, but those that land past the last bar are not drawn.",
        ),
        ("editable", "Plot settings cannot be edited from the chart."),
        ("format", "The value is formatted by the chart's own rules."),
        (
            "precision",
            "The value is formatted by the chart's own rules.",
        ),
    ])
}

fn hline() -> HashMap<&'static str, &'static str> {
    HashMap::from([("editable", "The line cannot be edited from the chart.")])
}

fn color_series() -> HashMap<&'static str, &'static str> {
    HashMap::from([("editable", "The color cannot be edited from the chart.")])
}

fn fill() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("editable", "The fill cannot be edited from the chart."),
        (
            "show_last",
            "The fill is drawn on every bar, not only the last ones.",
        ),
    ])
}

fn plotcandle() -> HashMap<&'static str, &'static str> {
    HashMap::from([(
        "offset",
        "The candles are not shifted; each is drawn on the bar that produced it.",
    )])
}

fn label_new() -> HashMap<&'static str, &'static str> {
    HashMap::from([(
        "text_formatting",
        "Label text is never drawn bold or italic.",
    )])
}

fn box_new() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("text_wrap", "Box text is never wrapped."),
        (
            "text_formatting",
            "Box text has no bold or italic formatting.",
        ),
    ])
}

fn request() -> HashMap<&'static str, &'static str> {
    HashMap::from([("currency", "Prices are not converted to another currency.")])
}

fn marker() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        (
            "transp",
            "Transparency is not applied; use `color.new(color, transparency)` instead.",
        ),
        ("editable", "The markers cannot be edited from the chart."),
    ])
}

/// Whole functions that do nothing, by name prefix. None today: the risk rules are enforced.
fn function_prefixes() -> [(&'static str, &'static str); 0] {
    []
}

/// Functions the engine accepts but cannot honour: what they return instead, by exact name.
fn stubbed_functions() -> Vec<(&'static str, &'static str)> {
    let feed = "The data feed is not available here, so it always returns `na`.";
    let mut table: Vec<(&'static str, &'static str)> =
        crate::pine::builtins::misc::UNAVAILABLE_FEEDS
            .iter()
            .map(|name| (*name, feed))
            .collect();
    table.retain(|(name, _)| *name != "request.currency_rate");
    table.push((
        "request.currency_rate",
        "Exchange rates are not available here: it returns 1 for the same currency and `na` otherwise.",
    ));
    for name in crate::pine::builtins::misc::UNIMPLEMENTED_FUNCTIONS {
        table.push((name, "It is not implemented, so it always returns `na`."));
    }
    for name in crate::pine::builtins::misc::CURRENCY_CONVERSIONS {
        table.push((
            name,
            "No exchange rates are available: the amount is returned unchanged, which is right only while the account and the symbol share a currency.",
        ));
    }
    table.push((
        "label.set_text_formatting",
        "Label text is never drawn bold or italic.",
    ));
    table.push((
        "table.cell_set_text_formatting",
        "Cell text is never drawn bold or italic.",
    ));
    table.push((
        "ticker.modify",
        "Session and adjustment modifiers are not applied; the symbol is used as given.",
    ));
    table.push((
        "ticker.inherit",
        "Modifiers are not modelled; the new symbol is used as given.",
    ));
    table
}

/// Functions that work, with a limit the script's author should know: what is different, by exact
/// name. The warning reads "only partly supported", as an argument with a limit does.
fn partly_supported_functions() -> [(&'static str, &'static str); 1] {
    [(
        "request.footprint",
        "It is built from 1-minute or longer intrabar candles (no tick data), so it is coarser than \
         TradingView's. It is `na` on charts of 1 minute or less, on price-based charts, and for a bar \
         that would need more than 1000 rows (use a larger `ticks_per_row`).",
    )]
}

/// Argument values that make the engine draw something else, keyed function → argument → constant.
/// None today: every constant the reference lists for these arguments is drawn as it says.
fn ignored_values()
-> HashMap<&'static str, HashMap<&'static str, HashMap<&'static str, &'static str>>> {
    HashMap::new()
}

/// An ignored argument that is written out with the value it has anyway changes nothing, so it is
/// not warned about (`calc_on_order_fills = false` is how many scripts spell the default).
fn states_the_default(function: &str, argument: &str, value: &Expression) -> bool {
    // `scale.none` is honoured: the chart gives the script a hidden scale of its own.
    if argument == "scale" {
        return matches!(value, Expression::Identifier(name, _) if name == "scale.none");
    }
    let Expression::Literal(literal, _) = value else {
        return false;
    };
    match (function, argument, literal) {
        ("strategy", "calc_on_order_fills", Literal::Bool(false)) => true,
        ("strategy", "close_entries_rule", Literal::String(rule)) => rule == "FIFO",
        _ => false,
    }
}

/// The parameter each argument of a call to `function` fills, by name or by position. A method-style
/// call (`lbl.set_text(…)`) leaves out the receiver, which fills the first parameter.
fn argument_names<'a>(
    function: &str,
    arguments: &'a [Argument],
    receiver_before: bool,
    fill_form: Option<FillForm>,
) -> Vec<Option<&'a str>> {
    // `fill` has three parameter lists, which the checker told apart by the types it saw.
    let mut parameters = match fill_form {
        Some(form) => form.parameters(),
        None => signatures::parameters(function).unwrap_or_default(),
    };
    // A constructor given `chart.point`s takes their parameter list, not the coordinates'.
    let first_positional = arguments.iter().find(|argument| argument.name.is_none());
    if let Some(Argument {
        value: Expression::Call { name, .. },
        ..
    }) = first_positional
        && name.starts_with("chart.point")
        && let Some(point) = drawings::point_parameters(function)
    {
        parameters = point.to_vec();
    }
    let mut positional = usize::from(receiver_before);
    arguments
        .iter()
        .map(|argument| match argument.name.as_deref() {
            Some(name) => Some(name),
            None => {
                positional += 1;
                parameters.get(positional - 1).copied()
            }
        })
        .collect()
}

/// Warnings for the features of the calls in `statements` that the engine accepts and ignores.
/// `builtin_methods` is what the type checker found the method-style calls to mean, by call site.
pub fn validate(
    statements: &[Statement],
    builtin_methods: &HashMap<usize, String>,
    fill_forms: &HashMap<usize, FillForm>,
) -> Vec<Diagnostic> {
    let own: std::collections::HashSet<&str> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Function { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    let arguments = ignored_arguments();
    let values = ignored_values();
    let prefixes = function_prefixes();
    let stubbed = stubbed_functions();
    let partly = partly_supported_functions();

    let mut diagnostics = Vec::new();
    for_each_call_site(statements, &mut |call| {
        let resolved = builtin_methods.get(&call.site);
        // A method called on an expression is known only by what the checker made of it.
        if own.contains(call.name) || (call.method && resolved.is_none()) {
            return;
        }
        let name = resolved.map_or(call.name, String::as_str);
        let range = call.range;
        if let Some((_, explanation)) = prefixes.iter().find(|(p, _)| name.starts_with(p)) {
            diagnostics.push(warning(
                "PINE7002",
                format!("{name}() is ignored. {explanation}"),
                spanning(call.name, range),
            ));
        }
        if let Some((_, explanation)) = stubbed.iter().find(|(stub, _)| *stub == name) {
            diagnostics.push(warning(
                "PINE7005",
                format!("{name}() is not supported. {explanation}"),
                spanning(call.name, range),
            ));
        }
        if let Some((_, limit)) = partly.iter().find(|(partial, _)| *partial == name) {
            diagnostics.push(warning(
                "PINE7001",
                format!("{name}() is only partly supported. {limit}"),
                spanning(call.name, range),
            ));
        }
        if !arguments.contains_key(name) && !values.contains_key(name) {
            return;
        }
        let fill_form = (name == "fill")
            .then(|| fill_forms.get(&call.site).copied())
            .flatten();
        let names = argument_names(name, call.arguments, resolved.is_some(), fill_form);
        for (argument, argument_name) in call.arguments.iter().zip(names) {
            let Some(argument_name) = argument_name else {
                continue;
            };
            if let Some(explanation) = arguments
                .get(name)
                .and_then(|table| table.get(argument_name))
                .filter(|_| !states_the_default(name, argument_name, &argument.value))
            {
                // An explanation that starts "Partly." belongs to an argument that works with a limit.
                let message = match explanation.strip_prefix("Partly. ") {
                    Some(limit) => {
                        format!("{name}(): `{argument_name}` is only partly supported. {limit}")
                    }
                    None => format!("{name}(): `{argument_name}` is ignored. {explanation}"),
                };
                diagnostics.push(warning(
                    "PINE7001",
                    message,
                    argument.name_range.unwrap_or(argument.value.range()),
                ));
            }
            if let Expression::Identifier(constant, value_range) = &argument.value
                && let Some(explanation) = values
                    .get(name)
                    .and_then(|table| table.get(argument_name))
                    .and_then(|table| table.get(constant.as_str()))
            {
                diagnostics.push(warning(
                    "PINE7004",
                    format!(
                        "{name}(): `{argument_name} = {constant}` is not supported. {explanation}"
                    ),
                    spanning(constant, *value_range),
                ));
            }
        }
    });
    for_each_identifier(statements, &mut |name, range| {
        if (crate::pine::compiler::symbol_catalog::is_unimplemented_variable(name)
            || name == "session.extended")
            && !own.contains(name)
        {
            let message = if name == "session.extended" {
                format!(
                    "`{name}` is only partly supported. Extended hours are not modelled, so the \
                     chart's session is always the regular one."
                )
            } else {
                format!("`{name}` is not supported. It is not modelled here, so it is always `na`.")
            };
            diagnostics.push(warning("PINE7003", message, spanning(name, range)));
        }
    });
    // A name no zone has stops the script at the time function that takes it.
    for_each_string_literal(statements, &mut |text, range| {
        if crate::pine::time::timezone::looks_like_iana(text)
            && crate::pine::time::timezone::resolve(text).is_none()
        {
            diagnostics.push(warning(
                "PINE7007",
                format!(
                    "Time zone '{text}' is not a known time zone: a time function that takes it stops the script. Use an IANA name such as America/New_York or a UTC offset such as UTC-5."
                ),
                range,
            ));
        }
    });
    diagnostics.sort_by_key(|d| d.range.start.offset);
    diagnostics
}

/// The parser records only the first token of a dotted name; the underline should cover all of it.
fn spanning(name: &str, range: SourceRange) -> SourceRange {
    let length = name.encode_utf16().count();
    if range.end.offset - range.start.offset >= length {
        return range;
    }
    let mut end = range.start;
    end.column += length;
    end.offset += length;
    SourceRange::new(range.start, end)
}

pub(in crate::pine) fn warning(code: &str, message: String, range: SourceRange) -> Diagnostic {
    Diagnostic {
        code: code.to_owned(),
        severity: DiagnosticSeverity::Warning,
        category: DiagnosticCategory::Unsupported,
        message,
        range,
    }
}
