//! What TradingView asks of each argument of the functions that make a script's outputs: the type,
//! and the highest qualifier.
//!
//! Types were measured on TradingView (2026-12-31) by giving every parameter a value of each type.
//! It tells the named choices (`plot.style_*`, `display.*`) apart from text and numbers; this
//! checker types them as strings and ints, so it cannot.
//!
//! Qualifiers were measured on TradingView (2026-12-28) by giving every parameter a `series` value and reading the
//! qualifier its compile error names, and each refused one a `simple` value to confirm it. A
//! parameter that is not listed takes `series`: the values drawn, the colours (but for `hline()`'s)
//! and a gradient fill's two values.

use super::types::Ty;
use crate::ValueType;
use crate::syntax::ast::Qualifier;

/// The type a parameter takes. `na`, and a value of unknown type, fits every one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Takes {
    /// A `float`, which an `int` widens to.
    Number,
    /// What `plotshape()` and `plotchar()` mark: also a condition.
    NumberOrBool,
    Int,
    Bool,
    Color,
    String,
    /// A `plot()` or `hline()` of `fill()`; which of the two goes where is `check_fill`'s.
    Handle,
}

impl Takes {
    pub fn admits(self, ty: &Ty) -> bool {
        // A `time` is an int.
        use ValueType::{Float, Int, Time};
        matches!(
            (self, ty),
            (_, Ty::Any)
                | (Self::Number, Ty::Scalar(Int | Float | Time))
                | (
                    Self::NumberOrBool,
                    Ty::Scalar(Int | Float | Time | ValueType::Bool)
                )
                | (Self::Int, Ty::Scalar(Int | Time))
                | (Self::Bool, Ty::Scalar(ValueType::Bool))
                | (Self::Color, Ty::Scalar(ValueType::Color))
                | (Self::String, Ty::Scalar(ValueType::String))
                | (Self::Handle, Ty::Plot | Ty::Hline)
        )
    }

    pub fn describe(self) -> &'static str {
        match self {
            Self::Number => "a number",
            Self::NumberOrBool => "a number or a bool",
            Self::Int => "an int",
            Self::Bool => "a bool",
            Self::Color => "a color",
            Self::String => "a string",
            Self::Handle => "a plot or an hline",
        }
    }
}

/// The type `parameter` of `function` takes, or None for a parameter or function this does not
/// judge. `alertcondition()`'s message is judged with `alert()`'s.
pub fn takes(function: &str, parameter: &str) -> Option<Takes> {
    if !is_output(function) {
        return None;
    }
    Some(match parameter {
        "series" if matches!(function, "plotshape" | "plotchar") => Takes::NumberOrBool,
        "series" | "open" | "high" | "low" | "close" | "price" | "histbase" | "top_value"
        | "bottom_value" => Takes::Number,
        "linewidth" | "offset" | "show_last" | "precision" | "minheight" | "maxheight"
        // `display.*` are ints to this checker.
        | "display" => Takes::Int,
        "condition" | "editable" | "trackprice" | "join" | "fillgaps" | "force_overlay" => {
            Takes::Bool
        }
        "color" | "textcolor" | "colorup" | "colordown" | "wickcolor" | "bordercolor"
        | "top_color" | "bottom_color" => Takes::Color,
        // `plot.style_*`, `plot.linestyle_*` and `shape.*` are strings to this checker.
        "title" | "text" | "size" | "location" | "char" | "format" | "style" | "linestyle" => {
            Takes::String
        }
        "plot1" | "plot2" | "hline1" | "hline2" => Takes::Handle,
        _ => return None,
    })
}

fn is_output(function: &str) -> bool {
    matches!(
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
    )
}

/// The highest qualifier `parameter` of `function` takes, or None where any will do.
pub fn required(function: &str, parameter: &str) -> Option<Qualifier> {
    if !is_output(function) {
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
