//! Binds each call to what evaluates it, when the session is built.
//!
//! A call that nothing in the program can capture (no function, method, type or import alias of that
//! name or head) always means the same builtin, so its route is looked up once here
//! (`registry::route_of`) and stored on the call (`Expression::Call::route`).
//!
//! A dotted call no builtin answers is a method of the variable at its head (`levels.push(x)`, which
//! the parser reads as one name), so it is routed to that variable (`Route::Receiver`).
//!
//! A call this pass leaves alone is looked up each time it runs (`Session::call_by_name`): the script's own
//! functions and constructors, library calls, a builtin whose name or head the script also uses, and
//! debugger watch expressions (parsed separately, so never bound). Both ways end in the same
//! handler, `Session::call_routed`. The tests run every registered function both ways and compare.

pub(crate) mod hoist;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod total;

use std::collections::HashSet;

use crate::builtins::table::Route;
use crate::compiler::program::CompiledProgram;
use crate::compiler::registry;
use crate::syntax::ast::{Expression, Statement};

/// Call-site number to the position of the function or method the type checker resolved it to.
type Targets = std::collections::HashMap<usize, usize>;

/// What the names of the namespaces with no variables to call a method on begin with. An unknown
/// member of one is an unknown function, not a method of a variable of that name.
const NO_RECEIVERS: [&str; 6] = [
    "request.",
    "log.",
    "ticker.",
    "footprint.",
    "volume_row.",
    "chart.point",
];

fn is_in_a_namespace_without_receivers(name: &str) -> bool {
    NO_RECEIVERS.iter().any(|prefix| name.starts_with(prefix))
}

/// Whether the call written as `name` is a builtin: `Session::call_by_name` finds it before it looks for a
/// variable that has the member (`levels.push(x)`). A builtin keeps the name it is written with,
/// whatever a local called like its namespace is renamed to (`syntax::rename`), and the debugger's
/// expressions follow the same rule.
pub fn is_builtin_call(name: &str) -> bool {
    registry::route_of(name).is_some() || is_in_a_namespace_without_receivers(name)
}

/// Whether the call written as `name` in `program` is answered without reading a variable: a
/// builtin, a constructor of a type the program declares (`Zone.new`), or a function or constructor
/// of a library it imports (`lib.f`, `lib.Zone.new`). Such a call keeps its written name where a
/// local is called like its head; any other dotted call is a method of the variable at its head.
pub(crate) fn is_declared_call(program: &CompiledProgram, name: &str) -> bool {
    if is_builtin_call(name) || constructs(&program.statements, name) {
        return true;
    }
    let Some((alias, member)) = name.split_once('.') else {
        return false;
    };
    program
        .imports
        .iter()
        .filter(|import| import.alias == alias)
        .filter_map(|import| import.library.as_deref())
        .any(|library| {
            constructs(&library.statements, member)
                || library.statements.iter().any(|statement| {
                    matches!(statement, Statement::Function { name, .. } if name == member)
                })
        })
}

/// Whether `name` is `Type.new` for a type `statements` declare.
fn constructs(statements: &[Statement], name: &str) -> bool {
    name.strip_suffix(".new").is_some_and(|written| {
        statements.iter().any(|statement| {
            matches!(statement, Statement::TypeDeclaration { name, .. } if name == written)
        })
    })
}

/// Sets `route` on every call in `program` and in the libraries it imports.
pub fn bind(program: &mut CompiledProgram) {
    let mut captured = HashSet::new();
    collect_captured(program, &mut captured);
    // Only the script's own calls are resolved: a library's call sites are numbered apart and name
    // that library's functions.
    let targets = std::mem::take(&mut program.resolutions);
    bind_block(&mut program.statements, &captured, Some(&targets));
    for import in &mut program.imports {
        if let Some(library) = &mut import.library {
            bind_program(library, &captured);
        }
    }
}

/// Every name a script or one of its libraries can introduce that a call might then mean: its
/// functions, methods, types, enums and the aliases and exports of its imports. Variables are not
/// here: a builtin always wins over a variable receiver.
fn collect_captured(program: &CompiledProgram, captured: &mut HashSet<String>) {
    for statement in &program.statements {
        match statement {
            Statement::Function { name, .. }
            | Statement::TypeDeclaration { name, .. }
            | Statement::EnumDeclaration { name, .. } => {
                captured.insert(name.clone());
            }
            _ => {}
        }
    }
    captured.extend(program.method_names.iter().cloned());
    captured.extend(program.exported_names.iter().cloned());
    for import in &program.imports {
        captured.insert(import.alias.clone());
        if let Some(library) = &import.library {
            collect_captured(library, captured);
        }
    }
}

fn bind_program(program: &mut CompiledProgram, captured: &HashSet<String>) {
    bind_block(&mut program.statements, captured, None);
    for import in &mut program.imports {
        if let Some(library) = &mut import.library {
            bind_program(library, captured);
        }
    }
}

