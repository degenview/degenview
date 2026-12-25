//! Scope and structure rules that need no type information, ported from
//! `PineStructureValidator.swift`: duplicate declarations, undeclared reassignment, `break`/`continue`
//! placement, what a loop's variable and a parameter may not be, duplicate functions, dangling
//! expression statements, and unsupported `request.*` calls.
//! Name rules (`CE10090`, `CE10190`) come from [`super::identifier_rules`].

use std::collections::{HashMap, HashSet};

use super::identifier_rules;
use crate::compiler::symbol_catalog;
use crate::syntax::ast::{Expression, Literal, Parameter, Statement};
use crate::syntax::scopes::{self, Binding, span};
use crate::syntax::traversal::{
    children, expressions, for_each_call, for_each_identifier, nested_blocks, value_blocks,
};
use crate::{Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourceRange, ValueType};

/// Validates `statements`. `methods` is the set of names declared with `method`, which may be
/// overloaded by receiver type; `source` supplies text for the statement-expression diagnostic.
pub fn validate(
    statements: &[Statement],
    methods: &HashSet<String>,
    source: &str,
) -> Vec<Diagnostic> {
    let mut validator = Validator {
        diagnostics: Vec::new(),
        methods,
        source,
        builtin_reads: builtin_reads(statements),
    };
    validator.validate(
        statements,
        &HashSet::new(),
        &HashSet::new(),
        &HashMap::new(),
        false,
        false,
    );
    for_each_call(statements, &mut |name, range| {
        // The data feeds the app lacks read as `na` (and warn); anything else under `request.` has no
        // meaningful stand-in, since its result is an object or a series the app cannot build.
        if name.starts_with("request.")
            && name != "request.security"
            && name != "request.security_lower_tf"
            && name != "request.footprint"
            && !crate::builtins::misc::UNAVAILABLE_FEEDS.contains(&name)
        {
            validator.report(
                "PINE9003",
                DiagnosticCategory::Unsupported,
                format!("Feature '{name}' is not supported in this release."),
                range,
            );
        }
    });
    validator.diagnostics
}

/// Why a name in sight cannot be assigned.
#[derive(Clone, Copy, PartialEq)]
enum Fixed {
    /// A `for` loop's counter or element. It has no history either.
    Loop,
    Parameter,
}

struct Validator<'a> {
    diagnostics: Vec<Diagnostic>,
    methods: &'a HashSet<String>,
    source: &'a str,
    /// Where each name is read as the builtin, as source offsets.
    builtin_reads: HashMap<String, Vec<usize>>,
}

/// The source offsets at which each name means the builtin: nothing the script declared is in sight
/// there. A top-level name is the script's only after its declaration, whose own value (and any
/// function written above it) still reads the builtin.
fn builtin_reads(statements: &[Statement]) -> HashMap<String, Vec<usize>> {
    let bindings = scopes::resolve(statements);
    let uses: HashMap<_, _> = bindings.uses().collect();
    let mut declared: HashSet<&str> = HashSet::new();
    let mut found: HashMap<String, Vec<usize>> = HashMap::new();
    for statement in statements {
        for_each_identifier(std::slice::from_ref(statement), &mut |name, range| {
            let builtin = match uses.get(&span(range)) {
                Some(Binding::Free(_)) => true,
                Some(Binding::Global(global)) => !declared.contains(global),
                _ => false,
            };
            if builtin {
                found
                    .entry(name.to_owned())
                    .or_default()
                    .push(range.start.offset);
            }
        });
        match statement {
            Statement::Declaration { name, .. } => {
                declared.insert(name);
            }
            Statement::TupleDeclaration { names, .. } => {
                declared.extend(names.iter().map(String::as_str));
            }
            _ => {}
        }
    }
    found
}

/// The offsets of everything `statement` reads.
fn read_offsets(statement: &Statement) -> HashSet<usize> {
    let mut offsets = HashSet::new();
    for_each_identifier(std::slice::from_ref(statement), &mut |_, range| {
        offsets.insert(range.start.offset);
    });
    offsets
}

