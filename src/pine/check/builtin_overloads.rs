//! A script function or method with a builtin function's name (`nz`, `fill`) is one more overload
//! of the builtin (TradingView, measured 2026-12-02). Which of the two a call means is decided
//! here, once, right after parsing, and written on the call's name. Everything that reads a call by
//! its spelling (input collection, alert and scope rules, routing, the editor, the run) then sees a
//! builtin's bare name only on a call of the builtin:
//!
//! - `nz`: the builtin, even where the script declares an `nz`;
//! - `nz#own`: a call the script's declarations take. Its [`Overload`] lists which of them the
//!   checker found, and whether the builtin takes it when a value of a type the checker could not
//!   tell fits none. The run chooses among those and no others.
//!
//! The mark starts with `rename::MARK`, so what a person reads (`rename::display_text`) is `nz`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::type_checker::TypeChecker;
use crate::pine::compiler::program::Overload;
use crate::pine::compiler::symbol_catalog;
use crate::pine::language::LanguageVersion;
use crate::pine::syntax::ast::{Expression, Statement};
use crate::pine::syntax::lexer::Lexer;
use crate::pine::syntax::parser::Parser;
use crate::pine::syntax::token::{DiagnosticCategory, Limits};
use crate::pine::syntax::traversal;

const OWN: &str = "#own";

/// The name a call was written with, and whether [`mark`] marked it as the script's.
pub fn split(name: &str) -> (&str, bool) {
    match name.strip_suffix(OWN) {
        Some(written) => (written, true),
        None => (name, false),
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

/// Marks the calls that mean the script's own function of a builtin's name and says, by call
/// site, what each may run. `imports`: the script imports a library, as the type checker needs to
/// know. Does nothing, and costs one look at the top level, for a script that declares no such
/// name.
pub fn mark(
    statements: &mut [Statement],
    imports: bool,
    language: LanguageVersion,
) -> HashMap<usize, Arc<Overload>> {
    let mut calls = HashMap::new();
    if declared_builtins(statements).is_empty() {
        return calls;
    }
    let checked = TypeChecker::check_program(statements, imports, language);
    // A callable's id is its position among the top-level functions (`Callables`).
    let declared_at: Vec<usize> = statements
        .iter()
        .filter(|statement| matches!(statement, Statement::Function { .. }))
        .map(|statement| statement.range().start.offset)
        .collect();
    let mut write = |expression: &mut Expression| {
        let Expression::Call { name, site, .. } = expression else {
            return;
        };
        if !symbol_catalog::is_function(name) {
            return;
        }
        let (ids, or_builtin) = if checked.either.contains(site) {
            (
                checked.candidates.get(site).cloned().unwrap_or_default(),
                true,
            )
        } else if let Some(&id) = checked.resolutions.get(site) {
            (vec![id], false)
        } else {
            return;
        };
        calls.insert(
            *site,
            Arc::new(Overload {
                declarations: ids.iter().map(|&id| declared_at[id]).collect(),
                or_builtin,
            }),
        );
        name.push_str(OWN);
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
    calls
}

/// Whose a call of a name that is both a builtin's and a script function's is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Callee {
    Builtin,
    Own,
    /// The run decides by the values.
    Either,
}

/// For the editor: where `source` calls such a name, by the UTF-16 offset of the name. Empty for a
/// script with no function of a builtin's name, or one that does not parse yet.
pub fn calls(source: &str) -> HashMap<usize, Callee> {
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
    let overloads = mark(&mut statements, false, LanguageVersion::of_source(source));
    let mut found = HashMap::new();
    traversal::for_each_expression_mut(&mut statements, &mut |expression| {
        if let Expression::Call {
            name, range, site, ..
        } = expression
            && declared.contains(split(name).0)
        {
            let callee = match overloads.get(site) {
                None => Callee::Builtin,
                Some(overload) if overload.or_builtin => Callee::Either,
                Some(_) => Callee::Own,
            };
            found.insert(range.start.offset, callee);
        }
    });
    found
}
