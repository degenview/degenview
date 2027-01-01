//! Runs a builtin call: [`Session::call_routed`] hands it to the handler of its [`Route`]. A call
//! that `call_binding` gave a route comes straight here; `Session::call_by_name` looks the route of
//! any other up (`registry::route_of`), once nothing of the script's has taken the call.
//!
//! The handlers of the families that compute everything from their evaluated arguments are here. The
//! others are next to what they compute: `session::scalar`, `ta::inline`, `ta::call`, `misc`.

use super::session::Session;
use super::types::RuntimeContext;
use super::value::RuntimeValue;
use crate::builtins::table::{Request, Route};
use crate::compiler::registry;
use crate::syntax::ast::Argument;
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};
use crate::{
    builtins::alert, builtins::array, builtins::map, builtins::math, builtins::matrix,
    builtins::strings, builtins::ta, outputs::drawings, outputs::visuals, strategy::builtins,
};

/// A call as the script wrote it: what a handler needs to know besides the bar it runs on.
#[derive(Clone, Copy)]
pub(crate) struct BuiltinCall<'a> {
    pub name: &'a str,
    pub arguments: &'a [Argument],
    /// Keys the state the call keeps from bar to bar (`Session::site_key`).
    pub site: usize,
    pub range: SourceRange,
}

impl Session {
    /// Evaluates a call with the handler of `route`.
    ///
    /// A nested call recurses through here, so the handlers are never inlined (each would add its
    /// locals to the stack every level takes), and each arm hands its result on as it is.
    pub(crate) fn call_routed(
        &mut self,
        route: Route,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        debug_assert_eq!(
            registry::route_of(call.name).unwrap_or(Route::Receiver),
            route,
            "{} is routed to a family that does not own it",
            call.name
        );
        match route {
            Route::Receiver => self.head_receiver_call(call, context),
            Route::Scalar(function) => self.scalar_call(function, call, context),
            Route::CalendarPart => self.calendar_part(call, context),
            Route::DrawingCast(kind) => self.drawing_cast(kind, call, context),
            Route::Array => self.array_call(call, context),
            Route::Map => self.map_call(call, context),
            Route::Matrix => self.matrix_call(call, context),
            Route::Math => self.math_call(call, context),
            Route::Strings => self.strings_call(call, context),
            Route::TaTable => self.ta_table_call(call, context),
            Route::TaInline(function) => self.inline_ta_call(function, call, context),
            Route::TaExtra(function) => self.extra_ta_call(function, call, context),
            Route::Drawings => self.drawings_call(call, context),
            Route::Visuals => self.visuals_call(call, context),
            Route::Strategy => self.strategy_call(call, context),
            Route::StrategyTrade => self.strategy_trade_call(call, context),
            Route::CurrencyConversion => self.currency_conversion(call, context),
            Route::Alert => self.alert_call(call, context),
            Route::Log(level) => self.log_call(level, call, context),
            Route::Ticker(function) => self.ticker_call(function, call, context),
            Route::Misc(function) => self.misc_call(function, call, context),
            Route::Input => self.input_value(call.site, call.range, context),
            // Their arguments are read at compile time.
            Route::Declaration => Ok(RuntimeValue::Na),
            Route::Request(function) => self.request_call(function, call, context),
            Route::FootprintMember => self.footprint_call(call, context),
            Route::Stub => Ok(RuntimeValue::Na),
        }
    }

