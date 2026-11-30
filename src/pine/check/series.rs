//! Which values can change from one bar to the next (Pine's `series`), as far as the warnings about
//! calls that skip bars need it (`execution_model`).
//!
//! A value is fixed for a run when it comes from constants, inputs, `syminfo`/`timeframe` and the
//! like, or from variables that hold only such values. A variable becomes series from where, in
//! source order, a series value is assigned to it, or it is assigned in a block that a bar can skip
//! and that does not also hold its declaration; a reassignment alone does not make it one.
//!
//! A function's parameter declared with a type (and no `simple`, `input` or `const`) is series, and
//! so is what the function makes of it, whatever the caller passed; one without a type is fixed.
//! Measured on TradingView, which stays silent about a call skipped by a condition that cannot
//! change.

use std::collections::HashMap;

use crate::pine::ValueType;
use crate::pine::compiler::{registry, symbol_catalog};
use crate::pine::runtime::call_binding::{is_builtin_call, route_of};
use crate::pine::syntax::ast::{Expression, Parameter, Qualifier, Route};

/// What a call of one of the script's functions does, as seen from its definition.
#[derive(Clone, Copy)]
pub struct Summary<'a> {
    pub name: &'a str,
    /// Whether what it returns changes from bar to bar even when given fixed arguments.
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

#[derive(Clone, Copy)]
struct Variable {
    varies: bool,
    /// Declared with a user type: reading its history does not make a function keep state.
    object: bool,
}

/// A block's variables, and whether what decides that a bar runs it can change.
#[derive(Default)]
struct Scope<'a> {
    skippable: bool,
    variables: HashMap<&'a str, Variable>,
}

/// The names in scope and the functions defined so far.
pub struct Values<'a> {
    /// The type checker's: the definition each call site picked, and the builtin each method-style
    /// call site means.
    resolutions: &'a HashMap<usize, usize>,
    builtin_methods: &'a HashMap<usize, String>,
    /// Innermost last.
    scopes: Vec<Scope<'a>>,
    /// The top-level functions walked so far, in source order, which is how `resolutions` numbers
    /// them. A call of one declared further down (which TradingView refuses) is not in here.
    functions: Vec<Summary<'a>>,
}

impl<'a> Values<'a> {
    pub fn new(
        resolutions: &'a HashMap<usize, usize>,
        builtin_methods: &'a HashMap<usize, String>,
    ) -> Self {
        Self {
            resolutions,
            builtin_methods,
            scopes: vec![Scope::default()],
            functions: Vec::new(),
        }
    }

    /// Opens a block, which a bar can skip if `skippable`.
    pub fn enter(&mut self, skippable: bool) {
        self.scopes.push(Scope {
            skippable,
            variables: HashMap::new(),
        });
    }

    pub fn leave(&mut self) {
        self.scopes.pop();
    }

