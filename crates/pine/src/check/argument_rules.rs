//! Named arguments a built-in function does not have, which TradingView refuses to compile.

use std::collections::{HashMap, HashSet};

use crate::compiler::signatures;
use crate::syntax::ast::Statement;
use crate::syntax::traversal::for_each_call_site;
use crate::{Diagnostic, DiagnosticCategory};

/// `builtin_methods` is what the type checker found the method-style calls to mean, by call site.
/// A name the script declares itself, or takes from a library, is not the built-in's.
pub fn validate(
    statements: &[Statement],
    builtin_methods: &HashMap<usize, String>,
    import_aliases: &HashSet<String>,
) -> Vec<Diagnostic> {
    let own: HashSet<&str> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Function { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    let mut diagnostics = Vec::new();
    for_each_call_site(statements, &mut |call| {
        let resolved = builtin_methods.get(&call.site);
        // A method called on an expression is known only by what the checker made of it.
        if own.contains(call.name) || (call.method && resolved.is_none()) {
            return;
        }
        let name = resolved.map_or(call.name, String::as_str);
        if resolved.is_none()
            && name
                .split_once('.')
                .is_some_and(|(alias, _)| import_aliases.contains(alias))
        {
            return;
        }
        let has_named = call.arguments.iter().any(|a| a.name.is_some());
        let Some(accepted) = signatures::accepted(name) else {
            return;
        };
        if has_named {
            for argument in call.arguments {
                let Some(parameter) = argument.name.as_deref() else {
                    continue;
                };
                if !accepted.contains(&parameter) {
                    diagnostics.push(Diagnostic::error(
                        "PINE3077",
                        DiagnosticCategory::Semantic,
                        format!(
                            "The '{name}' function does not have an argument with the name '{parameter}'."
                        ),
                        argument.name_range.unwrap_or(argument.value.range()),
                    ));
                }
            }
        }
        let required = signatures::required(name);
        if required.is_empty() {
            return;
        }
        let positional = call
            .arguments
            .iter()
            .filter(|a| a.name.is_none())
            .count();
        let Some(params) = signatures::parameters(name) else {
            return;
        };
        // A named arg on a slot already filled by position leaves a later slot empty (TV, #1828).
        let wasted_named = call.arguments.iter().any(|a| {
            a.name.as_deref().is_some_and(|n| {
                params
                    .iter()
                    .position(|p| *p == n)
                    .is_some_and(|i| i < positional)
            })
        });
        for (index, param) in params.iter().enumerate() {
            let assigned = index < positional
                || call
                    .arguments
                    .iter()
                    .any(|a| a.name.as_deref() == Some(*param));
            if assigned {
                continue;
            }
            if !required.contains(param) && !wasted_named {
                continue;
            }
            diagnostics.push(Diagnostic::error(
                "PINE3077",
                DiagnosticCategory::Semantic,
                format!("No value assigned to the \"{param}\" parameter in {name}()."),
                call.range,
            ));
            break;
        }
    });
    diagnostics
}
