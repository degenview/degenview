//! The builtins that take and return plain values (`table::Scalar`), each with its handler: `na`,
//! `nz` and the type casts here, `color.*`, the clock and `str.tostring` in their own files.

mod clock;
mod color;
mod text;

use super::Session;
use crate::Diagnostic;
use crate::builtins::table::Scalar;
use crate::runtime::call_routes::BuiltinCall;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;

impl Session {
    #[inline(never)]
    pub(crate) fn scalar_call(
        &mut self,
        function: Scalar,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        match function {
            Scalar::Na => Ok(RuntimeValue::Bool(
                self.cast_operand(call, context)?.is_na(),
            )),
            Scalar::Nz => self.nz(call, context),
            // `int(x)` truncates toward zero; only `na` and non-finite values have no integer.
            Scalar::Int => Ok(self.cast_operand(call, context)?.truncated()),
            // `float(x)` is a cast, not arithmetic: it hands an infinity on as it is.
            Scalar::Float => Ok(self
                .cast_operand(call, context)?
                .raw_number()
                .map_or(RuntimeValue::Na, RuntimeValue::ieee)),
            Scalar::Bool => Ok(match self.cast_operand(call, context)? {
                v @ RuntimeValue::Bool(_) => v,
                v => RuntimeValue::Bool(v.number().is_some_and(|n| n != 0.0)),
            }),
            Scalar::String => Ok(match self.cast_operand(call, context)? {
                v @ RuntimeValue::String(_) => v,
                _ => RuntimeValue::Na,
            }),
            Scalar::Color => Ok(match self.cast_operand(call, context)? {
                v @ RuntimeValue::Color(_) => v,
                _ => RuntimeValue::Na,
            }),
            Scalar::ColorNew => self.color_new(call, context),
            Scalar::ColorRgb => self.color_rgb(call, context),
            Scalar::ColorFromGradient => self.color_from_gradient(call, context),
            Scalar::ColorRed => self.color_component('r', call, context),
            Scalar::ColorGreen => self.color_component('g', call, context),
            Scalar::ColorBlue => self.color_component('b', call, context),
            Scalar::ColorTransparency => self.color_component('t', call, context),
            Scalar::TimeframeInSeconds => self.timeframe_in_seconds(call, context),
            Scalar::TimeframeChange => self.timeframe_change(call, context),
            Scalar::TimeframeFromSeconds => self.timeframe_from_seconds(call, context),
            Scalar::Time => self.time(call, context),
            Scalar::TimeClose => self.time_close(call, context),
            Scalar::Timestamp => self.timestamp(call, context),
            Scalar::FormatTime => self.format_time(call, context),
            Scalar::ToString => self.str_tostring(call, context),
        }
    }

    /// The one operand of `na()` and of a cast, which is read by position, whatever it is called.
    fn cast_operand(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.arg_value(call.arguments, 0, None, context)
    }

    /// `nz(source, replacement)`. The replacement is evaluated only when `source` is `na`.
    fn nz(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let v = self.arg_value(call.arguments, 0, Some("source"), context)?;
        if !v.is_na() {
            return Ok(v);
        }
        let replacement = self.arg_value(call.arguments, 1, Some("replacement"), context)?;
        if !replacement.is_na() {
            return Ok(replacement);
        }
        // Sites are numbered per source: a library's are looked up under the library.
        let int_sites = match &context.scope {
            None => Some(&self.program.int_nz),
            Some(library) => self.linkage.int_nz.get(library),
        };
        Ok(
            if int_sites.is_some_and(|sites| sites.contains(&call.site)) {
                RuntimeValue::Int(0)
            } else {
                RuntimeValue::Float(0.0)
            },
        )
    }
}
