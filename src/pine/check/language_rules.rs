//! What one version refuses, or warns about, and another takes: the rules that read the written
//! script and need no types. The ones that need them are in [`type_checker`](super::type_checker).
//!
//! The wording and the codes are TradingView's, as measured on it with both versions (2026-12-10).

use std::collections::{HashMap, HashSet};

use crate::pine::builtins;
use crate::pine::compiler::{constant_value, registry, signatures, symbol_catalog};
use crate::pine::language::{LanguageVersion, availability};
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::ast::{
    Argument, BinaryOperator, Expression, Literal, Qualifier, Statement,
};
use crate::pine::syntax::traversal::{children, expressions, for_each_nested_block};
use crate::pine::{Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourceRange};

/// The parameters whose type has no `na`, so that v6 refuses one written there.
const WITHOUT_NA: [(&str, &str); 7] = [
    ("plot", "style"),
    ("hline", "linestyle"),
    ("plotshape", "style"),
    ("plotshape", "location"),
    ("plotshape", "size"),
    ("plotchar", "location"),
    ("plotchar", "size"),
];

/// The parameters that take a text size, which v6 also takes as a number of points.
const TEXT_SIZES: [(&str, &str); 6] = [
    ("label.new", "size"),
    ("label.set_size", "size"),
    ("box.new", "text_size"),
    ("box.set_text_size", "text_size"),
    ("table.cell", "text_size"),
    ("table.cell_set_text_size", "text_size"),
];

/// The functions with one list of parameters, so that a positional argument's parameter is known.
const ONE_FORM: [&str; 13] = [
    "plot",
    "hline",
    "plotshape",
    "plotchar",
    "bgcolor",
    "barcolor",
    "strategy.entry",
    "strategy.order",
    "strategy.exit",
    "strategy.close",
    "strategy.close_all",
    "strategy.cancel",
    "strategy.cancel_all",
];

pub struct Script<'a> {
    pub statements: &'a [Statement],
    pub language: LanguageVersion,
    /// Names the script declares with `export`.
    pub exported: &'a HashSet<String>,
}

pub fn validate(script: &Script<'_>) -> Vec<Diagnostic> {
    let mut declared = HashSet::new();
    collect_names(script.statements, &mut declared);
    let mut rules = Rules {
        language: script.language,
        declared,
        dynamic_requests: dynamic_requests(script.statements, script.language),
        partial: script
            .statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::Declaration { name, value, .. } if chooses_without_a_default(value) => {
                    Some(name.clone())
                }
                _ => None,
            })
            .collect(),
        diagnostics: Vec::new(),
    };
    rules.block(script.statements, Place::default());
    rules.requests_in_functions(script.statements);
    rules.exported_constants(script.statements, script.exported);
    rules.diagnostics
}

/// Whether `request.*()` may run in a local scope and take series arguments: the declaration's
/// `dynamic_requests`, or the version's default.
pub fn dynamic_requests(statements: &[Statement], language: LanguageVersion) -> bool {
    statements
        .iter()
        .find_map(|statement| match statement {
            Statement::Expression(Expression::Call {
                name, arguments, ..
            }) if matches!(name.as_str(), "indicator" | "strategy" | "library") => arguments
                .iter()
                .find(|argument| argument.name.as_deref() == Some("dynamic_requests")),
            _ => None,
        })
        .and_then(
            |argument| match constant_value(&argument.value, &HashMap::new()) {
                Some(RuntimeValue::Bool(value)) => Some(value),
                _ => None,
            },
        )
        .unwrap_or(language.rules().dynamic_requests)
}

/// Every name the script declares, which hides a builtin of the same spelling.
fn collect_names(statements: &[Statement], names: &mut HashSet<String>) {
    for statement in statements {
        match statement {
            Statement::Declaration { name, .. }
            | Statement::TypeDeclaration { name, .. }
            | Statement::EnumDeclaration { name, .. } => {
                names.insert(name.clone());
            }
            Statement::TupleDeclaration { names: bound, .. } => {
                names.extend(bound.iter().cloned());
            }
            Statement::Function {
                name, parameters, ..
            } => {
                names.insert(name.clone());
                names.extend(parameters.iter().map(|parameter| parameter.name.clone()));
            }
            Statement::ForRange { variable, .. } => {
                names.insert(variable.clone());
            }
            Statement::ForIn { index, value, .. } => {
                names.extend(index.iter().cloned());
                names.insert(value.clone());
            }
            _ => {}
        }
        for expression in expressions(statement) {
            collect_held_names(expression, names);
        }
        for_each_nested_block(statement, |block| collect_names(block, names));
    }
}

