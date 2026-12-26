//! AST traversal helpers, ported from `PineSyntaxTraversal.swift`.

use super::ast::{Expression, Literal, Statement};
use crate::SourceRange;

/// Direct subexpressions. A `Statement`'s body is statements, reached through `nested_blocks`.
pub fn children(expression: &Expression) -> Vec<&Expression> {
    match expression {
        Expression::Literal(_, _) | Expression::Identifier(_, _) | Expression::Statement(_, _) => {
            Vec::new()
        }
        Expression::Unary { operand, .. } => vec![operand.as_ref()],
        Expression::Binary { lhs, rhs, .. } => vec![lhs.as_ref(), rhs.as_ref()],
        Expression::Ternary {
            condition,
            when_true,
            when_false,
            ..
        } => vec![condition.as_ref(), when_true.as_ref(), when_false.as_ref()],
        Expression::Call { arguments, .. } => arguments.iter().map(|a| &a.value).collect(),
        Expression::History { base, offset, .. } => vec![base.as_ref(), offset.as_ref()],
        Expression::Tuple(values, _) => values.iter().collect(),
        Expression::Member { base, .. } => vec![base.as_ref()],
        Expression::MethodCall {
            receiver,
            arguments,
            ..
        } => {
            let mut out = vec![receiver.as_ref()];
            out.extend(arguments.iter().map(|a| &a.value));
            out
        }
    }
}

/// Expressions this statement owns directly (not those of nested statements).
pub fn expressions(statement: &Statement) -> Vec<&Expression> {
    match statement {
        Statement::Declaration { value, .. }
        | Statement::Assignment { value, .. }
        | Statement::TupleDeclaration { value, .. } => vec![value],
        Statement::FieldAssignment { target, value, .. } => vec![target, value],
        Statement::Expression(expression) => vec![expression],
        Statement::Conditional { condition, .. } | Statement::WhileLoop { condition, .. } => {
            vec![condition]
        }
        Statement::Once { condition, .. } => condition.iter().collect(),
        Statement::ForRange { from, to, step, .. } => {
            let mut out = vec![from, to];
            if let Some(step) = step {
                out.push(step);
            }
            out
        }
        Statement::ForIn { collection, .. } => vec![collection],
        Statement::Switch { subject, arms, .. } => {
            let mut out = Vec::new();
            if let Some(subject) = subject {
                out.push(subject);
            }
            out.extend(arms.iter().filter_map(|arm| arm.condition.as_ref()));
            out
        }
        Statement::LoopControl(_, _) | Statement::Function { .. } => Vec::new(),
        Statement::TypeDeclaration { fields, .. } => fields
            .iter()
            .filter_map(|f| f.default_value.as_ref())
            .collect(),
        Statement::EnumDeclaration { .. } => Vec::new(),
    }
}

/// Directly nested statement lists: branches, loop and function bodies, switch arms.
pub fn nested_blocks(statement: &Statement) -> Vec<&[Statement]> {
    let mut blocks = Vec::new();
    for_each_nested_block(statement, |block| blocks.push(block));
    blocks
}

/// The blocks of each `if`, `switch` or loop `statement` uses for its value (`x = if …`), each as
/// the one statement it is.
pub fn value_blocks(statement: &Statement) -> Vec<&[Statement]> {
    fn values<'a>(expression: &'a Expression, found: &mut Vec<&'a [Statement]>) {
        match expression {
            Expression::Statement(inner, _) => found.push(std::slice::from_ref(inner)),
            other => children(other)
                .into_iter()
                .for_each(|child| values(child, found)),
        }
    }
    let mut found = Vec::new();
    for expression in expressions(statement) {
        values(expression, &mut found);
    }
    found
}

/// Every block directly under `statement`: its [`value_blocks`] and its [`nested_blocks`].
pub fn blocks_within(statement: &Statement) -> Vec<&[Statement]> {
    let mut found = value_blocks(statement);
    found.extend(nested_blocks(statement));
    found
}

