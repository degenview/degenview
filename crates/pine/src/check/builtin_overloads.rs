//! A script function or method with a builtin function's name (`nz`, `fill`) is one more overload
//! of the builtin (TradingView, measured 2026-12-02). Which of the two a call means is decided
//! here, once, right after parsing, and written on the call's name. Everything that reads a call by
//! its spelling (input collection, alert and scope rules, routing, the editor, the run) then sees a
//! builtin's bare name only on a call of the builtin:
//!
//! - `nz`: the builtin, even where the script declares an `nz`;
//! - `nz#own`: a call the script's declarations take. Its [`Overload`] lists which of them the
//!   checker found, and whether the builtin takes it when a value of a type the checker could not
//!   tell fits none. The run chooses among those and no others. Arguments it takes by the builtin's
//!   parameter names are put in the builtin's order, without their names.
//!
//! A type takes its name over from a builtin one (`box`, `line`, `array`) below its declaration, so
//! the same mark tells `box.new#own`, the type's constructor, from `box.new`, the builtin. A type's
//! `T.copy(object)` is marked whatever the type is called: bare, `T` may also be a variable.
//!
//! The mark starts with `rename::MARK`, so what a person reads (`rename::display_text`) is `nz`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::type_checker::TypeChecker;
use crate::compiler::program::Overload;
use crate::compiler::{registry, signatures, symbol_catalog};
use crate::syntax::ast::{Argument, Expression, FunctionKind, Parameter, Statement};
use crate::syntax::lexer::Lexer;
use crate::syntax::parser::Parser;
use crate::syntax::scopes;
use crate::syntax::token::{DiagnosticCategory, Limits, SourceRange};
use crate::syntax::traversal;

const OWN: &str = "#own";

/// The builtins that draw, alert, declare the script or make an input, and `timestamp`: a call
/// that names their parameters stays theirs, whatever the script declares under their name, where
/// `nz` or `year` hand it over (TradingView, measured 2026-12-27).
const KEEP_NAMED_CALLS: [&str; 17] = [
    "alert",
    "alertcondition",
    "barcolor",
    "bgcolor",
    "fill",
    "hline",
    "indicator",
    "input",
    "library",
    "plot",
    "plotarrow",
    "plotbar",
    "plotcandle",
    "plotchar",
    "plotshape",
    "strategy",
    "timestamp",
];

/// The name a call was written with, and whether [`mark`] marked it as the script's.
pub fn split(name: &str) -> (&str, bool) {
    match name.strip_suffix(OWN) {
        Some(written) => (written, true),
        None => (name, false),
    }
}

/// The type and the member of a call that a type answers if one of that name is declared, which is
/// the caller's to look up: `Zone.new(…)` and `lib.Zone.new(…)`, which could also be a method `new`
/// of a variable, and `box.new(…)` and `Zone.copy(zone)` once [`mark`] has marked them. None for a
/// builtin's. [`is_type_call`] is the answer without a lookup.
pub fn type_call(name: &str) -> Option<(&str, &str)> {
    let (written, own) = split(name);
    let (of, member) = written.rsplit_once('.')?;
    let declared = match member {
        "new" => own || of.contains('.') || !registry::is_function(written),
        "copy" => own,
        _ => false,
    };
    declared.then_some((of, member))
}

/// Whether [`mark`] found the call to mean a type the script declares.
pub fn is_type_call(name: &str) -> bool {
    split(name).1 && type_call(name).is_some()
}

/// The calls on a variable in sight that one of the script's methods `copy` above them takes as
/// written. Such a call is the method's even where the variable is called like a type
/// (`pivot.copy(2.0)`).
fn own_copies(statements: &[Statement]) -> HashSet<scopes::Span> {
    let methods: Vec<(usize, &[Parameter])> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Function {
                name,
                kind: FunctionKind::Method,
                parameters,
                range,
                ..
            } if name == "copy" => Some((range.start.offset, parameters.get(1..)?)),
            _ => None,
        })
        .collect();
    let mut found = HashSet::new();
    if methods.is_empty() {
        return found;
    }
    let bindings = scopes::resolve(statements);
    traversal::for_each_call_site(statements, &mut |call| {
        let site = scopes::span(call.range);
        if call.name.ends_with(".copy")
            && bindings.is_in_sight(site)
            && methods.iter().any(|(at, parameters)| {
                *at <= call.range.start.offset && takes(parameters, call.arguments)
            })
        {
            found.insert(site);
        }
    });
    found
}

/// Whether `arguments` can be given to `parameters`, by their count and names.
fn takes(parameters: &[Parameter], arguments: &[Argument]) -> bool {
    let mut given = vec![false; parameters.len()];
    arguments.iter().enumerate().all(|(position, argument)| {
        let slot = match &argument.name {
            Some(label) => parameters.iter().position(|p| &p.name == label),
            None => Some(position),
        };
        slot.and_then(|slot| given.get_mut(slot))
            .is_some_and(|taken| !std::mem::replace(taken, true))
    }) && parameters
        .iter()
        .zip(&given)
        .all(|(parameter, given)| *given || parameter.default_value.is_some())
}

