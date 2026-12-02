//! Rules about how functions and methods are declared, which need no types: where a declaration may
//! sit, what a method's receiver must look like and which overloads can coexist. TradingView
//! documents the scope and overload rules (User-defined functions page) and that a method's first
//! parameter must declare its type (Methods page); it documents none of the messages, so the texts
//! here are this app's own. Recursion needs to know which declaration a call selects, so the type
//! checker reports it.

use std::collections::{HashMap, HashSet};

use crate::pine::syntax::ast::{FunctionKind, Parameter, Qualifier, Statement, TypeRef};
use crate::pine::syntax::traversal::nested_blocks;
use crate::pine::{Diagnostic, DiagnosticCategory, SourceRange};

/// What tells two declarations of one name apart: the type and qualifier of every required parameter.
/// Optional parameters and parameter names do not count.
type Required = Vec<(Option<TypeRef>, Qualifier)>;

struct Declaration<'a> {
    name: &'a str,
    kind: FunctionKind,
    parameters: &'a [Parameter],
    range: SourceRange,
}

/// Checks every function and method in `statements`. `exported` is the set of names the script
/// exports (only a library may).
pub fn validate(statements: &[Statement], exported: &HashSet<String>) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for statement in statements {
        misplaced(statement, &mut diagnostics);
    }
    let declarations: Vec<Declaration> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Function {
                name,
                kind,
                parameters,
                range,
                ..
            } => Some(Declaration {
                name,
                kind: *kind,
                parameters,
                range: *range,
            }),
            _ => None,
        })
        .collect();
    for declaration in &declarations {
        if declaration.kind == FunctionKind::Method {
            receiver(declaration, &mut diagnostics);
        }
        if exported.contains(declaration.name) {
            exported_parameters(declaration, &mut diagnostics);
        }
    }
    overloads(&declarations, &mut diagnostics);
    if !exported.is_empty() {
        exported_inputs(statements, exported, &mut diagnostics);
    }
    diagnostics
}

fn is_input_call(name: &str) -> bool {
    name == "input" || name.starts_with("input.")
}

/// What `exported_inputs` knows of one function of a library.
struct Facts<'a> {
    name: &'a str,
    kind: FunctionKind,
    range: SourceRange,
    exported: bool,
    /// The first input call its own body makes.
    input_call: Option<SourceRange>,
    /// The calls of its body that might be a library function: a plain name, or a method.
    calls: Vec<(String, SourceRange)>,
    /// A variable declared with an input that its own body reads.
    reads: Option<String>,
}

/// The names a function's body brings in: its parameters and every variable it declares.
fn local_names(parameters: &[Parameter], body: &[Statement]) -> HashSet<String> {
    fn walk(body: &[Statement], names: &mut HashSet<String>) {
        for statement in body {
            match statement {
                Statement::Declaration { name, .. } => {
                    names.insert(name.clone());
                }
                Statement::TupleDeclaration {
                    names: declared, ..
                } => {
                    names.extend(declared.iter().cloned());
                }
                Statement::ForRange { variable, .. } => {
                    names.insert(variable.clone());
                }
                Statement::ForIn { index, value, .. } => {
                    names.extend(index.iter().cloned());
                    names.insert(value.clone());
                }
                _ => {}
            }
            for block in crate::pine::syntax::traversal::blocks_within(statement) {
                walk(block, names);
            }
        }
    }
    let mut names: HashSet<String> = parameters.iter().map(|p| p.name.clone()).collect();
    walk(body, &mut names);
    names
}

