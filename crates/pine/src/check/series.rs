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

use crate::ValueType;
use crate::check::builtin_overloads;
use crate::check::type_checker::Checked;
use crate::compiler::{registry, symbol_catalog};
use crate::runtime::call_binding::route_of;
use crate::syntax::ast::{Expression, Parameter, Qualifier, Route};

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
    /// Declared with a user type (`Zone z`, `Mode m`, `chart.point p`).
    user_type: bool,
}

/// A block's variables, and whether what decides that a bar runs it can change.
#[derive(Default)]
struct Scope<'a> {
    skippable: bool,
    variables: HashMap<&'a str, Variable>,
}

/// The names in scope and the functions defined so far.
pub struct Values<'a> {
    /// What the type checker found: the callables each call site picks or could pick, and the
    /// history references that read an object.
    checked: &'a Checked,
    /// Innermost last.
    scopes: Vec<Scope<'a>>,
    /// The top-level functions walked so far, in source order, which is how the checker numbers
    /// them. A call of one declared further down (which TradingView refuses) is not in here.
    functions: Vec<Summary<'a>>,
}

impl<'a> Values<'a> {
    pub fn new(checked: &'a Checked) -> Self {
        Self {
            checked,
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

    /// Declares a variable with a value that does or does not vary, written with the type `kind`.
    /// A collection or drawing is series by its type, whatever it holds.
    pub fn declare(&mut self, name: &'a str, varies: bool, kind: Option<ValueType>) {
        let varies = varies
            || matches!(
                kind,
                Some(
                    ValueType::Line
                        | ValueType::Label
                        | ValueType::Box
                        | ValueType::Table
                        | ValueType::Linefill
                        | ValueType::Polyline
                        | ValueType::Array
                        | ValueType::Matrix
                        | ValueType::Map
                )
            );
        let user_type = kind == Some(ValueType::Object);
        if let Some(scope) = self.scopes.last_mut() {
            scope.variables.insert(name, Variable { varies, user_type });
        }
    }

    pub fn declare_parameter(&mut self, parameter: &'a Parameter) {
        let series = match parameter.qualifier {
            Some(qualifier) => qualifier == Qualifier::Series,
            None => parameter.type_ref.is_some(),
        };
        let kind = parameter.type_ref.as_ref().map(|written| written.kind);
        self.declare(&parameter.name, series, kind);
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

    /// The script's function the call at `site` runs. Where the type checker could not pick one,
    /// the call does what every candidate does, and nothing that only some do. One that may run a
    /// builtin method instead keeps the state the script's method would, but returns no more than
    /// the builtin does.
    pub fn callee(&self, site: usize) -> Option<Summary<'a>> {
        let ids = match self.checked.resolutions.get(&site) {
            Some(id) => std::slice::from_ref(id),
            None => self.checked.candidates.get(&site)?,
        };
        let function = ids
            .iter()
            .map(|&id| self.functions.get(id).copied())
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .reduce(|a, b| Summary {
                name: a.name,
                returns_series: a.returns_series && b.returns_series,
                keeps_state: a.keeps_state && b.keeps_state,
            })?;
        let may_be_builtin = self.checked.maybe_builtin.contains(&site);
        Some(Summary {
            returns_series: function.returns_series && !may_be_builtin,
            ..function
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
                // `zone.f()` hands the variable `zone` to the method, like an argument.
                let receiver = !is_builtin(name)
                    && name.rsplit_once('.').is_some_and(|(receiver, _)| {
                        self.variable(receiver).is_some_and(|v| v.varies)
                    });
                let given = self.any(arguments.iter().map(|a| &a.value));
                match self.callee(*site) {
                    // A method's receiver is typed, so what it makes of it is in `returns_series`.
                    Some(function) => given || function.returns_series,
                    None => given || receiver || builtin_call_varies(name),
                }
            }
            Expression::MethodCall {
                receiver,
                arguments,
                site,
                ..
            } => {
                let given = self.any(arguments.iter().map(|a| &a.value));
                match self.callee(*site) {
                    Some(function) => given || function.returns_series,
                    None => given || self.varies(receiver),
                }
            }
            Expression::Member { base, .. } => self.varies(base),
            Expression::Statement(..) => true,
        }
    }

    /// Whether `base[n]` in a function reads a series of the script's own, which only has the bars
    /// the function ran on: a variable's. A builtin's history (`close[1]`) is the chart's, a value
    /// of a user type (an object or an enum) does not count, and neither does the history of a call
    /// or another expression.
    pub fn is_own_series(&self, base: &Expression) -> bool {
        match base {
            Expression::Identifier(name, range) => self.variable(name).is_some_and(|variable| {
                variable.varies
                    && !variable.user_type
                    && !self
                        .checked
                        .user_type_histories
                        .contains(&range.start.offset)
            }),
            _ => false,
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

/// Whether `name` is one of Pine's own variables, constants or functions.
fn is_builtin(name: &str) -> bool {
    registry::is_function(name) || registry::is_value(name)
}

/// Whether a builtin call gives something that changes whatever it is given. A collection, drawing
/// or object is series from where it is made; reading one gives what it was read from.
fn builtin_call_varies(name: &str) -> bool {
    const SERIES: [&str; 6] = [
        "request.",
        "chart.point",
        "strategy.closedtrades.",
        "strategy.opentrades.",
        "strategy.convert_",
        "array.new",
    ];
    builtin_keeps_state(name)
        || SERIES.iter().any(|prefix| name.starts_with(prefix))
        // The constructors of collections, drawings and the script's or a library's types.
        || (builtin_overloads::split(name).0.ends_with(".new")
            && !matches!(name, "color.new" | "ticker.new"))
        || matches!(
            name,
            "array.from"
                | "str.split"
                | "input.source"
                | "time"
                | "time_close"
                | "math.random"
                | "timeframe.change"
                | "ta.tr"
        )
}
