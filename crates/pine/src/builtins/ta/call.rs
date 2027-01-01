//! Call-site wiring for the `ta.*` functions in [`builtins::ta::extra`](super::extra): binds the Pine
//! parameters, finds the call site's state and hands both to the pure implementation.

use super::extra;
use crate::builtins::array::{Bound, new_array};
use crate::builtins::market_values;
use crate::builtins::table::TaExtra;
use crate::runtime::call_routes::BuiltinCall;
use crate::runtime::session::Session;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::{Diagnostic, DiagnosticCategory};

fn number(bound: &Bound, name: &str, default: f64) -> f64 {
    bound
        .get(name)
        .and_then(RuntimeValue::number)
        .unwrap_or(default)
}

fn length(bound: &Bound, name: &str) -> i64 {
    bound
        .get(name)
        .and_then(RuntimeValue::int_value)
        .unwrap_or(0)
}

/// The parameters of the `ta.*` functions in [`builtins::ta::extra`], in Pine's order; None for any other name.
pub fn parameters(name: &str) -> Option<&'static [&'static str]> {
    let (_, function) = TaExtra::ALL.iter().find(|(known, _)| *known == name)?;
    Some(function.parameters())
}

impl TaExtra {
    fn parameters(self) -> &'static [&'static str] {
        match self {
            Self::Alma => &["series", "length", "offset", "sigma", "floor"],
            Self::Cog | Self::Mode | Self::Vwma | Self::Rci => &["source", "length"],
            Self::PercentileNearestRank | Self::PercentileLinearInterpolation => {
                &["source", "length", "percentage"]
            }
            Self::ValueWhen => &["condition", "source", "occurrence"],
            Self::Mfi => &["series", "length"],
            Self::Stoch => &["source", "high", "low", "length"],
            Self::Wpr => &["length"],
            Self::Keltner | Self::KeltnerWidth => &["series", "length", "mult", "useTrueRange"],
            Self::BollingerWidth => &["series", "length", "mult"],
            Self::Tsi => &["source", "short_length", "long_length"],
            Self::PivotPointLevels => &["type", "anchor", "developing"],
        }
    }
}