/// `nested_blocks` without building the list, for code that runs once per executed statement.
pub fn for_each_nested_block<'a>(statement: &'a Statement, mut visit: impl FnMut(&'a [Statement])) {
    match statement {
        Statement::Conditional {
            when_true,
            when_false,
            ..
        } => {
            visit(when_true);
            visit(when_false);
        }
        Statement::ForRange { body, .. }
        | Statement::ForIn { body, .. }
        | Statement::WhileLoop { body, .. }
        | Statement::Once { body, .. }
        | Statement::Function { body, .. } => visit(body),
        Statement::Switch { arms, .. } => {
            for arm in arms {
                visit(&arm.body);
            }
        }
        _ => {}
    }
}

/// `children`, mutably.
fn children_mut(expression: &mut Expression) -> Vec<&mut Expression> {
    match expression {
        Expression::Literal(_, _) | Expression::Identifier(_, _) | Expression::Statement(_, _) => {
            Vec::new()
        }
        Expression::Unary { operand, .. } => vec![operand.as_mut()],
        Expression::Binary { lhs, rhs, .. } => vec![lhs.as_mut(), rhs.as_mut()],
        Expression::Ternary {
            condition,
            when_true,
            when_false,
            ..
        } => vec![condition.as_mut(), when_true.as_mut(), when_false.as_mut()],
        Expression::Call { arguments, .. } => arguments.iter_mut().map(|a| &mut a.value).collect(),
        Expression::History { base, offset, .. } => vec![base.as_mut(), offset.as_mut()],
        Expression::Tuple(values, _) => values.iter_mut().collect(),
        Expression::Member { base, .. } => vec![base.as_mut()],
        Expression::MethodCall {
            receiver,
            arguments,
            ..
        } => {
            let mut out = vec![receiver.as_mut()];
            out.extend(arguments.iter_mut().map(|a| &mut a.value));
            out
        }
    }
}

/// Calls `visit` on every statement of `statements`, the ones nested in them (branches, loop and
/// function bodies, switch arms) and the ones their expressions hold (`x = if …`), outer first.
pub fn for_each_statement_mut(
    statements: &mut [Statement],
    visit: &mut impl FnMut(&mut Statement),
) {
    for statement in statements {
        visit(statement);
        match statement {
            Statement::Declaration { value, .. }
            | Statement::Assignment { value, .. }
            | Statement::TupleDeclaration { value, .. } => held_statements(value, visit),
            Statement::FieldAssignment { target, value, .. } => {
                held_statements(target, visit);
                held_statements(value, visit);
            }
            Statement::Expression(expression) => held_statements(expression, visit),
            Statement::Conditional {
                condition,
                when_true,
                when_false,
                ..
            } => {
                held_statements(condition, visit);
                for_each_statement_mut(when_true, visit);
                for_each_statement_mut(when_false, visit);
            }
            Statement::ForRange {
                from,
                to,
                step,
                body,
                ..
            } => {
                held_statements(from, visit);
                held_statements(to, visit);
                if let Some(step) = step {
                    held_statements(step, visit);
                }
                for_each_statement_mut(body, visit);
            }
            Statement::ForIn {
                collection, body, ..
            } => {
                held_statements(collection, visit);
                for_each_statement_mut(body, visit);
            }
            Statement::WhileLoop {
                condition, body, ..
            } => {
                held_statements(condition, visit);
                for_each_statement_mut(body, visit);
            }
            Statement::Once {
                condition, body, ..
            } => {
                if let Some(condition) = condition {
                    held_statements(condition, visit);
                }
                for_each_statement_mut(body, visit);
            }
            Statement::Switch { subject, arms, .. } => {
                if let Some(subject) = subject {
                    held_statements(subject, visit);
                }
                for arm in arms {
                    if let Some(condition) = &mut arm.condition {
                        held_statements(condition, visit);
                    }
                    for_each_statement_mut(&mut arm.body, visit);
                }
            }
            Statement::Function { body, .. } => for_each_statement_mut(body, visit),
            Statement::LoopControl(..)
            | Statement::TypeDeclaration { .. }
            | Statement::EnumDeclaration { .. } => {}
        }
    }
}

