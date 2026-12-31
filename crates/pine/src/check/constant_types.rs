//! TradingView's constant types: the builtin constants that are not a plain string or number,
//! such as `plot.linestyle_solid` (`plot_line_style`) or `barmerge.gaps_on`. There is no empty
//! value of such a type: `?:` and `:=` cannot set one against `na`, and an `if` or `switch`
//! that hands one on needs an `else` or a default arm, none of its arms giving `na`, however
//! deeply nested. Nor can what decides between its arms change from bar to bar, and a `for`
//! cannot end in such a value (all measured on TradingView). An `if` or `switch` that stands
//! alone, its value unused, is not judged.

use crate::syntax::ast::{BinaryOperator, Expression, Literal, Statement};
use crate::{Diagnostic, DiagnosticCategory, SourceRange};
use std::collections::{HashMap, HashSet};

/// The builtin constants of a constant type, by the start of their name.
const PREFIXES: &[&str] = &[
    "plot.style_",
    "plot.linestyle_",
    "hline.style_",
    "display.",
    "barmerge.",
    "scale.",
    "settlement_as_close.",
    "backadjustment.",
    "text.format_",
];

/// The ones that share their namespace with plain constants.
const NAMES: &[&str] = &[
    "order.ascending",
    "order.descending",
    "strategy.long",
    "strategy.short",
];

/// Whether each name in sight holds a value of a constant type.
type Names = HashMap<String, bool>;

const NA: &str = "A constant such as `plot.linestyle_solid` cannot be set against `na`.";

const FOR: &str = "A `for` loop cannot end in a constant such as `plot.linestyle_solid`.";

fn is_na(expression: &Expression) -> bool {
    matches!(expression, Expression::Literal(Literal::Na, _))
}

/// Whether `statement`, as a block's last line, can give `na`: itself, or through an arm of a
/// structure however deep.
fn gives_na(statement: &Statement) -> bool {
    let arm_gives = |arm: &[Statement]| arm.last().is_some_and(gives_na);
    match statement {
        Statement::Expression(expression) => is_na(expression),
        Statement::Conditional {
            when_true,
            when_false,
            ..
        } => arm_gives(when_true) || arm_gives(when_false),
        Statement::Switch { arms, .. } => arms.iter().any(|arm| arm_gives(&arm.body)),
        Statement::ForRange { body, .. }
        | Statement::ForIn { body, .. }
        | Statement::WhileLoop { body, .. } => arm_gives(body),
        _ => false,
    }
}

/// The last line `statement` comes to: a `while` hands on its own, as a `for` around it sees it.
fn past_whiles(statement: &Statement) -> &Statement {
    match statement {
        Statement::WhileLoop { body, .. } => body.last().map_or(statement, past_whiles),
        _ => statement,
    }
}

fn is_structure(statement: &Statement) -> bool {
    statement.is_loop()
        || matches!(
            statement,
            Statement::Conditional { .. } | Statement::Switch { .. }
        )
}

/// `series` holds the conditions that change from bar to bar, by the offset they start at.
pub fn check(statements: &[Statement], series: &HashSet<usize>) -> Vec<Diagnostic> {
    let mut checker = Checker {
        series: series.clone(),
        ..Checker::default()
    };
    checker.block(statements, &mut Names::new());
    checker.diagnostics
}

#[derive(Default)]
struct Checker {
    diagnostics: Vec<Diagnostic>,
    series: HashSet<usize>,
    /// The script's functions whose body gives a value of a constant type.
    functions: HashMap<String, bool>,
    /// What [`Checker::block`] answered for each block walked, by its last statement. Asked for
    /// again when a structure's arms are judged: walking them a second time would double the
    /// work at every level of nesting.
    tails: HashMap<*const Statement, bool>,
}

impl Checker {
    /// Checks `statements`; returns whether the last one gives a value of a constant type, were
    /// it used.
    fn block(&mut self, statements: &[Statement], names: &mut Names) -> bool {
        let mut gives = false;
        for (at, statement) in statements.iter().enumerate() {
            gives = self.statement(statement, names, at + 1 == statements.len());
        }
        if let Some(last) = statements.last() {
            self.tails.insert(last, gives);
        }
        gives
    }

