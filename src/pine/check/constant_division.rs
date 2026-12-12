//! `x / 0`: TradingView refuses a division whose divisor it can prove is zero when the script
//! compiles (error CE10224, "Division by zero"). `close % 0`, `x %= 0` and a divisor that is only
//! zero at run time compile (probes V7 U1 and P18, 2026-12-01).
//!
//! The divisor is folded from literals, builtin constants, `math.abs` and `int` of a constant, and
//! the variables of the script's own level that straight-line code has made constant:
//!
//! - `z = 0`, `const int z = 0`, `float z = 0.0` and `var z = 0` then `close / z`;
//! - `y = z * 5` then `close / y`; `z = 1` then `z := 0` then `close / z`; `x /= z`;
//! - `math.abs(0)` and `int(0.5)`.
//!
//! It compiles when the variable is assigned inside an `if` (`z = 0`, `if close > 0` / `z := 1`),
//! comes from an input, or is the parameter of a function called with 0.
//!
//! Only what was measured is refused, because a wrong rule here stops a working script from
//! compiling. Everything else is left to the run: a name read inside a block, loop, `switch` arm or
//! function, a name assigned inside any block, a tuple's names, a `varip` or a `var` that is
//! reassigned, an object's field, and any other builtin call.

use std::collections::{HashMap, HashSet};

use crate::pine::compiler::{Folding, folded};
use crate::pine::runtime::operators;
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::ast::{
    AssignmentOperator, BinaryOperator, DeclarationMode, Expression, Statement,
};
use crate::pine::syntax::traversal::{
    assigned_names, blocks_within, children, expressions, for_each_nested_block,
};
use crate::pine::{Diagnostic, DiagnosticCategory, SourceRange};

const DIVISION_BY_ZERO: &str = "CE10224";

/// The constant values of the script's variables, by name.
type Known = HashMap<String, RuntimeValue>;

pub fn validate(statements: &[Statement]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut flow = Flow::new(statements);
    for statement in statements {
        visit_statement(statement, &flow.known, &mut diagnostics);
        flow.follow(statement);
    }
    diagnostics.sort_by_key(|diagnostic| diagnostic.range.start.offset);
    diagnostics
}

/// What the statements of the script's own level, run in order, have made constant so far.
struct Flow {
    known: Known,
    /// Names whose value is never taken as known: those assigned inside some block (whether that
    /// block runs is not known), and a `var` that is reassigned anywhere or a `varip`, which keep
    /// their value from one bar to the next.
    unfollowed: HashSet<String>,
}

impl Flow {
    fn new(statements: &[Statement]) -> Self {
        let mut unfollowed = HashSet::new();
        for statement in statements {
            for block in blocks_within(statement) {
                unfollowed.extend(assigned_names(block));
            }
        }
        let reassigned = assigned_names(statements);
        for statement in statements {
            if let Statement::Declaration { name, mode, .. } = statement
                && (*mode == DeclarationMode::Intrabar
                    || (*mode == DeclarationMode::Variable && reassigned.contains(name)))
            {
                unfollowed.insert(name.clone());
            }
        }
        Self {
            known: Known::new(),
            unfollowed,
        }
    }

    /// Takes what `statement` does to the names into account for the statements after it.
    fn follow(&mut self, statement: &Statement) {
        match statement {
            Statement::Declaration { name, value, .. } => {
                let value = self.value(value);
                self.set(name, value);
            }
            Statement::Assignment {
                name, op, value, ..
            } => {
                let value = self.value(value);
                let next = match op {
                    AssignmentOperator::Reassign => value,
                    AssignmentOperator::Compound(op) => self
                        .known
                        .get(name)
                        .zip(value)
                        .map(|(old, value)| operators::apply(*op, old, &value))
                        .filter(|result| *result != RuntimeValue::Na),
                };
                self.set(name, next);
            }
            Statement::TupleDeclaration { names, .. } => {
                for name in names {
                    self.known.remove(name);
                }
            }
            _ => {}
        }
    }

    fn value(&self, expression: &Expression) -> Option<RuntimeValue> {
        folded(expression, &self.known, Folding::Numbers)
    }

    fn set(&mut self, name: &str, value: Option<RuntimeValue>) {
        match value {
            Some(value) if !self.unfollowed.contains(name) => {
                self.known.insert(name.to_owned(), value);
            }
            _ => {
                self.known.remove(name);
            }
        }
    }
}

/// A block below the script's own level: no name is known there.
fn visit_block(statements: &[Statement], diagnostics: &mut Vec<Diagnostic>) {
    let known = Known::new();
    for statement in statements {
        visit_statement(statement, &known, diagnostics);
    }
}

fn visit_statement(statement: &Statement, known: &Known, diagnostics: &mut Vec<Diagnostic>) {
    // A field's default is read where its type is declared, not where the script stands there:
    // whether TradingView follows a variable into it is unmeasured.
    let nothing = Known::new();
    let known = if matches!(statement, Statement::TypeDeclaration { .. }) {
        &nothing
    } else {
        known
    };
    if let Statement::Assignment {
        op, value, range, ..
    }
    | Statement::FieldAssignment {
        op, value, range, ..
    } = statement
        && *op == AssignmentOperator::Compound(BinaryOperator::Divide)
        && is_zero(value, known)
    {
        diagnostics.push(division_by_zero(*range));
    }
    for expression in expressions(statement) {
        visit_expression(expression, known, diagnostics);
    }
    for_each_nested_block(statement, |block| visit_block(block, diagnostics));
}

fn visit_expression(expression: &Expression, known: &Known, diagnostics: &mut Vec<Diagnostic>) {
    if let Expression::Binary {
        op: BinaryOperator::Divide,
        rhs,
        range,
        ..
    } = expression
        && is_zero(rhs, known)
    {
        diagnostics.push(division_by_zero(*range));
    }
    if let Expression::Statement(statement, _) = expression {
        visit_block(std::slice::from_ref(statement.as_ref()), diagnostics);
    }
    for child in children(expression) {
        visit_expression(child, known, diagnostics);
    }
}

fn division_by_zero(range: SourceRange) -> Diagnostic {
    Diagnostic::error(
        DIVISION_BY_ZERO,
        DiagnosticCategory::Semantic,
        "Division by zero".to_string(),
        range,
    )
}

/// Whether the expression folds to zero (or minus zero) from `known` and what needs no name.
fn is_zero(expression: &Expression, known: &Known) -> bool {
    match folded(expression, known, Folding::Numbers) {
        Some(RuntimeValue::Int(value)) => value == 0,
        Some(RuntimeValue::Float(value)) => value == 0.0,
        _ => false,
    }
}