fn collect_held_names(expression: &Expression, names: &mut HashSet<String>) {
    if let Expression::Statement(statement, _) = expression {
        collect_names(std::slice::from_ref(statement.as_ref()), names);
    }
    for child in children(expression) {
        collect_held_names(child, names);
    }
}

/// Where an expression stands.
#[derive(Clone, Copy, Default)]
struct Place {
    /// Inside a block that does not run on every bar: of an `if`, `switch` or loop.
    local: bool,
    /// An operand that is not always evaluated: a branch of `?:`, the right side of `and`/`or`.
    lazy: bool,
}

struct Rules {
    language: LanguageVersion,
    declared: HashSet<String>,
    dynamic_requests: bool,
    /// The variables declared from an `if` or `switch` that may choose nothing.
    partial: HashSet<String>,
    diagnostics: Vec<Diagnostic>,
}

impl Rules {
    fn block(&mut self, statements: &[Statement], place: Place) {
        for statement in statements {
            for expression in expressions(statement) {
                self.expression(expression, place);
            }
            // A branch of a condition written as `true` runs on every bar.
            let always = matches!(
                statement,
                Statement::Conditional {
                    condition: Expression::Literal(Literal::Bool(true), _),
                    ..
                }
            );
            let inside = Place {
                local: place.local || !(always || matches!(statement, Statement::Function { .. })),
                lazy: place.lazy,
            };
            for_each_nested_block(statement, |block| self.block(block, inside));
        }
    }

    fn expression(&mut self, expression: &Expression, place: Place) {
        let lazy = Place {
            lazy: true,
            ..place
        };
        match expression {
            Expression::Statement(statement, _) => {
                self.block(std::slice::from_ref(statement.as_ref()), place);
            }
            Expression::Identifier(name, range) => self.name(name, *range),
            Expression::Call {
                name,
                arguments,
                range,
                ..
            } => {
                self.name(name, *range);
                self.arguments(name, arguments);
                self.request(name, place, *range);
                for argument in arguments {
                    self.expression(&argument.value, place);
                }
            }
            Expression::History {
                base,
                offset,
                range,
            } => {
                self.history(base, *range);
                self.expression(base, place);
                self.expression(offset, place);
            }
            Expression::Ternary {
                condition,
                when_true,
                when_false,
                ..
            } => {
                self.expression(condition, place);
                self.expression(when_true, lazy);
                self.expression(when_false, lazy);
            }
            Expression::Binary { lhs, op, rhs, .. } => {
                self.expression(lhs, place);
                let short = matches!(op, BinaryOperator::And | BinaryOperator::Or);
                self.expression(rhs, if short { lazy } else { place });
            }
            _ => {
                for child in children(expression) {
                    self.expression(child, place);
                }
            }
        }
    }

    fn error(&mut self, code: &str, message: String, range: SourceRange) {
        self.diagnostics.push(Diagnostic::error(
            code,
            DiagnosticCategory::Semantic,
            message,
            range,
        ));
    }

    fn warn(&mut self, code: &str, message: String, range: SourceRange) {
        self.error(code, message, range);
        if let Some(last) = self.diagnostics.last_mut() {
            last.severity = DiagnosticSeverity::Warning;
        }
    }

    /// A builtin a newer version added.
    fn name(&mut self, name: &str, range: SourceRange) {
        let head = name.split('.').next().unwrap_or(name);
        if availability::has_name(self.language, name)
            || self.declared.contains(name)
            || self.declared.contains(head)
        {
            return;
        }
        self.error(
            "CE10272",
            format!(
                "Undeclared identifier \"{name}\". It is not in Pine Script v{}.",
                self.language.number()
            ),
            range,
        );
    }

    /// `6[1]`, `color.red[1]`: a literal or a builtin constant has no history to read.
    fn history(&mut self, base: &Expression, range: SourceRange) {
        if self.language < LanguageVersion::V6 {
            return;
        }
        let constant = match base {
            Expression::Literal(value, _) => *value != Literal::Na,
            Expression::Identifier(name, _) => {
                !self.declared.contains(name)
                    && (builtins::color(name).is_some() || builtins::constant(name).is_some())
            }
            _ => false,
        };
        if constant {
            self.error(
                "CE10167",
                "The history-referencing operator can not be used on literals or built-in \
                 constants."
                    .to_owned(),
                range,
            );
        }
    }

