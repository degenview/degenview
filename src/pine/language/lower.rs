//! Writes the meaning a version gives to an expression into the tree, once, after it is checked.
//! The interpreter then evaluates every program the same way.

use std::collections::HashSet;

use super::LanguageVersion;
use crate::pine::SourceRange;
use crate::pine::syntax::ast::{
    AssignmentOperator, BinaryOperator, Expression, Literal, Statement, UnaryOperator,
};
use crate::pine::syntax::traversal::{for_each_expression_mut, for_each_statement_mut};

/// The nodes the type checker found to read differently in the script's version. An expression is
/// named by where it is in memory, which holds from the check to [`apply`]: nothing moves the tree
/// in between.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sites {
    /// Numbers that stand for a bool.
    pub truths: HashSet<usize>,
    /// `a / b` of two constant ints.
    pub truncations: HashSet<usize>,
    /// `x /= b` of the same, by the source offset the statement starts at.
    pub truncated_assignments: HashSet<usize>,
    /// Calls whose `transp` does nothing, by call site: the colour is worked out at run time.
    pub inert_transparency: HashSet<usize>,
}

impl Sites {
    pub fn of(expression: &Expression) -> usize {
        std::ptr::from_ref(expression) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.truths.is_empty()
            && self.truncations.is_empty()
            && self.truncated_assignments.is_empty()
            && self.inert_transparency.is_empty()
    }
}

/// Writes the casts and integer divisions of `sites` into `statements`.
pub fn apply(statements: &mut [Statement], sites: &Sites) {
    if sites.is_empty() {
        return;
    }
    // Outer first: the node a cast moves is no longer at a recorded address, so the operator is
    // changed before the cast wraps it, and its operands are still where they were.
    for_each_expression_mut(statements, &mut |expression| {
        let at = Sites::of(expression);
        if let Expression::Call {
            site, arguments, ..
        } = expression
            && sites.inert_transparency.contains(site)
        {
            arguments.retain(|argument| argument.name.as_deref() != Some("transp"));
        }
        if sites.truncations.contains(&at)
            && let Expression::Binary { op, .. } = expression
        {
            *op = BinaryOperator::TruncDivide;
        }
        if sites.truths.contains(&at) {
            let range = expression.range();
            let operand = std::mem::replace(expression, Expression::Literal(Literal::Na, range));
            *expression = Expression::Unary {
                op: UnaryOperator::Truth,
                operand: Box::new(operand),
                range,
            };
        }
    });
    for_each_statement_mut(statements, &mut |statement| {
        if let Statement::Assignment { op, range, .. } = statement
            && sites.truncated_assignments.contains(&range.start.offset)
        {
            *op = AssignmentOperator::Compound(BinaryOperator::TruncDivide);
        }
    });
}

/// Puts the values of the built-in colours that a version spells differently where the script
/// names them. Runs on the parsed tree, so that everything after it sees the colour.
pub fn colors(statements: &mut [Statement], language: LanguageVersion) {
    let colors = language.rules().colors;
    if colors.is_empty() {
        return;
    }
    let mut write = |expression: &mut Expression| {
        if let Expression::Identifier(name, range) = expression
            && let Some((_, color)) = colors.iter().find(|(known, _)| known == name)
        {
            *expression = literal(*color, *range);
        }
    };
    for_each_expression_mut(statements, &mut write);
    // A parameter's default is not among a statement's expressions.
    for_each_statement_mut(statements, &mut |statement| {
        if let Statement::Function { parameters, .. } = statement {
            for default in parameters
                .iter_mut()
                .filter_map(|p| p.default_value.as_mut())
            {
                crate::pine::syntax::traversal::walk_expression_mut(default, &mut write);
            }
        }
    });
}

fn literal(color: u32, range: SourceRange) -> Expression {
    Expression::Literal(Literal::Color(color), range)
}
