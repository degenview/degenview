//! `x / 0`: TradingView refuses a division whose divisor is zero when the script compiles (error
//! CE10224, "Division by zero"): `1.0 / 0.0`, `close / (1 - 1)`, `close / (true ? 0 : 1)` and
//! `x /= 0` do not compile; `close % 0`, `x %= 0` and a divisor that is only zero at run time do
//! (probes V7 U1 and P18, 2026-12-01). The divisor is folded from literals and builtin constants
//! only. TradingView also follows variables and calls (`z = 0` then `close / z`, `z := 0`,
//! `math.abs(0)`); that needs a data-flow pass and is not checked here.

use std::collections::HashMap;

use crate::pine::compiler::constant_value;
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::ast::{AssignmentOperator, BinaryOperator, Expression, Statement};
use crate::pine::syntax::traversal::{children, expressions, for_each_nested_block};
use crate::pine::{Diagnostic, DiagnosticCategory, SourceRange};

const DIVISION_BY_ZERO: &str = "CE10224";

pub fn validate(statements: &[Statement]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    visit_block(statements, &mut diagnostics);
    diagnostics.sort_by_key(|diagnostic| diagnostic.range.start.offset);
    diagnostics
}

fn visit_block(statements: &[Statement], diagnostics: &mut Vec<Diagnostic>) {
    for statement in statements {
        if let Statement::Assignment {
            op, value, range, ..
        }
        | Statement::FieldAssignment {
            op, value, range, ..
        } = statement
            && *op == AssignmentOperator::Compound(BinaryOperator::Divide)
            && is_zero(value)
        {
            diagnostics.push(division_by_zero(*range));
        }
        for expression in expressions(statement) {
            visit_expression(expression, diagnostics);
        }
        for_each_nested_block(statement, |block| visit_block(block, diagnostics));
    }
}

fn visit_expression(expression: &Expression, diagnostics: &mut Vec<Diagnostic>) {
    if let Expression::Binary {
        op: BinaryOperator::Divide,
        rhs,
        range,
        ..
    } = expression
        && is_zero(rhs)
    {
        diagnostics.push(division_by_zero(*range));
    }
    if let Expression::Statement(statement, _) = expression {
        visit_block(std::slice::from_ref(statement.as_ref()), diagnostics);
    }
    for child in children(expression) {
        visit_expression(child, diagnostics);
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

/// Whether the expression folds to zero (or minus zero) without knowing any of the script's names.
fn is_zero(expression: &Expression) -> bool {
    match constant_value(expression, &HashMap::new()) {
        Some(RuntimeValue::Int(value)) => value == 0,
        Some(RuntimeValue::Float(value)) => value == 0.0,
        _ => false,
    }
}
