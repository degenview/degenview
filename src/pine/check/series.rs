//! Which values can change from one bar to the next (Pine's `series`), as far as the warnings about
//! calls that skip bars need it (`execution_model`).
//!
//! A value is fixed for a run when it comes from constants, inputs, `syminfo`/`timeframe` and the
//! like, or from variables that hold only such values. A variable becomes series from where, in
//! source order, a series value is assigned to it or it is assigned in a block a bar can skip; a
//! reassignment alone does not make it one. A function's
//! parameter is series when it is declared with a type (and no `simple`, `input` or `const`); one
//! without a type is not. Measured on TradingView, which stays silent about a call skipped by a
//! condition that cannot change.

use std::collections::HashMap;

use crate::pine::compiler::symbol_catalog;
use crate::pine::runtime::call_binding::route_of;
use crate::pine::syntax::ast::{Expression, Parameter, Qualifier, Route};

/// What a call of one of the script's functions does, as seen from its definition.
#[derive(Clone, Copy)]
pub struct Summary<'a> {
    pub name: &'a str,
    /// Whether what it returns can change from bar to bar.
    pub varies: bool,
    /// Whether it keeps state from the bars it ran on.
    pub keeps_state: bool,
}

/// Whether the builtin `name` keeps state from the bars it ran on: the `ta` families (`math.sum`
/// and `fixnan` are evaluated by them), but for `ta.tr` and `runtime.error`.
pub fn builtin_keeps_state(name: &str) -> bool {
    !matches!(name, "ta.tr" | "runtime.error")
        && matches!(
            route_of(name),
            Some(Route::TaTable | Route::TaExtra | Route::TaInline)
        )
}

/// The names in scope and the functions defined so far.
pub struct Values<'a> {
    /// The type checker's: the definition each call site picked.
    resolutions: &'a HashMap<usize, usize>,
    /// Innermost last: each name and whether it can change.
    scopes: Vec<HashMap<&'a str, bool>>,
    /// The top-level functions walked so far, in source order, which is how `resolutions` numbers
    /// them. A call of one declared further down (which TradingView refuses) is not in here.
    functions: Vec<Summary<'a>>,
}

impl<'a> Values<'a> {
    pub fn new(resolutions: &'a HashMap<usize, usize>) -> Self {
        Self {
            resolutions,
            scopes: vec![HashMap::new()],
            functions: Vec::new(),
        }
    }

    pub fn enter(&mut self) {
        self.scopes.push(HashMap::new());
    }

    pub fn leave(&mut self) {
        self.scopes.pop();
    }

    /// Declares a variable that holds a value which does or does not vary.
    pub fn declare(&mut self, name: &'a str, varies: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, varies);
        }
    }

    /// An assignment to a declared variable of a value that does or does not vary.
    pub fn assign(&mut self, name: &str, varies: bool) {
        if let Some(variable) = self
            .scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.get_mut(name))
        {
            *variable |= varies;
        }
    }

    pub fn declare_parameter(&mut self, parameter: &'a Parameter) {
        let series = match parameter.qualifier {
            Some(qualifier) => qualifier == Qualifier::Series,
            None => parameter.type_ref.is_some(),
        };
        self.declare(&parameter.name, series);
    }

    pub fn define(&mut self, summary: Summary<'a>) {
        self.functions.push(summary);
    }

    /// The script's function the call site `site` runs.
    pub fn callee(&self, site: usize) -> Option<Summary<'a>> {
        self.functions.get(*self.resolutions.get(&site)?).copied()
    }

    /// The variable `name` starts with (`zone` in `zone.top`), if the script declares it.
    fn variable(&self, name: &str) -> Option<bool> {
        let head = name.split('.').next().unwrap_or(name);
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(head).copied())
    }

    pub fn varies(&self, expression: &Expression) -> bool {
        match expression {
            Expression::Literal(..) => false,
            Expression::Identifier(name, _) => self
                .variable(name)
                .unwrap_or_else(|| builtin_variable_varies(name)),
            Expression::Unary { operand, .. } => self.varies(operand),
            Expression::Binary { lhs, rhs, .. } => self.varies(lhs) || self.varies(rhs),
            Expression::Ternary {
                condition,
                when_true,
                when_false,
                ..
            } => [condition, when_true, when_false]
                .into_iter()
                .any(|part| self.varies(part)),
            Expression::Tuple(values, _) => values.iter().any(|value| self.varies(value)),
            Expression::History { base, .. } => self.varies(base),
            Expression::Call {
                name,
                arguments,
                site,
                ..
            } => match self.callee(*site) {
                Some(function) => function.varies,
                None => {
                    // A method of one of the script's collections or objects.
                    (name.contains('.') && self.variable(name).is_some())
                        || builtin_call_varies(name)
                        || arguments.iter().any(|a| self.varies(&a.value))
                }
            },
            Expression::MethodCall { .. }
            | Expression::Member { .. }
            | Expression::Statement(..) => true,
        }
    }

    /// Whether `base[n]` in a function reads a series of the script's own, which only has the bars
    /// the function ran on. A builtin's history (`close[1]`) is the chart's.
    pub fn is_own_series(&self, base: &Expression) -> bool {
        match base {
            Expression::Identifier(name, _) => self.variable(name) == Some(true),
            other => self.varies(other),
        }
    }
}

fn builtin_variable_varies(name: &str) -> bool {
    const FIXED: [&str; 4] = ["syminfo.", "timeframe.", "chart.", "runtime."];
    symbol_catalog::is_variable(name)
        && !FIXED.iter().any(|prefix| name.starts_with(prefix))
        && !matches!(
            name,
            "strategy.initial_capital" | "strategy.account_currency"
        )
}

fn builtin_call_varies(name: &str) -> bool {
    const SERIES: [&str; 9] = [
        "request.",
        "array.",
        "map.",
        "matrix.",
        "line.",
        "label.",
        "box.",
        "table.",
        "chart.point",
    ];
    builtin_keeps_state(name)
        || SERIES.iter().any(|prefix| name.starts_with(prefix))
        || name.ends_with(".new")
        || matches!(
            name,
            "input.source" | "time" | "time_close" | "math.random" | "timeframe.change"
        )
}