/// Marks the calls that mean a type `statements` declare, where the name alone does not say so.
fn mark_type_calls(statements: &mut [Statement]) {
    let declared_at: HashMap<String, usize> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::TypeDeclaration { name, range, .. } => {
                Some((name.clone(), range.start.offset))
            }
            _ => None,
        })
        .collect();
    if declared_at.is_empty() {
        return;
    }
    let own_copies = own_copies(statements);
    for_each_expression_mut(statements, &mut |expression| {
        let Expression::Call {
            name,
            arguments,
            type_arguments: None,
            site,
            range,
            ..
        } = expression
        else {
            return;
        };
        let Some((of, member)) = name.split_once('.') else {
            return;
        };
        if declared_at
            .get(of)
            .is_none_or(|at| *at > range.start.offset)
        {
            return;
        }
        match member {
            "new" if registry::is_function(name) => name.push_str(OWN),
            // With nothing to copy, or where the script's method takes it, it is a method of a
            // variable called like the type. Under a builtin's name it has to be written as one.
            "copy" if arguments.is_empty() || own_copies.contains(&scopes::span(*range)) => {
                if !registry::is_function(name) {
                    return;
                }
                let mut end = range.start;
                let length = of.encode_utf16().count();
                end.offset += length;
                end.column += length;
                let head = SourceRange {
                    start: range.start,
                    end,
                };
                *expression = Expression::MethodCall {
                    receiver: Box::new(Expression::Identifier(of.to_owned(), head)),
                    name: member.to_owned(),
                    arguments: std::mem::take(arguments),
                    site: *site,
                    range: *range,
                    target: None,
                };
            }
            "copy" => name.push_str(OWN),
            _ => {}
        }
    });
}

/// Visits every expression of `statements`, a parameter's default included, which is no statement's
/// own expression.
fn for_each_expression_mut(statements: &mut [Statement], visit: &mut impl FnMut(&mut Expression)) {
    traversal::for_each_expression_mut(statements, visit);
    traversal::for_each_statement_mut(statements, &mut |statement| {
        if let Statement::Function { parameters, .. } = statement {
            for default in parameters
                .iter_mut()
                .filter_map(|p| p.default_value.as_mut())
            {
                traversal::walk_expression_mut(default, visit);
            }
        }
    });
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

/// The order `arguments` have as the parameters of the builtin `name`, for a call that names some of
/// them and may go to the script's function by those places. None for one that names none, that
/// names a parameter the builtin lacks, that leaves one out before another it gives, or of a builtin
/// that keeps such calls.
pub(super) fn places(name: &str, arguments: &[Argument]) -> Option<Vec<usize>> {
    if KEEP_NAMED_CALLS.contains(&name) || arguments.iter().all(|argument| argument.name.is_none())
    {
        return None;
    }
    let parameters = signatures::parameters(name)?;
    let mut order = vec![None; arguments.len()];
    for (at, argument) in arguments.iter().enumerate() {
        let place = match &argument.name {
            Some(label) => parameters.iter().position(|parameter| parameter == label)?,
            None => at,
        };
        let slot = order.get_mut(place)?;
        if slot.replace(at).is_some() {
            return None;
        }
    }
    order.into_iter().collect()
}

/// Marks the calls that mean the script's own type or function of a builtin's name and says, by call
/// site, what each of a function's may run. `imports`: the script imports a library, as the type
/// checker needs to know. Does nothing, and costs one look at the top level, for a script that
/// declares no type and no such function.
pub fn mark(statements: &mut [Statement], imports: bool) -> HashMap<usize, Arc<Overload>> {
    mark_type_calls(statements);
    let mut calls = HashMap::new();
    if declared_builtins(statements).is_empty() {
        return calls;
    }
    let checked = TypeChecker::check_program(statements, imports);
    // A callable's id is its position among the top-level functions (`Callables`).
    let declared_at: Vec<usize> = statements
        .iter()
        .filter(|statement| matches!(statement, Statement::Function { .. }))
        .map(|statement| statement.range().start.offset)
        .collect();
    for_each_expression_mut(statements, &mut |expression| {
        let Expression::Call {
            name,
            site,
            arguments,
            ..
        } = expression
        else {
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
        // By place they fit the script's function and the builtin alike, whichever the run takes.
        if let Some(order) = checked.by_place.get(site) {
            let mut written: Vec<Option<Argument>> = arguments.drain(..).map(Some).collect();
            arguments.extend(order.iter().filter_map(|&at| {
                written[at].take().map(|argument| Argument {
                    name: None,
                    name_range: None,
                    ..argument
                })
            }));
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

/// For the editor: what `source` calls under such a name, each call by the UTF-16 offset of its
/// name.
#[derive(Debug, Default)]
pub struct Calls {
    pub callees: HashMap<usize, Callee>,
    /// The script's calls taken by the builtin's parameter names: their labels are the builtin's,
    /// even where one is spelled like a parameter of the script's function.
    pub by_place: HashSet<usize>,
}

/// Empty for a script with no function of a builtin's name, or one that does not parse yet.
pub fn calls(source: &str) -> Calls {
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
        return Calls::default();
    }
    let declared: HashSet<String> = declared_builtins(&statements)
        .into_iter()
        .map(str::to_owned)
        .collect();
    if declared.is_empty() {
        return Calls::default();
    }
    let mut named = HashSet::new();
    traversal::for_each_expression_mut(&mut statements, &mut |expression| {
        if let Expression::Call {
            site, arguments, ..
        } = expression
            && arguments.iter().any(|argument| argument.name.is_some())
        {
            named.insert(*site);
        }
    });
    let overloads = mark(&mut statements, false);
    let mut found = Calls::default();
    traversal::for_each_expression_mut(&mut statements, &mut |expression| {
        if let Expression::Call {
            name,
            range,
            site,
            arguments,
            ..
        } = expression
            && declared.contains(split(name).0)
        {
            let callee = match overloads.get(site) {
                None => Callee::Builtin,
                Some(overload) if overload.or_builtin => Callee::Either,
                Some(_) => Callee::Own,
            };
            found.callees.insert(range.start.offset, callee);
            // `mark` takes the names off a call it reads by place, and off no other.
            if callee != Callee::Builtin
                && named.contains(site)
                && arguments.iter().all(|argument| argument.name.is_none())
            {
                found.by_place.insert(range.start.offset);
            }
        }
    });
    found
}