/// Calls `visit` on every expression of `statements`, at any depth: the ones each statement owns
/// (`expressions`) and everything inside them, outer first, including the statements an expression
/// holds (`x = if …`).
pub fn for_each_expression_mut(
    statements: &mut [Statement],
    visit: &mut impl FnMut(&mut Expression),
) {
    for_each_statement_mut(statements, &mut |statement| {
        for expression in expressions_mut(statement) {
            walk_expression_mut(expression, visit);
        }
    });
}

/// Calls `visit` on `expression` and every expression inside it, outer first. The statements an
/// expression holds are not entered.
pub fn walk_expression_mut(expression: &mut Expression, visit: &mut impl FnMut(&mut Expression)) {
    visit(expression);
    for child in children_mut(expression) {
        walk_expression_mut(child, visit);
    }
}

/// `expressions`, mutably.
fn expressions_mut(statement: &mut Statement) -> Vec<&mut Expression> {
    match statement {
        Statement::Declaration { value, .. }
        | Statement::Assignment { value, .. }
        | Statement::TupleDeclaration { value, .. } => vec![value],
        Statement::FieldAssignment { target, value, .. } => vec![target, value],
        Statement::Expression(expression) => vec![expression],
        Statement::Conditional { condition, .. } | Statement::WhileLoop { condition, .. } => {
            vec![condition]
        }
        Statement::Once { condition, .. } => condition.iter_mut().collect(),
        Statement::ForRange { from, to, step, .. } => {
            let mut out = vec![from, to];
            if let Some(step) = step {
                out.push(step);
            }
            out
        }
        Statement::ForIn { collection, .. } => vec![collection],
        Statement::Switch { subject, arms, .. } => {
            let mut out = Vec::new();
            if let Some(subject) = subject {
                out.push(subject);
            }
            out.extend(arms.iter_mut().filter_map(|arm| arm.condition.as_mut()));
            out
        }
        Statement::LoopControl(_, _) | Statement::Function { .. } => Vec::new(),
        Statement::TypeDeclaration { fields, .. } => fields
            .iter_mut()
            .filter_map(|f| f.default_value.as_mut())
            .collect(),
        Statement::EnumDeclaration { .. } => Vec::new(),
    }
}

fn held_statements(expression: &mut Expression, visit: &mut impl FnMut(&mut Statement)) {
    if let Expression::Statement(statement, _) = expression {
        for_each_statement_mut(std::slice::from_mut(statement.as_mut()), visit);
    }
    for child in children_mut(expression) {
        held_statements(child, visit);
    }
}

/// Names that are the target of `:=` or a compound assignment anywhere in `statements`, blocks
/// used as values (`x = if …`) included.
pub fn assigned_names(statements: &[Statement]) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    for statement in statements {
        if let Statement::Assignment { name, .. } = statement {
            names.insert(name.clone());
        }
        for block in blocks_within(statement) {
            names.extend(assigned_names(block));
        }
    }
    names
}

/// Visits every call whose callee is a name, at any depth: builtins, the script's functions, and
/// `a.b(x)` on a plain variable path, which is a [`Call`](Expression::Call) named `"a.b"`. A method
/// called on anything else (`f().b(x)`) is a [`MethodCall`](Expression::MethodCall) and is not
/// visited.
pub fn for_each_call(statements: &[Statement], visit: &mut impl FnMut(&str, SourceRange)) {
    for_each_call_with_args(statements, &mut |name, _, range| visit(name, range));
}

/// Like `for_each_call`, with each call's arguments.
pub fn for_each_call_with_args<'a>(
    statements: &'a [Statement],
    visit: &mut impl FnMut(&'a str, &'a [super::ast::Argument], SourceRange),
) {
    for_each_call_site(statements, &mut |site| {
        if !site.method {
            visit(site.name, site.arguments, site.range);
        }
    });
}

