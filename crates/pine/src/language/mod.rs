//! Which Pine Script a program is written in, and everything that differs between the versions.
//!
//! One compiler and one runtime serve every version. A difference is stated once here and applied
//! in one of three places:
//!
//! - [`Rules`], read by the checks and, at run time, where a value rather than an expression
//!   differs;
//! - [`availability`], the names and parameters one version has and another does not;
//! - [`lower`], which writes into the tree what only the types can tell: where a number stands for
//!   a bool, and where a division is an integer one.
//!
//! The version belongs to a program, not to a session: an imported library keeps its own, and the
//! runtime carries it in `RuntimeContext::language` while that library's code runs.
//!
//! Adding a version: a variant here, its [`Rules`], its names in [`availability`], and whatever
//! [`lower`] must write for it. See `docs/pine-versions.md`.

pub mod availability;
pub mod convert;
pub mod lower;
pub mod rules;

pub use rules::{ExitLevels, OrderLimit, Rules};

use crate::{SourcePosition, SourceRange};

/// A Pine Script language version DegenView runs.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum LanguageVersion {
    V5,
    #[default]
    V6,
}

impl LanguageVersion {
    /// What new scripts are written in.
    pub const LATEST: Self = Self::V6;
    pub const ALL: [Self; 2] = [Self::V5, Self::V6];

    pub const fn number(self) -> u32 {
        match self {
            Self::V5 => 5,
            Self::V6 => 6,
        }
    }

    pub fn from_number(number: u32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|version| version.number() == number)
    }

    pub const fn rules(self) -> &'static Rules {
        match self {
            Self::V5 => &rules::V5,
            Self::V6 => &rules::V6,
        }
    }

    /// The version `source` declares, or [`Self::LATEST`] when it declares none that DegenView
    /// runs: what editor tools assume while a script is being typed. The compiler does not assume:
    /// it reports [`annotation`]'s problem.
    pub fn of_source(source: &str) -> Self {
        annotation(source)
            .and_then(|annotation| Self::from_number(annotation.number))
            .unwrap_or(Self::LATEST)
    }
}

/// A `//@version=N` line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Annotation {
    /// As written; DegenView may not run it.
    pub number: u32,
    /// The annotation's line, from its `//` to the end of the number.
    pub range: SourceRange,
    /// Where the number itself is, in UTF-16 offsets, for rewriting it.
    pub number_span: (usize, usize),
}

/// The version annotation of `source`, as TradingView reads it (measured 2026-12-10): a comment on
/// a line of its own, anywhere in the script, with blanks allowed around its parts and nothing
/// after the number. The first one counts. `None` where there is none, which TradingView takes for
/// version 1.
pub fn annotation(source: &str) -> Option<Annotation> {
    let mut offset = 0;
    for (index, line) in source.split('\n').enumerate() {
        let length = line.encode_utf16().count();
        if let Some(found) = annotation_on(line, index + 1, offset) {
            return Some(found);
        }
        offset += length + 1;
    }
    None
}

fn annotation_on(line: &str, number: usize, offset: usize) -> Option<Annotation> {
    let line = line.trim_end();
    // A byte order mark is an encoding marker, which the compiler drops; editors pass it on.
    let indented = line.trim_start_matches(|character: char| {
        character.is_whitespace() || (number == 1 && character == '\u{feff}')
    });
    let rest = indented.strip_prefix("//")?.trim_start();
    let rest = rest.strip_prefix("@version")?.trim_start();
    let digits = rest.strip_prefix('=')?.trim_start();
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let version = digits.parse().unwrap_or(u32::MAX);
    // Everything before the number is ASCII or blanks, so these count UTF-16 units too.
    let units = |text: &str| text.encode_utf16().count();
    let start = units(&line[..line.len() - indented.len()]);
    let end = units(line);
    let number_start = end - digits.len();
    Some(Annotation {
        number: version,
        range: SourceRange::new(
            SourcePosition::new(number, start + 1, offset + start),
            SourcePosition::new(number, end + 1, offset + end),
        ),
        number_span: (offset + number_start, offset + end),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(source: &str) -> Option<u32> {
        annotation(source).map(|annotation| annotation.number)
    }

    #[test]
    fn the_annotation_is_a_line_of_its_own() {
        assert_eq!(number("//@version=5\nindicator(\"T\")"), Some(5));
        assert_eq!(number("  //  @version = 6  \n"), Some(6));
        assert_eq!(number("indicator(\"T\")\n//@version=5"), Some(5));
        assert_eq!(number("//@version=05"), Some(5));
        assert_eq!(number("\u{feff}//@version=5\r\n"), Some(5));
        // Not annotations, so the script has none.
        assert_eq!(number("indicator(\"T\") //@version=5"), None);
        assert_eq!(number("//@version=5 beta"), None);
        assert_eq!(number("//@version=5.0"), None);
        assert_eq!(number("//@version="), None);
        assert_eq!(number("x = \"//@version=5\""), None);
        assert_eq!(number("indicator(\"T\")"), None);
    }

    #[test]
    fn the_first_annotation_counts() {
        assert_eq!(number("//@version=5\n//@version=6"), Some(5));
        assert_eq!(number("//@version=6\n//@version=5"), Some(6));
    }

    #[test]
    fn the_number_span_covers_the_digits() {
        let source = "// é\n// @version = 5\n";
        let found = annotation(source).unwrap();
        let units: Vec<u16> = source.encode_utf16().collect();
        let (start, end) = found.number_span;
        assert_eq!(String::from_utf16(&units[start..end]).unwrap(), "5");
        assert_eq!(found.range.start.line, 2);
    }

    #[test]
    fn an_unreadable_source_is_assumed_to_be_the_latest() {
        assert_eq!(LanguageVersion::of_source(""), LanguageVersion::V6);
        assert_eq!(
            LanguageVersion::of_source("//@version=4"),
            LanguageVersion::V6
        );
        assert_eq!(
            LanguageVersion::of_source("//@version=5"),
            LanguageVersion::V5
        );
    }
}