impl Session {
    /// `ta.alma`, `ta.mfi`, `ta.valuewhen`, …
    #[inline(never)]
    pub(crate) fn extra_ta_call(
        &mut self,
        function: TaExtra,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let range = call.range;
        let bound = self.bind_named(call.arguments, function.parameters(), context)?;
        let na = RuntimeValue::Na;
        let source = |key: &str| bound.get(key).unwrap_or(&na).clone();
        let bar = context.bar.clone();
        let previous_close = market_values::previous_close(&self.working);
        let state = self.ta_site(call, context);
        let value = match function {
            TaExtra::Alma => extra::alma(
                &source("series"),
                length(&bound, "length"),
                number(&bound, "offset", 0.85),
                number(&bound, "sigma", 6.0),
                bound
                    .get("floor")
                    .and_then(RuntimeValue::bool)
                    .unwrap_or(false),
                state,
            ),
            TaExtra::Cog => extra::cog(&source("source"), length(&bound, "length"), state),
            TaExtra::Mode => extra::mode(&source("source"), length(&bound, "length"), state),
            TaExtra::PercentileNearestRank | TaExtra::PercentileLinearInterpolation => {
                extra::percentile(
                    &source("source"),
                    length(&bound, "length"),
                    number(&bound, "percentage", f64::NAN),
                    function == TaExtra::PercentileLinearInterpolation,
                    state,
                )
            }
            TaExtra::ValueWhen => extra::valuewhen(
                &source("condition"),
                &source("source"),
                length(&bound, "occurrence"),
                state,
            ),
            TaExtra::Mfi => extra::mfi(&source("series"), length(&bound, "length"), &bar, state),
            TaExtra::Vwma => extra::vwma(&source("source"), length(&bound, "length"), &bar, state),
            TaExtra::Stoch => extra::stoch(
                &source("source"),
                &source("high"),
                &source("low"),
                length(&bound, "length"),
                state,
            ),
            TaExtra::Wpr => extra::wpr(length(&bound, "length"), &bar, state),
            TaExtra::Keltner => {
                let (basis, upper, lower) = extra::keltner(
                    &source("series"),
                    length(&bound, "length"),
                    number(&bound, "mult", f64::NAN),
                    bound
                        .get("useTrueRange")
                        .and_then(RuntimeValue::bool)
                        .unwrap_or(true),
                    &bar,
                    previous_close,
                    state,
                );
                let float =
                    |value: Option<f64>| value.map_or(RuntimeValue::Na, RuntimeValue::Float);
                RuntimeValue::Tuple(vec![float(basis), float(upper), float(lower)])
            }
            TaExtra::KeltnerWidth => extra::keltner_width(
                &source("series"),
                length(&bound, "length"),
                number(&bound, "mult", f64::NAN),
                bound
                    .get("useTrueRange")
                    .and_then(RuntimeValue::bool)
                    .unwrap_or(true),
                &bar,
                previous_close,
                state,
            ),
            TaExtra::BollingerWidth => extra::bollinger_width(
                &source("series"),
                length(&bound, "length"),
                number(&bound, "mult", 2.0),
                state,
            ),
            TaExtra::Rci => extra::rci(&source("source"), length(&bound, "length"), state),
            TaExtra::PivotPointLevels => {
                let kind = bound
                    .get("type")
                    .and_then(RuntimeValue::text_value)
                    .unwrap_or("");
                let flag = |key: &str| bound.get(key).and_then(RuntimeValue::bool).unwrap_or(false);
                if kind == "Woodie" && flag("developing") {
                    // Woodie's pivot weighs the open of the period that follows, which a running
                    // period does not have yet. TradingView stops the script (RE10128).
                    return Err(Diagnostic::error(
                        "PINE4035",
                        DiagnosticCategory::Runtime,
                        "ta.pivot_point_levels: the Woodie type cannot be used with developing = true (TradingView runtime error RE10128).",
                        range,
                    ));
                }
                let levels = extra::pivot_point_levels(
                    kind,
                    flag("anchor"),
                    flag("developing"),
                    &bar,
                    previous_close,
                    state,
                );
                let Some(levels) = levels else {
                    return Err(Diagnostic::error(
                        "PINE4035",
                        DiagnosticCategory::Runtime,
                        format!(
                            "ta.pivot_point_levels: the type must be one of {}, not '{kind}'.",
                            extra::PIVOT_TYPES.join(", ")
                        ),
                        range,
                    ));
                };
                let values = levels
                    .iter()
                    .map(|level| level.map_or(RuntimeValue::Na, RuntimeValue::Float))
                    .collect();
                new_array(&mut self.working, values)
            }
            TaExtra::Tsi => extra::tsi(
                &source("source"),
                length(&bound, "short_length"),
                length(&bound, "long_length"),
                state,
            ),
        };
        Ok(value)
    }

    /// The state of the `ta.*` call site `key`, told which bar of its series is running.
    pub(crate) fn ta_state(&mut self, key: usize) -> &mut super::State {
        let bar = usize::try_from(self.working.bar_index).unwrap_or(0);
        let state = self.working.ta_states.entry(key).or_default();
        state.bar = bar;
        state
    }

    /// `ta.obv`, `ta.accdist`, `ta.vwap`, … read as variables. None when `name` is not one of them.
    pub(crate) fn cumulative_variable(
        &mut self,
        name: &str,
        context: &RuntimeContext,
    ) -> Option<RuntimeValue> {
        let (slot, variable) = extra::VARIABLES
            .iter()
            .enumerate()
            .find(|(_, candidate)| candidate.name == name)?;
        let key = usize::MAX - slot;
        // The state leaves the map while it reads the committed history out of `working`.
        let mut state = self.working.ta_states.remove(&key).unwrap_or_default();
        let grid = self.request_grid.unwrap_or(self.symbol.grid);
        let value = extra::cumulative(variable, &context.bar, grid, &self.working, &mut state);
        self.working.ta_states.insert(key, state);
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cumulative_variable_is_listed_once_so_its_state_slot_is_its_own() {
        // The slot is the position in `VARIABLES` (`cumulative_variable`): a name listed twice
        // would still read, but two reads of it would no longer share one state.
        for (position, variable) in extra::VARIABLES.iter().enumerate() {
            assert_eq!(
                extra::VARIABLES
                    .iter()
                    .position(|other| other.name == variable.name),
                Some(position),
                "{} is listed twice",
                variable.name
            );
        }
    }
}
