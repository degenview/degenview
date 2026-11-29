//! Warnings about calls that skip bars, with TradingView's three codes and texts.
//!
//! A function that keeps state from the bars it ran on has holes in that state when a bar skips the
//! call: `ta.*` (but `ta.tr`, which only reads the previous bar), `math.sum`, `fixnan`, and a script
//! function or method that calls one, however indirectly, or reads the history of a series of its
//! own (`source[1]` of a typed parameter, a local or a global; not `close[1]`).
//!
//! TradingView runs three separate checks, so one call can get two warnings. Measured on
//! TradingView (Pine v6, 2026-11-29):
//!
//! - `CW10002`: anywhere in the right operand of `and`/`or`, at any depth, whatever the left side
//!   is. Not in the condition of a ternary written there (`c or (ta.change(close) > 0 ? a : b)`),
//!   nor in the receiver of a method or field (`c and make().total()` warns for `total` only).
//! - `CW10003`: anywhere in a local block that a bar can skip, at any depth: the body of a loop, or
//!   of an `if`, `switch` arm, `while` or `once` decided by a series. The condition of an `if` or
//!   `while`, the bounds of a `for`, a `switch` subject and the first test of a chain belong to the
//!   scope they are written in.
//! - `CW10004`: the value of a ternary arm whose condition is a series, or the condition of an `else
//!   if` or `switch` arm that follows a series one. Only a call that *is* that value counts: it is
//!   followed through operators, nested ternaries and a method's receiver, not into a call's
//!   arguments or a history reference (`c ? math.abs(ta.sma(close, 3)) : na` and
//!   `c ? ta.sma(close, 3)[1] : na` do not warn).
//!
//! A branch decided by an input, a constant or `syminfo` takes the same path on every bar, so only
//! `CW10002` is raised there (`series`). An `else` block and a `switch` default follow the first
//! condition of their chain.
//!
//! Two measured corners are not copied: a function reading a `var float x = 0.0` global in
//! `if x > 0` is silent on TradingView even after `x := close`, and in a `for` body TradingView
//! also warns when the condition's variable is only assigned a series further down the loop.
//!
//! Not measured: functions of imported libraries, which are never warned about here.

use std::collections::HashMap;

use super::series::{Summary, Values, builtin_keeps_state};
use crate::pine::syntax::ast::{BinaryOperator, Expression, Qualifier, Statement, SwitchArm};
use crate::pine::syntax::traversal::{children, expressions};
use crate::pine::{Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourceRange};

/// The warnings for `statements`, a script's top level. `resolutions` is the type checker's: the
/// definition each call site picked, by its position among the top-level functions.
pub fn validate(statements: &[Statement], resolutions: &HashMap<usize, usize>) -> Vec<Diagnostic> {
    let mut walker = Walker {
        values: Values::new(resolutions),
        keeps_state: false,
        warnings: Vec::new(),
    };
    for statement in statements {
        walker.statement(statement, Place::default());
    }
    walker.warnings
}

/// Where an expression is written, as far as it decides which warnings a call there gets.
#[derive(Clone, Copy, Default)]
struct Place {
    /// In the right operand of `and`/`or`.
    lazy_operand: bool,
    /// In a local block.
    local_block: bool,
    /// The value of a ternary arm or of a later test of a chain.
    branch_value: bool,
}

impl Place {
    /// The place of a local block written here, which a bar can skip if `skippable`.
    fn block(self, skippable: bool) -> Self {
        Self {
            local_block: self.local_block || skippable,
            branch_value: false,
            ..self
        }
    }

    /// A ternary arm, or a test that runs only when the ones before it failed.
    fn branch(self) -> Self {
        Self {
            branch_value: true,
            ..self
        }
    }

    /// A ternary's condition, which an `and`/`or` around the ternary does not reach.
    fn condition(self) -> Self {
        Self {
            lazy_operand: false,
            ..self
        }
    }

    /// What a method is called on or a field is read from, which an `and`/`or` around it does not
    /// reach either.
    fn receiver(self) -> Self {
        Self {
            lazy_operand: false,
            ..self
        }
    }

