//! Which values can change from one bar to the next (Pine's `series`), as far as the warnings about
//! calls that skip bars need it (`execution_model`).
//!
//! A value is fixed for a run when it comes from constants, inputs, `syminfo`/`timeframe` and the
//! like, or from variables that hold only such values. A variable becomes series from where, in
//! source order, a series value is assigned to it, or it is assigned in a block that a bar can skip
//! and that does not also hold its declaration; a reassignment alone does not make it one.
//!
//! A function's parameter declared with a type (and no `simple`, `input` or `const`) counts as
//! series inside the function, but what the function gives back still depends on the arguments it
//! was given; one without a type is fixed. Measured on TradingView, which stays silent about a call
//! skipped by a condition that cannot change.

use std::collections::HashMap;

use crate::pine::compiler::symbol_catalog;
use crate::pine::runtime::call_binding::route_of;
use crate::pine::syntax::ast::{Expression, Parameter, Qualifier, Route};

/// How much a value can change.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum Level {
    /// The same on every bar.
    #[default]
    Fixed,
    /// A typed parameter, or made from one: series inside its function, and as much as the
    /// argument is to a caller.
    Parameter,
    /// Changes from bar to bar.
    Series,
}

impl Level {
    pub fn series_if(series: bool) -> Self {
        if series { Self::Series } else { Self::Fixed }
    }

    /// Whether a condition of this level can differ between the bars of the code it is in.
    pub fn varies(self) -> bool {
        self > Self::Fixed
    }
}

/// What a call of one of the script's functions does, as seen from its definition.
#[derive(Clone, Copy)]
pub struct Summary<'a> {
    pub name: &'a str,
    /// Whether what it returns changes from bar to bar whatever it is given.
    pub returns_series: bool,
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

/// A block's variables, and the level of what decides whether a bar runs it.
#[derive(Default)]
struct Scope<'a> {
    decided_by: Level,
    variables: HashMap<&'a str, Level>,
}

/// The names in scope and the functions defined so far.
pub struct Values<'a> {
    /// The type checker's: the definition each call site picked.
    resolutions: &'a HashMap<usize, usize>,
    /// Innermost last.
    scopes: Vec<Scope<'a>>,
    /// The top-level functions walked so far, in source order, which is how `resolutions` numbers
    /// them. A call of one declared further down (which TradingView refuses) is not in here.
    functions: Vec<Summary<'a>>,
}

impl<'a> Values<'a> {
    pub fn new(resolutions: &'a HashMap<usize, usize>) -> Self {
        Self {
            resolutions,
            scopes: vec![Scope::default()],
            functions: Vec::new(),
        }
    }

    /// Opens a block that a bar runs or skips by something of level `decided_by`.
    pub fn enter(&mut self, decided_by: Level) {
        self.scopes.push(Scope {
            decided_by,
            variables: HashMap::new(),
        });
    }

    pub fn leave(&mut self) {
        self.scopes.pop();
    }

    pub fn declare(&mut self, name: &'a str, level: Level) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.variables.insert(name, level);
        }
    }

    pub fn declare_parameter(&mut self, parameter: &'a Parameter) {
        let series = match parameter.qualifier {
            Some(qualifier) => qualifier == Qualifier::Series,
            None => parameter.type_ref.is_some(),
        };
        let level = if series {
            Level::Parameter
        } else {
            Level::Fixed
        };
        self.declare(&parameter.name, level);
    }

    /// An assignment of a value of `level` to a declared variable.
    pub fn assign(&mut self, name: &str, level: Level) {
        let mut skipped = Level::Fixed;
        for scope in self.scopes.iter_mut().rev() {
            if let Some(variable) = scope.variables.get_mut(name) {
                *variable = (*variable).max(level).max(skipped);
                return;
            }
            skipped = skipped.max(scope.decided_by);
        }
    }

    pub fn define(&mut self, summary: Summary<'a>) {
        self.functions.push(summary);
    }

    /// The script's function the call site `site` runs.
    pub fn callee(&self, site: usize) -> Option<Summary<'a>> {
        self.functions.get(*self.resolutions.get(&site)?).copied()
    }

    /// The variable `name` starts with (`zone` in `zone.top`), if the script declares it.
    fn variable(&self, name: &str) -> Option<Level> {
        let head = name.split('.').next().unwrap_or(name);
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.variables.get(head).copied())
    }

    fn highest<'e>(&self, expressions: impl IntoIterator<Item = &'e Expression>) -> Level {
        expressions
            .into_iter()
            .map(|expression| self.level(expression))
            .max()
            .unwrap_or_default()
    }

    pub fn level(&self, expression: &Expression) -> Level {
        match expression {
            Expression::Literal(..) => Level::Fixed,
            Expression::Identifier(name, _) => self
                .variable(name)
                .unwrap_or_else(|| Level::series_if(builtin_variable_varies(name))),
            Expression::Unary { operand, .. } => self.level(operand),
            Expression::Binary { lhs, rhs, .. } => self.level(lhs).max(self.level(rhs)),
            Expression::Ternary {
                condition,
                when_true,
                when_false,
                ..
            } => self.highest([&**condition, &**when_true, &**when_false]),
            Expression::Tuple(values, _) => self.highest(values),
            Expression::History { base, .. } => self.level(base),
            Expression::Call {
                name,
                arguments,
                site,
                ..
            } => {
                let given = self.highest(arguments.iter().map(|a| &a.value));
                match self.callee(*site) {
                    Some(function) => given.max(Level::series_if(function.returns_series)),
                    // A method of one of the script's collections or objects, or a builtin.
                    None => given.max(Level::series_if(
                        (name.contains('.') && self.variable(name).is_some())
                            || builtin_call_varies(name),
                    )),
                }
            }
            Expression::MethodCall { .. }
            | Expression::Member { .. }
            | Expression::Statement(..) => Level::Series,
        }
    }

    /// Whether `base[n]` in a function reads a series of the script's own, which only has the bars
    /// the function ran on. A builtin's history (`close[1]`) is the chart's.
    pub fn is_own_series(&self, base: &Expression) -> bool {
        match base {
            Expression::Identifier(name, _) => self.variable(name).is_some_and(Level::varies),
            other => self.level(other).varies(),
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