    /// Whether the block, already walked, ends in a value of a constant type.
    fn tail_is_constant(&self, statements: &[Statement]) -> bool {
        statements
            .last()
            .is_some_and(|last| self.tails.get(&std::ptr::from_ref(last)) == Some(&true))
    }

    fn inner(&mut self, statements: &[Statement], names: &Names) -> bool {
        self.block(statements, &mut names.clone())
    }

    /// Checks `statement`. `is_last` says its value may be its block's, which is when an
    /// expression statement's value matters.
    fn statement(&mut self, statement: &Statement, names: &mut Names, is_last: bool) -> bool {
        match statement {
            Statement::Declaration { name, value, .. } => {
                let held = self.value(value, names);
                names.insert(name.clone(), held);
                held
            }
            Statement::Assignment { name, value, .. } => {
                let mut held = self.value(value, names);
                if names.get(name) == Some(&true) {
                    if is_na(value) {
                        self.report(NA, value.range());
                    }
                    held = true;
                }
                names.insert(name.clone(), held);
                held
            }
            Statement::Expression(expression) => is_last && self.expression(expression, names),
            Statement::TupleDeclaration {
                names: bound,
                value,
                ..
            } => {
                self.value(value, names);
                for name in bound {
                    names.insert(name.clone(), false);
                }
                false
            }
            Statement::Function {
                name,
                parameters,
                body,
                ..
            } => {
                let mut inner = names.clone();
                for parameter in parameters {
                    inner.insert(parameter.name.clone(), false);
                }
                let gives = self.block(body, &mut inner);
                // The body's last structure is the function's value, called or not.
                if let Some(last) = body.last() {
                    self.require_every_path(last);
                }
                // A call by the name may run any of its overloads, so all of them have to.
                *self.functions.entry(name.clone()).or_insert(gives) &= gives;
                false
            }
            Statement::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let a = self.inner(when_true, names);
                let b = self.inner(when_false, names);
                a || b
            }
            Statement::Switch { arms, .. } => {
                let mut gives = false;
                for arm in arms {
                    gives |= self.inner(&arm.body, names);
                }
                gives
            }
            Statement::WhileLoop { body, .. } | Statement::Once { body, .. } => {
                self.inner(body, names)
            }
            Statement::ForRange { variable, body, .. } => {
                self.for_body(body, [Some(variable), None], names)
            }
            Statement::ForIn {
                index, value, body, ..
            } => self.for_body(body, [index.as_ref(), Some(value)], names),
            // `scale.big` of the script's own `enum scale` is no builtin.
            Statement::TypeDeclaration { name, .. } | Statement::EnumDeclaration { name, .. } => {
                names.insert(name.clone(), false);
                false
            }
            Statement::FieldAssignment { .. } | Statement::LoopControl(..) => false,
        }
    }

    /// Checks a `for` body, in which its variables hide any builtin of their names.
    fn for_body(
        &mut self,
        body: &[Statement],
        variables: [Option<&String>; 2],
        names: &Names,
    ) -> bool {
        let mut inner = names.clone();
        for variable in variables.into_iter().flatten() {
            inner.insert(variable.clone(), false);
        }
        let gives = self.block(body, &mut inner);
        // TradingView lets an `if`, `switch` or loop be the last line, and nothing else.
        if gives
            && let Some(last) = body.last()
            && !is_structure(past_whiles(last))
        {
            self.report(FOR, last.range());
        }
        gives
    }

    /// Checks an expression whose value is used.
    fn value(&mut self, expression: &Expression, names: &Names) -> bool {
        let gives = self.expression(expression, names);
        if let Expression::Statement(statement, _) = expression {
            self.require_every_path(statement);
        }
        gives
    }

    /// Whether `expression` is of a constant type.
    fn expression(&mut self, expression: &Expression, names: &Names) -> bool {
        match expression {
            Expression::Identifier(name, _) => match names.get(name) {
                Some(&held) => held,
                // A field of a variable is no builtin, whatever it is called.
                None if name
                    .split_once('.')
                    .is_some_and(|(head, _)| names.contains_key(head)) =>
                {
                    false
                }
                None => {
                    PREFIXES.iter().any(|prefix| name.starts_with(prefix))
                        || NAMES.contains(&name.as_str())
                }
            },
            Expression::Ternary {
                when_true,
                when_false,
                ..
            } => {
                let a = self.expression(when_true, names);
                let b = self.expression(when_false, names);
                if (a && is_na(when_false)) || (b && is_na(when_true)) {
                    self.report(NA, expression.range());
                }
                a || b
            }
            // `display.all - display.status_line` is a `display` still; a comparison is a bool.
            Expression::Binary { lhs, op, rhs, .. } => {
                let a = self.expression(lhs, names);
                let b = self.expression(rhs, names);
                matches!(op, BinaryOperator::Add | BinaryOperator::Subtract) && (a || b)
            }
            Expression::History { base, .. } => self.expression(base, names),
            Expression::Call { name, .. } => self.functions.get(name) == Some(&true),
            Expression::Statement(statement, _) => {
                let mut inner = names.clone();
                self.statement(statement, &mut inner, true)
            }
            _ => false,
        }
    }

    /// Reports an `if` or `switch` used as a value that hands on a constant type and can give
    /// nothing instead: on the way through one of its arms, or past all of them.
    fn require_every_path(&mut self, statement: &Statement) {
        let (arms, has_default): (Vec<&[Statement]>, bool) = match statement {
            Statement::Conditional {
                when_true,
                when_false,
                ..
            } => (vec![when_true, when_false], !when_false.is_empty()),
            Statement::Switch { arms, .. } => (
                arms.iter().map(|arm| arm.body.as_slice()).collect(),
                arms.iter().any(|arm| arm.condition.is_none()),
            ),
            // A loop's value is its last line's, so what that line needs holds there too.
            Statement::WhileLoop { body, .. } => {
                if let Some(last) = body.last() {
                    self.require_every_path(last);
                }
                return;
            }
            Statement::ForRange { body, .. } | Statement::ForIn { body, .. } => {
                let Some(last) = body.last() else {
                    return;
                };
                self.require_every_path(last);
                // A `for` whose value is used cannot end in one at all; a last line that is no
                // structure is reported with the loop itself.
                if is_structure(past_whiles(last)) && self.tail_is_constant(body) {
                    self.report(FOR, last.range());
                }
                return;
            }
            _ => return,
        };
        // An arm's last line is its value, so a structure there is used as well.
        let mut gives = false;
        let mut na = false;
        for arm in arms {
            let Some(last) = arm.last() else {
                continue;
            };
            na |= gives_na(last);
            gives |= self.tail_is_constant(arm);
            self.require_every_path(last);
        }
        if !gives {
            return;
        }
        if self.varies(statement) {
            self.report(
                "An `if` or `switch` that gives a constant such as `plot.linestyle_solid` cannot be decided by a `series` value.",
                statement.range(),
            );
        } else if na {
            self.report(NA, statement.range());
        } else if !has_default {
            self.report(
                "An `if` or `switch` that gives a constant such as `plot.linestyle_solid` needs an `else` or a `=>` default arm.",
                statement.range(),
            );
        }
    }

    /// Whether what decides which value `statement` gives changes from bar to bar.
    fn varies(&self, statement: &Statement) -> bool {
        let series =
            |expression: &Expression| self.series.contains(&expression.range().start.offset);
        let arm_varies = |arm: &[Statement]| arm.last().is_some_and(|last| self.varies(last));
        match statement {
            Statement::Conditional {
                condition,
                when_true,
                when_false,
                ..
            } => series(condition) || arm_varies(when_true) || arm_varies(when_false),
            Statement::Switch { subject, arms, .. } => {
                subject.as_ref().is_some_and(series)
                    || arms.iter().any(|arm| {
                        arm.condition.as_ref().is_some_and(series) || arm_varies(&arm.body)
                    })
            }
            Statement::ForRange { body, .. }
            | Statement::ForIn { body, .. }
            | Statement::WhileLoop { body, .. } => arm_varies(body),
            _ => false,
        }
    }

    fn report(&mut self, message: &str, range: SourceRange) {
        self.diagnostics.push(Diagnostic::error(
            "PINE3078",
            DiagnosticCategory::Semantic,
            message,
            range,
        ));
    }
}
