//! `str.tostring`, and arrays as the text a message shows.

use crate::builtins::{number_format, strings};
use crate::runtime::call_routes::BuiltinCall;
use crate::runtime::session::Session;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::{Diagnostic, DiagnosticCategory};

impl Session {
    pub(super) fn str_tostring(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let range = call.range;
        let v = self.arg_value(call.arguments, 0, None, context)?;
        let pattern = self
            .arg_value(call.arguments, 1, Some("format"), context)?
            .text_value()
            .map(str::to_owned);
        let text = match &v {
            RuntimeValue::Ref(RefKind::Array, id) => number_format::format_items(
                self.working.arrays.items(*id).unwrap_or_default(),
                pattern.as_deref(),
                self.mintick,
            )
            .map_err(|message| strings::format_error(message, range))?,
            RuntimeValue::Ref(RefKind::Matrix, id) => {
                let text = self.working.matrices.get(id).map_or_else(
                    || Ok(Some(String::new())),
                    |m| {
                        number_format::format_rows(
                            (0..m.rows())
                                .map(|row| &m.all_elements()[row * m.columns()..][..m.columns()]),
                            pattern.as_deref(),
                            self.mintick,
                        )
                    },
                );
                let text = text.map_err(|message| strings::format_error(message, range))?;
                text.ok_or_else(|| {
                    Diagnostic::error(
                        "PINE4043",
                        DiagnosticCategory::Runtime,
                        format!(
                            "String is too long, max allowed length is {}.",
                            number_format::MAX_STRING_LENGTH
                        ),
                        range,
                    )
                })?
            }
            _ => number_format::format(&v, pattern.as_deref(), self.mintick)
                .map_err(|message| strings::format_error(message, range))?,
        };
        Ok(RuntimeValue::String(text))
    }

    /// Arguments of `str.format()` and `log.*()` with each array as the text TradingView writes
    /// there (`[2.0, 0.3333333333333333]`, see [`number_format::message_items`]).
    pub(crate) fn arrays_as_text(&self, values: Vec<RuntimeValue>) -> Vec<RuntimeValue> {
        values
            .into_iter()
            .map(|value| match value {
                RuntimeValue::Ref(RefKind::Array, id) => RuntimeValue::String(
                    number_format::message_items(self.working.arrays.items(id).unwrap_or_default()),
                ),
                other => other,
            })
            .collect()
    }
}