    /// A call's argument or a history reference: no longer the value of the branch around it.
    fn consumed(self) -> Self {
        Self {
            branch_value: false,
            ..self
        }
    }
}

struct Walker<'a> {
    values: Values<'a>,
    /// Whether the function being walked has done something that keeps state.
    keeps_state: bool,
    warnings: Vec<Diagnostic>,
}

/// Walking a statement or a block also answers whether the value it gives can change.
impl<'a> Walker<'a> {
    /// A local block, which a bar can skip if `skippable`.
    fn block(&mut self, statements: &'a [Statement], place: Place, skippable: bool) -> bool {
        let place = place.block(skippable);
        self.values.enter();
        let mut varies = false;
        for statement in statements {
            varies = self.statement(statement, place);
        }
        self.values.leave();
        varies
    }

    fn statement(&mut self, statement: &'a Statement, place: Place) -> bool {
        match statement {
            Statement::Declaration {
                name,
                annotation,
                value,
                ..
            } => {
                self.expression(value, place);
                let varies =
                    annotation.qualifier == Some(Qualifier::Series) || self.values.varies(value);
                self.values.declare(name, varies);
                varies
            }
            Statement::TupleDeclaration { names, value, .. } => {
                self.expression(value, place);
                let varies = self.values.varies(value);
                for name in names {
                    self.values.declare(name, varies);
                }
                varies
            }
            Statement::Assignment { name, value, .. } => {
                self.expression(value, place);
                // Assigned only on some bars, the variable differs from bar to bar.
                let varies = place.local_block || self.values.varies(value);
                self.values.assign(name, varies);
                varies
            }
            Statement::Expression(expression) => {
                self.expression(expression, place);
                self.values.varies(expression)
            }
            Statement::Conditional { condition, .. } => {
                let first = self.values.varies(condition);
                self.conditional(statement, place, place, false, first)
            }
            Statement::ForRange {
                variable,
                from,
                to,
                step,
                body,
                ..
            } => {
                for bound in [from, to].into_iter().chain(step) {
                    self.expression(bound, place);
                }
                self.values.enter();
                self.values.declare(variable, true);
                self.block(body, place, true);
                self.values.leave();
                true
            }
            Statement::ForIn {
                index,
                value,
                collection,
                body,
                ..
            } => {
                self.expression(collection, place);
                self.values.enter();
                for name in index.iter().chain([value]) {
                    self.values.declare(name, true);
                }
                self.block(body, place, true);
                self.values.leave();
                true
            }
            Statement::WhileLoop {
                condition, body, ..
            } => {
                self.expression(condition, place);
                let skippable = self.values.varies(condition);
                self.block(body, place, skippable);
                true
            }
            Statement::Once {
                condition, body, ..
            } => {
                if let Some(condition) = condition {
                    self.expression(condition, place);
                }
                let skippable = condition.as_ref().is_some_and(|c| self.values.varies(c));
                self.block(body, place, skippable);
                true
            }
            Statement::Switch { subject, arms, .. } => self.switch(subject.as_ref(), arms, place),
            Statement::Function {
                name,
                parameters,
                body,
                ..
            } => {
                self.values.enter();
                for parameter in parameters {
                    self.values.declare_parameter(parameter);
                }
                self.keeps_state = false;
                let mut varies = false;
                // The body is not a conditional place by itself.
                for statement in body {
                    varies = self.statement(statement, Place::default());
                }
                self.values.leave();
                self.values.define(Summary {
                    name,
                    varies,
                    keeps_state: std::mem::take(&mut self.keeps_state),
                });
                false
            }
            other => {
                for expression in expressions(other) {
                    self.expression(expression, place);
                }
                false
            }
        }
    }

