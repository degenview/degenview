//! What evaluates a call (the families of builtins, and the variable a method is called on), as
//! methods the interpreter reaches two ways: the long chain in `Session::call` asks each in turn, and
//! a call that `call_binding` gave a `Route` goes straight there. Both run the same code, so a routed call can only be faster,
//! never different.

use super::session::Session;
use super::types::RuntimeContext;
use super::value::RuntimeValue;
use crate::syntax::ast::{Argument, Route};
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};
use crate::{
    builtins::alert, builtins::market_values, builtins::math, builtins::strings, builtins::ta,
    outputs::drawings, outputs::visuals, strategy::builtins,
};

/// Whether the call passed parameter `name`, the `position`th, by name or by position.
fn is_passed(arguments: &[Argument], name: &str, position: usize) -> bool {
    arguments.iter().any(|a| a.name.as_deref() == Some(name))
        || arguments.iter().filter(|a| a.name.is_none()).count() > position
}

impl Session {
    /// Evaluates a call that was routed to `route`. `None` means the family does not take it after
    /// all (only the families that can say so, which are the ones that answer `Option` themselves),
    /// and the caller falls back to the chain.
    pub(crate) fn call_routed(
        &mut self,
        route: Route,
        name: &str,
        arguments: &[Argument],
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Option<RuntimeValue>, Diagnostic> {
        debug_assert_eq!(
            super::call_binding::route_of(name).unwrap_or(Route::Receiver),
            route,
            "{name} is routed to a family that does not own it"
        );
        match route {
            Route::Receiver => self.receiver_call(name, arguments, site, range, context),
            Route::Scalar => self.scalar_call(name, arguments, site, range, context),
            Route::Collection => self.collection_call(name, arguments, range, context),
            Route::Math => self.math_call(name, arguments, site, context).map(Some),
            Route::Strings => self.strings_call(name, arguments, range, context).map(Some),
            Route::TaTable => self.ta_table_call(name, arguments, site, context).map(Some),
            Route::TaExtra => self.extra_ta_call(name, arguments, site, range, context),
            Route::TaInline => self
                .inline_call(name, arguments, site, range, context)
                .map(Some),
            Route::StrategyTrade => self
                .strategy_trade_call(name, arguments, range, context)
                .map(Some),
            Route::Input => self.input_call(name, site, range, context).map(Some),
            Route::Drawings => self
                .drawings_call(name, arguments, range, context)
                .map(Some),
            Route::Visuals => self
                .visuals_call(name, arguments, site, range, context)
                .map(Some),
            Route::Strategy => self
                .strategy_call(name, arguments, range, context)
                .map(Some),
            Route::Alert => self
                .alert_call(name, arguments, site, range, context)
                .map(Some),
        }
    }

    pub(crate) fn math_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        site: usize,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        if name == "math.random" {
            return self.random_call(arguments, site, context);
        }
        let values = self.eval_in_parameter_order(name, arguments, context)?;
        Ok(math::call(name, &values, self.mintick))
    }

    /// `math.random(min, max, seed)`, by position or by name: `min` and `max` default to 0 and 1.
    /// Which generator a seed (or none) draws on is in `builtins::random`.
    fn random_call(
        &mut self,
        arguments: &[Argument],
        site: usize,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        const NAMES: [&str; 3] = ["min", "max", "seed"];
        let mut values = [None, None, None];
        let mut position = 0;
        for argument in arguments {
            let slot = match argument.name.as_deref() {
                Some(name) => NAMES.iter().position(|known| *known == name),
                None => {
                    position += 1;
                    Some(position - 1)
                }
            };
            let value = self.eval(&argument.value, context)?;
            if let Some(slot) = slot.filter(|slot| *slot < NAMES.len()) {
                values[slot] = Some(value);
            }
        }
        let [min, max, seed] = values;
        let bound = |value: Option<RuntimeValue>, default: f64| {
            value
                .map_or(Some(default), |value| value.raw_number())
                .filter(|bound| bound.is_finite())
        };
        let (Some(min), Some(max)) = (bound(min, 0.0), bound(max, 1.0)) else {
            return Ok(RuntimeValue::Na);
        };
        // An na seed is seed 0's sequence, a seed of 0 is none.
        let seed = seed.map(|seed| match seed {
            RuntimeValue::Int(seed) => (seed != 0).then_some(seed),
            other => match other.raw_number().filter(|seed| seed.is_finite()) {
                Some(seed) => (seed as i64 != 0).then_some(seed as i64),
                None => Some(0),
            },
        });
        let value = match seed.flatten() {
            Some(seed) => {
                let key = self.site_key(site, context);
                self.working.random.draw(key, seed, min, max)
            }
            None => self.unseeded.draw(min, max),
        };
        Ok(RuntimeValue::Float(value))
    }

