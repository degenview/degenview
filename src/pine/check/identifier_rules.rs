//! What a user may name a variable, function, parameter or loop counter, ported from
//! `PineIdentifierRules.swift`.
//!
//! Pine identifiers are `[A-Za-z_][A-Za-z0-9_]*`, so a dotted name is never one. A builtin
//! *function's* name is free for anything the script declares (TradingView, measured 2026-12-02):
//! a declared function of that name overloads the builtin (see `type_checker`). A builtin
//! *variable's* name has rules of its own (`structure_validator`). A bare namespace (`math`, `ta`)
//! is not a builtin, so it stays free.
//!
//! The thirteen words Pine reserves ([`RESERVED_WORDS`]) cannot name anything the script declares:
//! a variable, function, method, parameter, loop counter, tuple element, type, enum, field or enum
//! member (TradingView, measured 2026-11-30). Named arguments (`label.new(text = "x")`), the
//! `text.*` namespace and `ta.range` are not declarations and stay free.

use crate::pine::compiler::symbol_catalog;

/// The words TradingView reserves ("A number of words are reserved and cannot be used for variable
/// or function names", the manual's *To Pine Script v5* migration guide). `in` is a loop keyword the
/// parser never takes for a name, so it is here for the editor's rename check.
pub const RESERVED_WORDS: [&str; 13] = [
    "catch", "class", "do", "ellipse", "in", "is", "polygon", "range", "return", "struct", "text",
    "throw", "try",
];

/// A naming violation: the diagnostic code and its message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Violation {
    pub code: &'static str,
    pub message: String,
}

/// The reserved-word rule alone, for names the other rules leave free: methods, types, enums and
/// their fields.
pub fn reserved(name: &str) -> Option<Violation> {
    RESERVED_WORDS.contains(&name).then(|| Violation {
        code: "CE10150",
        message: format!("\"{name}\" cannot be used as a variable or function name."),
    })
}

/// The violation for a user-declared `name`, or None when it is free. `_` is always free.
pub fn violation(name: &str) -> Option<Violation> {
    if name == "_" {
        return None;
    }
    if name.contains('.') {
        return Some(Violation {
            code: "CE10090",
            message: format!(
                "User variable identifiers should not contain \".\" character: \"{name}\"."
            ),
        });
    }
    if let Some(violation) = reserved(name) {
        return Some(violation);
    }
    if symbol_catalog::is_variable(name) {
        return Some(Violation {
            code: "CE10190",
            message: format!("Cannot shadow the built-in variable \"{name}\"."),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn underscore_and_plain_names_are_free() {
        assert_eq!(violation("_"), None);
        assert_eq!(violation("myVar"), None);
        assert_eq!(violation("math"), None, "a bare namespace stays free");
        assert_eq!(violation("color"), None, "color is a namespace first");
    }

    #[test]
    fn dotted_names_are_ce10090() {
        let v = violation("a.b").unwrap();
        assert_eq!(v.code, "CE10090");
    }

    #[test]
    fn every_reserved_word_is_ce10150() {
        for word in RESERVED_WORDS {
            let v = violation(word).unwrap_or_else(|| panic!("{word} is free"));
            assert_eq!(v.code, "CE10150", "{word}");
            assert_eq!(
                v.message,
                format!("\"{word}\" cannot be used as a variable or function name.")
            );
        }
    }

    #[test]
    fn names_that_only_contain_a_reserved_word_are_free() {
        for name in [
            "ranges",
            "text_size",
            "my_range",
            "Struct",
            "isDone",
            "doIt",
        ] {
            assert_eq!(violation(name), None, "{name}");
        }
    }

    #[test]
    fn only_a_builtin_variables_name_is_taken() {
        assert_eq!(violation("close").unwrap().code, "CE10190");
        for name in ["plot", "fill", "nz", "timestamp"] {
            assert_eq!(violation(name), None, "{name}");
        }
        assert_eq!(violation("bar_index").unwrap().code, "CE10190");
        assert_eq!(
            violation("ta").map(|v| v.code),
            None,
            "a bare namespace stays free"
        );
    }
}