    /// An `if` whose condition is written at `test`. The `else if`s chained to it are tests of the
    /// same chain at `place`, not an `if` inside an `else` block. `chain` says whether an earlier
    /// condition of the chain varies, `first` whether its first one does.
    fn conditional(
        &mut self,
        statement: &'a Statement,
        place: Place,
        test: Place,
        chain: bool,
        first: bool,
    ) -> bool {
        let Statement::Conditional {
            condition,
            when_true,
            when_false,
            else_if,
            ..
        } = statement
        else {
            return self.statement(statement, place);
        };
        self.expression(condition, test);
        let chain = chain || self.values.varies(condition);
        let mut varies = self.block(when_true, place, chain) || chain;
        if *else_if {
            let later = if chain { place.branch() } else { place };
            for chained in when_false {
                varies |= self.conditional(chained, place, later, chain, first);
            }
        } else {
            varies |= self.block(when_false, place, first);
        }
        varies
    }

    fn switch(
        &mut self,
        subject: Option<&'a Expression>,
        arms: &'a [SwitchArm],
        place: Place,
    ) -> bool {
        if let Some(subject) = subject {
            self.expression(subject, place);
        }
        let subject = subject.is_some_and(|s| self.values.varies(s));
        let first = subject
            || arms
                .first()
                .and_then(|arm| arm.condition.as_ref())
                .is_some_and(|c| self.values.varies(c));
        let mut chain = subject;
        let mut varies = false;
        for (index, arm) in arms.iter().enumerate() {
            let skippable = match &arm.condition {
                Some(condition) => {
                    let later = index > 0 && chain;
                    self.expression(condition, if later { place.branch() } else { place });
                    chain |= self.values.varies(condition);
                    chain
                }
                None => first,
            };
            varies |= self.block(&arm.body, place, skippable) || skippable;
        }
        varies
    }

    fn expression(&mut self, expression: &'a Expression, place: Place) {
        match expression {
            Expression::Ternary {
                condition,
                when_true,
                when_false,
                ..
            } => {
                self.expression(condition, place.condition());
                let arm = if self.values.varies(condition) {
                    place.branch()
                } else {
                    place
                };
                self.expression(when_true, arm);
                self.expression(when_false, arm);
            }
            Expression::Binary {
                lhs,
                op: BinaryOperator::And | BinaryOperator::Or,
                rhs,
                ..
            } => {
                self.expression(lhs, place);
                let right = Place {
                    lazy_operand: true,
                    ..place
                };
                self.expression(rhs, right);
            }
            Expression::Call {
                name,
                arguments,
                site,
                range,
                ..
            } => {
                self.call(name, *site, *range, place);
                for argument in arguments {
                    self.expression(&argument.value, place.consumed());
                }
            }
            Expression::MethodCall {
                receiver,
                name,
                arguments,
                site,
                range,
                ..
            } => {
                self.call(name, *site, *range, place);
                self.expression(receiver, place.receiver());
                for argument in arguments {
                    self.expression(&argument.value, place.consumed());
                }
            }
            Expression::History { base, offset, .. } => {
                self.keeps_state |= self.values.is_own_series(base);
                self.expression(base, place.consumed());
                self.expression(offset, place.consumed());
            }
            Expression::Member { base, .. } => self.expression(base, place.receiver()),
            Expression::Statement(statement, _) => {
                self.statement(statement, place);
            }
            other => {
                for child in children(other) {
                    self.expression(child, place);
                }
            }
        }
    }