    /// The arguments of a call of a builtin function.
    fn arguments(&mut self, function: &str, arguments: &[Argument]) {
        let builtin = registry::is_function(function) || symbol_catalog::is_function(function);
        if self.declared.contains(function) || !builtin {
            return;
        }
        let positional = arguments
            .iter()
            .take_while(|argument| argument.name.is_none())
            .count();
        let parameters = ONE_FORM
            .contains(&function)
            .then(|| signatures::parameters(function))
            .flatten()
            .unwrap_or_default();
        let mut given: HashSet<&str> = parameters.iter().take(positional).copied().collect();
        for (position, argument) in arguments.iter().enumerate() {
            let Some(parameter) = argument
                .name
                .as_deref()
                .or_else(|| parameters.get(position).copied())
            else {
                continue;
            };
            let range = argument.name_range.unwrap_or(argument.value.range());
            if argument.name.is_some() {
                self.parameter(function, parameter, range);
                if !given.insert(parameter) {
                    self.duplicate(function, parameter, range);
                }
            }
            self.value(function, parameter, &argument.value);
        }
    }

    /// A parameter one version has and the other does not.
    fn parameter(&mut self, function: &str, parameter: &str, range: SourceRange) {
        if !availability::has_parameter(self.language, function, parameter) {
            self.error(
                "CE10120",
                format!(
                    "The \"{function}\" function does not have an argument with the name \
                     \"{parameter}\" in Pine Script v{}.",
                    self.language.number()
                ),
                range,
            );
        } else if availability::is_deprecated(self.language, function, parameter) {
            self.warn(
                "PINE3079",
                format!(
                    "The \"{parameter}\" argument of \"{function}\" is deprecated; Pine Script v6 \
                     removed it."
                ),
                range,
            );
        }
    }

    fn duplicate(&mut self, function: &str, parameter: &str, range: SourceRange) {
        if self.language < LanguageVersion::V6 {
            self.warn(
                "CE10072",
                format!(
                    "More than one '{parameter}' arguments are supplied. Only the first one will \
                     be used."
                ),
                range,
            );
        } else {
            self.error(
                "CE10072",
                format!("\"{function}\" is given the argument \"{parameter}\" more than once."),
                range,
            );
        }
    }

    /// What is written for `parameter` of `function`.
    fn value(&mut self, function: &str, parameter: &str, value: &Expression) {
        let strict = self.language >= LanguageVersion::V6;
        let range = value.range();
        if strict
            && matches!(value, Expression::Literal(Literal::Na, _))
            && WITHOUT_NA.contains(&(function, parameter))
        {
            self.error(
                "CE10123",
                format!(
                    "Cannot call \"{function}\" with argument \"{parameter}\"=\"na\". An argument \
                     of this type cannot be na."
                ),
                range,
            );
        }
        let partial = match value {
            Expression::Identifier(name, _) => self.partial.contains(name),
            _ => chooses_without_a_default(value),
        };
        if strict && partial && WITHOUT_NA.contains(&(function, parameter)) {
            self.error(
                "CE10139",
                format!(
                    "The \"{parameter}\" argument of \"{function}\" cannot be na, which this \
                     gives when no branch runs. Add an `else` or a default `=>` arm."
                ),
                range,
            );
        }
        if parameter == "linewidth"
            && matches!(function, "plot" | "hline")
            && constant_value(value, &HashMap::new())
                .and_then(|value| value.number())
                .is_some_and(|width| width < 1.0)
        {
            let message =
                format!("The \"{function}()\" function requires a positive \"linewidth\" value.");
            if strict {
                self.error("CE10040", message, range);
            } else {
                self.warn("CE10040", message, range);
            }
        }
        if !strict
            && TEXT_SIZES.contains(&(function, parameter))
            && matches!(value, Expression::Literal(Literal::Int(_), _))
        {
            self.error(
                "CE10123",
                format!(
                    "Cannot call \"{function}\" with argument \"{parameter}\". A \"literal int\" \
                     was used but a \"series string\" is expected: Pine Script v5 sizes text with \
                     the `size.*` constants."
                ),
                range,
            );
        }
    }

