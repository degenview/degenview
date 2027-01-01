//! The `ta` functions that fit neither the table of [`super::evaluate`] (one source and a length)
//! nor [`super::extra`]: each binds its own Pine parameters, finds its call site's state and hands
//! both to the evaluator in this module's parent.

use super::State;
use crate::builtins::array::Bound;
use crate::builtins::market_values;
use crate::builtins::ta;
use crate::builtins::table::TaInline;
use crate::runtime::call_routes::BuiltinCall;
use crate::runtime::session::Session;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::ast::Argument;
use crate::syntax::token::Diagnostic;

/// Whether the call passed parameter `name`, the `position`th, by name or by position.
fn is_passed(arguments: &[Argument], name: &str, position: usize) -> bool {
    arguments.iter().any(|a| a.name.as_deref() == Some(name))
        || arguments.iter().filter(|a| a.name.is_none()).count() > position
}

fn value(bound: &Bound, parameter: &str) -> RuntimeValue {
    bound.get(parameter).cloned().unwrap_or(RuntimeValue::Na)
}

fn length(bound: &Bound, parameter: &str, default: i64) -> i64 {
    bound
        .get(parameter)
        .and_then(RuntimeValue::int_value)
        .unwrap_or(default)
}

impl Session {
    #[inline(never)]
    pub(crate) fn inline_ta_call(
        &mut self,
        function: TaInline,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        match function {
            TaInline::Fixnan => self.fixnan(call, context),
            TaInline::TrueRange => self.true_range(call, context),
            TaInline::Atr => self.atr(call, context),
            TaInline::Dmi => self.dmi(call, context),
            TaInline::Sar => self.price_indicator(["start", "inc", "max"], call, context),
            TaInline::Supertrend => self.price_indicator(["factor", "atrPeriod"], call, context),
            TaInline::BarsSince => self.bars_since(call, context),
            TaInline::Cum => self.cum(call, context),
            TaInline::Correlation => self.correlation(call, context),
            TaInline::Vwap => self.vwap(call, context),
            TaInline::Macd => self.macd(call, context),
            TaInline::StandardDeviation | TaInline::Variance => self.dispersion(call, context),
            TaInline::BollingerBands => self.bollinger_bands(call, context),
            TaInline::LinearRegression => self.linear_regression(call, context),
            TaInline::PivotHigh => self.pivot(true, call, context),
            TaInline::PivotLow => self.pivot(false, call, context),
        }
    }

    /// The state of the call's own site. It is taken after the arguments are evaluated, as they may
    /// hold calls with a state of theirs.
    pub(crate) fn ta_site(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &RuntimeContext,
    ) -> &mut State {
        let key = self.site_key(call.site, context);
        self.ta_state(key)
    }

    fn fixnan(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let source = self.arg_value(call.arguments, 0, Some("source"), context)?;
        Ok(ta::evaluate_fixnan(&source, self.ta_site(call, context)))
    }

    fn true_range(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let handle_na = self
            .arg_value(call.arguments, 0, Some("handle_na"), context)?
            .bool()
            .unwrap_or(false);
        let range = ta::true_range_checked(
            &context.bar,
            market_values::previous_close(&self.working),
            handle_na,
        );
        Ok(range.map_or(RuntimeValue::Na, RuntimeValue::Float))
    }

    fn atr(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let length = self.arg_value(call.arguments, 0, Some("length"), context)?;
        let previous_close = market_values::previous_close(&self.working);
        Ok(ta::evaluate_atr(
            self.ta_site(call, context),
            &context.bar,
            previous_close,
            length.int_value().unwrap_or(14),
        ))
    }

    fn dmi(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let di = self.arg_value(call.arguments, 0, Some("diLength"), context)?;
        let smoothing = self.arg_value(call.arguments, 1, Some("adxSmoothing"), context)?;
        let previous_close = market_values::previous_close(&self.working);
        Ok(ta::evaluate_dmi(
            self.ta_site(call, context),
            &context.bar,
            previous_close,
            di.int_value().unwrap_or(0),
            smoothing.int_value().unwrap_or(0),
        ))
    }

