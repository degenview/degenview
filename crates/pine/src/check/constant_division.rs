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
//! comes from an input, or is the parameter of a function called with 0. It also compiles where a
//! constant condition rules the division out: `z != 0 ? close / z : 0.0`, `z != 0 and close / z > 1`,
//! `false ? close / math.abs(0) : close` (2026-12-20). A literal `0` is refused even there.
//!
//! So variables, `math.abs` and `int` are followed only in code that is certain to run: not in a
//! block, not in a ternary's arm or the right side of `and`/`or` unless the condition folds to run
//! it, and not in a `switch` condition after the first. Elsewhere only what folds by itself from
//! literals and builtin constants is refused. TradingView also refuses some of what that leaves
//! (`close > 0 ? close / z : 0.0`), but telling those apart needs every constant condition it can
//! fold, and a wrong rule here stops a working script from compiling.
//!
//! Only what was measured is refused, for that reason. Also left to the run: a name assigned inside
//! any block, a tuple's names, a `varip` or a `var` that is reassigned, an object's field, and any
//! other builtin call.

use std::collections::{HashMap, HashSet};

use crate::compiler::{Folding, constant_value, folded};
use crate::runtime::operators;
use crate::runtime::session::Session;
use crate::runtime::value::RuntimeValue;
use crate::syntax::ast::{
    AssignmentOperator, BinaryOperator, DeclarationMode, Expression, Statement,
};
use crate::syntax::traversal::{
    assigned_names, blocks_within, children, expressions, for_each_nested_block,
};
use crate::{Diagnostic, DiagnosticCategory, SourceRange};

const DIVISION_BY_ZERO: &str = "CE10224";

/// The constant values of the script's variables, by name.
type Known = HashMap<String, RuntimeValue>;

pub fn validate(statements: &[Statement]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut flow = Flow::new(statements);
    for statement in statements {
        visit_statement(statement, Some(&flow.known), &mut diagnostics);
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
                        .and_then(|(old, value)| operators::apply(*op, old, &value).ok())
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

/// The names that may be followed where the check stands, or None in code that is not certain to
/// run, where only what folds by itself is refused.
type Scope<'a> = Option<&'a Known>;

/// A block below the script's own level, which may never run.
fn visit_block(statements: &[Statement], diagnostics: &mut Vec<Diagnostic>) {
    for statement in statements {
        visit_statement(statement, None, diagnostics);
    }
}

fn visit_statement(statement: &Statement, known: Scope, diagnostics: &mut Vec<Diagnostic>) {
    // A field's default is read where its type is declared, not where the script stands there:
    // whether TradingView follows a variable into it is unmeasured.
    let known = known.filter(|_| !matches!(statement, Statement::TypeDeclaration { .. }));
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
    // A `switch` reads its subject and first condition; the rest only if none matched before.
    let certain = match statement {
        Statement::Switch { subject, .. } => usize::from(subject.is_some()) + 1,
        _ => usize::MAX,
    };
    for (index, expression) in expressions(statement).into_iter().enumerate() {
        let known = known.filter(|_| index < certain);
        visit_expression(expression, known, diagnostics);
    }
    for_each_nested_block(statement, |block| visit_block(block, diagnostics));
}

fn visit_expression(expression: &Expression, known: Scope, diagnostics: &mut Vec<Diagnostic>) {
    match expression {
        Expression::Binary {
            op,
            lhs,
            rhs,
            range,
        } => {
            if *op == BinaryOperator::Divide && is_zero(rhs, known) {
                diagnostics.push(division_by_zero(*range));
            }
            visit_expression(lhs, known, diagnostics);
            let rhs_scope = match op {
                BinaryOperator::And => known.filter(|known| truth(lhs, known) == Some(true)),
                BinaryOperator::Or => known.filter(|known| truth(lhs, known) == Some(false)),
                _ => known,
            };
            visit_expression(rhs, rhs_scope, diagnostics);
        }
        Expression::Ternary {
            condition,
            when_true,
            when_false,
            ..
        } => {
            visit_expression(condition, known, diagnostics);
            let holds = known.and_then(|known| truth(condition, known));
            let when_true_scope = known.filter(|_| holds == Some(true));
            visit_expression(when_true, when_true_scope, diagnostics);
            let when_false_scope = known.filter(|_| holds == Some(false));
            visit_expression(when_false, when_false_scope, diagnostics);
        }
        Expression::Statement(statement, _) => {
            visit_block(std::slice::from_ref(statement.as_ref()), diagnostics);
        }
        _ => {
            for child in children(expression) {
                visit_expression(child, known, diagnostics);
            }
        }
    }
}

/// Whether the condition holds, where `known` settles it.
fn truth(condition: &Expression, known: &Known) -> Option<bool> {
    Session::truth(folded(condition, known, Folding::Numbers)?)
}

fn division_by_zero(range: SourceRange) -> Diagnostic {
    Diagnostic::error(
        DIVISION_BY_ZERO,
        DiagnosticCategory::Semantic,
        "Division by zero".to_string(),
        range,
    )
}

/// Whether the expression folds to zero (or minus zero).
fn is_zero(expression: &Expression, known: Scope) -> bool {
    let value = match known {
        Some(known) => folded(expression, known, Folding::Numbers),
        None => constant_value(expression, &Known::new()),
    };
    match value {
        Some(RuntimeValue::Int(value)) => value == 0,
        Some(RuntimeValue::Float(value)) => value == 0.0,
        _ => false,
    }
}
