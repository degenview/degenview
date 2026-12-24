//! Compile-time check for names that resolve to nothing. The runtime only finds an undefined
//! variable (`PINE4008`) or function (`PINE4007`) when the line runs, so `plot(nosuchvariable)`
//! used to compile with no diagnostics. This pass reports the same mistakes without running.
//!
//! A report is an error: the script would fail the run at that name anyway, and showing it as a
//! warning first made the Problems tab flip from yellow to red once the run failed.
//!
//! That includes a member of a namespace whose functions are all listed (`array.resize`,
//! `UNKNOWN_MEMBER`): it was a warning first, but a script with one cannot run correctly, and the
//! chart then ran it up to the line and failed there.
//!
//! Names follow Pine's scoping, as TradingView's compiler has it: a variable is there from its
//! declaration to the end of its block ([`scopes`]), and a function, method, type or enum only
//! below the line that declares it. A declaration supplies what it declares: a variable cannot be
//! called, a function's name is no value and has no members, an enum's name is no value
//! ([`Declared`]). A dotted name whose head is a builtin namespace is left to the runtime to judge.

use std::collections::{HashMap, HashSet};

use super::builtin_overloads;
use super::builtin_types;
use crate::syntax::ast::{Expression, Statement};
use crate::syntax::scopes::{self, Bindings, head, span};
use crate::syntax::traversal::{
    blocks_within, expressions, for_each_call, for_each_identifier, nested_blocks,
};
use crate::{
    Diagnostic, DiagnosticCategory, SourceRange, builtins, builtins::alert, builtins::array,
    builtins::map, builtins::math, builtins::matrix, builtins::misc, builtins::strings,
    builtins::ta, builtins::ta::extra, compiler, compiler::registry, compiler::symbol_catalog,
    outputs::drawings, outputs::visuals, strategy::builtins as strategy_builtins,
};

pub const UNDEFINED_VARIABLE: &str = "PINE3050";
pub const UNDEFINED_FUNCTION: &str = "PINE3051";
/// A call to a function DegenView does not run, in a namespace whose functions are all known.
pub const UNKNOWN_MEMBER: &str = "PINE3053";

/// The names a script introduces, by what they can be used as. Where a variable is in sight is
/// [`Bindings`]' to say; the others start at the offset of their first declaration.
#[derive(Default)]
struct Declared {
    /// Variables, parameters and loop counters, of any scope.
    values: HashSet<String>,
    /// Functions and methods.
    functions: HashMap<String, usize>,
    /// The names declared with `method`, which a dot calls.
    methods: HashSet<String>,
    types: HashMap<String, usize>,
    enums: HashMap<String, usize>,
    aliases: HashSet<String>,
}

impl Declared {
    /// Whether the script uses `name` for anything, wherever: its own `array` or `log` is then
    /// left alone.
    fn contains(&self, name: &str) -> bool {
        self.values.contains(name)
            || self.functions.contains_key(name)
            || self.types.contains_key(name)
            || self.enums.contains_key(name)
            || self.aliases.contains(name)
    }

    /// Whether `name` is a type, enum or import alias above `at`: what can stand before a dot.
    fn is_head(&self, name: &str, at: usize) -> bool {
        self.aliases.contains(name)
            || [&self.types, &self.enums]
                .iter()
                .any(|names| names.get(name).is_some_and(|&start| start < at))
    }

    fn is_function(&self, name: &str, at: usize) -> bool {
        self.functions.get(name).is_some_and(|&start| start < at)
    }
}

/// One place a name is written.
#[derive(Clone, Copy)]
struct Site {
    /// Its source offset.
    at: usize,
    /// Whether the name's head is a variable in sight there.
    variable: bool,
}

impl Site {
    fn of(bindings: &Bindings<'_>, range: SourceRange) -> Self {
        Self {
            at: range.start.offset,
            variable: bindings.is_in_sight(span(range)),
        }
    }
}

/// Reports each variable read, assignment and call whose name nothing there defines.
/// `import_aliases` are the aliases of the script's `import` lines; `methods` the names declared
/// with `method`.
pub fn validate(
    statements: &[Statement],
    import_aliases: &HashSet<String>,
    methods: &HashSet<String>,
) -> Vec<Diagnostic> {
    let mut declared = Declared {
        methods: methods.clone(),
        aliases: import_aliases.clone(),
        ..Declared::default()
    };
    collect_declared(statements, &mut declared);
    let bindings = scopes::resolve(statements);

    let mut diagnostics = Vec::new();
    for_each_identifier(statements, &mut |name, range| {
        let site = Site::of(&bindings, range);
        let message = if is_function_read(name, site, &declared) {
            format!("'{name}' is a function, not a variable: call it, as `{name}(…)`.")
        } else if !site.variable && declared.enums.get(name).is_some_and(|at| *at <= site.at) {
            format!("'{name}' is an enum, not a value: use one of its fields.")
        } else if !variable_is_defined(name, site, &declared)
            || unknown_value(name, site, &declared)
        {
            format!("Undefined variable '{name}'.")
        } else {
            return;
        };
        diagnostics.push(error(UNDEFINED_VARIABLE, message, range));
    });
    for_each_call(statements, &mut |name, range| {
        let name = builtin_overloads::split(name).0;
        let site = Site::of(&bindings, range);
        if !function_is_defined(name, site, &declared) {
            diagnostics.push(error(
                UNDEFINED_FUNCTION,
                if declared.values.contains(name) && site.variable {
                    format!("'{name}' is a variable, not a function.")
                } else {
                    format!("Undefined function '{name}'.")
                },
                range,
            ));
        } else if let Some(message) = unknown_member(name, &declared) {
            diagnostics.push(error(UNKNOWN_MEMBER, message, range));
        }
    });
    check_statements(statements, &bindings, &declared, &mut diagnostics);
    diagnostics
}

