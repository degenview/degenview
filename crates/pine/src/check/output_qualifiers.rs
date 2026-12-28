//! The qualifier TradingView asks of each argument of the functions that make a script's outputs.
//!
//! Measured on TradingView (2026-12-28) by giving every parameter a `series` value and reading the
//! qualifier its compile error names, and each refused one a `simple` value to confirm it. A
//! parameter that is not listed takes `series`: the values drawn, the colours (but for `hline()`'s)
//! and a gradient fill's two values.

use crate::syntax::ast::Qualifier;

/// The highest qualifier `parameter` of `function` takes, or None where any will do.
pub fn required(function: &str, parameter: &str) -> Option<Qualifier> {
    if !matches!(
        function,
        "plot"
            | "hline"
            | "plotshape"
            | "plotchar"
            | "plotarrow"
            | "plotcandle"
            | "plotbar"
            | "fill"
            | "bgcolor"
            | "barcolor"
            | "alertcondition"
    ) {
        return None;
    }
    match parameter {
        "title" | "text" | "size" | "force_overlay" | "fillgaps" | "message" => {
            Some(Qualifier::Constant)
        }
        "linewidth" | "style" | "linestyle" | "trackprice" | "histbase" | "join" | "editable"
        | "show_last" | "display" | "format" | "precision" | "minheight" | "maxheight"
        | "location" | "char" => Some(Qualifier::Input),
        // A horizontal line stays where and as it is.
        "price" | "color" if function == "hline" => Some(Qualifier::Input),
        "offset" => Some(Qualifier::Simple),
        _ => None,
    }
}
