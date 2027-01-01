//! `color.new`, `color.rgb`, `color.from_gradient` and the components of a colour.

use crate::Diagnostic;
use crate::builtins;
use crate::runtime::call_routes::BuiltinCall;
use crate::runtime::session::Session;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;

impl Session {
    pub(super) fn color_new(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let c = self.arg_value(call.arguments, 0, None, context)?;
        let transparency = self.arg_value(call.arguments, 1, None, context)?.number();
        Ok(match (&c, transparency) {
            (RuntimeValue::Color(c), Some(t)) => {
                RuntimeValue::Color(builtins::with_transparency(*c, t))
            }
            _ => RuntimeValue::Na,
        })
    }

    pub(super) fn color_rgb(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let mut component = |index: usize| -> Result<f64, Diagnostic> {
            let value = self.arg_value(call.arguments, index, None, context)?;
            Ok(value.number().unwrap_or(0.0))
        };
        let (r, g, b) = (component(0)?, component(1)?, component(2)?);
        let transparency = component(3)?;
        Ok(RuntimeValue::Color(builtins::rgb(r, g, b, transparency)))
    }

    pub(super) fn color_from_gradient(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let arguments = call.arguments;
        let value = self.arg_value(arguments, 0, Some("value"), context)?;
        let bottom = self.arg_value(arguments, 1, Some("bottom_value"), context)?;
        let top = self.arg_value(arguments, 2, Some("top_value"), context)?;
        let from = self.arg_value(arguments, 3, Some("bottom_color"), context)?;
        let to = self.arg_value(arguments, 4, Some("top_color"), context)?;
        Ok(
            match (value.number(), bottom.number(), top.number(), from, to) {
                (Some(v), Some(b), Some(t), RuntimeValue::Color(f), RuntimeValue::Color(c)) => {
                    RuntimeValue::Color(builtins::gradient(v, b, t, f, c))
                }
                _ => RuntimeValue::Na,
            },
        )
    }

    /// `color.r` and its likes: `component` is the letter after the dot.
    pub(super) fn color_component(
        &mut self,
        component: char,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let color = self.arg_value(call.arguments, 0, Some("color"), context)?;
        Ok(match color {
            RuntimeValue::Color(c) => RuntimeValue::Float(builtins::color_component(c, component)),
            _ => RuntimeValue::Na,
        })
    }
}
