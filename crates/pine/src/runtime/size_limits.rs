//! How much one collection may hold: TradingView's documented limits. Without them a single call
//! (`array.new_float(10000000000)`) could take all the memory there is, and the app with it.
//!
//! What makes a collection of a size a script chose, or makes one grow, asks here before it
//! allocates. What is made from a collection (a copy, a row, the keys) is no larger than that one,
//! so it does not have to ask; nor do `label.all` and its siblings, as a script keeps at most 500
//! drawings of a kind (`drawings::count_in_range`).

use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

/// The most elements of an array, and of a matrix counting rows × columns.
pub const MAX_ELEMENTS: usize = 100_000;

/// The most key-value pairs of a map: each is two elements.
pub const MAX_PAIRS: usize = MAX_ELEMENTS / 2;

/// The kind of collection that would have passed its limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TooLarge {
    Array,
    Matrix,
    Map,
}

impl TooLarge {
    /// The error that stops the script, in TradingView's documented words. It documents none for a
    /// map. A `Resource` error, as every limit's is: one reached while a method's receiver is read
    /// (`array.new<int>(n).size()`) goes up as it is, not as an unknown function.
    pub fn at(self, range: SourceRange) -> Diagnostic {
        let message = match self {
            Self::Array => "Array is too large. Maximum size is 100000.",
            Self::Matrix => "Matrix is too large. Maximum size of the matrix is 100,000 elements.",
            Self::Map => "Map is too large. Maximum size is 50,000 key-value pairs.",
        };
        Diagnostic::error("PINE4048", DiagnosticCategory::Resource, message, range)
    }
}

/// Whether an array may hold `size` elements.
pub fn array(size: usize) -> Result<(), TooLarge> {
    if size > MAX_ELEMENTS {
        return Err(TooLarge::Array);
    }
    Ok(())
}

/// Whether a matrix may have this shape. A side of 0 counts as 1: a matrix without cells still
/// gets no more rows or columns than it could ever hold cells in, as many functions walk them.
pub fn matrix(rows: usize, columns: usize) -> Result<(), TooLarge> {
    match rows.max(1).checked_mul(columns.max(1)) {
        Some(cells) if cells <= MAX_ELEMENTS => Ok(()),
        _ => Err(TooLarge::Matrix),
    }
}

/// Whether a map may hold `pairs` key-value pairs.
pub fn map(pairs: usize) -> Result<(), TooLarge> {
    if pairs > MAX_PAIRS {
        return Err(TooLarge::Map);
    }
    Ok(())
}