/// A library's exported function may not contain an input call, directly or through a function it
/// calls, nor read a variable declared with one (TradingView, probed 2026-12-02; its words). A
/// parameter or a local named like such a variable is not that variable. A call that could be one of
/// several overloads counts only when every one of them does, so a valid library is never refused
/// for what it does not call.
fn exported_inputs(
    statements: &[Statement],
    exported: &HashSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    use crate::pine::syntax::ast::Expression;
    use crate::pine::syntax::traversal::{for_each_call_site, for_each_identifier};
    let input_variables: HashSet<&str> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Declaration {
                name,
                value: Expression::Call { name: function, .. },
                ..
            } if is_input_call(function) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    let mut facts: Vec<Facts> = Vec::new();
    for statement in statements {
        let Statement::Function {
            name,
            kind,
            parameters,
            body,
            range,
            ..
        } = statement
        else {
            continue;
        };
        let locals = local_names(parameters, body);
        let mut input_call = None;
        let mut calls = Vec::new();
        for_each_call_site(body, &mut |site| {
            let head = site.name.split('.').next().unwrap_or("");
            if is_input_call(site.name) && !locals.contains(head) {
                input_call.get_or_insert(site.range);
            } else {
                calls.push((site.name.to_owned(), site.range));
            }
        });
        let mut reads = None;
        for_each_identifier(body, &mut |identifier, _| {
            if reads.is_none()
                && !locals.contains(identifier)
                && input_variables.contains(identifier)
            {
                reads = Some(identifier.to_owned());
            }
        });
        facts.push(Facts {
            name,
            kind: *kind,
            range: *range,
            exported: exported.contains(name),
            input_call,
            calls,
            reads,
        });
    }
    // The functions a call could be: the functions of that name, or for `x.name(...)` its methods.
    let candidates = |callee: &str| -> Vec<usize> {
        let (member, wanted) = match callee.rsplit_once('.') {
            Some((_, member)) => (member, FunctionKind::Method),
            None => (callee, FunctionKind::Function),
        };
        facts
            .iter()
            .enumerate()
            .filter(|(_, fact)| fact.name == member && fact.kind == wanted)
            .map(|(at, _)| at)
            .collect()
    };
    // Spread "reaches an input" and "reads an input variable" along the calls until nothing changes.
    let mut reaches: Vec<bool> = facts.iter().map(|fact| fact.input_call.is_some()).collect();
    let mut reading: Vec<Option<String>> = facts.iter().map(|fact| fact.reads.clone()).collect();
    loop {
        let mut changed = false;
        for at in 0..facts.len() {
            for (callee, _) in &facts[at].calls {
                let options = candidates(callee);
                if options.is_empty() {
                    continue;
                }
                if !reaches[at] && options.iter().all(|option| reaches[*option]) {
                    reaches[at] = true;
                    changed = true;
                }
                if reading[at].is_none() && options.iter().all(|option| reading[*option].is_some())
                {
                    reading[at] = reading[options[0]].clone();
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    for (at, fact) in facts.iter().enumerate() {
        if !fact.exported {
            continue;
        }
        let name = fact.name;
        // One error for the call that is, or leads to, an input.
        let offending = fact.input_call.or_else(|| {
            fact.calls.iter().find_map(|(callee, call_range)| {
                let options = candidates(callee);
                (!options.is_empty() && options.iter().all(|option| reaches[*option]))
                    .then_some(*call_range)
            })
        });
        if let Some(range) = offending {
            diagnostics.push(error(
                "PINE3076",
                format!("Exported function \"{name}\" contains input call."),
                range,
            ));
        }
        if let Some(variable) = &reading[at] {
            diagnostics.push(error(
                "PINE3076",
                format!(
                    "The exported function \"{name}\" depends on the \"{variable}\" input variable, which is not allowed."
                ),
                fact.range,
            ));
        }
    }
}

fn error(code: &str, message: String, range: SourceRange) -> Diagnostic {
    Diagnostic::error(code, DiagnosticCategory::Semantic, message, range)
}

fn noun(kind: FunctionKind) -> &'static str {
    match kind {
        FunctionKind::Function => "function",
        FunctionKind::Method => "method",
    }
}

/// A function or method declared inside another statement: only the global scope may declare them.
fn misplaced(statement: &Statement, diagnostics: &mut Vec<Diagnostic>) {
    for block in nested_blocks(statement) {
        for inner in block {
            if let Statement::Function {
                name, kind, range, ..
            } = inner
            {
                diagnostics.push(error(
                    "PINE3061",
                    format!(
                        "The {} '{name}' must be declared in the global scope.",
                        noun(*kind)
                    ),
                    *range,
                ));
            }
            misplaced(inner, diagnostics);
        }
    }
}

/// A method's first parameter is the receiver, and the type it declares is what the method attaches to.
fn receiver(declaration: &Declaration, diagnostics: &mut Vec<Diagnostic>) {
    let name = declaration.name;
    match declaration.parameters.first() {
        None => diagnostics.push(error(
            "PINE3060",
            format!("The method '{name}' needs a receiver: declare its first parameter with a type."),
            declaration.range,
        )),
        Some(first) if first.type_ref.is_none() => diagnostics.push(error(
            "PINE3060",
            format!(
                "The receiver of the method '{name}' (its first parameter, '{}') must declare its type: it is the type the method attaches to.",
                first.name
            ),
            declaration.range,
        )),
        Some(_) => {}
    }
}

/// An exported function or method declares the type of every parameter.
fn exported_parameters(declaration: &Declaration, diagnostics: &mut Vec<Diagnostic>) {
    for (index, parameter) in declaration.parameters.iter().enumerate() {
        // A method's untyped receiver is already reported as such.
        let receiver = declaration.kind == FunctionKind::Method && index == 0;
        if parameter.type_ref.is_none() && !receiver {
            diagnostics.push(error(
                "PINE3062",
                format!(
                    "The parameter '{}' of the exported {} '{}' must declare its type.",
                    parameter.name,
                    noun(declaration.kind),
                    declaration.name
                ),
                declaration.range,
            ));
        }
    }
}

fn required(parameters: &[Parameter]) -> Required {
    parameters
        .iter()
        .filter(|parameter| parameter.default_value.is_none())
        .map(|parameter| {
            (
                parameter.type_ref.clone(),
                parameter.qualifier.unwrap_or(Qualifier::Series),
            )
        })
        .collect()
}

/// Two declarations of one name conflict when their required parameters have the same types and
/// qualifiers, which includes the same count; names and optional parameters do not tell them apart.
fn overloads(declarations: &[Declaration], diagnostics: &mut Vec<Diagnostic>) {
    let mut seen: HashMap<&str, Vec<Required>> = HashMap::new();
    for declaration in declarations {
        let signature = required(declaration.parameters);
        let known = seen.entry(declaration.name).or_default();
        if known.contains(&signature) {
            diagnostics.push(error(
                "PINE3024",
                format!(
                    "The {} '{}' is already declared with the same required parameters: overloads must differ in how many required parameters they take or in a parameter's type or qualifier.",
                    noun(declaration.kind),
                    declaration.name
                ),
                declaration.range,
            ));
        }
        known.push(signature);
    }
}