/// What the two walks above do not see: the target of an assignment, and a declaration's type.
fn check_statements(
    statements: &[Statement],
    bindings: &Bindings<'_>,
    declared: &Declared,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for statement in statements {
        match statement {
            Statement::Assignment { name, range, .. }
                if declared.values.contains(name)
                    && !bindings.is_target_in_sight(range.start.offset) =>
            {
                let message = format!("Undefined variable '{name}'.");
                diagnostics.push(error(UNDEFINED_VARIABLE, message, *range));
            }
            Statement::Declaration {
                type_ref: Some(reference),
                range,
                ..
            } => {
                if let Some(written) = &reference.name
                    && [&declared.types, &declared.enums]
                        .iter()
                        .any(|names| names.get(written).is_some_and(|&s| s > range.start.offset))
                {
                    let message = format!("'{written}' is used before it is declared.");
                    diagnostics.push(error(UNDEFINED_VARIABLE, message, *range));
                }
            }
            _ => {}
        }
        for block in blocks_within(statement) {
            check_statements(block, bindings, declared, diagnostics);
        }
    }
}

fn error(code: &str, message: String, range: SourceRange) -> Diagnostic {
    Diagnostic::error(code, DiagnosticCategory::Semantic, message, range)
}

/// Whether `name` reads a value in a value-closed namespace that the namespace does not have
/// (`barstate.nosuch`).
fn unknown_value(name: &str, site: Site, declared: &Declared) -> bool {
    let Some((namespace, _)) = name.split_once('.') else {
        return false;
    };
    registry::is_closed_for_values(namespace)
        && !site.variable
        && !declared.is_head(namespace, site.at)
        && !registry::is_value(name)
}

/// Whether `name` is read as a variable but is a function, builtin or the script's own, with no
/// value of that name (`plot(ta.sma)`, `x = nz`): TradingView rejects it as an undeclared
/// identifier, and the run would stop at that line (`PINE4008`). A name that is both a function
/// and a value (`ta.tr`, `time`, `year`) is a value when read, and a variable of the same spelling
/// in sight wins.
fn is_function_read(name: &str, site: Site, declared: &Declared) -> bool {
    if declared.functions.contains_key(name) {
        return !variable_is_defined(name, site, declared);
    }
    !site.variable
        && !declared.is_head(head(name), site.at)
        && !registry::is_value(name)
        && !matches!(name, "true" | "false" | "na" | "ask" | "bid")
        && is_builtin_function(name)
}

/// The message for a call into a closed namespace (see `registry`) when `name` is not one of its
/// functions. A script's own `array` or `str` (a variable, an import alias) is left alone, as it is
/// for `log`.
fn unknown_member(name: &str, declared: &Declared) -> Option<String> {
    let (namespace, _) = name.split_once('.')?;
    // A method called on a builtin value of a namespace: any method of a collection
    // (`table.all.size()`), which the type checker judges, and else one the script declares
    // (`color.red.name()`).
    let on_a_value = name.rsplit_once('.').is_some_and(|(path, member)| {
        builtin_types::collection(path).is_some()
            || (path.contains('.')
                && declared.contains(member)
                && (builtins::color(path).is_some()
                    || registry::is_value(path)
                    || symbol_catalog::is_variable(path)))
    });
    if !registry::is_closed(namespace)
        || declared.contains(namespace)
        || declared.contains(name)
        || registry::is_function(name)
        || on_a_value
    {
        return None;
    }
    let mut message = format!("'{name}' is not a function DegenView runs.");
    if let Some(close) = closest(name, registry::members(namespace)) {
        message.push_str(&format!(" Did you mean '{close}'?"));
    }
    Some(message)
}

/// The listed name nearest to `name`, if one is a typo away (two edits or fewer).
fn closest<'a>(name: &str, known: &'a [String]) -> Option<&'a str> {
    known
        .iter()
        .map(|candidate| (edit_distance(name, candidate), candidate))
        .filter(|(distance, _)| *distance <= 2)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, candidate)| candidate.as_str())
}

