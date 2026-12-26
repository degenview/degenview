//! What the expression of a request may take from a loop around it.
//!
//! A request is computed once for its series, whatever pass of the loop asks for it, so an
//! expression that is another one in each pass has no answer. TradingView refuses to compile it:
//! `Cannot use loop variables or mutable variables from a loop's local scope as "expression"
//! arguments in "request.*()" calls.` (CE10052, measured 2026-12-24.) The symbol and the timeframe
//! may change with the loop.
//!
//! So these are refused where the expression names them: the variables of a `for` loop, and what the
//! body of a loop declares and something reassigns.
//!
//! **Not measured, so not refused** (a stricter rule breaks working scripts; probe on TradingView
//! before widening): a name the loop declares once and computes from its variable (`n = i * 2`), a
//! mutable name of a block inside the loop, one declared outside the loop that the loop reassigns,
//! a field the loop assigns, and a loop's variable handed to a function that makes the request.

use std::collections::HashSet;

use crate::compiler::registry;
use crate::runtime::call_binding::is_builtin_call;
use crate::runtime::security_slice::request_expression;
use crate::syntax::ast::{Expression, Statement};
use crate::syntax::scopes::{self, Binding, Bindings};
use crate::syntax::traversal;
use crate::{Diagnostic, DiagnosticCategory};

/// The requests that run their third argument, `expression`, on another series.
pub(super) const REQUESTS: [&str; 3] = [
    "request.security",
    "request.security_lower_tf",
    "request.seed",
];

/// One error for each request whose expression names what a loop changes from pass to pass.
/// `imports` are the aliases of the libraries.
pub fn validate(statements: &[Statement], imports: &HashSet<String>) -> Vec<Diagnostic> {
    let mut expressions = Vec::new();
    traversal::for_each_call_with_args(statements, &mut |name, arguments, _| {
        if REQUESTS.contains(&name)
            && let Some(expression) = request_expression(arguments)
        {
            expressions.push(expression);
        }
    });
    if expressions.is_empty() {
        return Vec::new();
    }
    let bindings = scopes::resolve(statements);
    let mut assigned = HashSet::new();
    collect_assigned(statements, &bindings, &mut assigned);
    let mut changing = HashSet::new();
    collect_changing(statements, &bindings, &assigned, &mut changing);
    let names = Names {
        bindings,
        changing,
        declared: declared_types(statements)
            .chain(imports.iter().map(String::as_str))
            .collect(),
    };
    expressions
        .into_iter()
        .filter(|expression| names.any_changing(expression))
        .map(|expression| {
            Diagnostic::error(
                "PINE3077",
                DiagnosticCategory::Semantic,
                "Cannot use loop variables or mutable variables from a loop's local scope as \
                 \"expression\" arguments in \"request.*()\" calls.",
                expression.range(),
            )
        })
        .collect()
}

/// Every variable something assigns with `:=` or its like.
fn collect_assigned<'a>(
    statements: &'a [Statement],
    bindings: &Bindings<'a>,
    into: &mut HashSet<Binding<'a>>,
) {
    for statement in statements {
        into.extend(bindings.target(statement));
        for block in traversal::blocks_within(statement) {
            collect_assigned(block, bindings, into);
        }
    }
}

/// The variables of every loop, and those of its body that are `assigned`.
fn collect_changing<'a>(
    statements: &'a [Statement],
    bindings: &Bindings<'a>,
    assigned: &HashSet<Binding<'a>>,
    into: &mut HashSet<Binding<'a>>,
) {
    for statement in statements {
        if statement.is_loop() {
            into.extend(bindings.introduced(statement));
            let body = traversal::nested_blocks(statement).into_iter().flatten();
            let declared = body.flat_map(|inner| bindings.introduced(inner));
            into.extend(declared.filter(|binding| assigned.contains(binding)));
        }
        for block in traversal::blocks_within(statement) {
            collect_changing(block, bindings, assigned, into);
        }
    }
}