    /// `ta.sar` and `ta.supertrend`, which read the bars and take only settings.
    fn price_indicator<const N: usize>(
        &mut self,
        parameters: [&'static str; N],
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let bound = self.bind_named(call.arguments, &parameters, context)?;
        let values = parameters.map(|parameter| value(&bound, parameter));
        let previous_close = market_values::previous_close(&self.working);
        Ok(ta::evaluate_price(
            call.name,
            &values,
            &context.bar,
            previous_close,
            self.ta_site(call, context),
        ))
    }

    fn bars_since(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let condition = self.arg_value(call.arguments, 0, Some("condition"), context)?;
        Ok(ta::evaluate_barssince(
            &condition,
            self.ta_site(call, context),
        ))
    }

    fn cum(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let source = self.arg_value(call.arguments, 0, Some("source"), context)?;
        Ok(ta::evaluate_cum(&source, self.ta_site(call, context)))
    }

    fn correlation(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let first = self.arg_value(call.arguments, 0, Some("source1"), context)?;
        let second = self.arg_value(call.arguments, 1, Some("source2"), context)?;
        let length = self.arg_value(call.arguments, 2, Some("length"), context)?;
        Ok(ta::evaluate_correlation(
            &first,
            &second,
            length.int_value().unwrap_or(0),
            self.ta_site(call, context),
        ))
    }

    fn vwap(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let parameters = ["source", "anchor", "stdev_mult"];
        let bound = self.bind_named(call.arguments, &parameters, context)?;
        // An argument left out binds as `na`, which is not the same as passing one: `source`
        // then is the close and `anchor` the new day.
        let passed = |position| is_passed(call.arguments, parameters[position], position);
        let price = match bound.get("source").filter(|_| passed(0)) {
            Some(source) => source.number().unwrap_or(f64::NAN),
            None => context.bar.close,
        };
        let anchor =
            passed(1).then(|| bound.get("anchor").and_then(RuntimeValue::bool) == Some(true));
        let multiplier = bound.get("stdev_mult").and_then(RuntimeValue::number);
        let grid = self.request_grid.unwrap_or(self.symbol.grid);
        Ok(ta::evaluate_vwap(
            price,
            &context.bar,
            grid,
            anchor,
            multiplier,
            self.ta_site(call, context),
        ))
    }

    fn macd(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let parameters = ["source", "fastlen", "slowlen", "siglen"];
        let bound = self.bind_named(call.arguments, &parameters, context)?;
        let [fast, slow, signal] = ta::MACD_DEFAULTS;
        Ok(ta::evaluate_macd(
            &value(&bound, "source"),
            length(&bound, "fastlen", fast),
            length(&bound, "slowlen", slow),
            length(&bound, "siglen", signal),
            self.ta_site(call, context),
        ))
    }

    fn dispersion(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let bound = self.bind_named(call.arguments, &["source", "length", "biased"], context)?;
        let biased = bound
            .get("biased")
            .and_then(RuntimeValue::bool)
            .unwrap_or(true);
        Ok(ta::evaluate_dispersion(
            call.name,
            &value(&bound, "source"),
            length(&bound, "length", 0),
            biased,
            self.ta_site(call, context),
        ))
    }

    fn bollinger_bands(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let source = self.arg_value(call.arguments, 0, Some("series"), context)?;
        let length = self.arg_value(call.arguments, 1, Some("length"), context)?;
        let multiplier = self.arg_value(call.arguments, 2, Some("mult"), context)?;
        Ok(ta::evaluate_bb(
            &source,
            length.int_value().unwrap_or(0),
            multiplier.number().unwrap_or(2.0),
            self.ta_site(call, context),
        ))
    }

    fn linear_regression(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let bound = self.bind_named(call.arguments, &["source", "length", "offset"], context)?;
        Ok(ta::evaluate(
            call.name,
            &value(&bound, "source"),
            &value(&bound, "offset"),
            length(&bound, "length", 0),
            self.ta_site(call, context),
        ))
    }

    /// `ta.pivothigh` and `ta.pivotlow`: `(source, leftbars, rightbars)`, or `(leftbars, rightbars)`
    /// reading the bar's own high or low.
    fn pivot(
        &mut self,
        high: bool,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let arguments = call.arguments;
        let positional = arguments.iter().filter(|a| a.name.is_none()).count();
        let has_source = positional >= 3
            || arguments
                .iter()
                .any(|a| a.name.as_deref() == Some("source"));
        let (source, first) = if has_source {
            (self.arg_value(arguments, 0, Some("source"), context)?, 1)
        } else {
            let own = if high {
                context.bar.high
            } else {
                context.bar.low
            };
            (RuntimeValue::Float(own), 0)
        };
        let left = self.arg_value(arguments, first, Some("leftbars"), context)?;
        let right = self.arg_value(arguments, first + 1, Some("rightbars"), context)?;
        Ok(ta::evaluate_pivot(
            &source,
            left.int_value().unwrap_or(0),
            right.int_value().unwrap_or(0),
            high,
            self.ta_site(call, context),
        ))
    }
}