    /// `levels.push(x)`: a method of the variable at the call's head. When that holds nothing the
    /// member can be called on, nothing answers the call.
    #[inline(never)]
    fn head_receiver_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.receiver_call(call.name, call.arguments, call.site, call.range, context)?
            .ok_or_else(|| unknown_function(call.name, call.range))
    }

    #[inline(never)]
    fn array_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let (name, arguments, range) = (call.name, call.arguments, call.range);
        // `array.from` is variadic, so it cannot use the named-parameter binder. Evaluate its
        // arguments exactly once, in source order, and construct the array directly.
        if name == "array.from" {
            let values = self.eval_all(arguments, context)?;
            return array::call(
                name,
                &array::Bound::default(),
                &values,
                &mut self.working,
                self.mintick,
                range,
            );
        }
        if let Some(read) = name.strip_prefix("array.").and_then(array::Read::of)
            && let Some(value) =
                self.array_read_positional(read, None, arguments, range, context)?
        {
            return Ok(value);
        }
        let bound = self.bind_named(arguments, array::parameters(name), context)?;
        array::call(name, &bound, &[], &mut self.working, self.mintick, range)
    }

    #[inline(never)]
    fn map_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let (name, arguments, range) = (call.name, call.arguments, call.range);
        let parameters = map::parameters(name);
        // With only positional arguments there is nothing to bind by name.
        if let Some(slots) = self.positional_operands(None, arguments, parameters.len(), context)? {
            return map::call_positional(
                name,
                &slots[..parameters.len()],
                &mut self.working,
                range,
            );
        }
        let bound = self.bind_named(arguments, parameters, context)?;
        map::call(name, &bound, &mut self.working, range)
    }

    #[inline(never)]
    fn matrix_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let parameters = matrix::parameters(call.name);
        let bound = self.bind_named(call.arguments, parameters, context)?;
        matrix::call(
            call.name,
            &bound,
            &mut self.working,
            self.mintick,
            call.range,
        )
    }

    #[inline(never)]
    fn math_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let values = self.eval_all(call.arguments, context)?;
        Ok(math::call(call.name, &values, self.mintick))
    }

    #[inline(never)]
    fn strings_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let mut values = self.eval_all(call.arguments, context)?;
        if call.name == "str.format" {
            values = self.arrays_as_text(values);
        }
        strings::call(call.name, &values, call.range)
    }

    /// The functions `ta::evaluate` computes from one source and a length.
    #[inline(never)]
    fn ta_table_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let (name, arguments) = (call.name, call.arguments);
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
        let state = self.ta_site(call, context);
        Ok(ta::evaluate(name, &source, &second, length, state))
    }

    #[inline(never)]
    fn drawings_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let args = self.eval_args(call.arguments, context)?;
        drawings::call(
            call.name,
            &args,
            &mut self.working,
            context,
            &self.drawing_limits,
            call.range,
        )
    }

    #[inline(never)]
    fn visuals_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let args = self.eval_args(call.arguments, context)?;
        let key = self.site_key(call.site, context);
        visuals::call(call.name, &args, key, &mut self.working, call.range)
    }

    #[inline(never)]
    fn strategy_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let args = self.eval_args(call.arguments, context)?;
        let is_strategy =
            self.program.declaration.script_type == crate::compiler::program::ScriptType::Strategy;
        builtins::call(call.name, &args, &mut self.working, is_strategy, call.range)
    }

    #[inline(never)]
    fn strategy_trade_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let number = self.arg_value(call.arguments, 0, Some("trade_num"), context)?;
        builtins::trade_property(
            call.name,
            number.int_value(),
            &self.working.broker,
            context.bar.close,
        )
        .ok_or_else(|| unknown_function(call.name, call.range))
    }

    #[inline(never)]
    fn alert_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        // A request evaluates another series, and the chart's own run is what fires alerts: an event
        // from a slice or a function the expression calls would repeat the chart's and use up its
        // once-per-bar ledger.
        if self.security_depth > 0 {
            return Ok(RuntimeValue::Void);
        }
        let args = self.eval_args(call.arguments, context)?;
        let key = self.site_key(call.site, context);
        if let Some(event) = alert::call(
            call.name,
            &args,
            alert::CallOrigin {
                site: key,
                range: call.range,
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

    #[inline(never)]
    fn request_call(
        &mut self,
        function: Request,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let (arguments, site, range) = (call.arguments, call.site, call.range);
        match function {
            Request::Security => {
                // Sites are numbered per source: a library's are looked up under the library.
                let blank = match &context.scope {
                    None => self.program.request_blanks.get(&site),
                    Some(library) => self
                        .linkage
                        .request_blanks
                        .get(library)
                        .and_then(|blanks| blanks.get(&site)),
                }
                .copied();
                let outer = std::mem::replace(&mut self.request_scope, context.scope.clone());
                let value = self.security_call(arguments, site, range, context);
                self.request_scope = outer;
                let value = value?;
                self.run_on_chart(arguments, context)?;
                Ok(value.or_blank(blank.unwrap_or_default()))
            }
            Request::SecurityLowerTf => {
                let outer = std::mem::replace(&mut self.request_scope, context.scope.clone());
                let value = self.security_lower_tf_call(arguments, site, range, context);
                self.request_scope = outer;
                let value = value?;
                self.run_on_chart(arguments, context)?;
                Ok(value)
            }
            Request::Footprint => self.footprint_request(arguments, range, context),
        }
    }

    #[inline(never)]
    fn footprint_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let (namespace, member) = call.name.split_once('.').unwrap_or((call.name, ""));
        self.footprint_function(namespace, member, call.arguments, call.range, context)
    }
}

/// The error of a call nothing answers.
pub(crate) fn unknown_function(name: &str, range: SourceRange) -> Diagnostic {
    Diagnostic::error(
        "PINE4007",
        DiagnosticCategory::Runtime,
        format!(
            "Unknown or unsupported function '{}'.",
            crate::syntax::rename::display_text(name)
        ),
        range,
    )
}