/// Levenshtein distance between two names.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(above + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// Every name the script itself introduces, at any depth: variables, tuple parts, loop counters,
/// functions and their parameters, types and enums.
fn collect_declared(statements: &[Statement], declared: &mut Declared) {
    for statement in statements {
        match statement {
            Statement::Declaration { name, .. } => {
                declared.values.insert(name.clone());
            }
            Statement::TupleDeclaration { names, .. } => {
                declared.values.extend(names.iter().cloned());
            }
            Statement::ForRange { variable, .. } => {
                declared.values.insert(variable.clone());
            }
            Statement::ForIn { index, value, .. } => {
                declared.values.extend(index.iter().cloned());
                declared.values.insert(value.clone());
            }
            Statement::Function {
                name,
                parameters,
                range,
                ..
            } => {
                declare_at(&mut declared.functions, name, range);
                let parameters = parameters.iter().map(|parameter| parameter.name.clone());
                declared.values.extend(parameters);
            }
            Statement::TypeDeclaration { name, range, .. } => {
                declare_at(&mut declared.types, name, range);
            }
            Statement::EnumDeclaration { name, range, .. } => {
                declare_at(&mut declared.enums, name, range);
            }
            _ => {}
        }
        for expression in expressions(statement) {
            collect_declared_in_expression(expression, declared);
        }
        for block in nested_blocks(statement) {
            collect_declared(block, declared);
        }
    }
}

/// Notes the first declaration of `name`.
fn declare_at(names: &mut HashMap<String, usize>, name: &str, range: &SourceRange) {
    names.entry(name.to_owned()).or_insert(range.start.offset);
}

/// `x = if …` and `x = switch …` carry whole statements inside an expression.
fn collect_declared_in_expression(expression: &Expression, declared: &mut Declared) {
    if let Expression::Statement(statement, _) = expression {
        collect_declared(std::slice::from_ref(statement.as_ref()), declared);
    }
    for child in crate::syntax::traversal::children(expression) {
        collect_declared_in_expression(child, declared);
    }
}

/// Whether the head of a dotted name can supply it: a variable in sight (`levels.push`,
/// `zone.top`), a type, enum or library above (`lib.value`, an enum member), a builtin variable a
/// method is called on (`close.scaled(2)`) or a builtin namespace, whose members the runtime
/// judges.
fn head_is_defined(name: &str, site: Site, declared: &Declared) -> bool {
    let head = head(name);
    site.variable || declared.is_head(head, site.at) || builtin_head(head)
}

fn builtin_head(head: &str) -> bool {
    symbol_catalog::is_variable(head)
        || compiler::is_builtin_namespace(head)
        || symbol_catalog::OBJECT_TYPES.contains(&head)
        || OTHER_BUILTIN_HEADS.contains(&head)
}

/// Pine namespaces and object types DegenView has no table for, or whose members are only named
/// constants (`size.small`, `display.none`). Scripts using the unsupported ones are reported
/// elsewhere (`PINE9003`, `PINE7001`–`PINE7006`), so this pass leaves their members alone.
const OTHER_BUILTIN_HEADS: &[&str] = &[
    "footprint",
    "volume_row",
    "earnings",
    "dividends",
    "splits",
    "adjustment",
    "backadjustment",
    "barmerge",
    "currency",
    "dayofweek",
    "display",
    "extend",
    "font",
    "format",
    "hline",
    "location",
    "order",
    "plot",
    "position",
    "scale",
    "settlement_as_close",
    "shape",
    "size",
    "text",
    "xloc",
    "yloc",
];

fn variable_is_defined(name: &str, site: Site, declared: &Declared) -> bool {
    // A bare type's name is a value of its type, which the type checker judges. A namespace
    // (`size`, `color`) is none unless it is a variable too (`time`, `dayofweek`).
    let supplied = if name.contains('.') {
        head_is_defined(name, site, declared)
    } else {
        site.variable || declared.is_head(name, site.at)
    };
    supplied
        || symbol_catalog::is_variable(name)
        || symbol_catalog::is_unimplemented_variable(name)
        || symbol_catalog::is_reserved_constant(name)
        || builtins::color(name).is_some()
        || builtins::constant(name).is_some()
        || compiler::is_named_constant(name)
        || matches!(name, "true" | "false" | "na")
        // Pine variables the runtime has no value for; a script reads them only in realtime or
        // tick branches (`ta` library: `timeframe.isticks`), so a script that never gets there runs.
        || matches!(name, "ask" | "bid")
}

fn function_is_defined(name: &str, site: Site, declared: &Declared) -> bool {
    // `log` is a namespace of exactly three functions: that it is a namespace does not make
    // `log.hi` one. A script's own `log` (an import alias, say) is left alone.
    if name.starts_with("log.") && !declared.contains("log") && !declared.contains(name) {
        return crate::logs::LogLevel::from_function(name).is_some();
    }
    // A dotted name is judged by its head, and by its method where only the script has one. A
    // bare one is a function above the call, a builtin or a cast: a namespace (`size`, `order`)
    // and a type's name are nothing to call.
    let supplied = match name.rsplit_once('.') {
        Some((_, member)) => {
            head_is_defined(name, site, declared) && !method_is_below(member, site, declared)
        }
        None => declared.is_function(name, site.at),
    };
    supplied || is_builtin_call(name)
}

