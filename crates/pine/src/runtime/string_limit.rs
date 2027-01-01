//! How long one string may be: TradingView's documented limit. Without it a single call
//! (`str.repeat("a", 10000000000)`) or a loop that doubles a string could take all the memory there
//! is, and the app with it.
//!
//! Every operator and builtin that makes a string asks here. What can make one far longer than what
//! it was given (a repeat, a replacement, a join) asks before it builds it or builds it as a
//! [`Text`]; the rest may ask about the result.

use super::value::RuntimeValue;
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

/// The most characters of a string, counted as `str.length` counts them: Unicode scalars.
/// TradingView's manual says "40,960 encoded characters" and does not name the unit. Should it count
/// UTF-16 units, a string of emoji stops there at half this length; none stops here alone.
pub const MAX_LENGTH: usize = 40_960;

/// A string would have passed [`MAX_LENGTH`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TooLong;

impl TooLong {
    /// The error that stops the script. A `Resource` error, as every limit's is: one reached while a
    /// method's receiver is read goes up as it is, not as an unknown function.
    pub fn at(self, range: SourceRange) -> Diagnostic {
        Diagnostic::error(
            "PINE4043",
            DiagnosticCategory::Resource,
            format!("String is too long, max allowed length is {MAX_LENGTH}."),
            range,
        )
    }
}

/// Whether a string may have `length` characters.
pub fn length(length: usize) -> Result<(), TooLong> {
    if length > MAX_LENGTH {
        return Err(TooLong);
    }
    Ok(())
}

/// Whether a string may be `parts` one after the other. No text has more characters than bytes, so
/// only one near the limit is counted.
pub fn parts(parts: &[&str]) -> Result<(), TooLong> {
    if parts.iter().map(|part| part.len()).sum::<usize>() <= MAX_LENGTH {
        return Ok(());
    }
    length(parts.iter().map(|part| part.chars().count()).sum())
}

/// `value`, unless it is a string that is too long.
pub fn checked(value: RuntimeValue) -> Result<RuntimeValue, TooLong> {
    if let RuntimeValue::String(text) = &value {
        parts(&[text])?;
    }
    Ok(value)
}

/// A string made piece by piece, which never grows past the limit.
#[derive(Default)]
pub struct Text {
    text: String,
    length: usize,
}

impl Text {
    pub fn push(&mut self, part: &str) -> Result<(), TooLong> {
        let longer = self.length + part.chars().count();
        length(longer)?;
        self.length = longer;
        self.text.push_str(part);
        Ok(())
    }

    pub fn finish(self) -> String {
        self.text
    }
}