    /// The warnings for one call written at `place`.
    fn call(&mut self, written: &str, site: usize, range: SourceRange, place: Place) {
        // A script's function or method goes by its own name (`close.mm()` is `mm`).
        let name = match self.values.callee(site) {
            Some(function) if function.keeps_state => function.name,
            None if builtin_keeps_state(written) => written,
            _ => return,
        };
        self.keeps_state = true;
        let consistency = |from: &str| {
            format!(
                "The function \"{name}\" should be called on each calculation for consistency. It is recommended to extract the call from {from}"
            )
        };
        let found = [
            place.lazy_operand.then(|| {
                (
                    "CW10002",
                    format!(
                        "The \"{name}()\" call inside the conditional expression might not execute on every bar, which can cause inconsistent calculations because the function depends on historical results. For consistency, assign the call's result to a global variable and use that variable in the expression instead."
                    ),
                )
            }),
            place
                .local_block
                .then(|| ("CW10003", consistency("this scope"))),
            place.branch_value.then(|| {
                (
                    "CW10004",
                    consistency("the ternary operator or from the scope"),
                )
            }),
        ];
        self.warnings.extend(
            found
                .into_iter()
                .flatten()
                .map(|(code, message)| Diagnostic {
                    code: code.to_owned(),
                    severity: DiagnosticSeverity::Warning,
                    category: DiagnosticCategory::Semantic,
                    message,
                    range,
                }),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::pine::compiler::{self, NoLibraries};
    use crate::pine::syntax::token::{DiagnosticSeverity, Limits};

    /// The definitions the cases below may call, after `c = close > open`.
    const PRELUDE: &str = "fixed = input.bool(true)
c = close > open
d = close > 1
x = 0.0
sma3() => ta.sma(close, 3)
through() => sma3() + 1
summing() => math.sum(close, 3)
unused() =>
    n = ta.sma(close, 3)
    1
history() => ta.sma(close, 3)[1]
plain() => close * 2
back() => close[1]
range_only() => ta.tr + 1
counter() =>
    var int n = 0
    n += 1
    n
identity(float s) => s
method average(float s) => ta.sma(s, 3)
glob = close * 2
back_of_parameter(float s) => s[1]
back_of_untyped(s) => s[1]
back_of_local() =>
    y = close * 2
    y[1]
back_of_global() => glob[1]
trend() => close > open
setting() => fixed
method doubled(float s) => s * 2
type Holder
    float v
made() => Holder.new(ta.sma(close, 3))
over(float s) => ta.sma(s, 3)
over(string s) => s
";

    /// The warnings `body` raises, as `code:function`, in source order.
    fn found(body: &str) -> Vec<String> {
        let source = format!("//@version=6\nindicator(\"T\")\n{PRELUDE}{body}\nplot(x)");
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        let errors: Vec<_> = program
            .diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .collect();
        assert!(errors.is_empty(), "{body}: {errors:?}");
        let own = PRELUDE.lines().count() + 2;
        program
            .diagnostics
            .iter()
            .filter(|d| d.code.starts_with("CW1000") && d.range.start.line > own)
            .map(|d| {
                let name = d.message.split('"').nth(1).unwrap();
                format!("{}:{}", &d.code[6..], name.trim_end_matches("()"))
            })
            .collect()
    }

    /// Each case was measured on TradingView: which calls it marks and with which code.
    fn check(cases: &[(&str, &[&str])]) {
        for (body, expected) in cases {
            assert_eq!(found(body), *expected, "{body}");
        }
    }

    #[test]
    fn the_messages_are_trading_views() {
        let source = "//@version=6\nindicator(\"T\")\nc = close > open\nx = 0.0\nif c\n    x := c and ta.sma(close, 3) > 0 ? ta.ema(close, 3) : 0\nplot(x)";
        let messages: Vec<String> = compiler::compile(source, Limits::default(), &NoLibraries)
            .diagnostics
            .into_iter()
            .inspect(|d| assert_eq!(d.severity, DiagnosticSeverity::Warning))
            .map(|d| format!("{} {}", d.code, d.message))
            .collect();
        assert_eq!(
            messages,
            [
                "CW10002 The \"ta.sma()\" call inside the conditional expression might not execute on every bar, which can cause inconsistent calculations because the function depends on historical results. For consistency, assign the call's result to a global variable and use that variable in the expression instead.",
                "CW10003 The function \"ta.sma\" should be called on each calculation for consistency. It is recommended to extract the call from this scope",
                "CW10003 The function \"ta.ema\" should be called on each calculation for consistency. It is recommended to extract the call from this scope",
                "CW10004 The function \"ta.ema\" should be called on each calculation for consistency. It is recommended to extract the call from the ternary operator or from the scope",
            ]
        );
    }

    #[test]
    fn the_right_side_of_and_or_warns_at_any_depth() {
        check(&[
            ("a = c and ta.sma(close, 3) > 0", &["2:ta.sma"]),
            ("a = c or ta.sma(close, 3) > 0", &["2:ta.sma"]),
            ("a = c and math.abs(ta.sma(close, 3)) > 0", &["2:ta.sma"]),
            ("a = c and ta.sma(close, 3)[1] > 0", &["2:ta.sma"]),
            (
                "if c and ta.crossover(close, open)\n    x := 1",
                &["2:ta.crossover"],
            ),
            ("a = c and sma3() > 0", &["2:sma3"]),
            ("a = c and close.average() > 0", &["2:average"]),
            ("a = ta.falling(close, 2) and c", &[]),
            ("a = c or (ta.crossover(close, open) ? c : d)", &[]),
            ("a = c and math.abs(ta.sma(close, 3) > 0 ? 1 : 2) > 0", &[]),
            (
                "a = c or (c ? ta.crossover(close, open) : d)",
                &["2:ta.crossover", "4:ta.crossover"],
            ),
            (
                "a = c and ((c and ta.rising(close, 2)) ? c : d)",
                &["2:ta.rising"],
            ),
            (
                "x := c ? (d and ta.sma(close, 3)[1] > 0 ? 1 : 2) : 3",
                &["2:ta.sma"],
            ),
            (
                "x := c ? (d and ta.sma(close, 3) > 0 ? 1 : 2) : 3",
                &["2:ta.sma", "4:ta.sma"],
            ),
        ]);
    }

    #[test]
    fn the_right_side_of_and_or_does_not_reach_a_receiver() {
        check(&[
            ("a = c and sma3().average() > 0", &["2:average"]),
            ("a = c and sma3().doubled() > 0", &[]),
            ("a = c and made().v > 0", &[]),
            ("a = c and (sma3() + 1).doubled() > 0", &[]),
            // A local block and a ternary arm do reach it.
            ("if c\n    x := sma3().average()", &["3:average", "3:sma3"]),
            ("x := c ? made().v : na", &["4:made"]),
            ("x := c ? sma3().doubled() : na", &["4:sma3"]),
        ]);
    }

    #[test]
    fn a_local_block_warns_at_any_depth() {
        check(&[
            ("if c\n    x := ta.sma(close, 3)", &["3:ta.sma"]),
            ("if c\n    x := identity(ta.sma(close, 3))", &["3:ta.sma"]),
            (
                "if c\n    x := 1\nelse\n    x := ta.sma(close, 3)",
                &["3:ta.sma"],
            ),
            (
                "if c\n    if ta.cross(close, open)\n        x := 1",
                &["3:ta.cross"],
            ),
            (
                "x := if c\n    ta.sma(close, 3)\nelse\n    0.0",
                &["3:ta.sma"],
            ),
            (
                "x := switch\n    c => ta.sma(close, 3)\n    => 0.0",
                &["3:ta.sma"],
            ),
            (
                "x := switch\n    c => 1.0\n    => ta.sma(close, 3)",
                &["3:ta.sma"],
            ),
            (
                "for i = 0 to 1\n    x += ta.sma(close, 3)[1]",
                &["3:ta.sma"],
            ),
            (
                "for v in array.from(1.0)\n    x += ta.sma(close, 3)",
                &["3:ta.sma"],
            ),
            ("while c\n    x += ta.sma(close, 3)", &["3:ta.sma"]),
            ("once c\n    x += ta.sma(close, 3)", &["3:ta.sma"]),
            (
                "f() =>\n    if d\n        x + ta.sma(close, 3)\n    else\n        0.0\nx := f()",
                &["3:ta.sma"],
            ),
            (
                "if c\n    x := c ? ta.sma(close, 3) : 0.0",
                &["3:ta.sma", "4:ta.sma"],
            ),
        ]);
    }

    #[test]
    fn the_value_of_a_branch_warns() {
        check(&[
            ("x := c ? ta.sma(close, 3) : na", &["4:ta.sma"]),
            ("x := c ? na : ta.sma(close, 3)", &["4:ta.sma"]),
            ("x := c ? -ta.sma(close, 3) * 2 : na", &["4:ta.sma"]),
            ("x := c ? ta.sma(close, 3) > 0 ? 1 : 0 : 0", &["4:ta.sma"]),
            (
                "x := c ? ta.change(ta.sma(close, 3)) : na",
                &["4:ta.change"],
            ),
            ("x := identity(c ? ta.sma(close, 3) : 1.0)", &["4:ta.sma"]),
            (
                "x := c ? ta.ema(close, 3) + ta.sma(close, 3)[1] : na",
                &["4:ta.ema"],
            ),
            ("x := c ? close.average() : na", &["4:average"]),
            (
                "if c\n    x := 1\nelse if ta.change(close) > 0\n    x := 2",
                &["4:ta.change"],
            ),
            (
                "x := switch bar_index\n    1 => 1.0\n    ta.barssince(c) => 2.0\n    => 0.0",
                &["4:ta.barssince"],
            ),
            (
                "x := switch\n    c => 1.0\n    ta.cross(close, open) => 2.0\n    => 0.0",
                &["4:ta.cross"],
            ),
        ]);
    }

    #[test]
    fn a_call_that_is_not_the_value_of_a_branch_does_not_warn() {
        check(&[
            ("x := c ? math.abs(ta.sma(close, 3)) : na", &[]),
            ("x := c ? nz(ta.sma(close, 3)) : na", &[]),
            ("x := c ? identity(sma3()) : na", &[]),
            ("x := c ? ta.sma(close, 3)[1] : na", &[]),
            ("x := c ? (ta.sma(close, 3) + 1)[1] : na", &[]),
            ("x := c ? sma3()[1] : na", &[]),
            (
                "x := c ? request.security(syminfo.tickerid, \"D\", ta.sma(close, 3)) : na",
                &[],
            ),
            (
                "if c\n    x := 1\nelse if math.abs(ta.sma(close, 3)) > 0\n    x := 2",
                &[],
            ),
            (
                "x := switch bar_index\n    1 => 1.0\n    int(ta.sma(close, 3)) => 2.0\n    => 0.0",
                &[],
            ),
        ]);
    }

    #[test]
    fn calls_made_on_every_calculation_do_not_warn() {
        check(&[
            ("x := ta.sma(close, 3)", &[]),
            ("x := ta.sma(close, 3) > 1 ? 1 : 0", &[]),
            ("x := ta.sma(close, 3) > 1 and c ? 1 : 0", &[]),
            ("if ta.crossover(close, open)\n    x := 1", &[]),
            ("for i = 0 to int(ta.highest(close, 3))\n    x += i", &[]),
            ("while ta.highest(close, 3) > x\n    x += 1000000", &[]),
            ("once ta.sma(close, 3) > 0\n    x += 1", &[]),
            (
                "x := switch\n    ta.crossover(close, open) => 1.0\n    => 0.0",
                &[],
            ),
            ("var float first = ta.rsi(close, 3)", &[]),
        ]);
    }

    #[test]
    fn a_branch_that_cannot_change_does_not_warn() {
        check(&[
            ("x := fixed ? ta.sma(close, 3) : na", &[]),
            ("x := true ? ta.sma(close, 3) : na", &[]),
            ("x := syminfo.mintick > 0 ? ta.sma(close, 3) : na", &[]),
            ("x := timeframe.isintraday ? ta.sma(close, 3) : na", &[]),
            ("x := setting() ? ta.sma(close, 3) : na", &[]),
            ("n = 1\nn := 2\nx := n > 0 ? ta.sma(close, 3) : na", &[]),
            (
                "n = 1\nif fixed\n    n := 2\nx := n > 0 ? ta.sma(close, 3) : na",
                &[],
            ),
            (
                "n = 1\nx := n > 0 ? ta.sma(close, 3) : na\nn := bar_index",
                &[],
            ),
            (
                "var float never = 1.0\nx := never > 0 ? ta.sma(close, 3) : na",
                &[],
            ),
            (
                "if fixed\n    x := ta.sma(close, 3)\nelse\n    x := ta.ema(close, 3)",
                &[],
            ),
            ("while fixed\n    x := ta.sma(close, 3)", &[]),
            ("once fixed\n    x := ta.sma(close, 3)", &[]),
            ("once\n    x := ta.sma(close, 3)", &[]),
            (
                "x := switch\n    fixed => ta.sma(close, 3)\n    => 0.0",
                &[],
            ),
            (
                "x := switch syminfo.type\n    \"stock\" => ta.sma(close, 3)\n    => ta.ema(close, 3)",
                &[],
            ),
            ("g(kind) => kind ? ta.sma(close, 3) : 0.0\nx := g(c)", &[]),
            (
                "g(simple bool kind) => kind ? ta.sma(close, 3) : 0.0\nx := g(fixed)",
                &[],
            ),
            // `and`/`or` warn whatever the left side is.
            ("a = fixed and ta.sma(close, 3) > 0", &["2:ta.sma"]),
        ]);
    }

    #[test]
    fn a_branch_that_can_change_warns() {
        check(&[
            (
                "x := barstate.isfirst ? ta.sma(close, 3) : na",
                &["4:ta.sma"],
            ),
            ("x := trend() ? ta.sma(close, 3) : na", &["4:ta.sma"]),
            (
                "n = 1\nif c\n    n := 2\nx := n > 0 ? ta.sma(close, 3) : na",
                &["4:ta.sma"],
            ),
            (
                "n = 0\nfor i = 0 to 1\n    n += 1\nx := n > 0 ? ta.sma(close, 3) : na",
                &["4:ta.sma"],
            ),
            (
                "var bool seen = false\nseen := c\nx := seen ? ta.sma(close, 3) : na",
                &["4:ta.sma"],
            ),
            (
                "g(bool kind) => kind ? ta.sma(close, 3) : 0.0\nx := g(fixed)",
                &["4:ta.sma"],
            ),
            (
                "x := c ? (fixed ? ta.sma(close, 3) : 1.0) : 2.0",
                &["4:ta.sma"],
            ),
            (
                "if fixed\n    if c\n        x := ta.sma(close, 3)",
                &["3:ta.sma"],
            ),
            (
                "if c\n    if fixed\n        x := ta.sma(close, 3)",
                &["3:ta.sma"],
            ),
            (
                "if fixed\n    x := c ? ta.sma(close, 3) : 0.0",
                &["4:ta.sma"],
            ),
            ("for i = 0 to 1\n    x += ta.sma(close, 3)", &["3:ta.sma"]),
            (
                "if c\n    x := 1\nelse if fixed\n    x := ta.sma(close, 3)",
                &["3:ta.sma"],
            ),
            (
                "if fixed\n    x := 1\nelse if c\n    x := ta.sma(close, 3)\nelse\n    x := ta.ema(close, 3)",
                &["3:ta.sma"],
            ),
        ]);
    }

    #[test]
    fn a_function_that_reads_its_own_history_keeps_state() {
        check(&[
            (
                "x := c ? back_of_parameter(close) : 0.0",
                &["4:back_of_parameter"],
            ),
            ("x := c ? back_of_local() : 0.0", &["4:back_of_local"]),
            ("x := c ? back_of_global() : 0.0", &["4:back_of_global"]),
            ("x := c ? back_of_untyped(close) : 0.0", &[]),
            ("x := c ? back() : 0.0", &[]),
        ]);
    }

    #[test]
    fn which_calls_keep_state() {
        for call in [
            "ta.ema(close, 3)",
            "ta.cum(close)",
            "ta.max(close)",
            "ta.swma(close)",
            "ta.vwap(close)",
            "ta.pivothigh(2, 2)",
            "math.sum(close, 3)",
            "fixnan(close)",
            "sma3()",
            "through()",
            "summing()",
            "unused()",
            "history()",
            "over(close)",
        ] {
            let found = found(&format!("x := c ? {call} : 0.0"));
            assert_eq!(found.len(), 1, "{call}: {found:?}");
        }
        for call in [
            "ta.tr",
            "ta.tr(true)",
            "math.max(close, open)",
            "math.random()",
            "plain()",
            "back()",
            "range_only()",
            "counter()",
        ] {
            let found = found(&format!("x := c ? {call} : 0.0"));
            assert!(found.is_empty(), "{call}: {found:?}");
        }
        check(&[
            ("a = c and timeframe.change(\"W\")", &[]),
            ("a = c ? over(\"a\") : \"\"", &[]),
        ]);
    }
}
