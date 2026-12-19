//! The names and parameters a version does not have: what compiles in one and is "undeclared" or
//! "no such argument" in the other. Read off TradingView's v5 and v6 reference manuals
//! (2026-12-10); everything not listed is in both.
//!
//! TradingView adds new features to v6 only, so a name added to the runtime from now on belongs in
//! [`SINCE_V6`] unless the v5 reference has it too.

use super::LanguageVersion;

/// Functions, variables, constants and types that v5 does not have. A name ending in `.` stands for
/// everything in that namespace.
pub const SINCE_V6: &[&str] = &[
    "aggressor.",
    "aggressor_side",
    "ask",
    "bid",
    "box.set_text_formatting",
    "box.set_xloc",
    "currency.AED",
    "currency.ARS",
    "currency.BDT",
    "currency.BHD",
    "currency.BRL",
    "currency.CLP",
    "currency.CNY",
    "currency.COP",
    "currency.CZK",
    "currency.DKK",
    "currency.EGP",
    "currency.HUF",
    "currency.IDR",
    "currency.ILS",
    "currency.ISK",
    "currency.KES",
    "currency.KWD",
    "currency.LKR",
    "currency.MAD",
    "currency.MXN",
    "currency.NGN",
    "currency.PEN",
    "currency.PHP",
    "currency.PKR",
    "currency.PLN",
    "currency.QAR",
    "currency.RON",
    "currency.RSD",
    "currency.SAR",
    "currency.THB",
    "currency.TND",
    "currency.TWD",
    "currency.VES",
    "currency.VND",
    "display.pine_screener",
    "footprint.",
    "label.set_text_formatting",
    "plot.linestyle_dashed",
    "plot.linestyle_dotted",
    "plot.linestyle_solid",
    "request.footprint",
    "runtime.calculation.",
    "strategy.closedtrades.first_index",
    "syminfo.current_contract",
    "syminfo.isin",
    "syminfo.main_tickerid",
    "syminfo.mincontract",
    "ta.rci",
    "table.cell_set_text_formatting",
    "text.format_bold",
    "text.format_italic",
    "text.format_none",
    "timeframe.main_period",
    "volume_row.",
];

/// A parameter only some version has.
#[derive(Debug)]
pub struct Parameter {
    pub functions: &'static [&'static str],
    pub name: &'static str,
}

const INPUTS: &[&str] = &[
    "input",
    "input.bool",
    "input.color",
    "input.enum",
    "input.float",
    "input.int",
    "input.price",
    "input.session",
    "input.source",
    "input.string",
    "input.symbol",
    "input.text_area",
    "input.time",
    "input.timeframe",
];

/// Parameters v5 does not have.
pub const PARAMETERS_SINCE_V6: &[Parameter] = &[
    Parameter {
        functions: &[
            "array.binary_search",
            "array.binary_search_leftmost",
            "array.binary_search_rightmost",
            "array.sort",
            "array.sort_indices",
            "matrix.sort",
        ],
        name: "sort_field",
    },
    Parameter {
        functions: INPUTS,
        name: "active",
    },
    Parameter {
        functions: &["plot"],
        name: "linestyle",
    },
    Parameter {
        functions: &["strategy"],
        name: "calc_on_every_history_tick",
    },
    Parameter {
        functions: &["box.new", "label.new", "table.cell"],
        name: "text_formatting",
    },
    Parameter {
        functions: &["time", "time_close"],
        name: "timeframe_bars_back",
    },
];

/// Deprecated parameters v5 still takes and v6 removed.
pub const PARAMETERS_REMOVED_IN_V6: &[Parameter] = &[
    Parameter {
        functions: &[
            "strategy.cancel",
            "strategy.cancel_all",
            "strategy.close",
            "strategy.close_all",
            "strategy.entry",
            "strategy.exit",
            "strategy.order",
        ],
        name: "when",
    },
    Parameter {
        functions: &[
            "bgcolor",
            "fill",
            "plot",
            "plotarrow",
            "plotchar",
            "plotshape",
        ],
        name: "transp",
    },
];

/// Whether `version` has the function, variable, constant or type `name`.
pub fn has_name(version: LanguageVersion, name: &str) -> bool {
    version >= LanguageVersion::V6
        || !SINCE_V6.iter().any(|since| {
            if since.ends_with('.') {
                name.starts_with(since)
            } else {
                name == *since
            }
        })
}

fn lists(parameters: &[Parameter], function: &str, parameter: &str) -> bool {
    parameters
        .iter()
        .any(|entry| entry.name == parameter && entry.functions.contains(&function))
}

/// Whether `function` takes `parameter` in `version`, as far as the versions differ: a parameter
/// both lack is not judged here.
pub fn has_parameter(version: LanguageVersion, function: &str, parameter: &str) -> bool {
    match version {
        LanguageVersion::V5 => !lists(PARAMETERS_SINCE_V6, function, parameter),
        LanguageVersion::V6 => !lists(PARAMETERS_REMOVED_IN_V6, function, parameter),
    }
}

/// Whether `parameter` of `function` is one a newer version removed: v5 takes it with a warning.
pub fn is_deprecated(version: LanguageVersion, function: &str, parameter: &str) -> bool {
    version == LanguageVersion::V5 && lists(PARAMETERS_REMOVED_IN_V6, function, parameter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_names_are_missing_from_v5_only() {
        for name in ["bid", "ta.rci", "footprint.poc", "text.format_bold"] {
            assert!(!has_name(LanguageVersion::V5, name), "{name}");
            assert!(has_name(LanguageVersion::V6, name), "{name}");
        }
        for name in ["close", "ta.sma", "text.align_left", "currency.USD"] {
            assert!(has_name(LanguageVersion::V5, name), "{name}");
        }
    }

    #[test]
    fn removed_parameters_stay_in_v5() {
        assert!(has_parameter(LanguageVersion::V5, "strategy.entry", "when"));
        assert!(!has_parameter(
            LanguageVersion::V6,
            "strategy.entry",
            "when"
        ));
        assert!(is_deprecated(LanguageVersion::V5, "plot", "transp"));
        assert!(!has_parameter(LanguageVersion::V5, "plot", "linestyle"));
        assert!(has_parameter(LanguageVersion::V6, "plot", "linestyle"));
    }
}