fn route_for(name: &str, captured: &HashSet<String>) -> Option<Route> {
    let head = name.split('.').next().unwrap_or(name);
    if captured.contains(name) || captured.contains(head) {
        return None;
    }
    registry::route_of(name).or_else(|| {
        (name.contains('.') && !is_in_a_namespace_without_receivers(name))
            .then_some(Route::Receiver)
    })
}

fn bind_block(statements: &mut [Statement], captured: &HashSet<String>, targets: Option<&Targets>) {
    for statement in statements {
        bind_statement(statement, captured, targets);
    }
}

fn bind_statement(
    statement: &mut Statement,
    captured: &HashSet<String>,
    targets: Option<&Targets>,
) {
    match statement {
        Statement::Declaration { value, .. }
        | Statement::Assignment { value, .. }
        | Statement::TupleDeclaration { value, .. } => bind_expression(value, captured, targets),
        Statement::FieldAssignment { target, value, .. } => {
            bind_expression(target, captured, targets);
            bind_expression(value, captured, targets);
        }
        Statement::Expression(expression) => bind_expression(expression, captured, targets),
        Statement::Conditional {
            condition,
            when_true,
            when_false,
            ..
        } => {
            bind_expression(condition, captured, targets);
            bind_block(when_true, captured, targets);
            bind_block(when_false, captured, targets);
        }
        Statement::ForRange {
            from,
            to,
            step,
            body,
            ..
        } => {
            bind_expression(from, captured, targets);
            bind_expression(to, captured, targets);
            if let Some(step) = step {
                bind_expression(step, captured, targets);
            }
            bind_block(body, captured, targets);
        }
        Statement::ForIn {
            collection, body, ..
        } => {
            bind_expression(collection, captured, targets);
            bind_block(body, captured, targets);
        }
        Statement::WhileLoop {
            condition, body, ..
        } => {
            bind_expression(condition, captured, targets);
            bind_block(body, captured, targets);
        }
        Statement::Once {
            condition, body, ..
        } => {
            if let Some(condition) = condition {
                bind_expression(condition, captured, targets);
            }
            bind_block(body, captured, targets);
        }
        Statement::Switch { subject, arms, .. } => {
            if let Some(subject) = subject {
                bind_expression(subject, captured, targets);
            }
            for arm in arms {
                if let Some(condition) = &mut arm.condition {
                    bind_expression(condition, captured, targets);
                }
                bind_block(&mut arm.body, captured, targets);
            }
        }
        Statement::LoopControl(..) | Statement::EnumDeclaration { .. } => {}
        Statement::TypeDeclaration { fields, .. } => {
            for field in fields {
                if let Some(default) = &mut field.default_value {
                    bind_expression(default, captured, targets);
                }
            }
        }
        Statement::Function {
            parameters, body, ..
        } => {
            for parameter in parameters {
                if let Some(default) = &mut parameter.default_value {
                    bind_expression(default, captured, targets);
                }
            }
            bind_block(body, captured, targets);
        }
    }
}

fn bind_expression(
    expression: &mut Expression,
    captured: &HashSet<String>,
    targets: Option<&Targets>,
) {
    match expression {
        Expression::Literal(..) | Expression::Identifier(..) => {}
        Expression::Unary { operand, .. } => bind_expression(operand, captured, targets),
        Expression::Binary { lhs, rhs, .. } => {
            bind_expression(lhs, captured, targets);
            bind_expression(rhs, captured, targets);
        }
        Expression::Ternary {
            condition,
            when_true,
            when_false,
            ..
        } => {
            bind_expression(condition, captured, targets);
            bind_expression(when_true, captured, targets);
            bind_expression(when_false, captured, targets);
        }
        Expression::Call {
            name,
            arguments,
            route,
            site,
            target,
            ..
        } => {
            *route = route_for(name, captured);
            *target = targets.and_then(|resolved| resolved.get(site).copied());
            for argument in arguments {
                bind_expression(&mut argument.value, captured, targets);
            }
        }
        Expression::History { base, offset, .. } => {
            bind_expression(base, captured, targets);
            bind_expression(offset, captured, targets);
        }
        Expression::Tuple(values, _) => {
            for value in values {
                bind_expression(value, captured, targets);
            }
        }
        Expression::Member { base, .. } => bind_expression(base, captured, targets),
        Expression::MethodCall {
            receiver,
            arguments,
            site,
            target,
            ..
        } => {
            *target = targets.and_then(|resolved| resolved.get(site).copied());
            bind_expression(receiver, captured, targets);
            for argument in arguments {
                bind_expression(&mut argument.value, captured, targets);
            }
        }
        Expression::Statement(statement, _) => bind_statement(statement, captured, targets),
    }
}