    pub fn declare(&mut self, name: &'a str, varies: bool, object: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.variables.insert(name, Variable { varies, object });
        }
    }

    pub fn declare_parameter(&mut self, parameter: &'a Parameter) {
        let series = match parameter.qualifier {
            Some(qualifier) => qualifier == Qualifier::Series,
            None => parameter.type_ref.is_some(),
        };
        let object = parameter
            .type_ref
            .as_ref()
            .is_some_and(|written| written.kind == ValueType::Object);
        self.declare(&parameter.name, series, object);
    }

    /// An assignment to a declared variable of a value that does or does not vary, answering
    /// whether the variable varies from here on.
    pub fn assign(&mut self, name: &str, varies: bool) -> bool {
        let mut skipped = false;
        for scope in self.scopes.iter_mut().rev() {
            if let Some(variable) = scope.variables.get_mut(name) {
                variable.varies |= varies || skipped;
                return variable.varies;
            }
            skipped |= scope.skippable;
        }
        varies
    }

    pub fn define(&mut self, summary: Summary<'a>) {
        self.functions.push(summary);
    }

    /// The script's function the call written as `name` at `site` runs. `method` says it is written
    /// on a value (`x.f()`).
    ///
    /// Where the type checker could not pick one (a receiver or argument of unknown type), the call
    /// does what every definition of that name does, and nothing that only some do.
    pub fn callee(&self, name: &str, site: usize, method: bool) -> Option<Summary<'a>> {
        if let Some(&id) = self.resolutions.get(&site) {
            return self.functions.get(id).copied();
        }
        if self.builtin_methods.contains_key(&site) || is_builtin(name) {
            return None;
        }
        let name = match name.rsplit_once('.') {
            Some((receiver, member))
                if self.variable(receiver).is_some() || symbol_catalog::is_variable(receiver) =>
            {
                member
            }
            Some(_) if !method => return None,
            _ => name,
        };
        self.functions
            .iter()
            .filter(|function| function.name == name)
            .copied()
            .reduce(|a, b| Summary {
                name: a.name,
                returns_series: a.returns_series && b.returns_series,
                keeps_state: a.keeps_state && b.keeps_state,
            })
    }

    /// The variable `name` starts with (`zone` in `zone.top`), if the script declares it. A builtin
    /// (`session.isfirstbar`) wins over a variable called like its namespace.
    fn variable(&self, name: &str) -> Option<Variable> {
        if name.contains('.') && is_builtin(name) {
            return None;
        }
        let head = name.split('.').next().unwrap_or(name);
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.variables.get(head).copied())
    }

    /// Whether the script's variable of this name, or else the builtin, changes.
    fn named(&self, name: &str) -> bool {
        self.variable(name)
            .map_or_else(|| builtin_variable_varies(name), |variable| variable.varies)
    }

    fn any<'e>(&self, expressions: impl IntoIterator<Item = &'e Expression>) -> bool {
        expressions
            .into_iter()
            .any(|expression| self.varies(expression))
    }

    pub fn varies(&self, expression: &Expression) -> bool {
        match expression {
            Expression::Literal(..) => false,
            Expression::Identifier(name, _) => self.named(name),
            Expression::Unary { operand, .. } => self.varies(operand),
            Expression::Binary { lhs, rhs, .. } => self.varies(lhs) || self.varies(rhs),
            Expression::Ternary {
                condition,
                when_true,
                when_false,
                ..
            } => self.any([&**condition, &**when_true, &**when_false]),
            Expression::Tuple(values, _) => self.any(values),
            Expression::History { base, .. } => self.varies(base),
            Expression::Call {
                name,
                arguments,
                site,
                ..
            } => {
                let given = self.any(arguments.iter().map(|a| &a.value));
                match self.callee(name, *site, false) {
                    // A method's receiver is typed, so what it makes of it is in `returns_series`.
                    Some(function) => given || function.returns_series,
                    // A builtin, or a method of one of the script's collections or objects.
                    None => {
                        let of_variable = !is_builtin(name)
                            && name
                                .rsplit_once('.')
                                .is_some_and(|(receiver, _)| self.variable(receiver).is_some());
                        given || of_variable || builtin_call_varies(name)
                    }
                }
            }
            Expression::MethodCall {
                name,
                arguments,
                site,
                ..
            } => self.callee(name, *site, true).is_none_or(|function| {
                function.returns_series || self.any(arguments.iter().map(|a| &a.value))
            }),
            Expression::Member { .. } | Expression::Statement(..) => true,
        }
    }

    /// Whether `base[n]` in a function reads a series of the script's own, which only has the bars
    /// the function ran on. A builtin's history (`close[1]`) is the chart's, and a user type's
    /// object does not count.
    pub fn is_own_series(&self, base: &Expression) -> bool {
        match base {
            Expression::Identifier(name, _) => self
                .variable(name)
                .is_some_and(|variable| variable.varies && !variable.object),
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

/// Whether `name` is one of Pine's own variables or functions.
fn is_builtin(name: &str) -> bool {
    symbol_catalog::is_variable(name) || is_builtin_call(name) || registry::is_function(name)
}

fn builtin_call_varies(name: &str) -> bool {
    const SERIES: [&str; 14] = [
        "request.",
        "array.",
        "map.",
        "matrix.",
        "line.",
        "label.",
        "box.",
        "table.",
        "linefill.",
        "polyline.",
        "chart.point",
        "strategy.closedtrades.",
        "strategy.opentrades.",
        "strategy.convert_",
    ];
    builtin_keeps_state(name)
        || SERIES.iter().any(|prefix| name.starts_with(prefix))
        // A constructor of a type the script or a library declares, not `color.new`.
        || (name.ends_with(".new") && !registry::is_function(name))
        || matches!(
            name,
            "input.source" | "time" | "time_close" | "math.random" | "timeframe.change" | "ta.tr"
        )
}