/// Whether `x.member(…)` can only mean a method of the script that is declared below the call.
fn method_is_below(member: &str, site: Site, declared: &Declared) -> bool {
    declared.methods.contains(member)
        && !declared.is_function(member, site.at)
        && !BUILTIN_METHOD_HEADS
            .iter()
            .any(|namespace| is_builtin_function(&format!("{namespace}.{member}")))
}

/// The namespaces whose functions a dot calls on a value of theirs.
const BUILTIN_METHOD_HEADS: &[&str] = &[
    "array",
    "matrix",
    "map",
    "line",
    "label",
    "box",
    "table",
    "linefill",
    "polyline",
    "str",
    "chart.point",
];

/// Whether `name(…)` can be a call of something builtin, whatever the script declares.
pub(super) fn is_builtin_call(name: &str) -> bool {
    is_builtin_function(name)
        || misc::is_drawing_cast(name)
        || symbol_catalog::FUNCTIONS.contains(&name)
        || symbol_catalog::is_unimplemented_function(name)
        || symbol_catalog::OBJECT_TYPES.contains(&name)
        || misc::UNAVAILABLE_FEEDS.contains(&name)
        || misc::UNIMPLEMENTED_FUNCTIONS.contains(&name)
}

/// Whether `name` is a function DegenView runs. Not the functions it knows only by name (the
/// unimplemented and unavailable ones, the object types): a script that reads one of those may
/// be reading a variable of a newer Pine release.
fn is_builtin_function(name: &str) -> bool {
    symbol_catalog::is_function(name)
        || registry::is_function(name)
        || UNDOTTED_BUILTINS.contains(&name)
        || visuals::handles(name)
        || drawings::handles(name)
        || strategy_builtins::handles(name)
        || alert::handles(name)
        || array::handles(name)
        || map::handles(name)
        || matrix::handles(name)
        || math::SUPPORTED.contains(&name)
        || strings::SUPPORTED.contains(&name)
        || ta::is_supported(name)
        || extra::FUNCTIONS.contains(&name)
        || crate::logs::LogLevel::from_function(name).is_some()
}

