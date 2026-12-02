//! A script function or method with a builtin function's name (`nz`, `fill`) is one more overload
//! of the builtin (TradingView, measured 2026-12-02). Which of the two a call means is decided
//! here, once, right after parsing, and written on the call's name. Everything that reads a call by
//! its spelling (input collection, alert and scope rules, routing, the editor, the run) then sees a
//! builtin's bare name only on a call of the builtin:
//!
//! - `nz`: the builtin, even where the script declares an `nz`;
//! - `nz#own`: the script's;
//! - `nz#either`: the script's overload takes it only if a value of a type the checker could not
//!   tell turns out to fit, so the run looks at the values and else calls the builtin.
//!
//! The mark starts with `rename::MARK`, so what a person reads (`rename::display_text`) is `nz`.

use std::collections::{HashMap, HashSet};

use super::type_checker::TypeChecker;
use crate::pine::compiler::symbol_catalog;
use crate::pine::syntax::ast::{Expression, Statement};
use crate::pine::syntax::lexer::Lexer;
use crate::pine::syntax::parser::Parser;
use crate::pine::syntax::token::{DiagnosticCategory, Limits};
use crate::pine::syntax::traversal;

const OWN: &str = "#own";
const EITHER: &str = "#either";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    Own,
    Either,
}

/// The name a call was written with, and what [`mark`] wrote on it.
pub fn split(name: &str) -> (&str, Option<Choice>) {
    if let Some(written) = name.strip_suffix(OWN) {
        (written, Some(Choice::Own))
    } else if let Some(written) = name.strip_suffix(EITHER) {
        (written, Some(Choice::Either))
    } else {
        (name, None)
    }
}

/// The builtin functions' names that `statements` declare a function or method with.
fn declared_builtins(statements: &[Statement]) -> HashSet<&str> {
    statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Function { name, .. } if symbol_catalog::is_function(name) => {
                Some(name.as_str())
            }
            _ => None,
        })
        .collect()
}

/// Marks the calls that mean the script's own function of a builtin's name. `imports`: the script
/// imports a library, as the type checker needs to know. Does nothing, and costs one look at the
/// top level, for a script that declares no such name.
pub fn mark(statements: &mut [Statement], imports: bool) {
    if declared_builtins(statements).is_empty() {
        return;
    }
    let checked = TypeChecker::check_program(statements, imports);
    let mut write = |expression: &mut Expression| {
        let Expression::Call { name, site, .. } = expression else {
            return;
        };
        if !symbol_catalog::is_function(name) {
            return;
        }
        if checked.either.contains(site) {
            name.push_str(EITHER);
        } else if checked.resolutions.contains_key(site) {
            name.push_str(OWN);
        }
    };
    traversal::for_each_expression_mut(statements, &mut write);
    // A parameter's default is no statement's own expression.
    traversal::for_each_statement_mut(statements, &mut |statement| {
        if let Statement::Function { parameters, .. } = statement {
            for default in parameters
                .iter_mut()
                .filter_map(|p| p.default_value.as_mut())
            {
                traversal::walk_expression_mut(default, &mut write);
            }
        }
    });
}

/// For the editor: where `source` calls a name that is both a builtin's and one of its own
/// functions', by the UTF-16 offset of the name. None: the builtin. Empty for a script with no
/// such function, or one that does not parse yet.
pub fn calls(source: &str) -> HashMap<usize, Option<Choice>> {
    let lexed = Lexer::new(source).lex();
    let mut parser = Parser::new(lexed.tokens, Limits::default(), HashSet::new());
    let (mut statements, diagnostics) = parser.parse();
    let broken = lexed.diagnostics.iter().chain(&diagnostics).any(|d| {
        matches!(
            d.category,
            DiagnosticCategory::Lexical | DiagnosticCategory::Syntax
        )
    });
    if broken {
        return HashMap::new();
    }
    let declared: HashSet<String> = declared_builtins(&statements)
        .into_iter()
        .map(str::to_owned)
        .collect();
    if declared.is_empty() {
        return HashMap::new();
    }
    mark(&mut statements, false);
    let mut found = HashMap::new();
    traversal::for_each_expression_mut(&mut statements, &mut |expression| {
        if let Expression::Call { name, range, .. } = expression {
            let (written, choice) = split(name);
            if declared.contains(written) {
                found.insert(range.start.offset, choice);
            }
        }
    });
    found
}
