//! How a series is named: `CODE`, or `CODE.FIELD` for one field of it. A code is the identity a
//! saved chart, alert or script keeps, so it never changes; the name a person reads is a
//! definition's and can.

use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

const MAX_LENGTH: usize = 32;

/// Why some text is not a code or a field name.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum NameError {
    #[error("a name cannot be empty")]
    Empty,
    #[error("a name has at most {MAX_LENGTH} characters")]
    TooLong,
    #[error("a name holds letters, digits and underscores only, not {0:?}")]
    Character(char),
}

/// `text` as a name: trimmed and upper-cased, so `btc_flow` and `BTC_FLOW` are one.
fn name(text: &str) -> Result<String, NameError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(NameError::Empty);
    }
    if let Some(other) = text
        .chars()
        .find(|c| !c.is_ascii_alphanumeric() && *c != '_')
    {
        return Err(NameError::Character(other));
    }
    if text.len() > MAX_LENGTH {
        return Err(NameError::TooLong);
    }
    Ok(text.to_ascii_uppercase())
}

macro_rules! named {
    ($(#[$doc:meta])* $type:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $type(String);

        impl $type {
            pub fn parse(text: &str) -> Result<Self, NameError> {
                name(text).map(Self)
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $type {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl TryFrom<String> for $type {
            type Error = NameError;

            fn try_from(text: String) -> Result<Self, NameError> {
                Self::parse(&text)
            }
        }

        impl From<$type> for String {
            fn from(value: $type) -> String {
                value.0
            }
        }
    };
}

named!(
    /// A series' permanent identifier, `GLOBAL_LIQUIDITY`.
    SymbolCode
);
named!(
    /// One value of a series that has several, `BID` or `SCORE`.
    FieldName
);

/// A series, or one field of it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SeriesRef {
    pub code: SymbolCode,
    /// `None` for the series itself, which reads its default field.
    pub field: Option<FieldName>,
}

impl SeriesRef {
    pub fn parse(text: &str) -> Result<Self, NameError> {
        let (code, field) = match text.split_once('.') {
            Some((code, field)) => (code, Some(FieldName::parse(field)?)),
            None => (text, None),
        };
        Ok(Self {
            code: SymbolCode::parse(code)?,
            field,
        })
    }
}

impl fmt::Display for SeriesRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.field {
            Some(field) => write!(f, "{}.{field}", self.code),
            None => write!(f, "{}", self.code),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_trimmed_upper_cased_and_limited() {
        assert_eq!(
            SymbolCode::parse(" btc_sentiment ").unwrap().as_str(),
            "BTC_SENTIMENT"
        );
        assert_eq!(SymbolCode::parse(""), Err(NameError::Empty));
        assert_eq!(SymbolCode::parse("A B"), Err(NameError::Character(' ')));
        assert_eq!(SymbolCode::parse("A:B"), Err(NameError::Character(':')));
        assert_eq!(SymbolCode::parse("Ä"), Err(NameError::Character('Ä')));
        assert_eq!(SymbolCode::parse(&"A".repeat(33)), Err(NameError::TooLong));
    }

    #[test]
    fn a_series_may_name_one_field() {
        let whole = SeriesRef::parse("book").unwrap();
        assert_eq!((whole.to_string(), whole.field), ("BOOK".to_owned(), None));
        let bid = SeriesRef::parse("book.bid").unwrap();
        assert_eq!(bid.to_string(), "BOOK.BID");
        assert!(SeriesRef::parse("book.").is_err());
        assert!(SeriesRef::parse("a.b.c").is_err());
    }

    #[test]
    fn stored_text_that_is_no_name_is_refused() {
        assert!(serde_json::from_str::<SymbolCode>("\"ok_1\"").is_ok());
        assert!(serde_json::from_str::<SymbolCode>("\"../x\"").is_err());
    }
}