/// Callable names without a namespace that the runtime dispatches inline rather than from a table.
const UNDOTTED_BUILTINS: &[&str] = &["time", "time_close", "max_bars_back", "fixnan"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiagnosticSeverity;
    use crate::compiler::compile;
    use crate::{Limits, compiler::NoLibraries};

    fn codes(body: &str) -> Vec<String> {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}");
        compile(&source, Limits::default(), &NoLibraries)
            .diagnostics
            .into_iter()
            .filter(|d| d.code == UNDEFINED_VARIABLE || d.code == UNDEFINED_FUNCTION)
            .map(|d| format!("{}:{}", d.code, d.message))
            .collect()
    }

    fn unknown_members(body: &str) -> Vec<Diagnostic> {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}");
        compile(&source, Limits::default(), &NoLibraries)
            .diagnostics
            .into_iter()
            .filter(|d| d.code == UNKNOWN_MEMBER)
            .collect()
    }

    #[test]
    fn an_unknown_array_function_is_an_error_on_the_whole_name() {
        let body = "var a = array.new_float()\nif barstate.islast\n    array.resize(a, 5)\n";
        let found = unknown_members(body);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].severity, DiagnosticSeverity::Error);
        assert!(
            found[0]
                .message
                .starts_with("'array.resize' is not a function")
        );
        let source = format!("//@version=6\nindicator(\"T\")\n{body}");
        let range = found[0].range;
        assert_eq!(
            &source[range.start.offset..range.end.offset],
            "array.resize"
        );
    }

    #[test]
    fn a_typo_of_a_listed_function_names_the_one_meant() {
        let hint = |body: &str| unknown_members(body).remove(0).message;
        assert!(
            hint("a = array.new_float()\narray.pusj(a, 1)").ends_with("Did you mean 'array.push'?")
        );
        assert!(hint("plot(math.sqr(close))").ends_with("Did you mean 'math.sqrt'?"));
        assert!(hint("x = str.upperr(\"a\")").ends_with("Did you mean 'str.upper'?"));
        assert!(
            hint("m = map.new<string, float>()\nmap.putt(m, \"a\", 1.0)")
                .ends_with("Did you mean 'map.put'?")
        );
        // Nothing near it: no guess.
        assert!(!hint("a = array.new_float()\narray.resize1(a, 5)").contains("Did you mean"));
    }

    #[test]
    fn listed_functions_and_generic_forms_are_not_warned() {
        let body = "\
a = array.new<float>(3)
b = array.new_float()
c = array.from(1.0, 2.0)
array.push(b, 1.0)
m = map.new<string, float>()
map.put(m, \"k\", 1.0)
x = matrix.new<float>(2, 2, 0.0)
y = math.max(1, 2) + math.sqrt(4) + math.sum(close, 3)
s = str.format(\"{0}\", 1) + str.tostring(2)
";
        assert!(
            unknown_members(body).is_empty(),
            "{:?}",
            unknown_members(body)
        );
    }

    #[test]
    fn an_unknown_ta_function_is_an_error_with_a_hint_for_a_typo() {
        let found = unknown_members("x = ta.covariance(close, open, 5)");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].severity, DiagnosticSeverity::Error);
        assert!(
            found[0]
                .message
                .starts_with("'ta.covariance' is not a function")
        );
        let hint = unknown_members("plot(ta.smaa(close, 3))").remove(0).message;
        assert!(hint.ends_with("Did you mean 'ta.sma'?"), "{hint}");
        // Used by the script, listed or inline: all fine.
        let fine = "a = ta.sma(close, 3) + ta.atr(14) + ta.correlation(close, open, 5)\n\
                    [m, s, h] = ta.macd(close, 12, 26, 9)\nb = ta.linreg(close, 5, 0)\n\
                    c = ta.stoch(close, high, low, 14)\nd = ta.tr(true)";
        assert!(
            unknown_members(fine).is_empty(),
            "{:?}",
            unknown_members(fine)
        );
    }

    #[test]
    fn every_closed_namespace_rejects_a_function_it_does_not_have() {
        for namespace in registry::CLOSED {
            let found = unknown_members(&format!("x = {namespace}.nosuch_zz(1)"));
            assert_eq!(found.len(), 1, "{namespace}: {found:?}");
            assert_eq!(found[0].severity, DiagnosticSeverity::Error);
        }
    }

    #[test]
    fn a_typo_in_a_drawing_input_or_strategy_name_gets_a_hint() {
        let hint = |body: &str| unknown_members(body).remove(0).message;
        assert!(hint("l = line.nwe(1, 2, 3, 4)").ends_with("Did you mean 'line.new'?"));
        assert!(hint("label.delet(x)").ends_with("Did you mean 'label.delete'?"));
        assert!(
            hint("strategy.entery(\"a\", strategy.long)")
                .ends_with("Did you mean 'strategy.entry'?")
        );
        assert!(hint("v = input.itn(3)").ends_with("Did you mean 'input.int'?"));
        // `alert` has no dotted functions at all, so there is nothing to suggest.
        let message = hint("alert.fire(\"x\")");
        assert!(!message.contains("Did you mean"), "{message}");
    }

    #[test]
    fn real_drawing_input_strategy_and_alert_calls_are_not_reported() {
        let body = "\
l = line.new(bar_index, close, bar_index + 1, close)
line.set_x2(l, bar_index + 2)
line.delete(l)
b = box.new(bar_index, high, bar_index + 1, low)
t = table.new(position.top_right, 2, 2)
table.cell(t, 0, 0, \"a\")
lb = label.new(bar_index, high, \"x\", style = label.style_label_down)
lf = linefill.new(l, l)
n = input.int(3, \"n\") + input.float(1.0) + (input.bool(true) ? 1 : 0)
s = input.string(\"a\") + input.timeframe(\"D\") + input.source(close)
alert(\"x\", alert.freq_once_per_bar)
alertcondition(close > open, \"c\", \"m\")
amount = strategy.convert_to_account(12.5)
";
        assert!(
            unknown_members(body).is_empty(),
            "{:?}",
            unknown_members(body)
        );
        let strategy = "//@version=6\nstrategy(\"S\")\n\
            strategy.entry(\"l\", strategy.long)\nstrategy.close_all()\n\
            strategy.risk.max_drawdown(10, strategy.percent_of_equity)\n\
            p = strategy.closedtrades.profit(0) + strategy.opentrades.size(0)\n";
        let program = compile(strategy, Limits::default(), &NoLibraries);
        assert!(
            program.diagnostics.iter().all(|d| d.code != UNKNOWN_MEMBER),
            "{:?}",
            program.diagnostics
        );
    }

    #[test]
    fn a_script_variable_named_like_a_drawing_namespace_is_left_alone() {
        // `table` the variable, not the namespace: `table.anything()` is then the script's own.
        assert!(unknown_members("table = 3\nx = table.nosuch(1)").is_empty());
    }

    #[test]
    fn an_unknown_value_in_a_closed_namespace_is_an_undefined_variable() {
        let codes = |body: &str| {
            let source = format!("//@version=6\nindicator(\"T\")\n{body}\n");
            compile(&source, Limits::default(), &NoLibraries)
                .diagnostics
                .into_iter()
                .filter(|d| d.code == UNDEFINED_VARIABLE)
                .map(|d| d.message)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            codes("x = barstate.nosuch"),
            ["Undefined variable 'barstate.nosuch'."]
        );
        assert_eq!(codes("x = chart.nosuch + math.nosuch").len(), 2);
        // `syminfo` and `strategy` gain variables with Pine releases, so their reads stay open.
        assert!(codes("x = syminfo.cftc_code + strategy.some_new_variable").is_empty());
        // Real ones: builtin variables, constants and the drawing collections.
        let real = "a = syminfo.mintick + math.pi + timeframe.multiplier + bar_index\n\
            b = barstate.islast ? 1 : 0\nc = ta.tr\nd = array.size(line.all)\n\
            e = label.style_label_up == label.style_label_up\nf = color.red\n\
            g = chart.bg_color\nh = strategy.position_size";
        assert!(codes(real).is_empty(), "{:?}", codes(real));
        // A script's own name wins, as for functions.
        assert!(codes("barstate = 3\nx = barstate.nosuch").is_empty());
    }

    #[test]
    fn open_namespaces_are_left_to_the_runtime() {
        // `request` has its own error for an unknown function (`PINE9003`); `footprint` and
        // `volume_row` are object types whose functions are called on a value.
        assert!(unknown_members("t = request.nosuch(1)").is_empty());
        assert!(unknown_members("t = footprint.nosuch(1)").is_empty());
        assert!(!registry::is_closed("request"));
    }

    #[test]
    fn an_undefined_variable_is_reported() {
        assert_eq!(
            codes("plot(nosuchvariable)"),
            ["PINE3050:Undefined variable 'nosuchvariable'."]
        );
    }

    #[test]
    fn a_name_is_used_as_what_it_is_declared() {
        // TradingView refuses each of these (CE10271 for the calls, CE10272 for the reads).
        for body in [
            "foo = 1\nplot(foo(1, 2))",
            "f(g) => g(1)\nplot(f(close))",
            "for i = 0 to 3\n    x = i(1)",
            "[a, b] = ta.supertrend(3, 10)\nplot(a(1))",
        ] {
            let found = codes(body);
            assert_eq!(found.len(), 1, "{body}: {found:?}");
            assert!(
                found[0].starts_with("PINE3051:")
                    && found[0].ends_with("is a variable, not a function."),
                "{body}: {found:?}"
            );
        }
        let function = "foo(a) => a\nplot(foo(1))\n";
        assert_eq!(
            codes(&format!("{function}foo.push(1)")),
            ["PINE3051:Undefined function 'foo.push'."]
        );
        for read in [
            "if foo\n    x = 1",
            "once foo\n    x = 1",
            "x = foo",
            "plot(foo[1])",
        ] {
            assert_eq!(
                codes(&format!("{function}{read}")),
                ["PINE3050:'foo' is a function, not a variable: call it, as `foo(…)`."],
                "{read}"
            );
        }
        assert_eq!(
            codes(&format!("{function}x = foo.bar")),
            ["PINE3050:Undefined variable 'foo.bar'."]
        );
    }

    #[test]
    fn what_tradingview_refuses_a_name_for_is_one_error() {
        for (body, code) in [
            ("foo = 1\nfoo(1, 2)", "PINE3051"),
            ("foo(a) => a\nfoo(1, 2)", "PINE3066"),
            ("foo(a) => a\nfoo.push(1)", "PINE3051"),
            ("foo(a) => a\nif foo\n    x = 1", "PINE3050"),
            ("foo(a) => a\nonce foo\n    x = 1", "PINE3050"),
            ("type foo\n    int a = 1\nif foo\n    x = 1", "PINE3033"),
            ("type foo\n    int a = 1\nonce foo\n    x = 1", "PINE3033"),
            ("if [1]\n    x = 1", "PINE3069"),
        ] {
            let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(1)\n");
            let program = compile(&source, Limits::default(), &NoLibraries);
            let found: Vec<_> = program.diagnostics.iter().map(|d| &*d.code).collect();
            assert_eq!(found, [code], "{body}: {:?}", program.diagnostics);
            assert!(!program.is_valid(), "{body}");
        }
        // `once [` is no condition but the history of a name.
        let source = "//@version=6\nindicator(\"T\")\nonce [1]\n    x = 1\nplot(1)\n";
        assert!(!compile(source, Limits::default(), &NoLibraries).is_valid());
    }

    #[test]
    fn a_namespace_is_nothing_to_call() {
        // TradingView: CE10271 for a call of a namespace's name, CE10115 for the extra argument.
        assert_eq!(
            codes("size = 1\nplot(size(1))"),
            ["PINE3051:'size' is a variable, not a function."]
        );
        for name in ["size", "order", "format", "ta"] {
            assert_eq!(
                codes(&format!("x = {name}(1)")),
                [format!("PINE3051:Undefined function '{name}'.")]
            );
            let source =
                format!("//@version=6\nindicator(\"T\")\n{name}(a) => a\nplot({name}(1, 2))\n");
            let program = compile(&source, Limits::default(), &NoLibraries);
            let found: Vec<_> = program.diagnostics.iter().map(|d| &*d.code).collect();
            assert_eq!(found, ["PINE3066"], "{name}");
        }
        // The casts, and the functions that share a namespace's name.
        for name in [
            "int",
            "float",
            "bool",
            "string",
            "color",
            "line",
            "linefill",
            "label",
            "box",
            "table",
            "na",
            "nz",
            "time",
            "year",
            "month",
            "dayofweek",
            "input",
            "plot",
            "hline",
            "timestamp",
            "weekofyear",
        ] {
            assert_eq!(
                codes(&format!("x = {name}(na)")),
                Vec::<String>::new(),
                "{name}"
            );
        }
        for declaration in ["indicator", "strategy", "library"] {
            assert_eq!(
                codes(&format!("{declaration}(\"t\")")),
                Vec::<String>::new()
            );
        }
    }

    #[test]
    fn a_name_declared_as_several_things_is_each_of_them() {
        for body in [
            // A function, and a variable of another scope.
            "foo(a) => a\nbar(b) =>\n    foo = b\n    foo + 1\nplot(foo(1) + bar(2))",
            "foo(a) => a\nbar(foo) => foo.size()\nplot(foo(1) + bar(array.new_float(1)))",
            // A variable, and a builtin that is called.
            "time_close = 1\nplot(time_close + time_close(timeframe.period))",
            "line = line.new(0, 0, 1, 1)\nplot(line.get_x1(line))",
            "nz = 1\nplot(nz(close) + nz)",
            // A script's function named like a builtin value.
            "volume(x) => x\nplot(volume(1) + volume)",
            // A method called as a function and with a dot.
            "method up(float x) => x + 1\nplot(up(close) + close.up())",
            // Types and enums in front of a dot.
            "type T\n    int n = 0\nenum E\n    a\nt = T.new()\ne = E.a\nplot(t.n)",
        ] {
            assert_eq!(codes(body), Vec::<String>::new(), "{body}");
        }
    }

    #[test]
    fn a_builtin_function_read_as_a_variable_is_an_error() {
        // The shapes TradingView rejects as `Undeclared identifier` (probed on a 5-minute chart):
        // a function name with no call, in a namespace or bare, in every place a value goes.
        for read in [
            "plot(ta.sma)",
            "x = ta.sma",
            "x = ta.sma + 1",
            "x = ta.sma[1]",
            "x = math.abs",
            "x = str.tostring",
            "x = nz",
            "x = plot",
            "x = int",
            "x = timestamp",
            "x = alert",
            "x = timeframe.change",
            "x = request.security",
            "x = input.int",
            "x = array.new_float",
            "x = color.new",
            "x = label.new",
            "x = strategy.entry",
            "x = log.info",
            "x = ta.supertrend",
        ] {
            let name = read
                .trim_start_matches("plot(")
                .trim_start_matches("x = ")
                .split(['+', '[', ')'])
                .next()
                .unwrap()
                .trim();
            assert_eq!(
                codes(read),
                [format!(
                    "PINE3050:'{name}' is a function, not a variable: call it, as `{name}(…)`."
                )],
                "{read}"
            );
        }
    }

    #[test]
    fn a_name_that_is_a_value_is_not_a_function_read() {
        // Each of these compiled on TradingView: builtin variables and constants, also the ones
        // whose name is a function as well (`ta.tr`, `time`, `year`).
        let real = "a = ta.vwap + ta.tr + ta.obv + ta.accdist + ta.pvt + ta.wvad + ta.iii\n\
            b = math.pi + timeframe.multiplier + year + month + hour + time + bar_index\n\
            c = syminfo.tickerid == timeframe.period ? 1 : 0\n\
            d = na(close) ? 1 : 0\nf = barstate.islast ? close : open";
        assert!(codes(real).is_empty(), "{:?}", codes(real));
        for variable in symbol_catalog::VARIABLES {
            assert!(
                !is_function_read(
                    variable,
                    Site {
                        at: 0,
                        variable: false
                    },
                    &Declared::default()
                ),
                "{variable} is a builtin variable"
            );
        }
    }

    #[test]
    fn a_function_name_the_script_declares_is_its_own() {
        // The script's own name wins, as for an undefined variable: a variable, a function, a
        // namespace (`ta` an import alias or a variable) and a parameter.
        assert!(codes("sma = 3\nx = sma + 1").is_empty());
        assert!(codes("ta = 3\nx = ta.sma").is_empty());
        assert!(codes("f(nz) => nz + 1\nx = f(2)").is_empty());
        assert!(codes("max = 3\nx = math.max(max, 2)").is_empty());
    }

    #[test]
    fn calling_a_function_is_not_reading_it() {
        assert!(codes("x = ta.sma(close, 3) + nz(close) + math.abs(-1)\nplot(x)").is_empty());
    }

    #[test]
    fn log_has_three_functions_and_no_others() {
        assert!(codes("log.info(\"a\")\nlog.warning(\"b\")\nlog.error(\"c\")").is_empty());
        assert_eq!(
            codes("log.hi(\"hiii\")"),
            ["PINE3051:Undefined function 'log.hi'."]
        );
        assert_eq!(codes("log.infos(\"x\")").len(), 1);
    }

    #[test]
    fn an_import_named_log_keeps_its_own_members() {
        let mut libraries = std::collections::HashMap::new();
        libraries.insert(
            "user/Mine/1".to_owned(),
            "//@version=6\nlibrary(\"Mine\")\nexport hi(string text) => text\n".to_owned(),
        );
        struct Libraries(std::collections::HashMap<String, String>);
        impl crate::compiler::LibraryResolver for Libraries {
            fn source_for_library(&self, path: &str) -> Option<String> {
                self.0.get(path).cloned()
            }
        }
        let source =
            "//@version=6\nindicator(\"T\")\nimport user/Mine/1 as log\nx = log.hi(\"a\")\n";
        let program = compile(source, Limits::default(), &Libraries(libraries));
        assert!(
            program
                .diagnostics
                .iter()
                .all(|d| d.code != UNDEFINED_FUNCTION),
            "{:?}",
            program.diagnostics
        );
    }

    #[test]
    fn an_undefined_function_is_reported() {
        assert_eq!(
            codes("plot(undefined_fn(close))"),
            ["PINE3051:Undefined function 'undefined_fn'."]
        );
    }

    #[test]
    fn a_dotted_name_under_an_unknown_head_is_reported() {
        assert_eq!(
            codes("plot(nosuch.value)\nnosuch.run()").len(),
            2,
            "a variable and a call"
        );
    }

    #[test]
    fn declared_names_are_defined() {
        let body = "\
len = input.int(14, \"Length\")
var float total = 0.0
[a, b] = [close, open]
f(x, y = 1) =>
    z = x + y
    z * 2
method scaled(float self, float k) => self * k
type Zone
    float top
    float bottom
enum Mode
    fast
    slow
zone = Zone.new(high, low)
total += f(a) + zone.top + close.scaled(2.0)
for i = 0 to 3
    total += i
for [j, v] in array.from(1.0, 2.0)
    total += j + v
levels = array.new_float()
levels.push(total)
mode = Mode.fast
plot(total + b)";
        assert_eq!(codes(body), Vec::<String>::new());
    }

    #[test]
    fn names_declared_inside_a_value_statement_are_defined() {
        let body = "\
x = if close > open
    inner = close
    inner
else
    open
plot(x)";
        assert_eq!(codes(body), Vec::<String>::new());
    }

    #[test]
    fn builtins_are_defined() {
        let body = "\
plot(ta.sma(close, 3) + math.abs(open) + nz(volume) + bar_index + hl2)
plot(syminfo.mintick + timeframe.multiplier + time + year(time))
if barstate.islast and not na(close)
    label.new(bar_index, high, str.tostring(close), color = color.red, style = label.style_label_down)
hline(0, linestyle = hline.style_dashed)
plotshape(close > open, style = shape.triangleup, location = location.top, size = size.small)
alertcondition(close > open, \"c\", \"m\")
plot(close, display = display.none, linewidth = 2)";
        assert_eq!(codes(body), Vec::<String>::new());
    }

    #[test]
    fn pine_variables_without_a_runtime_value_are_defined() {
        // The `ta` library reads these in a `timeframe.isticks` branch only.
        let body = "if timeframe.isticks\n    plot(math.avg(ask, bid))";
        assert_eq!(codes(body), Vec::<String>::new());
    }

    #[test]
    fn every_catalog_variable_is_defined() {
        let mut body = String::new();
        for name in symbol_catalog::VARIABLES {
            body.push_str(&format!("v_{} = {name}\n", name.replace('.', "_")));
        }
        assert_eq!(codes(&body), Vec::<String>::new());
    }

    #[test]
    fn every_catalog_function_is_defined() {
        let mut body = String::new();
        for name in symbol_catalog::FUNCTIONS {
            body.push_str(&format!("{name}()\n"));
        }
        assert_eq!(codes(&body), Vec::<String>::new());
    }

    #[test]
    fn library_aliases_are_defined() {
        let source = "//@version=6\nindicator(\"T\")\nimport someone/Lib/1 as lib\nplot(lib.value)\nlib.run(close)";
        let found: Vec<_> = compile(source, Limits::default(), &NoLibraries)
            .diagnostics
            .into_iter()
            .filter(|d| d.code == UNDEFINED_VARIABLE || d.code == UNDEFINED_FUNCTION)
            .collect();
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn the_report_is_an_error_with_the_name_range() {
        let source = "//@version=6\nindicator(\"T\")\nplot(nosuchvariable)";
        let program = compile(source, Limits::default(), &NoLibraries);
        let found = program
            .diagnostics
            .iter()
            .find(|d| d.code == UNDEFINED_VARIABLE)
            .expect("reported");
        assert_eq!(found.severity, crate::DiagnosticSeverity::Error);
        assert_eq!(found.range.start.line, 3);
        assert!(!program.is_valid(), "the script is refused, not run");
    }
}