/// What the expressions of the requests are judged by.
struct Names<'a> {
    bindings: Bindings<'a>,
    /// The variables a loop changes from pass to pass.
    changing: HashSet<Binding<'a>>,
    /// The types, enums and libraries of the script. TradingView lets a variable be called like one,
    /// and `Zone.new()` stays the type's.
    declared: HashSet<&'a str>,
}

impl Names<'_> {
    /// Whether `expression` names a changing variable anywhere in it.
    fn any_changing(&self, expression: &Expression) -> bool {
        let named = || self.bindings.occurrence(expression);
        (self.reads_a_variable(expression)
            && named().is_some_and(|binding| self.changing.contains(&binding)))
            || traversal::children(expression)
                .into_iter()
                .any(|child| self.any_changing(child))
    }

    /// Whether the name `expression` is written with starts with a variable, if the script has one
    /// called so. A builtin keeps its meaning (`timeframe.change()` in `for timeframe in …`), and a
    /// function is no variable (`nz(close)` in `for nz in …`).
    fn reads_a_variable(&self, expression: &Expression) -> bool {
        let member_of_a_variable = |name: &str| {
            name.split_once('.')
                .is_some_and(|(head, _)| !self.declared.contains(head))
        };
        match expression {
            Expression::Identifier(name, _) => {
                !name.contains('.') || (member_of_a_variable(name) && !registry::is_value(name))
            }
            Expression::Call { name, .. } => member_of_a_variable(name) && !is_builtin_call(name),
            _ => false,
        }
    }
}

