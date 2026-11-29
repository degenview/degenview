//! Warnings about calls that skip bars, with TradingView's three codes and texts.
//!
//! A function that keeps state from the bars it ran on (`ta.sma`, `math.sum`, `fixnan`, and a script
//! function or method that calls one, however indirectly) has holes in that state when a bar skips
//! the call. `ta.tr` only reads the previous bar and keeps nothing.
//!
//! TradingView runs three separate checks, so one call can get two warnings. Measured on
//! TradingView (Pine v6, 2026-11-29):
//!
//! - `CW10002`: anywhere in the right operand of `and`/`or`, at any depth.
//! - `CW10003`: anywhere in a local block (an `if`, `else`, `switch` arm, loop or `once` body), at
//!   any depth. The condition of an `if` or `while`, the bounds of a `for`, a `switch` subject and
//!   the first test of a chain belong to the scope they are written in.
//! - `CW10004`: the value of a ternary arm, or the condition of an `else if` or of a `switch` arm
//!   after the first. Only a call that *is* that value counts: it is followed through operators,
//!   nested ternaries and a method's receiver, not into a call's arguments or a history reference
//!   (`c ? math.abs(ta.sma(close, 3)) : na` and `c ? ta.sma(close, 3)[1] : na` do not warn).
//!
//! The body of a user function is not a conditional place by itself; the places inside it are, and a
//! call of the function is judged where it is written.
//!
//! Not measured: functions of imported libraries (never warned about here) and the field read of a
//! call's result (treated like a method's receiver).

use std::collections::HashMap;

use crate::pine::runtime::call_binding::route_of;
use crate::pine::syntax::ast::{BinaryOperator, Expression, Route, Statement};
use crate::pine::syntax::traversal::{children, expressions, for_each_call_site};
use crate::pine::{Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourceRange};

/// The warnings for `statements`, a script's top level. `resolutions` is the type checker's: the
/// definition each call site picked, by its position among the top-level functions.
pub fn validate(statements: &[Statement], resolutions: &HashMap<usize, usize>) -> Vec<Diagnostic> {
    let functions: Vec<(&str, &[Statement])> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Function { name, body, .. } => Some((name.as_str(), body.as_slice())),
            _ => None,
        })
        .collect();
    let mut walker = Walker {
        resolutions,
        stateful: stateful_functions(&functions, resolutions),
        functions,
        warnings: Vec::new(),
    };
    walker.block(statements, Place::default());
    walker.warnings
}

/// Whether each of `functions` keeps state: it calls a builtin that does, or a function that does.
fn stateful_functions(
    functions: &[(&str, &[Statement])],
    resolutions: &HashMap<usize, usize>,
) -> Vec<bool> {
    let mut stateful = vec![false; functions.len()];
    loop {
        let mut changed = false;
        for (id, (_, body)) in functions.iter().enumerate() {
            if stateful[id] {
                continue;
            }
            for_each_call_site(body, &mut |call| {
                let keeps = match resolutions.get(&call.site) {
                    Some(&callee) => stateful[callee],
                    None => !call.method && builtin_keeps_state(call.name),
                };
                if keeps && !stateful[id] {
                    stateful[id] = true;
                    changed = true;
                }
            });
        }
        if !changed {
            return stateful;
        }
    }
}

/// Whether the builtin `name` keeps state from the bars it ran on: the `ta` families (`math.sum`
/// and `fixnan` are evaluated by them), but for `ta.tr` and `runtime.error`.
fn builtin_keeps_state(name: &str) -> bool {
    !matches!(name, "ta.tr" | "runtime.error")
        && matches!(
            route_of(name),
            Some(Route::TaTable | Route::TaExtra | Route::TaInline)
        )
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
    /// The place of a local block written here.
    fn block(self) -> Self {
        Self {
            local_block: true,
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

    /// A call's argument or a history reference: no longer the value of the branch around it.
    fn consumed(self) -> Self {
        Self {
            branch_value: false,
            ..self
        }
    }
}

struct Walker<'a> {
    resolutions: &'a HashMap<usize, usize>,
    functions: Vec<(&'a str, &'a [Statement])>,
    stateful: Vec<bool>,
    warnings: Vec<Diagnostic>,
}

impl Walker<'_> {
    fn block(&mut self, statements: &[Statement], place: Place) {
        for statement in statements {
            self.statement(statement, place);
        }
    }

    fn statement(&mut self, statement: &Statement, place: Place) {
        match statement {
            Statement::Conditional { .. } => self.conditional(statement, place, place),
            Statement::ForRange {
                from,
                to,
                step,
                body,
                ..
            } => {
                for bound in [from, to].into_iter().chain(step) {
                    self.expression(bound, place);
                }
                self.block(body, place.block());
            }
            Statement::ForIn {
                collection, body, ..
            } => {
                self.expression(collection, place);
                self.block(body, place.block());
            }
            Statement::WhileLoop {
                condition, body, ..
            } => {
                self.expression(condition, place);
                self.block(body, place.block());
            }
            Statement::Once {
                condition, body, ..
            } => {
                if let Some(condition) = condition {
                    self.expression(condition, place);
                }
                self.block(body, place.block());
            }
            Statement::Switch { subject, arms, .. } => {
                if let Some(subject) = subject {
                    self.expression(subject, place);
                }
                for (index, arm) in arms.iter().enumerate() {
                    if let Some(condition) = &arm.condition {
                        let test = if index == 0 { place } else { place.branch() };
                        self.expression(condition, test);
                    }
                    self.block(&arm.body, place.block());
                }
            }
            Statement::Function { body, .. } => self.block(body, Place::default()),
            other => {
                for expression in expressions(other) {
                    self.expression(expression, place);
                }
            }
        }
    }

    /// An `if` whose condition is written at `test`. The `else if`s chained to it are tests of the
    /// same chain at `place`, not an `if` inside an `else` block.
    fn conditional(&mut self, statement: &Statement, place: Place, test: Place) {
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
        self.block(when_true, place.block());
        if *else_if {
            for chained in when_false {
                self.conditional(chained, place, place.branch());
            }
        } else {
            self.block(when_false, place.block());
        }
    }

    fn expression(&mut self, expression: &Expression, place: Place) {
        match expression {
            Expression::Ternary {
                condition,
                when_true,
                when_false,
                ..
            } => {
                self.expression(condition, place);
                self.expression(when_true, place.branch());
                self.expression(when_false, place.branch());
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
                self.expression(receiver, place);
                for argument in arguments {
                    self.expression(&argument.value, place.consumed());
                }
            }
            Expression::History { base, offset, .. } => {
                self.expression(base, place.consumed());
                self.expression(offset, place.consumed());
            }
            Expression::Statement(statement, _) => self.statement(statement, place),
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
        let name = match self.resolutions.get(&site) {
            Some(&id) if self.stateful[id] => self.functions[id].0,
            None if builtin_keeps_state(written) => written,
            _ => return,
        };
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
    const PRELUDE: &str = "c = close > open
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
            ("while x < 0\n    x += ta.sma(close, 3)", &["3:ta.sma"]),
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
