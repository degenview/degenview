//! Named arguments a built-in function does not have, which TradingView refuses to compile.

use std::collections::HashSet;

use crate::syntax::ast::Statement;
use crate::syntax::traversal::for_each_call_site;
use crate::{Diagnostic, DiagnosticCategory};

/// By function, names a script could expect from `plot()` that it does not take (measured on
/// TradingView).
const REFUSED: [(&str, &str); 2] = [("plotcandle", "offset"), ("plotbar", "offset")];

pub fn validate(statements: &[Statement]) -> Vec<Diagnostic> {
    let own: HashSet<&str> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Function { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    let mut diagnostics = Vec::new();
    for_each_call_site(statements, &mut |call| {
        if call.method || own.contains(call.name) {
            return;
        }
        for argument in call.arguments {
            let Some(name) = argument.name.as_deref() else {
                continue;
            };
            if REFUSED.contains(&(call.name, name)) {
                diagnostics.push(Diagnostic::error(
                    "PINE3077",
                    DiagnosticCategory::Semantic,
                    format!(
                        "The '{}' function does not have an argument with the name '{name}'.",
                        call.name
                    ),
                    argument.name_range.unwrap_or(argument.value.range()),
                ));
            }
        }
    });
    diagnostics
}