/// The names of the types and enums `statements` declare, which only the top level can.
fn declared_types(statements: &[Statement]) -> impl Iterator<Item = &str> {
    statements.iter().filter_map(|statement| match statement {
        Statement::TypeDeclaration { name, .. } | Statement::EnumDeclaration { name, .. } => {
            Some(name.as_str())
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use crate::compiler::{self, NoLibraries};
    use crate::syntax::token::{DiagnosticSeverity, Limits};
    use crate::{Lexer, Parser};
    use std::collections::HashSet;

    const REQUEST: &str = "request.security(syminfo.tickerid, \"1D\", ";

    /// How many requests of an indicator with `body` are refused for a loop.
    fn refused(body: &str) -> usize {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)\n");
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        let (loops, others): (Vec<_>, Vec<_>) = program
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
            .partition(|diagnostic| diagnostic.code == "PINE3077");
        assert!(others.is_empty(), "{body}: {others:?}");
        loops.len()
    }

    #[test]
    fn an_expression_that_names_what_the_loop_changes_is_refused() {
        for body in [
            format!("for i = 1 to 3\n    v = {REQUEST}close * i)"),
            format!("for i = 1 to 3\n    v = {REQUEST}close[i])"),
            format!("for i = 1 to 3\n    v = {REQUEST}ta.sma(close, i * 10))"),
            format!("for i = 1 to 3\n    v = {REQUEST}[open, close + i])"),
            format!("for i = 1 to 3\n    if close > open\n        v = {REQUEST}close * i)"),
            format!("for i = 1 to 3\n    for j = 1 to 2\n        v = {REQUEST}close * i)"),
            format!("a = array.from(1.0)\nfor x in a\n    v = {REQUEST}close * x)"),
            format!("a = array.from(1.0)\nfor [i, x] in a\n    v = {REQUEST}volume * (10 - i))"),
            format!("for i = 1 to 3\n    n = 0\n    n += i\n    v = {REQUEST}close * n)"),
            // A field and a method of the loop's variable, and one called like a namespace.
            format!(
                "type P\n    float y\nfor p in array.from(P.new(1.0))\n    v = {REQUEST}close * p.y)"
            ),
            format!(
                "for a in array.from(line.new(1, 1, 2, 2))\n    v = {REQUEST}close + a.get_y1())"
            ),
            format!("for color in array.from(1.0)\n    v = {REQUEST}close * color)"),
            format!(
                "k = 0\nwhile k < 2\n    k += 1\n    n = 1.0\n    v = {REQUEST}close * n)\n    n := 2"
            ),
            format!(
                "f() =>\n    r = 0.0\n    for i = 1 to 3\n        r := {REQUEST}close * i)\n    r\nx = f()"
            ),
            format!("x = for i = 1 to 3\n    {REQUEST}close * i)"),
            "for i = 1 to 3\n    v = request.security_lower_tf(syminfo.tickerid, \"1\", close * i)"
                .into(),
            "for i = 1 to 3\n    v = request.security(expression = close * i, \
             symbol = syminfo.tickerid, timeframe = \"1D\")"
                .into(),
        ] {
            assert_eq!(refused(&body), 1, "{body}");
        }
    }

    #[test]
    fn what_stays_the_same_in_every_pass_or_was_not_measured_compiles() {
        for body in [
            // Another market or timeframe in each pass, which is what a loop of requests is for.
            "a = array.from(\"NASDAQ:AAPL\", \"NASDAQ:MSFT\")\nfor s in a\n    \
             v = request.security(s, \"1D\", close)"
                .into(),
            "for i = 1 to 3\n    v = request.security(syminfo.tickerid, str.tostring(i), close)"
                .into(),
            // A name like the loop's that means another variable.
            format!("i = 2\nfor j = 1 to 3\n    v = {REQUEST}close * i)"),
            format!("for i = 1 to 3\n    x = i\ni = 2\nv = {REQUEST}close * i)"),
            format!("for i = 1 to 3\n    n = 2\n    v = {REQUEST}close * n)"),
            // A builtin or a function called like the loop's variable.
            "for timeframe in array.from(\"60\", \"240\")\n    v = request.security(syminfo.tickerid, \
             timeframe, timeframe.change(\"1D\") ? 1 : 0)"
                .into(),
            format!(
                "for color in array.from(color.red)\n    \
                 v = {REQUEST}close > open ? color.green : color.red)"
            ),
            format!("for nz in array.from(1.0)\n    v = {REQUEST}nz(close))"),
            format!(
                "rsi(a, b) => a + b\nfor i = 1 to 3\n    rsi = 0.0\n    rsi += i\n    \
                 v = {REQUEST}rsi(close, 14))"
            ),
            // Not measured.
            format!("for i = 1 to 3\n    n = i * 2\n    v = {REQUEST}close * n)"),
            format!("n = 0\nfor i = 1 to 3\n    n += 1\n    v = {REQUEST}close * n)"),
            format!("f(k) => {REQUEST}close * k)\nfor i = 1 to 3\n    v = f(i)"),
        ] {
            assert_eq!(refused(&body), 0, "{body}");
        }
    }

    /// TradingView compiles a loop variable called like a library or a type of the script.
    #[test]
    fn a_library_or_a_type_called_like_the_variable_keeps_its_members() {
        let refused = |declared: &str, variable: &str, value: &str| {
            let source =
                format!("{declared}for {variable} in array.from(1.0)\n    v = {REQUEST}{value})\n");
            let lexed = Lexer::new(&source).lex();
            let imports = HashSet::from(["lib".to_owned()]);
            let mut parser = Parser::new(lexed.tokens, Limits::default(), imports.clone());
            let (statements, diagnostics) = parser.parse();
            assert!(diagnostics.is_empty(), "{source}: {diagnostics:?}");
            super::validate(&statements, &imports).len()
        };
        let zone = "type Zone\n    float y\n";
        for (declared, variable, value) in [
            ("", "lib", "lib.half(close)"),
            (zone, "Zone", "Zone.new(close).y"),
        ] {
            assert_eq!(refused(declared, variable, value), 0, "{value}");
            let used = format!("{value} * {variable}");
            assert_eq!(refused(declared, variable, &used), 1, "{used}");
        }
    }

    #[test]
    fn the_error_is_told_as_on_tradingview_and_at_the_expression() {
        let source = format!(
            "//@version=6\nindicator(\"T\")\nfor i = 1 to 3\n    v = {REQUEST}close * i)\nplot(close)"
        );
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        let error = program
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "PINE3077")
            .expect("refused");
        assert_eq!(
            error.message,
            "Cannot use loop variables or mutable variables from a loop's local scope as \
             \"expression\" arguments in \"request.*()\" calls."
        );
        assert_eq!(error.range.start.line, 4);
    }
}