impl Validator<'_> {
    /// `inherited` are the names visible from the enclosing scopes; `own` the ones that belong to
    /// this scope already (a function's parameters). A name declared again in this scope is an
    /// error; one that only an enclosing scope has is shadowed, as in Pine. A loop's variables are
    /// around its body, not in it (TradingView, measured 2026-12-25).
    /// `fixed` are the names that mean a loop's variable or a parameter here.
    fn validate(
        &mut self,
        statements: &[Statement],
        inherited: &HashSet<String>,
        own: &HashSet<String>,
        fixed: &HashMap<String, Fixed>,
        in_loop: bool,
        is_nested: bool,
    ) {
        let mut declared = inherited.clone();
        let mut local = own.clone();
        let mut fixed = fixed.clone();
        for statement in statements {
            // An `if`, `switch` or loop used for its value (`x = if …`) holds blocks like any other.
            // They run before the statement declares anything.
            for block in value_blocks(statement) {
                self.validate(block, &declared, &HashSet::new(), &fixed, in_loop, true);
            }
            for expression in expressions(statement) {
                self.check_history(expression, &fixed);
            }
            // What a declaration's own value reads is read before the name is the script's.
            let own_reads = match statement {
                Statement::Declaration { .. } | Statement::TupleDeclaration { .. } => {
                    read_offsets(statement)
                }
                _ => HashSet::new(),
            };
            match statement {
                Statement::Declaration {
                    name,
                    annotation,
                    value,
                    range,
                    ..
                } => {
                    self.declare(name, &mut declared, &mut local, *range);
                    fixed.remove(name);
                    self.check_name(name, *range, Some(&own_reads));
                    if annotation.kind == Some(ValueType::Bool)
                        && matches!(value, Expression::Literal(Literal::Na, _))
                    {
                        self.report(
                            "PINE3021",
                            DiagnosticCategory::Semantic,
                            "Boolean values cannot be na in Pine v6.".to_owned(),
                            *range,
                        );
                    }
                }
                Statement::Assignment { name, range, .. } => {
                    if !declared.contains(name) {
                        self.report(
                            "PINE3022",
                            DiagnosticCategory::Semantic,
                            format!("Cannot reassign undeclared variable '{name}'."),
                            *range,
                        );
                    } else if let Some(fixed) = fixed.get(name) {
                        let (code, message) = match fixed {
                            Fixed::Loop => {
                                ("PINE3075", format!("Variable '{name}' cannot be mutable."))
                            }
                            Fixed::Parameter => (
                                "CE10175",
                                format!("Function arguments cannot be mutable (\"{name}\")."),
                            ),
                        };
                        self.report(code, DiagnosticCategory::Semantic, message, *range);
                    }
                }
                Statement::TupleDeclaration { names, range, .. } => {
                    for name in names.iter().filter(|name| name.as_str() != "_") {
                        self.declare(name, &mut declared, &mut local, *range);
                        fixed.remove(name);
                        self.check_name(name, *range, Some(&own_reads));
                    }
                }
                Statement::LoopControl(_, range) => {
                    if !in_loop {
                        self.report(
                            "PINE3023",
                            DiagnosticCategory::Semantic,
                            "break and continue are only allowed inside a loop.".to_owned(),
                            *range,
                        );
                    }
                }
                Statement::Function {
                    name,
                    parameters,
                    body,
                    range,
                    ..
                } => self.function(name, parameters, body, *range),
                Statement::Conditional { .. }
                | Statement::ForRange { .. }
                | Statement::ForIn { .. }
                | Statement::WhileLoop { .. }
                | Statement::Once { .. }
                | Statement::Switch { .. } => {
                    self.validate_nested(statement, &declared, &fixed, in_loop);
                }
                Statement::Expression(expression) => {
                    // A value on a line of its own is refused at global scope only: TradingView
                    // compiles it anywhere in a block (measured 2026-12-01).
                    if !is_nested {
                        self.check_statement_expression(expression);
                    }
                }
                Statement::TypeDeclaration {
                    name,
                    fields,
                    range,
                } => {
                    self.check_reserved(name, *range);
                    for field in fields {
                        self.check_reserved(&field.name, field.range);
                    }
                }
                Statement::EnumDeclaration {
                    name,
                    members,
                    range,
                } => {
                    self.check_reserved(name, *range);
                    for member in members {
                        self.check_reserved(&member.name, member.range);
                    }
                }
                Statement::FieldAssignment { .. } => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn function(
        &mut self,
        name: &str,
        parameters: &[Parameter],
        body: &[Statement],
        range: SourceRange,
    ) {
        // A method may share a builtin's name, picked by receiver type, and a builtin function's
        // name is free for a function, which also leaves a builtin variable of it (`year`) as it
        // was: neither warns. A reserved word neither may take.
        if self.methods.contains(name) || symbol_catalog::is_function(name) {
            self.check_reserved(name, range);
        } else {
            self.check_name(name, range, None);
        }
        for parameter in parameters {
            self.check_name(&parameter.name, range, None);
        }
        let parameters: HashSet<String> = parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect();
        let fixed = parameters
            .iter()
            .map(|name| (name.clone(), Fixed::Parameter))
            .collect();
        self.validate(body, &parameters, &parameters, &fixed, false, true);
    }

    fn validate_nested(
        &mut self,
        statement: &Statement,
        declared: &HashSet<String>,
        fixed: &HashMap<String, Fixed>,
        in_loop: bool,
    ) {
        let mut inherited = declared.clone();
        let mut fixed = fixed.clone();
        let mut looped = in_loop;
        match statement {
            Statement::ForRange {
                variable, range, ..
            } => {
                self.check_name(variable, *range, Some(&HashSet::new()));
                fixed.insert(variable.clone(), Fixed::Loop);
                inherited.insert(variable.clone());
                looped = true;
            }
            Statement::ForIn {
                index,
                value,
                range,
                ..
            } => {
                for name in [index.as_ref(), Some(value)].into_iter().flatten() {
                    // The collection counts as read above the loop's names, unlike the bounds
                    // of a `for ... to` above its counter.
                    self.check_name(name, *range, Some(&read_offsets(statement)));
                    fixed.insert(name.clone(), Fixed::Loop);
                    inherited.insert(name.clone());
                }
                looped = true;
            }
            Statement::WhileLoop { .. } => looped = true,
            _ => {}
        }
        for block in nested_blocks(statement) {
            self.validate(block, &inherited, &HashSet::new(), &fixed, looped, true);
        }
    }

    /// Refuses the history of a loop's variable, alone (`i[1]`) or in what `[]` reads
    /// (`(close + i)[1]`). A call's result has a history of its own, whatever it is given, and so
    /// has a variable the script assigns the counter to (TradingView, measured 2026-12-25).
    fn check_history(&mut self, expression: &Expression, fixed: &HashMap<String, Fixed>) {
        if let Expression::History { base, .. } = expression {
            self.check_past_of(base, fixed);
        }
        for child in children(expression) {
            self.check_history(child, fixed);
        }
    }

    /// Refuses the loop's variables that `base`, whose past is read, holds outside a call.
    fn check_past_of(&mut self, base: &Expression, fixed: &HashMap<String, Fixed>) {
        match base {
            Expression::Identifier(name, range) if fixed.get(name) == Some(&Fixed::Loop) => {
                self.report(
                    "CE10070",
                    DiagnosticCategory::Semantic,
                    format!("Variable \"{name}\" doesn't have history values."),
                    *range,
                );
            }
            Expression::Call { .. } | Expression::MethodCall { .. } => {}
            // What this one reads the past of is looked at on its own.
            Expression::History { offset, .. } => self.check_past_of(offset, fixed),
            _ => {
                for child in children(base) {
                    self.check_past_of(child, fixed);
                }
            }
        }
    }

    /// Only calls do something as a statement; a value on its own line is a syntax error.
    fn check_statement_expression(&mut self, expression: &Expression) {
        if matches!(
            expression,
            Expression::Call { .. } | Expression::MethodCall { .. } | Expression::Statement(..)
        ) {
            return;
        }
        let range = expression.range();
        self.report(
            "PINE3048",
            DiagnosticCategory::Syntax,
            format!(
                "\"{}\" is not a valid statement.",
                self.statement_text(range)
            ),
            range,
        );
    }

    /// The statement's source text: from its first token to the end of that line.
    fn statement_text(&self, range: SourceRange) -> String {
        let byte = utf16_to_byte(self.source, range.start.offset);
        let Some(rest) = self.source.get(byte..) else {
            return String::new();
        };
        rest.split('\n').next().unwrap_or("").trim().to_owned()
    }

    fn declare(
        &mut self,
        name: &str,
        declared: &mut HashSet<String>,
        local: &mut HashSet<String>,
        range: SourceRange,
    ) {
        if !local.insert(name.to_owned()) {
            self.report(
                "PINE3020",
                DiagnosticCategory::Semantic,
                format!("Variable '{name}' is already declared in this scope."),
                range,
            );
        }
        declared.insert(name.to_owned());
    }

    fn check_reserved(&mut self, name: &str, range: SourceRange) {
        if let Some(violation) = identifier_rules::reserved(name) {
            self.report(
                violation.code,
                DiagnosticCategory::Semantic,
                violation.message,
                range,
            );
        }
    }

    /// `variable`: for a variable or loop name, the offsets its declaring statement reads, which
    /// count as before it. `None` for a function or parameter name, which may be a builtin
    /// variable's however the script has read it.
    fn check_name(&mut self, name: &str, range: SourceRange, variable: Option<&HashSet<usize>>) {
        // Pine lets a script declare a name that a builtin variable has (`low = shareZ < limit`): from
        // that line on the name is the script's, which is worth a warning but not a refusal.
        if symbol_catalog::is_variable(name) {
            // TradingView refuses it once the script has read the builtin above the declaration:
            // the name would mean two things. The manual says "anywhere", but published scripts read
            // the builtin below a local shadow, so only a read before the declaration counts, and
            // one in its own value (`var low = low`). Reading a variable, parameter or loop counter
            // of that name is not reading the builtin.
            let read_as_builtin = variable.is_some_and(|own_reads| {
                self.builtin_reads.get(name).is_some_and(|reads| {
                    reads
                        .iter()
                        .any(|read| *read < range.start.offset || own_reads.contains(read))
                })
            });
            if read_as_builtin {
                self.report(
                    "CE10190",
                    DiagnosticCategory::Semantic,
                    format!(
                        "Cannot shadow the built-in variable \"{name}\" because it has already been used as a built-in."
                    ),
                    range,
                );
                return;
            }
            self.diagnostics.push(Diagnostic {
                code: "PINE7006".to_owned(),
                severity: DiagnosticSeverity::Warning,
                category: DiagnosticCategory::Semantic,
                message: format!(
                    "'{name}' shadows the built-in variable '{name}' from this declaration on; earlier lines still read the built-in, and `{name}[n]` keeps reading the built-in's history."
                ),
                range,
            });
            return;
        }
        if let Some(violation) = identifier_rules::violation(name) {
            self.report(
                violation.code,
                DiagnosticCategory::Semantic,
                violation.message,
                range,
            );
        }
    }

    fn report(
        &mut self,
        code: &str,
        category: DiagnosticCategory,
        message: String,
        range: SourceRange,
    ) {
        self.diagnostics
            .push(Diagnostic::error(code, category, message, range));
    }
}

fn utf16_to_byte(source: &str, utf16: usize) -> usize {
    let mut offset = 0usize;
    for (index, character) in source.char_indices() {
        if offset == utf16 {
            return index;
        }
        if offset > utf16 {
            break;
        }
        offset += character.len_utf16();
    }
    source.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceRange;
    use crate::syntax::ast::{DeclarationMode, TypeAnnotation};

    fn decl(name: &str, kind: Option<ValueType>, value: Expression) -> Statement {
        Statement::Declaration {
            name: name.to_owned(),
            annotation: TypeAnnotation {
                kind,
                qualifier: None,
            },
            type_ref: None,
            mode: DeclarationMode::Ordinary,
            value,
            range: SourceRange::ZERO,
        }
    }

    fn literal(value: i64) -> Expression {
        Expression::Literal(Literal::Int(value), SourceRange::ZERO)
    }

    fn run(statements: &[Statement]) -> Vec<Diagnostic> {
        validate(statements, &HashSet::new(), "")
    }

    fn codes(diagnostics: &[Diagnostic]) -> Vec<&str> {
        diagnostics.iter().map(|d| d.code.as_str()).collect()
    }

    #[test]
    fn duplicate_declaration_is_pine3020() {
        let statements = [decl("x", None, literal(1)), decl("x", None, literal(2))];
        assert_eq!(codes(&run(&statements)), ["PINE3020"]);
    }

    #[test]
    fn bool_with_na_is_pine3021() {
        let statements = [decl(
            "flag",
            Some(ValueType::Bool),
            Expression::Literal(Literal::Na, SourceRange::ZERO),
        )];
        assert_eq!(codes(&run(&statements)), ["PINE3021"]);
    }

    #[test]
    fn reassigning_an_undeclared_variable_is_pine3022() {
        let statements = [Statement::Assignment {
            name: "missing".to_owned(),
            op: crate::syntax::ast::AssignmentOperator::Reassign,
            value: literal(1),
            range: SourceRange::ZERO,
        }];
        assert_eq!(codes(&run(&statements)), ["PINE3022"]);
    }

    #[test]
    fn break_outside_a_loop_is_pine3023() {
        let statements = [Statement::LoopControl(
            crate::syntax::ast::LoopControl::Break,
            SourceRange::ZERO,
        )];
        assert_eq!(codes(&run(&statements)), ["PINE3023"]);
    }

    #[test]
    fn a_bare_literal_statement_is_pine3048() {
        let statements = [Statement::Expression(literal(3))];
        assert_eq!(codes(&run(&statements)), ["PINE3048"]);
    }

    #[test]
    fn a_call_statement_is_allowed() {
        let statements = [Statement::Expression(Expression::Call {
            name: "plot".to_owned(),
            arguments: vec![],
            type_arguments: None,
            site: 0,
            route: None,
            target: None,
            range: SourceRange::ZERO,
        })];
        assert!(run(&statements).is_empty());
    }

    #[test]
    fn shadowing_a_builtin_variable_is_a_warning() {
        let statements = [decl("close", None, literal(1))];
        assert_eq!(codes(&run(&statements)), ["PINE7006"]);
    }

    #[test]
    fn an_unsupported_request_call_is_pine9003() {
        let statements = [Statement::Expression(Expression::Call {
            name: "request.volume_flow".to_owned(),
            arguments: vec![],
            type_arguments: None,
            site: 0,
            route: None,
            target: None,
            range: SourceRange::ZERO,
        })];
        assert_eq!(codes(&run(&statements)), ["PINE9003"]);
    }
}