    pub(crate) fn strings_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let mut values = self.eval_in_parameter_order(name, arguments, context)?;
        if name == "str.format" {
            values = self.arrays_as_text(values);
        }
        strings::call(name, &values, range)
    }

    /// The `ta.*` functions `ta::evaluate` computes from one source and a length.
    pub(crate) fn ta_table_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        site: usize,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let default_source = match name {
            "ta.highest" | "ta.highestbars" => Some("high"),
            "ta.lowest" | "ta.lowestbars" => Some("low"),
            _ => None,
        };
        let uses_default_source = default_source.is_some()
            && arguments.len() == 1
            && !arguments
                .iter()
                .any(|argument| argument.name.as_deref() == Some("source"));
        let (source, second) = if uses_default_source {
            (
                self.market(default_source.unwrap_or_default(), context)
                    .unwrap_or(RuntimeValue::Na),
                self.arg_value(arguments, 0, Some("length"), context)?,
            )
        } else {
            (
                self.arg_value(arguments, 0, Some("source"), context)?,
                self.arg_value(arguments, 1, Some("length"), context)?,
            )
        };
        let length = second.int_value().unwrap_or(0);
        let key = self.site_key(site, context);
        let state = self.ta_state(key);
        Ok(ta::evaluate(name, &source, &second, length, state))
    }

    pub(crate) fn drawings_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let args = self.eval_args(arguments, context)?;
        drawings::call(
            name,
            &args,
            &mut self.working,
            context,
            &self.drawing_limits,
            range,
        )
    }

    pub(crate) fn visuals_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let args = self.eval_args(arguments, context)?;
        let key = self.site_key(site, context);
        visuals::call(name, &args, key, &mut self.working, range)
    }

    pub(crate) fn strategy_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let args = self.eval_args(arguments, context)?;
        let is_strategy =
            self.program.declaration.script_type == crate::compiler::program::ScriptType::Strategy;
        builtins::call(name, &args, &mut self.working, is_strategy, range)
    }

    pub(crate) fn alert_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        // A request evaluates another series, and the chart's own run is what fires alerts: an event
        // from a slice or a function the expression calls would repeat the chart's and use up its
        // once-per-bar ledger.
        if self.security_depth > 0 {
            return Ok(RuntimeValue::Void);
        }
        let args = self.eval_args(arguments, context)?;
        let key = self.site_key(site, context);
        if let Some(event) = alert::call(
            name,
            &args,
            alert::CallOrigin {
                site: key,
                range,
                from_library: context.scope.is_some(),
            },
            &mut self.working,
            &context.flags,
            &mut self.once_per_bar_ledger,
            &self.symbol,
            self.mintick,
            self.bar_seconds,
            &context.bar,
            context.time,
        )? {
            self.emit(event);
        }
        Ok(RuntimeValue::Void)
    }

    /// The declaration and input builtins are no-ops here (their values are read at compile time).
    pub(crate) fn input_call(
        &mut self,
        name: &str,
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        match name {
            "indicator" | "strategy" | "library" => Ok(RuntimeValue::Na),
            _ => self.input_value(site, range, context),
        }
    }

    pub(crate) fn strategy_trade_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let number = self.arg_value(arguments, 0, Some("trade_num"), context)?;
        builtins::trade_property(
            name,
            number.int_value(),
            &self.working.broker,
            context.bar.close,
        )
        .ok_or_else(|| {
            Diagnostic::error(
                "PINE4007",
                DiagnosticCategory::Runtime,
                format!(
                    "Unknown or unsupported function '{}'.",
                    crate::syntax::rename::display_text(name)
                ),
                range,
            )
        })
    }

    /// The functions `call_binding::INLINE` lists: computed here rather than in a table of their own.
    pub(crate) fn inline_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        if name == "ta.macd" {
            let bound = self.bind_named(
                arguments,
                &["source", "fastlen", "slowlen", "siglen"],
                context,
            )?;
            let source = bound.get("source").cloned().unwrap_or(RuntimeValue::Na);
            let [fast, slow, signal] = ta::MACD_DEFAULTS;
            let length = |parameter: &str, default: i64| {
                bound
                    .get(parameter)
                    .and_then(RuntimeValue::int_value)
                    .unwrap_or(default)
            };
            let (fast, slow, signal) = (
                length("fastlen", fast),
                length("slowlen", slow),
                length("siglen", signal),
            );
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_macd(&source, fast, slow, signal, state));
        }
        if matches!(name, "ta.stdev" | "ta.variance") {
            let bound = self.bind_named(arguments, &["source", "length", "biased"], context)?;
            let source = bound.get("source").cloned().unwrap_or(RuntimeValue::Na);
            let length = bound
                .get("length")
                .and_then(RuntimeValue::int_value)
                .unwrap_or(0);
            let biased = bound
                .get("biased")
                .and_then(RuntimeValue::bool)
                .unwrap_or(true);
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_dispersion(
                name, &source, length, biased, state,
            ));
        }
        if matches!(name, "ta.sar" | "ta.supertrend") {
            let parameters: &[&'static str] = if name == "ta.sar" {
                &["start", "inc", "max"]
            } else {
                &["factor", "atrPeriod"]
            };
            let bound = self.bind_named(arguments, parameters, context)?;
            let values: Vec<RuntimeValue> = parameters
                .iter()
                .map(|parameter| bound.get(parameter).cloned().unwrap_or(RuntimeValue::Na))
                .collect();
            let previous_close = market_values::previous_close(&self.working);
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_price(
                name,
                &values,
                &context.bar,
                previous_close,
                state,
            ));
        }
        if name == "fixnan" {
            let source = self.arg_value(arguments, 0, Some("source"), context)?;
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_fixnan(&source, state));
        }
        if name == "ta.tr" {
            let handle_na = self
                .arg_value(arguments, 0, Some("handle_na"), context)?
                .bool()
                .unwrap_or(false);
            let range = ta::true_range_checked(
                &context.bar,
                market_values::previous_close(&self.working),
                handle_na,
            );
            return Ok(range.map_or(RuntimeValue::Na, RuntimeValue::Float));
        }
        if name == "runtime.error" {
            let message = self.arg_value(arguments, 0, Some("message"), context)?;
            let text = match message {
                RuntimeValue::String(text) => text,
                _ => "runtime.error()".to_owned(),
            };
            return Err(Diagnostic::error(
                "PINE4030",
                DiagnosticCategory::Runtime,
                text,
                range,
            ));
        }
        if name == "ta.barssince" {
            let condition = self.arg_value(arguments, 0, Some("condition"), context)?;
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_barssince(&condition, state));
        }
        if name == "ta.vwap" {
            let parameters = ["source", "anchor", "stdev_mult"];
            let bound = self.bind_named(arguments, &parameters, context)?;
            // An argument left out binds as `na`, which is not the same as passing one: `source`
            // then is the close and `anchor` the new day.
            let passed = |position| is_passed(arguments, parameters[position], position);
            let price = match bound.get("source").filter(|_| passed(0)) {
                Some(source) => source.number().unwrap_or(f64::NAN),
                None => context.bar.close,
            };
            let anchor =
                passed(1).then(|| bound.get("anchor").and_then(RuntimeValue::bool) == Some(true));
            let multiplier = bound.get("stdev_mult").and_then(RuntimeValue::number);
            let grid = self.request_grid.unwrap_or(self.symbol.grid);
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_vwap(
                price,
                &context.bar,
                grid,
                anchor,
                multiplier,
                state,
            ));
        }
        if name == "ta.dmi" {
            let di = self.arg_value(arguments, 0, Some("diLength"), context)?;
            let smoothing = self.arg_value(arguments, 1, Some("adxSmoothing"), context)?;
            let previous_close = market_values::previous_close(&self.working);
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_dmi(
                state,
                &context.bar,
                previous_close,
                di.int_value().unwrap_or(0),
                smoothing.int_value().unwrap_or(0),
            ));
        }
        if name == "ta.cum" {
            let source = self.arg_value(arguments, 0, Some("source"), context)?;
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_cum(&source, state));
        }
        if name == "ta.correlation" {
            let first = self.arg_value(arguments, 0, Some("source1"), context)?;
            let second = self.arg_value(arguments, 1, Some("source2"), context)?;
            let length = self.arg_value(arguments, 2, Some("length"), context)?;
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_correlation(
                &first,
                &second,
                length.int_value().unwrap_or(0),
                state,
            ));
        }
        if name == "ta.atr" {
            let length = self.arg_value(arguments, 0, Some("length"), context)?;
            let previous_close = market_values::previous_close(&self.working);
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_atr(
                state,
                &context.bar,
                previous_close,
                length.int_value().unwrap_or(14),
            ));
        }
        if name == "ta.bb" {
            let source = self.arg_value(arguments, 0, Some("series"), context)?;
            let length = self.arg_value(arguments, 1, Some("length"), context)?;
            let multiplier = self.arg_value(arguments, 2, Some("mult"), context)?;
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_bb(
                &source,
                length.int_value().unwrap_or(0),
                multiplier.number().unwrap_or(2.0),
                state,
            ));
        }
        if matches!(name, "ta.pivothigh" | "ta.pivotlow") {
            let high = name == "ta.pivothigh";
            // `(source, leftbars, rightbars)`, or `(leftbars, rightbars)` reading the bar's own
            // high or low.
            let positional = arguments.iter().filter(|a| a.name.is_none()).count();
            let (source, left, right) = if positional >= 3
                || arguments
                    .iter()
                    .any(|a| a.name.as_deref() == Some("source"))
            {
                (
                    self.arg_value(arguments, 0, Some("source"), context)?,
                    self.arg_value(arguments, 1, Some("leftbars"), context)?,
                    self.arg_value(arguments, 2, Some("rightbars"), context)?,
                )
            } else {
                let own = if high {
                    context.bar.high
                } else {
                    context.bar.low
                };
                (
                    RuntimeValue::Float(own),
                    self.arg_value(arguments, 0, Some("leftbars"), context)?,
                    self.arg_value(arguments, 1, Some("rightbars"), context)?,
                )
            };
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate_pivot(
                &source,
                left.int_value().unwrap_or(0),
                right.int_value().unwrap_or(0),
                high,
                state,
            ));
        }
        if name == "ta.linreg" {
            let bound = self.bind_named(arguments, &["source", "length", "offset"], context)?;
            let source = bound.get("source").cloned().unwrap_or(RuntimeValue::Na);
            let length = bound
                .get("length")
                .and_then(RuntimeValue::int_value)
                .unwrap_or(0);
            let offset = bound.get("offset").cloned().unwrap_or(RuntimeValue::Na);
            let key = self.site_key(site, context);
            let state = self.ta_state(key);
            return Ok(ta::evaluate(name, &source, &offset, length, state));
        }
        Err(Diagnostic::error(
            "PINE4007",
            DiagnosticCategory::Runtime,
            format!(
                "Unknown or unsupported function '{}'.",
                crate::syntax::rename::display_text(name)
            ),
            range,
        ))
    }
}