/// One call as written, with the number the checker knows it by.
pub struct CallSite<'a> {
    /// The callee as written: a name, a dotted path (`levels.top`), or for a method called on
    /// another expression (`f().top(x)`) the method's name alone.
    pub name: &'a str,
    pub arguments: &'a [super::ast::Argument],
    pub site: usize,
    pub range: SourceRange,
    /// A method called on something that is not a plain variable path.
    pub method: bool,
}

/// Visits every call at any depth, including methods called on other expressions, which
/// [`for_each_call_with_args`] leaves out.
pub fn for_each_call_site<'a>(statements: &'a [Statement], visit: &mut impl FnMut(CallSite<'a>)) {
    for statement in statements {
        for expression in expressions(statement) {
            for_each_call_site_in_expression(expression, visit);
        }
        for block in nested_blocks(statement) {
            for_each_call_site(block, visit);
        }
    }
}

fn for_each_call_site_in_expression<'a>(
    expression: &'a Expression,
    visit: &mut impl FnMut(CallSite<'a>),
) {
    match expression {
        Expression::Call {
            name,
            arguments,
            site,
            range,
            ..
        } => visit(CallSite {
            name,
            arguments,
            site: *site,
            range: *range,
            method: false,
        }),
        Expression::MethodCall {
            name,
            arguments,
            site,
            range,
            ..
        } => visit(CallSite {
            name,
            arguments,
            site: *site,
            range: *range,
            method: true,
        }),
        Expression::Statement(statement, _) => {
            for_each_call_site(std::slice::from_ref(statement.as_ref()), visit);
        }
        _ => {}
    }
    for child in children(expression) {
        for_each_call_site_in_expression(child, visit);
    }
}

/// Visits every plain or dotted name read in `statements`, at any depth.
pub fn for_each_identifier(statements: &[Statement], visit: &mut impl FnMut(&str, SourceRange)) {
    for statement in statements {
        for expression in expressions(statement) {
            for_each_identifier_in_expression(expression, visit);
        }
        for block in nested_blocks(statement) {
            for_each_identifier(block, visit);
        }
    }
}

/// Visits the name of every plain identifier that a history operator reads (`name` in `name[n]`),
/// at any depth. A dotted name is one identifier (`barstate.isfirst[1]`).
pub fn for_each_history_identifier(statements: &[Statement], visit: &mut impl FnMut(&str)) {
    for statement in statements {
        for expression in expressions(statement) {
            for_each_history_identifier_in_expression(expression, visit);
        }
        for block in nested_blocks(statement) {
            for_each_history_identifier(block, visit);
        }
    }
}

pub fn for_each_history_identifier_in_expression(
    expression: &Expression,
    visit: &mut impl FnMut(&str),
) {
    if let Expression::History { base, .. } = expression
        && let Expression::Identifier(name, _) = base.as_ref()
    {
        visit(name);
    }
    if let Expression::Statement(statement, _) = expression {
        for_each_history_identifier(std::slice::from_ref(statement.as_ref()), visit);
    }
    for child in children(expression) {
        for_each_history_identifier_in_expression(child, visit);
    }
}

fn for_each_identifier_in_expression(
    expression: &Expression,
    visit: &mut impl FnMut(&str, SourceRange),
) {
    if let Expression::Identifier(name, range) = expression {
        visit(name, *range);
    }
    if let Expression::Statement(statement, _) = expression {
        for_each_identifier(std::slice::from_ref(statement.as_ref()), visit);
    }
    for child in children(expression) {
        for_each_identifier_in_expression(child, visit);
    }
}

/// Visits every literal in `statements`, at any depth.
pub fn for_each_literal(statements: &[Statement], visit: &mut impl FnMut(&Literal, SourceRange)) {
    for statement in statements {
        for expression in expressions(statement) {
            for_each_literal_in_expression(expression, visit);
        }
        for block in nested_blocks(statement) {
            for_each_literal(block, visit);
        }
    }
}

