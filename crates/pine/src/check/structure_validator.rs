//! Scope and structure rules that need no type information, ported from
//! `PineStructureValidator.swift`: duplicate declarations, undeclared reassignment, `break`/`continue`
//! placement, duplicate functions, dangling expression statements, unsupported `request.*` calls and
//! methods called on a variable named `input` (`CE10153`).
//! Name rules (`CE10090`, `CE10190`) come from [`super::identifier_rules`].

use std::collections::{HashMap, HashSet};

use super::identifier_rules;
use crate::compiler::{registry, symbol_catalog};
use crate::syntax::ast::{Expression, Literal, Parameter, Statement};
use crate::syntax::scopes::{self, Binding, Bindings};
use crate::syntax::traversal::{
    for_each_call, for_each_identifier, for_each_literal, nested_blocks, value_blocks,
};
use crate::{Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourceRange, ValueType};

/// Validates `statements`. `methods` is the set of names declared with `method`, which may be
/// overloaded by receiver type; `source` supplies text for the statement-expression diagnostic.
pub fn validate(
    statements: &[Statement],
    methods: &HashSet<String>,
    source: &str,
) -> Vec<Diagnostic> {
    let bindings = scopes::resolve(statements);
    let mut validator = Validator {
        diagnostics: Vec::new(),
        methods,
        source,
        builtin_reads: builtin_reads(statements, &bindings),
    };
    validator.validate(
        statements,
        &HashSet::new(),
        &HashSet::new(),
        &HashSet::new(),
        false,
        false,
    );
    for_each_call(statements, &mut |name, range| {
        if registry::is_function(name) {
            return;
        }
        // What is no function of the namespace is a method of the script's variable called like it.
        let on_variable = bindings.reads_variable(range);
        if name.starts_with("input.") && on_variable {
            // `input` alone is refused as such a variable (measured 2026-12-25).
            validator.report(
                "CE10153",
                DiagnosticCategory::Semantic,
                "Cannot name a method \"input\" or use dot notation to call a method from a \
                 variable with this identifier."
                    .to_owned(),
                range,
            );
        }
        // The data feeds the app lacks read as `na` (and warn); anything else under `request.` has no
        // meaningful stand-in, since its result is an object or a series the app cannot build.
        if name.starts_with("request.") && !on_variable {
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
fn builtin_reads(statements: &[Statement], bindings: &Bindings<'_>) -> HashMap<String, Vec<usize>> {
    let mut declared: HashSet<&str> = HashSet::new();
    let mut found: HashMap<String, Vec<usize>> = HashMap::new();
    for statement in statements {
        for_each_read(statement, &mut |name, range| {
            let builtin = match bindings.at(range) {
                // A literal, which only the builtin `na` is.
                None | Some(Binding::Free(_)) => true,
                Some(Binding::Global(global)) => !declared.contains(global),
                Some(Binding::Local(_) | Binding::Parameter { .. }) => false,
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

/// Visits every name `statement` reads, at any depth, with the builtin `na`, which the parser
/// hands on as a literal. A parameter's `= na` is a read of it too, as on TradingView.
fn for_each_read(statement: &Statement, visit: &mut impl FnMut(&str, SourceRange)) {
    if let Statement::Function { parameters, .. } = statement {
        for parameter in parameters {
            if let Some(Expression::Literal(Literal::Na, range)) = &parameter.default_value {
                visit("na", *range);
            }
        }
    }
    let statement = std::slice::from_ref(statement);
    for_each_identifier(statement, visit);
    for_each_literal(statement, &mut |literal, range| {
        if matches!(literal, Literal::Na) {
            visit("na", range);
        }
    });
}

/// The offsets of everything `statement` reads.
fn read_offsets(statement: &Statement) -> HashSet<usize> {
    let mut offsets = HashSet::new();
    for_each_read(statement, &mut |_, range| {
        offsets.insert(range.start.offset);
    });
    offsets
}

impl Validator<'_> {
    /// `inherited` are the names visible from the enclosing scopes; `own` the ones that belong to
    /// this scope already (a function's parameters, a loop's counter). A name declared again in
    /// this scope is an error; one that only an enclosing scope has is shadowed, as in Pine.
    /// `fixed` are the names that are a `for ... in` loop's here: they cannot be assigned.
    fn validate(
        &mut self,
        statements: &[Statement],
        inherited: &HashSet<String>,
        own: &HashSet<String>,
        fixed: &HashSet<String>,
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
                    } else if fixed.contains(name) {
                        self.report(
                            "PINE3075",
                            DiagnosticCategory::Semantic,
                            format!("Variable '{name}' cannot be mutable."),
                            *range,
                        );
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
        self.validate(body, &parameters, &parameters, &HashSet::new(), false, true);
    }

    fn validate_nested(
        &mut self,
        statement: &Statement,
        declared: &HashSet<String>,
        fixed: &HashSet<String>,
        in_loop: bool,
    ) {
        let mut inherited = declared.clone();
        let mut fixed = fixed.clone();
        let mut own: HashSet<String> = HashSet::new();
        let mut looped = in_loop;
        match statement {
            Statement::ForRange {
                variable, range, ..
            } => {
                self.check_name(variable, *range, Some(&HashSet::new()));
                fixed.remove(variable);
                inherited.insert(variable.clone());
                own.insert(variable.clone());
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
                }
                if let Some(index) = index {
                    inherited.insert(index.clone());
                    own.insert(index.clone());
                }
                inherited.insert(value.clone());
                own.insert(value.clone());
                fixed.extend(index.iter().cloned());
                fixed.insert(value.clone());
                looped = true;
            }
            Statement::WhileLoop { .. } => looped = true,
            _ => {}
        }
        for block in nested_blocks(statement) {
            self.validate(block, &inherited, &own, &fixed, looped, true);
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
        if symbol_catalog::hides_variable(name) {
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
            let history = if symbol_catalog::BAR_SERIES.contains(&name) {
                format!(", and `{name}[n]` keeps reading the built-in's history")
            } else {
                String::new()
            };
            self.diagnostics.push(Diagnostic {
                code: "PINE7006".to_owned(),
                severity: DiagnosticSeverity::Warning,
                category: DiagnosticCategory::Semantic,
                message: format!(
                    "'{name}' shadows the built-in variable '{name}' from this declaration on; earlier lines still read the built-in{history}."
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