    /// Without dynamic requests, a `request.*()` runs on every bar or not at all.
    fn request(&mut self, name: &str, place: Place, range: SourceRange) {
        if self.dynamic_requests || !name.starts_with("request.") {
            return;
        }
        // v6 counts an operand that may be skipped as a local scope; v5 does not.
        let lazy = place.lazy && self.language >= LanguageVersion::V6;
        if place.local || lazy {
            self.local_request(range);
        }
    }

    fn local_request(&mut self, range: SourceRange) {
        self.error(
            "CE10054",
            "Cannot use `request.*()` call within loops or conditional structures, when \
             `dynamic_requests` is `false` in the `indicator()` function."
                .to_owned(),
            range,
        );
    }

    /// v6 without dynamic requests also refuses a function that requests when it is called from a
    /// local scope.
    fn requests_in_functions(&mut self, statements: &[Statement]) {
        if self.dynamic_requests || self.language < LanguageVersion::V6 {
            return;
        }
        let requesting: HashSet<&str> = statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::Function { name, body, .. } if requests(body) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        if requesting.is_empty() {
            return;
        }
        let mut found = Vec::new();
        local_calls(statements, Place::default(), &requesting, &mut found);
        for range in found {
            self.local_request(range);
        }
    }

    /// `export const`, which v5 does not have.
    fn exported_constants(&mut self, statements: &[Statement], exported: &HashSet<String>) {
        if self.language >= LanguageVersion::V6 {
            return;
        }
        for statement in statements {
            if let Statement::Declaration {
                name,
                annotation,
                range,
                ..
            } = statement
                && annotation.qualifier == Some(Qualifier::Constant)
                && exported.contains(name)
            {
                self.error(
                    "PINE3037",
                    "Pine Script v5 cannot export constants; `export const` needs v6.".to_owned(),
                    *range,
                );
            }
        }
    }
}

/// An `if` without an `else`, or a `switch` without a default arm, used for its value.
fn chooses_without_a_default(expression: &Expression) -> bool {
    let Expression::Statement(statement, _) = expression else {
        return false;
    };
    match statement.as_ref() {
        Statement::Conditional { when_false, .. } => when_false.is_empty(),
        Statement::Switch { arms, .. } => arms.iter().all(|arm| arm.condition.is_some()),
        _ => false,
    }
}

/// Whether anything in `statements` calls `request.*()`.
fn requests(statements: &[Statement]) -> bool {
    let mut found = false;
    crate::pine::syntax::traversal::for_each_call(statements, &mut |name, _| {
        found |= name.starts_with("request.");
    });
    found
}

/// Where a function of `names` is called from a local scope or a skippable operand.
fn local_calls(
    statements: &[Statement],
    place: Place,
    names: &HashSet<&str>,
    found: &mut Vec<SourceRange>,
) {
    fn visit(
        expression: &Expression,
        place: Place,
        names: &HashSet<&str>,
        found: &mut Vec<SourceRange>,
    ) {
        match expression {
            Expression::Statement(statement, _) => {
                local_calls(
                    std::slice::from_ref(statement.as_ref()),
                    place,
                    names,
                    found,
                );
            }
            Expression::Call { name, range, .. }
                if (place.local || place.lazy) && names.contains(name.as_str()) =>
            {
                found.push(*range);
            }
            Expression::Ternary {
                condition,
                when_true,
                when_false,
                ..
            } => {
                let lazy = Place {
                    lazy: true,
                    ..place
                };
                visit(condition, place, names, found);
                visit(when_true, lazy, names, found);
                visit(when_false, lazy, names, found);
                return;
            }
            Expression::Binary {
                lhs,
                op: BinaryOperator::And | BinaryOperator::Or,
                rhs,
                ..
            } => {
                visit(lhs, place, names, found);
                visit(
                    rhs,
                    Place {
                        lazy: true,
                        ..place
                    },
                    names,
                    found,
                );
                return;
            }
            _ => {}
        }
        for child in children(expression) {
            visit(child, place, names, found);
        }
    }
    for statement in statements {
        for expression in expressions(statement) {
            visit(expression, place, names, found);
        }
        let inside = Place {
            local: place.local || !matches!(statement, Statement::Function { .. }),
            ..place
        };
        for_each_nested_block(statement, |block| local_calls(block, inside, names, found));
    }
}