fn for_each_literal_in_expression(
    expression: &Expression,
    visit: &mut impl FnMut(&Literal, SourceRange),
) {
    if let Expression::Literal(literal, range) = expression {
        visit(literal, *range);
    }
    if let Expression::Statement(statement, _) = expression {
        for_each_literal(std::slice::from_ref(statement.as_ref()), visit);
    }
    for child in children(expression) {
        for_each_literal_in_expression(child, visit);
    }
}

/// Visits every string literal in `statements`, at any depth.
pub fn for_each_string_literal(
    statements: &[Statement],
    visit: &mut impl FnMut(&str, SourceRange),
) {
    for_each_literal(statements, &mut |literal, range| {
        if let Literal::String(text) = literal {
            visit(text, range);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lexer, Limits, Parser};
    use std::collections::{BTreeSet, HashSet};

    /// One numbered call in every place a statement or expression can hold one, plus both method
    /// forms.
    const FIXTURE: &str = "\
a = c1(0)
a := c2(0)
[p, q] = c3(0)
type T
    float v = c4(0)
t = T.new()
t.v := c5(0)
if c6(0)
    c7(0)
else
    c8(0)
for i = c9(0) to c10(0) by c11(0)
    c12(0)
for x in c13(0)
    c14(0)
while c15(0)
    c16(0)
switch c17(0)
    c18(0) => c19(0)
    => c20(0)
f(x) =>
    c21(x)
y = c22(0) ? c23(0) : c24(0)
z = -c25(0) + c26(0)[c27(0)]
w = [c28(0), c29(0)]
m = c30(0).name
n = c31(0).method(c32(0))
o = plainobj.method(c33(0))
k = if c34(0)
    c35(0)
else
    c36(0)
";

    fn parse(source: &str) -> Vec<Statement> {
        let lexed = Lexer::new(source).lex();
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        let mut parser = Parser::new(lexed.tokens, Limits::default(), HashSet::new());
        let (statements, diagnostics) = parser.parse();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        statements
    }

    #[test]
    fn every_call_in_every_position_is_visited() {
        let statements = parse(FIXTURE);
        let mut plain = BTreeSet::new();
        for_each_call(&statements, &mut |name, _| {
            plain.insert(name.to_owned());
        });
        for number in 1..=36 {
            assert!(
                plain.contains(&format!("c{number}")),
                "c{number} not visited"
            );
        }
        assert!(plain.contains("plainobj.method"), "{plain:?}");
        assert!(plain.contains("T.new"), "{plain:?}");
    }

    #[test]
    fn the_named_call_walkers_leave_out_a_method_on_a_computed_receiver() {
        let statements = parse(FIXTURE);
        let mut names = Vec::new();
        for_each_call(&statements, &mut |name, _| names.push(name.to_owned()));
        assert!(!names.iter().any(|name| name == "method"), "{names:?}");
        assert!(names.iter().any(|name| name == "plainobj.method"));
        let mut with_arguments = 0;
        for_each_call_with_args(&statements, &mut |_, _, _| with_arguments += 1);
        assert_eq!(with_arguments, names.len());
    }

    #[test]
    fn a_method_called_on_a_computed_receiver_is_not_mistaken_for_a_builtin() {
        let statements = parse("x = foo().plot(1)\n");
        let mut names = Vec::new();
        for_each_call(&statements, &mut |name, _| names.push(name.to_owned()));
        assert_eq!(names, vec!["foo".to_owned()]);
    }

    #[test]
    fn assigned_names_are_found_in_every_nested_block() {
        let statements = parse(
            "\
a = 0
b = 0
c = 0
d = 0
e = 0
f = 0
g = 0
if true
    a := 1
for i = 0 to 1
    b += 1
for x in [1]
    c -= 1
while false
    d := 2
switch
    true => e := 3
h() =>
    f := 4
j = 0
k = 0
l = 0
x = if true
    j := 5
    j
y = switch
    true =>
        k += 1
        k
if true
    z = if true
        l := 6
        l
",
        );
        let names = assigned_names(&statements);
        for name in ["a", "b", "c", "d", "e", "f", "j", "k", "l"] {
            assert!(names.contains(name), "{name} missing from {names:?}");
        }
        assert!(!names.contains("g"));
    }
}