impl Session {
    /// Evaluates the arguments of a math.* or str.* call in Pine's parameter order, so that
    /// arguments given by name (math.pow(exponent = 2, base = 3)) land in the right slot.
    /// Calls written only with positional arguments keep their source order. Arguments are
    /// evaluated in source order either way.
    fn eval_in_parameter_order(
        &mut self,
        name: &str,
        arguments: &[Argument],
        context: &mut RuntimeContext,
    ) -> Result<Vec<RuntimeValue>, Diagnostic> {
        if arguments.iter().all(|argument| argument.name.is_none()) {
            return self.eval_all(arguments, context);
        }
        let Some(parameters) = crate::compiler::signatures::parameters(name) else {
            return self.eval_all(arguments, context);
        };
        // Variadic lists end in an ellipsis, which names no single parameter.
        let parameters: Vec<&str> = parameters
            .into_iter()
            .filter(|parameter| *parameter != "…")
            .collect();
        let mut evaluated = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = self.eval(&argument.value, context)?;
            evaluated.push((argument.name.as_deref(), value));
        }
        let positional: Vec<&RuntimeValue> = evaluated
            .iter()
            .filter(|(name, _)| name.is_none())
            .map(|(_, value)| value)
            .collect();
        let mut ordered = Vec::with_capacity(evaluated.len().max(parameters.len()));
        for (index, parameter) in parameters.iter().enumerate() {
            let value = evaluated
                .iter()
                .find(|(name, _)| *name == Some(*parameter))
                .map(|(_, value)| value)
                .or_else(|| positional.get(index).copied());
            ordered.push(value.cloned().unwrap_or(RuntimeValue::Na));
        }
        // Extra positional arguments of a variadic function (math.max, str.format, ...).
        ordered.extend(
            positional
                .iter()
                .skip(parameters.len())
                .map(|value| (*value).clone()),
        );
        Ok(ordered)
    }
}
