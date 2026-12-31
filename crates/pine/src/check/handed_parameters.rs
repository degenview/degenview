//! Whether a function hands a parameter on to a call.
//!
//! TradingView calls a typed parameter without a qualifier `series`, unless the body passes it,
//! directly or through a variable, where only `simple` values fit (`ta.ema`'s length, a
//! `simple` parameter of another function): then it is `simple` throughout the body (measured
//! 2026-12-31). The checker does not know what every call asks of its arguments, so it leaves the
//! qualifier of a handed-on parameter unknown.

use std::collections::HashSet;

use crate::syntax::ast::{Expression, Statement};
use crate::syntax::traversal::{
    assigned_names, blocks_within, children, expressions, nested_blocks,
};

/// Whether `body` passes `parameter`, or a variable made from it, to a call.
pub fn is_handed_on(parameter: &str, body: &[Statement]) -> bool {
    let mut made = HashSet::from([parameter.to_owned()]);
    // A variable can be read above the line that gives it the parameter, in a loop.
    loop {
        let before = made.len();
        collect_made(body, &mut made);
        if made.len() == before {
            break;
        }
    }
    body.iter().any(|statement| hands_on(statement, &made))
}

/// Adds the names a declaration or assignment gives one of `made`.
fn collect_made(block: &[Statement], made: &mut HashSet<String>) {
    for statement in block {
        let (value, names) = match statement {
            Statement::Declaration { name, value, .. }
            | Statement::Assignment { name, value, .. } => (value, std::slice::from_ref(name)),
            Statement::TupleDeclaration { names, value, .. } => (value, names.as_slice()),
            _ => {
                // What a branch or loop sets is made from what decides it.
                if expressions(statement).into_iter().any(|e| reads(e, made)) {
                    for inner in nested_blocks(statement) {
                        made.extend(assigned_names(inner));
                    }
                }
                for inner in blocks_within(statement) {
                    collect_made(inner, made);
                }
                continue;
            }
        };
        if reads(value, made) {
            made.extend(names.iter().cloned());
        }
        for inner in blocks_within(statement) {
            collect_made(inner, made);
        }
    }
}

/// Whether `expression` reads one of `made`, anywhere inside it.
fn reads(expression: &Expression, made: &HashSet<String>) -> bool {
    match expression {
        Expression::Identifier(name, _) => names_one_of(name, made),
        Expression::Statement(statement, _) => statement_reads(statement, made),
        Expression::Call {
            name, arguments, ..
        } => names_one_of(name, made) || arguments.iter().any(|a| reads(&a.value, made)),
        other => children(other).into_iter().any(|child| reads(child, made)),
    }
}

fn statement_reads(statement: &Statement, made: &HashSet<String>) -> bool {
    expressions(statement).into_iter().any(|e| reads(e, made))
        // Its value blocks are inside those expressions: walking them again would double the
        // work at every level of nesting.
        || nested_blocks(statement)
            .into_iter()
            .flatten()
            .any(|inner| statement_reads(inner, made))
}

/// `p`, or `p.method` and `p.field`.
fn names_one_of(name: &str, made: &HashSet<String>) -> bool {
    made.contains(name.split('.').next().unwrap_or(name))
}

fn hands_on(statement: &Statement, made: &HashSet<String>) -> bool {
    expressions(statement)
        .into_iter()
        .any(|e| call_takes(e, made))
        || blocks_within(statement)
            .into_iter()
            .flatten()
            .any(|inner| hands_on(inner, made))
}

/// Whether a call inside `expression` is given one of `made`.
fn call_takes(expression: &Expression, made: &HashSet<String>) -> bool {
    match expression {
        Expression::Call { .. } | Expression::MethodCall { .. } => reads(expression, made),
        other => children(other)
            .into_iter()
            .any(|child| call_takes(child, made)),
    }
}
