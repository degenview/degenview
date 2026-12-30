//! Source text → `CompiledProgram`: lex, parse, read the declaration, fold constants, collect
//! inputs, then run the structural and type checks. Ported from `PineCompiler*.swift` +
//! `PineLibraryLinker.swift`.

pub mod program;
pub mod registry;
pub mod signature_forms;
pub mod signatures;
pub mod symbol_catalog;

use std::collections::{HashMap, HashSet};

use super::builtins;
use super::builtins::alert::frequency::AlertFrequency;
use super::check::{identifier_rules, structure_validator};
use super::inputs::activity;
use super::inputs::arguments::InputArguments;
use super::outputs::{LineExtend, LineStyle, MarkerLocation, MarkerShape, Size, TablePosition};
use super::runtime::operators;
use super::runtime::session::Session;
use super::runtime::value::RuntimeValue;
use super::strategy::StrategySettings;
use super::syntax::ast::{Argument, BinaryOperator, EnumMember, Expression, Literal, Statement};
use program::{
    CompiledProgram, DeclarationMetadata, Import, InputDefinition, InputSchema, InputValue,
    ScriptType,
};

use super::syntax::traversal::assigned_names;
use super::time::timestamp;
use crate::{Diagnostic, DiagnosticCategory, Lexer, Limits, Parser, SourceRange, ValueType};

/// Where an `import user/Library/version` finds its source. The compiler never reads files: the
/// app supplies the libraries it has, and tests supply their own.
pub trait LibraryResolver {
    fn source_for_library(&self, path: &str) -> Option<String>;
}

/// The default: no library can be found.
pub struct NoLibraries;

impl LibraryResolver for NoLibraries {
    fn source_for_library(&self, _path: &str) -> Option<String> {
        None
    }
}

const SUPPORTED_VERSION: &str = "6";

pub fn compile(source: &str, limits: Limits, libraries: &dyn LibraryResolver) -> CompiledProgram {
    compile_internal(source, limits, libraries, &[])
}

fn compile_internal(
    source: &str,
    limits: Limits,
    libraries: &dyn LibraryResolver,
    import_stack: &[String],
) -> CompiledProgram {
    let normalized = normalize_source(source);
    let mut diagnostics = Vec::new();
    let version = declared_version(&normalized, &mut diagnostics);

    let lexed = Lexer::with_limits(&normalized, limits).lex();
    diagnostics.extend(lexed.diagnostics);

    let scanned = scan_imports(&normalized);
    diagnostics.extend(scanned.diagnostics);

    let import_aliases: HashSet<String> = scanned
        .declarations
        .iter()
        .map(|d| d.alias.clone())
        .collect();
    let mut parser = Parser::new(lexed.tokens, limits, import_aliases.clone());
    let (mut statements, parse_diagnostics) = parser.parse();
    diagnostics.extend(parse_diagnostics);

    // Before anything reads a call by its spelling.
    let overload_calls = if diagnostics.iter().any(is_early_error) {
        HashMap::new()
    } else {
        super::check::builtin_overloads::mark(&mut statements, !import_aliases.is_empty())
    };

    let linked = link_imports(&scanned.declarations, libraries, limits, import_stack);
    diagnostics.extend(linked.diagnostics);
    diagnostics.extend(validate_usage(&statements, &linked.imports));

    let environment = constant_environment(&statements);
    let metadata = declaration_metadata(
        &statements,
        version.as_deref(),
        &environment,
        &mut diagnostics,
    );
    if metadata.script_type != ScriptType::Library {
        diagnostics.extend(parser.export_ranges().iter().map(|range| {
            Diagnostic::error(
                "PINE3037",
                DiagnosticCategory::Semantic,
                "export is only allowed in a library().",
                *range,
            )
        }));
    }
    let mut collector = InputCollector {
        environment: &environment,
        enums: enum_declarations(&statements),
        bindings: super::syntax::scopes::resolve(&statements),
        declared: activity::Declared::new(),
        ids: InputIds::default(),
        schema: InputSchema::default(),
        sites: HashMap::new(),
        positions: Vec::new(),
        diagnostics: &mut diagnostics,
    };
    collector.collect(&statements, Scope::Global);
    collector.sort_by_source();
    let InputCollector {
        schema,
        sites: input_sites,
        ..
    } = collector;

    let method_names = super::syntax::ast::method_names(&statements);
    diagnostics.extend(structure_validate(&statements, &method_names, &normalized));
    diagnostics.extend(super::check::declaration_rules::validate(
        &statements,
        parser.exported_names(),
    ));
    diagnostics.extend(super::builtins::alert::call::validate(&statements));
    diagnostics.extend(super::logs::call::validate(&statements));
    let has_early_error = diagnostics.iter().any(is_early_error);
    let mut resolutions = HashMap::new();
    let mut constant_fills = HashSet::new();
    let mut blanks = HashMap::new();
    let mut request_blanks = HashMap::new();
    let mut int_nz = HashSet::new();
    if !has_early_error {
        let mut checked = super::check::type_checker::TypeChecker::check_program(
            &statements,
            !import_aliases.is_empty(),
        );
        diagnostics.append(&mut checked.diagnostics);
        diagnostics.extend(super::check::request_rules::validate(
            &statements,
            &checked.resolutions,
            &checked.builtin_methods,
        ));
        diagnostics.extend(super::check::argument_rules::validate(
            &statements,
            &checked.builtin_methods,
            &import_aliases,
        ));
        diagnostics.extend(super::check::ignored_features::validate(
            &statements,
            &checked.builtin_methods,
            &checked.fill_forms,
        ));
        diagnostics.extend(super::check::execution_model::validate(
            &statements,
            &checked,
        ));
        resolutions = checked.resolutions;
        constant_fills = checked.constant_fills;
        blanks = checked.blanks;
        request_blanks = checked.request_blanks;
        int_nz = checked.int_nz;
        diagnostics.extend(super::check::constant_division::validate(&statements));
        diagnostics.extend(super::check::name_check::validate(
            &statements,
            &import_aliases,
            &method_names,
        ));
    }

    // Written on the tree, where the runtime reads it, and where a library's travels with it.
    super::syntax::traversal::for_each_statement_mut(&mut statements, &mut |statement| {
        let at = statement.range().start.offset;
        if let Some(blank) = statement.blank_mut()
            && let Some(known) = blanks.get(&at)
        {
            *blank = *known;
        }
    });
    // An `na` has no type at run time, so what the checker knows of it is written out: an int
    // zero after the arguments of each `nz()` that gives an int. For `nz(count)` that is its
    // replacement; `nz(count, other)` takes it where `other` is `na` too.
    if !int_nz.is_empty() {
        super::syntax::traversal::for_each_expression_mut(&mut statements, &mut |expression| {
            if let Expression::Call {
                arguments,
                site,
                range,
                ..
            } = expression
                && int_nz.contains(site)
            {
                arguments.push(Argument {
                    name: None,
                    value: Expression::Literal(Literal::Int(0), *range),
                    name_range: None,
                });
            }
        });
    }

    CompiledProgram {
        source: normalized,
        statements,
        declaration: metadata,
        input_schema: schema,
        input_sites,
        diagnostics,
        method_names,
        resolutions,
        overload_calls,
        constant_fills,
        request_blanks,
        exported_names: parser.exported_names().clone(),
        imports: linked.imports,
        statement_ends: parser.statement_ends(),
    }
}

/// Text copied from browsers can contain CR-only or Unicode line separators, and a file saved by
/// Windows editors starts with a byte order mark: an encoding marker, not part of the script.
pub fn normalize_source(source: &str) -> String {
    source
        .strip_prefix('\u{feff}')
        .unwrap_or(source)
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}'], "\n")
}

/// The version in a `//@version=6` comment. TradingView also takes blanks around the parts:
/// `// @version = 6`.
fn version_annotation(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("//")?.trim_start();
    let rest = rest.strip_prefix("@version")?.trim_start();
    Some(rest.strip_prefix('=')?.trim().to_owned())
}

fn declared_version(source: &str, diagnostics: &mut Vec<Diagnostic>) -> Option<String> {
    let versions: Vec<String> = source.lines().filter_map(version_annotation).collect();
    let first = versions.first().cloned();
    match first {
        None => {
            diagnostics.push(Diagnostic::error(
                "PINE0001",
                DiagnosticCategory::Semantic,
                "Missing //@version=6 annotation.",
                SourceRange::ZERO,
            ));
            None
        }
        Some(version) => {
            if version != SUPPORTED_VERSION {
                diagnostics.push(Diagnostic::error(
                    "PINE0002",
                    DiagnosticCategory::Semantic,
                    format!(
                        "Pine Script version {version} is not supported; this runtime targets v6."
                    ),
                    SourceRange::ZERO,
                ));
            }
            Some(version)
        }
    }
}

/// Whether the source did not read, so that its tree cannot be trusted to be checked.
fn is_early_error(diagnostic: &Diagnostic) -> bool {
    matches!(
        diagnostic.category,
        DiagnosticCategory::Lexical | DiagnosticCategory::Syntax
    )
}

// MARK: Declaration

struct ScriptDeclaration {
    script_type: ScriptType,
    name: String,
    arguments: Vec<Argument>,
    range: SourceRange,
}

fn script_declarations(statements: &[Statement]) -> Vec<ScriptDeclaration> {
    statements
        .iter()
        .filter_map(|statement| {
            let Statement::Expression(Expression::Call {
                name,
                arguments,
                range,
                ..
            }) = statement
            else {
                return None;
            };
            let script_type = match name.as_str() {
                "indicator" => ScriptType::Indicator,
                "strategy" => ScriptType::Strategy,
                "library" => ScriptType::Library,
                _ => return None,
            };
            Some(ScriptDeclaration {
                script_type,
                name: name.clone(),
                arguments: arguments.clone(),
                range: *range,
            })
        })
        .collect()
}

const COMMON_ARGUMENTS: [&str; 18] = [
    "calc_bars_count",
    "timeframe",
    "timeframe_gaps",
    "title",
    "shorttitle",
    "overlay",
    "format",
    "precision",
    "max_bars_back",
    "max_lines_count",
    "max_labels_count",
    "max_boxes_count",
    "max_polylines_count",
    "behind_chart",
    "explicit_plot_zorder",
    "dynamic_requests",
    "scale",
    "backadjustment",
];

const STRATEGY_ARGUMENTS: [&str; 18] = [
    "use_bar_magnifier",
    "fill_orders_on_standard_ohlc",
    "backtest_fill_limits_assumption",
    "risk_free_rate",
    "initial_capital",
    "default_qty_type",
    "default_qty_value",
    "commission_type",
    "commission_value",
    "slippage",
    "pyramiding",
    "currency",
    "process_orders_on_close",
    "calc_on_order_fills",
    "calc_on_every_tick",
    "close_entries_rule",
    "margin_long",
    "margin_short",
];

fn declaration_metadata(
    statements: &[Statement],
    version: Option<&str>,
    environment: &HashMap<String, RuntimeValue>,
    diagnostics: &mut Vec<Diagnostic>,
) -> DeclarationMetadata {
    let declarations = script_declarations(statements);
    if declarations.len() != 1 {
        diagnostics.push(Diagnostic::error(
            "PINE3001",
            DiagnosticCategory::Semantic,
            "A script must contain exactly one indicator(), strategy(), or library() declaration.",
            declarations.first().map_or(SourceRange::ZERO, |d| d.range),
        ));
    }
    let mut metadata = DeclarationMetadata {
        script_type: declarations
            .first()
            .map_or(ScriptType::Indicator, |d| d.script_type),
        pine_version: version.and_then(|v| v.parse().ok()),
        ..DeclarationMetadata::default()
    };
    if metadata.script_type == ScriptType::Strategy {
        metadata.strategy = Some(StrategySettings::default());
    }
    if let Some(declaration) = declarations.first() {
        apply_declaration(declaration, environment, &mut metadata, diagnostics);
    }
    metadata
}

fn apply_declaration(
    declaration: &ScriptDeclaration,
    environment: &HashMap<String, RuntimeValue>,
    metadata: &mut DeclarationMetadata,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some(first) = declaration.arguments.first()
        && first.name.as_deref().is_none_or(|n| n == "title")
        && let Some(RuntimeValue::String(title)) = constant_value(&first.value, environment)
    {
        metadata.title = title;
        return apply_remaining(declaration, environment, metadata, diagnostics);
    }
    diagnostics.push(Diagnostic::error(
        "PINE3002",
        DiagnosticCategory::Semantic,
        format!("{}() title must be a constant string.", declaration.name),
        declaration.range,
    ));
    apply_remaining(declaration, environment, metadata, diagnostics);
}

fn apply_remaining(
    declaration: &ScriptDeclaration,
    environment: &HashMap<String, RuntimeValue>,
    metadata: &mut DeclarationMetadata,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let supported: HashSet<&str> = {
        let mut set: HashSet<&str> = COMMON_ARGUMENTS.iter().copied().collect();
        if metadata.script_type == ScriptType::Strategy {
            set.extend(STRATEGY_ARGUMENTS);
        }
        set
    };
    for argument in &declaration.arguments {
        let Some(name) = argument.name.as_deref() else {
            continue;
        };
        if !supported.contains(name) {
            diagnostics.push(Diagnostic::error(
                "PINE9001",
                DiagnosticCategory::Unsupported,
                format!("Unsupported {}() argument '{name}'.", declaration.name),
                argument.name_range.unwrap_or(argument.value.range()),
            ));
            continue;
        }
        let Some(value) = constant_value(&argument.value, environment) else {
            continue;
        };
        apply_argument(name, value, metadata);
    }
    // A pane has an axis of its own: `scale.none` is for an overlay on the price axis.
    if metadata.scale_none
        && !metadata.overlay
        && let Some(argument) = declaration
            .arguments
            .iter()
            .find(|argument| argument.name.as_deref() == Some("scale"))
    {
        metadata.scale_none = false;
        diagnostics.push(crate::check::ignored_features::warning(
            "PINE7001",
            format!(
                "{}(): `scale = scale.none` is ignored. It applies to an overlay (`overlay = true`); \
                 a script with its own pane keeps its axis.",
                declaration.name
            ),
            argument.name_range.unwrap_or(argument.value.range()),
        ));
    }
}

fn apply_argument(name: &str, value: RuntimeValue, metadata: &mut DeclarationMetadata) {
    match (name, &value) {
        ("shorttitle", RuntimeValue::String(v)) => metadata.short_title = Some(v.clone()),
        ("overlay", RuntimeValue::Bool(v)) => metadata.overlay = *v,
        ("format", RuntimeValue::String(v)) => metadata.format = Some(v.clone()),
        ("precision", RuntimeValue::Int(v)) => metadata.precision = Some(*v),
        ("max_bars_back", RuntimeValue::Int(v)) => metadata.max_bars_back = Some(*v),
        ("max_lines_count", RuntimeValue::Int(v)) => metadata.max_lines_count = Some(*v),
        ("max_labels_count", RuntimeValue::Int(v)) => metadata.max_labels_count = Some(*v),
        ("max_boxes_count", RuntimeValue::Int(v)) => metadata.max_boxes_count = Some(*v),
        ("max_polylines_count", RuntimeValue::Int(v)) => metadata.max_polylines_count = Some(*v),
        ("behind_chart", RuntimeValue::Bool(v)) => metadata.behind_chart = Some(*v),
        ("scale", RuntimeValue::String(v)) => metadata.scale_none = v == "scale.none",
        _ => apply_strategy_setting(name, value, metadata),
    }
}

fn apply_strategy_setting(name: &str, value: RuntimeValue, metadata: &mut DeclarationMetadata) {
    let Some(settings) = metadata.strategy.as_mut() else {
        return;
    };
    match (name, &value) {
        ("initial_capital", _) => {
            if let Some(n) = value.number().filter(|n| *n > 0.0) {
                settings.initial_capital = n;
            }
        }
        ("default_qty_type", RuntimeValue::String(v)) => {
            settings.quantity_type = match v.as_str() {
                "strategy.cash" => super::strategy::QuantityType::Cash,
                "strategy.percent_of_equity" => super::strategy::QuantityType::PercentOfEquity,
                _ => super::strategy::QuantityType::Fixed,
            };
        }
        ("default_qty_value", _) => {
            if let Some(n) = value.number().filter(|n| *n >= 0.0) {
                settings.quantity_value = n;
            }
        }
        ("commission_type", RuntimeValue::String(v)) => {
            settings.commission_type = match v.as_str() {
                "strategy.commission.cash_per_order" => {
                    super::strategy::CommissionType::CashPerOrder
                }
                "strategy.commission.cash_per_contract" => {
                    super::strategy::CommissionType::CashPerContract
                }
                _ => super::strategy::CommissionType::Percent,
            };
        }
        ("commission_value", _) => {
            if let Some(n) = value.number().filter(|n| *n >= 0.0) {
                settings.commission_value = n;
            }
        }
        ("risk_free_rate", _) => {
            if let Some(n) = value.number().filter(|n| n.is_finite()) {
                settings.risk_free_rate = n;
            }
        }
        ("slippage", _) => {
            if let Some(n) = value.number().filter(|n| *n >= 0.0 && *n < 1e6) {
                settings.slippage = n as usize;
            }
        }
        ("pyramiding", _) => {
            if let Some(n) = value.number().filter(|n| *n >= 0.0 && *n < 1e6) {
                settings.pyramiding = n as usize;
            }
        }
        ("close_entries_rule", RuntimeValue::String(rule)) => {
            settings.close_any_entry = rule == "ANY"
        }
        ("margin_long", _) => {
            if let Some(n) = value.number().filter(|n| *n >= 0.0) {
                settings.margin_long = n;
            }
        }
        ("margin_short", _) => {
            if let Some(n) = value.number().filter(|n| *n >= 0.0) {
                settings.margin_short = n;
            }
        }
        ("currency", RuntimeValue::String(v)) => settings.currency = Some(v.clone()),
        ("process_orders_on_close", RuntimeValue::Bool(v)) => settings.process_orders_on_close = *v,
        ("calc_on_every_tick", RuntimeValue::Bool(v)) => settings.calc_on_every_tick = *v,
        _ => {}
    }
}

// MARK: Constants

fn constant_environment(statements: &[Statement]) -> HashMap<String, RuntimeValue> {
    let reassigned = assigned_names(statements);
    let mut environment = HashMap::new();
    for statement in statements {
        let Statement::Declaration {
            name, mode, value, ..
        } = statement
        else {
            continue;
        };
        if *mode != super::syntax::ast::DeclarationMode::Ordinary || reassigned.contains(name) {
            continue;
        }
        if let Some(value) = constant_value(value, &environment) {
            environment.insert(name.clone(), value);
        }
    }
    environment
}

/// Which calls [`folded`] evaluates. `timestamp` and `color.*` always fold; a check that follows
/// TradingView's own compile-time folding also takes the number functions measured on it.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Folding {
    /// What a setting's value needs: no number function folds, so an `input.*` default or an
    /// `active` condition that calls one is left to the run.
    Settings,
    /// `math.abs` and `int` of a constant fold too (TradingView, probe P18).
    Numbers,
}

pub(super) fn constant_value(
    expression: &Expression,
    environment: &HashMap<String, RuntimeValue>,
) -> Option<RuntimeValue> {
    folded(expression, environment, Folding::Settings)
}

/// The value `expression` has without running the script, from literals, builtin constants and the
/// names in `environment`; None when it depends on anything else.
pub(super) fn folded(
    expression: &Expression,
    environment: &HashMap<String, RuntimeValue>,
    folding: Folding,
) -> Option<RuntimeValue> {
    match expression {
        Expression::Literal(value, _) => {
            let value = match value {
                super::syntax::ast::Literal::Int(n) => RuntimeValue::Int(*n),
                super::syntax::ast::Literal::Float(n) => RuntimeValue::Float(*n),
                super::syntax::ast::Literal::Bool(b) => RuntimeValue::Bool(*b),
                super::syntax::ast::Literal::String(s) => RuntimeValue::String(s.clone()),
                super::syntax::ast::Literal::Color(c) => RuntimeValue::Color(*c),
                super::syntax::ast::Literal::Na => return None,
            };
            Some(value)
        }
        Expression::Identifier(name, _) => {
            if let Some(value) = environment.get(name) {
                return Some(value.clone());
            }
            if let Some(value) = builtins::constant(name) {
                return Some(value);
            }
            if let Some(color) = builtins::color(name) {
                return Some(RuntimeValue::Color(color));
            }
            // A named constant is the string of its own name (`size.small`, `shape.circle`).
            if is_named_constant(name) {
                Some(RuntimeValue::String(name.clone()))
            } else {
                None
            }
        }
        Expression::Unary {
            op: super::syntax::ast::UnaryOperator::Negate,
            operand,
            ..
        } => match folded(operand, environment, folding)? {
            RuntimeValue::Int(n) => Some(RuntimeValue::Int(0i64.wrapping_sub(n))),
            RuntimeValue::Float(n) => Some(RuntimeValue::Float(-n)),
            _ => None,
        },
        Expression::Unary {
            op: super::syntax::ast::UnaryOperator::Not,
            operand,
            ..
        } => Session::truth(folded(operand, environment, folding)?)
            .map(|value| RuntimeValue::Bool(!value)),
        Expression::Binary { lhs, op, rhs, .. } => {
            let a = folded(lhs, environment, folding)?;
            let b = folded(rhs, environment, folding)?;
            let value = match op {
                BinaryOperator::And => RuntimeValue::Bool(Session::truth(a)? && Session::truth(b)?),
                BinaryOperator::Or => RuntimeValue::Bool(Session::truth(a)? || Session::truth(b)?),
                _ => operators::apply(*op, &a, &b),
            };
            if value == RuntimeValue::Na {
                None
            } else {
                Some(value)
            }
        }
        Expression::Ternary {
            condition,
            when_true,
            when_false,
            ..
        } => {
            let chosen = if Session::truth(folded(condition, environment, folding)?)? {
                when_true
            } else {
                when_false
            };
            folded(chosen, environment, folding)
        }
        Expression::Call {
            name, arguments, ..
        } if folding == Folding::Numbers && matches!(name.as_str(), "math.abs" | "int") => {
            let [argument] = arguments.as_slice() else {
                return None;
            };
            let value = folded(&argument.value, environment, folding)?;
            let result = if name == "int" {
                value.truncated()
            } else {
                builtins::math::call(name, &[value], 0.0)
            };
            (result != RuntimeValue::Na).then_some(result)
        }
        Expression::Call {
            name, arguments, ..
        } if name == "timestamp" => constant_timestamp(arguments, environment),
        Expression::Call {
            name, arguments, ..
        } if name == "color.new" || name == "color.rgb" => {
            constant_color(expression, environment).map(RuntimeValue::Color)
        }
        _ => None,
    }
}

fn constant_timestamp(
    arguments: &[Argument],
    environment: &HashMap<String, RuntimeValue>,
) -> Option<RuntimeValue> {
    let mut positional = Vec::new();
    let mut named = HashMap::new();
    for argument in arguments {
        let value = constant_value(&argument.value, environment)?;
        if let Some(name) = &argument.name {
            named.insert(name.clone(), value);
        } else {
            positional.push(value);
        }
    }
    // A zone that is none is left to the run, which stops there.
    let value = timestamp::evaluate(&positional, &named).ok()?;
    value.map(RuntimeValue::Int)
}

fn constant_color(
    expression: &Expression,
    environment: &HashMap<String, RuntimeValue>,
) -> Option<u32> {
    match expression {
        Expression::Literal(super::syntax::ast::Literal::Color(rgba), _) => Some(*rgba),
        Expression::Identifier(_, _) => match constant_value(expression, environment)? {
            RuntimeValue::Color(rgba) => Some(rgba),
            _ => None,
        },
        Expression::Call {
            name, arguments, ..
        } if name == "color.new" => {
            if arguments.len() < 2 {
                return None;
            }
            let base = constant_color(&arguments[0].value, environment)?;
            let transparency = constant_number(&arguments[1].value, environment)?;
            Some(builtins::with_transparency(base, transparency))
        }
        Expression::Call {
            name, arguments, ..
        } if name == "color.rgb" => {
            let numbers: Vec<f64> = arguments
                .iter()
                .filter_map(|a| constant_number(&a.value, environment))
                .collect();
            if numbers.len() != arguments.len() || numbers.len() < 3 {
                return None;
            }
            Some(builtins::rgb(
                numbers[0],
                numbers[1],
                numbers[2],
                numbers.get(3).copied().unwrap_or(0.0),
            ))
        }
        _ => None,
    }
}

fn constant_number(
    expression: &Expression,
    environment: &HashMap<String, RuntimeValue>,
) -> Option<f64> {
    match expression {
        Expression::Literal(value, _) => match value {
            super::syntax::ast::Literal::Int(n) => Some(*n as f64),
            super::syntax::ast::Literal::Float(n) => Some(*n),
            _ => None,
        },
        Expression::Identifier(_, _) => constant_value(expression, environment)?.number(),
        Expression::Unary {
            op: super::syntax::ast::UnaryOperator::Negate,
            operand,
            ..
        } => constant_number(operand, environment).map(|n| -n),
        _ => None,
    }
}

// MARK: Inputs

/// Where a statement stands: the script's own level, or inside a block of it.
#[derive(Clone, Copy)]
enum Scope {
    Global,
    /// A block of an `if` or `switch`.
    Block,
    /// The body of a function, loop or `once`, and what stands in it.
    Nested,
}

/// An `input.*` call, and the variable it declares if it is a declaration's whole value.
#[derive(Clone, Copy)]
struct InputDeclaration<'a> {
    variable: Option<&'a str>,
    function: &'a str,
    arguments: &'a [Argument],
    range: SourceRange,
    site: usize,
}

fn input_declaration(statement: &Statement) -> Option<InputDeclaration<'_>> {
    let Statement::Declaration {
        name: variable,
        value:
            Expression::Call {
                name: function,
                arguments,
                range,
                site,
                ..
            },
        ..
    } = statement
    else {
        return None;
    };
    is_input_function(function).then_some(InputDeclaration {
        variable: Some(variable),
        function,
        arguments,
        range: *range,
        site: *site,
    })
}

fn is_input_function(function: &str) -> bool {
    function.starts_with("input.") || function == "input"
}

/// Every `input.*` call written inside `expression`, outermost and leftmost first. The calls
/// inside an input's own arguments are not looked at: its arguments are constants.
fn inline_inputs<'a>(expression: &'a Expression, found: &mut Vec<InputDeclaration<'a>>) {
    if let Expression::Call {
        name,
        arguments,
        range,
        site,
        ..
    } = expression
        && is_input_function(name)
    {
        found.push(InputDeclaration {
            variable: None,
            function: name,
            arguments,
            range: *range,
            site: *site,
        });
        return;
    }
    for child in super::syntax::traversal::children(expression) {
        inline_inputs(child, found);
    }
}

/// What inputs are called in the settings and in saved values: the variable declared with the
/// call. A block may declare a name again, and TradingView keeps those as separate inputs, so a
/// block's input is numbered among the blocks' ones of its name (`len#1`; no variable can be
/// written that way). A global's plain name and a block's numbered one never meet: declaring one
/// moves no saved value of the other. A call that declares nothing (`plot(input.int(3))`) has no
/// name, so it is numbered among the calls of its function (`input.int#1`; no variable can have a
/// dot either).
#[derive(Default)]
struct InputIds {
    blocks: HashMap<String, usize>,
    nested: HashMap<String, usize>,
}

impl InputIds {
    /// The id of an input declared as `variable` in a block, or of an inline call of `function`,
    /// taken in source order.
    fn numbered(&mut self, name: &str) -> String {
        let count = self.blocks.entry(name.to_owned()).or_default();
        *count += 1;
        format!("{name}{}{count}", super::syntax::rename::MARK)
    }

    /// The id of an input declared as `variable` in the body of a function, loop or `once`: its
    /// own count (`len#f1`), so that these never move the saved value of an input an `if` declares.
    fn nested(&mut self, variable: &str) -> String {
        let count = self.nested.entry(variable.to_owned()).or_default();
        *count += 1;
        format!("{variable}{}f{count}", super::syntax::rename::MARK)
    }
}

/// Builds the settings' schema from the `input.*` calls of a script, in source order.
struct InputCollector<'a, 's> {
    environment: &'a HashMap<String, RuntimeValue>,
    enums: HashMap<String, Vec<EnumMember>>,
    bindings: super::syntax::scopes::Bindings<'s>,
    /// The inputs declared above the statement at hand.
    declared: activity::Declared<'s>,
    ids: InputIds,
    schema: InputSchema,
    /// Each call's site to the id of its input.
    sites: HashMap<usize, String>,
    /// Where each input of the schema is called, for putting them in source order.
    positions: Vec<usize>,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'s> InputCollector<'_, 's> {
    /// Inputs stand anywhere in the script: declared as a variable, or called inside another
    /// expression. Each, in source order, is one setting.
    fn collect(&mut self, statements: &'s [Statement], scope: Scope) {
        for statement in statements {
            if let Some(declared) = input_declaration(statement) {
                let variable = declared.variable.unwrap_or_default();
                let id = match scope {
                    Scope::Global => variable.to_owned(),
                    Scope::Block => self.ids.numbered(variable),
                    Scope::Nested => self.ids.nested(variable),
                };
                self.sites.insert(declared.site, id.clone());
                self.define(&declared, id.clone());
                if let Some(binding) = self.bindings.declaration(statement) {
                    self.declared.insert(binding, id);
                }
            } else {
                let mut inline = Vec::new();
                for expression in super::syntax::traversal::expressions(statement) {
                    inline_inputs(expression, &mut inline);
                }
                // An input called alone on a line of the script's own level is refused by
                // TradingView (measured 2026-12-02; inside a block, loop or function it compiles).
                let alone = matches!(scope, Scope::Global)
                    && matches!(statement, Statement::Expression(Expression::Call { name, .. }) if is_input_function(name));
                for call in inline {
                    let id = self.ids.numbered(call.function);
                    self.sites.insert(call.site, id.clone());
                    let errors = self.error_count();
                    self.define(&call, id);
                    // A call with no default is told so first, as there.
                    if alone && self.error_count() == errors {
                        self.diagnostics.push(Diagnostic::error(
                            "PINE3049",
                            DiagnosticCategory::Syntax,
                            "Incorrect usage of input function. Use it like this: 'my_var = input(title='MyVar', ...)'.".to_owned(),
                            call.range,
                        ));
                    }
                }
            }
            let inside = match (statement, scope) {
                (_, Scope::Nested)
                | (
                    Statement::ForRange { .. }
                    | Statement::ForIn { .. }
                    | Statement::WhileLoop { .. }
                    | Statement::Once { .. }
                    | Statement::Function { .. },
                    _,
                ) => Scope::Nested,
                _ => Scope::Block,
            };
            for block in super::syntax::traversal::blocks_within(statement) {
                self.collect(block, inside);
            }
        }
    }

    fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == crate::DiagnosticSeverity::Error)
            .count()
    }

    /// Puts the schema's inputs in the order they are written in: the walk takes a statement's own
    /// expressions before its blocks, which is not the order of a `switch`'s arms.
    fn sort_by_source(&mut self) {
        let mut order: Vec<usize> = (0..self.schema.inputs.len()).collect();
        order.sort_by_key(|at| self.positions[*at]);
        let mut inputs: Vec<Option<InputDefinition>> = std::mem::take(&mut self.schema.inputs)
            .into_iter()
            .map(Some)
            .collect();
        self.schema.inputs = order
            .into_iter()
            .filter_map(|at| inputs[at].take())
            .collect();
    }

    /// Adds the input `declared` describes, or says why it cannot be one.
    fn define(&mut self, declared: &InputDeclaration<'_>, id: String) {
        let before = self.schema.inputs.len();
        self.define_input(declared, id);
        if self.schema.inputs.len() > before {
            self.positions.push(declared.range.start.offset);
        }
    }

    fn define_input(&mut self, declared: &InputDeclaration<'_>, id: String) {
        let InputDeclaration {
            function: fn_name,
            arguments,
            range,
            ..
        } = *declared;
        let environment = self.environment;
        let error = |message: String| {
            Diagnostic::error("PINE3010", DiagnosticCategory::Semantic, message, range)
        };
        // TradingView's words (measured 2026-12-02): the same error for a call that is declared, used
        // inside another expression or alone, in any scope.
        let inputs = InputArguments::new(fn_name, arguments);
        let Some(default) = inputs.find("defval") else {
            self.diagnostics.push(error(format!(
                "No value assigned to the \"defval\" parameter in {fn_name}()."
            )));
            return;
        };
        if fn_name == "input.enum" {
            if let Some(mut input) = enum_input(&id, arguments, &self.enums, environment) {
                input.active = input_active(
                    fn_name,
                    arguments,
                    environment,
                    &self.schema,
                    activity::Names {
                        bindings: &self.bindings,
                        inputs: &self.declared,
                    },
                    self.diagnostics,
                );
                self.schema.inputs.push(input);
            } else {
                self.diagnostics.push(error(
                    "input.enum requires a member of a declared enum as its default value."
                        .to_owned(),
                ));
            }
            return;
        }
        let constant = |expression: &Expression| constant_value(expression, environment);
        let Some(default_value) = input_value(&default.value, fn_name, environment) else {
            self.diagnostics.push(error(format!(
                "{fn_name} requires a constant default value."
            )));
            return;
        };
        let active = input_active(
            fn_name,
            arguments,
            environment,
            &self.schema,
            activity::Names {
                bindings: &self.bindings,
                inputs: &self.declared,
            },
            self.diagnostics,
        );
        let kind = builtins::input_kind(fn_name, &default_value);
        let display = input_display(&inputs, &constant, &default_value);
        self.schema.inputs.push(InputDefinition {
            id,
            kind,
            control: builtins::input_control(fn_name),
            default_value: default_value.typed(kind),
            title: input_title(&inputs, &constant),
            tooltip: inputs.tooltip(&constant),
            group: inputs.string("group", &constant),
            inline: inputs.string("inline", &constant),
            confirm: inputs.flag("confirm", &constant),
            min_value: inputs.number("minval", &constant),
            max_value: inputs.number("maxval", &constant),
            step: inputs.number("step", &constant),
            options: input_options(&inputs, fn_name, environment)
                .map(|options| options.into_iter().map(|v| v.typed(kind)).collect()),
            option_titles: None,
            display,
            active,
        });
    }
}

/// Where the input's value is listed: its `display` argument, else everywhere, except for a bool
/// and a colour, which say too little beside a name to be listed.
fn input_display(
    inputs: &InputArguments,
    constant: &dyn Fn(&Expression) -> Option<RuntimeValue>,
    default: &InputValue,
) -> u32 {
    if let Some(display) = inputs.number("display", constant) {
        return display as u32;
    }
    match default {
        InputValue::Bool(_) | InputValue::Color(_) => 0,
        _ => crate::outputs::DISPLAY_ALL,
    }
}

/// When the call's `active` lets the user edit the input, as a condition on other inputs. None
/// when the call sets none, and when what it sets cannot be known before the script runs: that is
/// warned about, and the input stays editable.
fn input_active(
    function: &str,
    arguments: &[Argument],
    environment: &HashMap<String, RuntimeValue>,
    schema: &InputSchema,
    names: activity::Names,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Expression> {
    let argument = InputArguments::new(function, arguments).find("active")?;
    let Some(condition) = activity::compile(argument, environment, &schema.inputs, names) else {
        diagnostics.push(super::check::ignored_features::warning(
            "PINE7001",
            format!(
                "{function}(): `active` is ignored. Only inputs declared above it and constants can set it, so the input can always be edited."
            ),
            argument.name_range.unwrap_or(argument.value.range()),
        ));
        return None;
    };
    // An input that is always active needs no condition.
    (condition != Expression::Literal(super::syntax::ast::Literal::Bool(true), condition.range()))
        .then_some(condition)
}

fn enum_declarations(statements: &[Statement]) -> HashMap<String, Vec<EnumMember>> {
    let mut enums = HashMap::new();
    for statement in statements {
        if let Statement::EnumDeclaration { name, members, .. } = statement {
            enums.insert(name.clone(), members.clone());
        }
    }
    enums
}

fn enum_input(
    variable: &str,
    args: &[Argument],
    enums: &HashMap<String, Vec<EnumMember>>,
    environment: &HashMap<String, RuntimeValue>,
) -> Option<InputDefinition> {
    let inputs = InputArguments::new("input.enum", args);
    let constant = |expression: &Expression| constant_value(expression, environment);
    let first = inputs.find("defval")?;
    let (initial_name, _) = enum_member(&first.value, enums)?;
    let mut choices: Vec<(String, EnumMember)> = Vec::new();
    if let Some(listed) = inputs.find("options") {
        if let Expression::Tuple(values, _) = &listed.value {
            choices = values
                .iter()
                .filter_map(|v| enum_member(v, enums))
                .collect();
        }
    } else if let Some((prefix, _)) = initial_name.split_once('.')
        && let Some(all) = enums.get(prefix)
    {
        choices = all
            .iter()
            .map(|m| (format!("{prefix}.{}", m.name), m.clone()))
            .collect();
    }
    Some(InputDefinition {
        id: variable.to_owned(),
        kind: ValueType::String,
        default_value: InputValue::String(initial_name.clone()),
        control: program::InputControl::Standard,
        title: input_title(&inputs, &constant),
        tooltip: inputs.tooltip(&constant),
        group: inputs.string("group", &constant),
        inline: inputs.string("inline", &constant),
        confirm: inputs.flag("confirm", &constant),
        min_value: None,
        max_value: None,
        step: None,
        options: Some(
            choices
                .iter()
                .map(|(n, _)| InputValue::String(n.clone()))
                .collect(),
        ),
        option_titles: Some(choices.iter().map(|(_, m)| m.title.clone()).collect()),
        display: input_display(&inputs, &constant, &InputValue::String(initial_name)),
        active: None,
    })
}

fn enum_member(
    expression: &Expression,
    enums: &HashMap<String, Vec<EnumMember>>,
) -> Option<(String, EnumMember)> {
    let Expression::Identifier(full, _) = expression else {
        return None;
    };
    let (prefix, member_name) = full.split_once('.')?;
    let member = enums
        .get(prefix)?
        .iter()
        .find(|m| m.name == member_name)?
        .clone();
    Some((full.clone(), member))
}

/// The input's title: `title`, in the second place when passed by position.
fn input_title(
    inputs: &InputArguments,
    constant: &dyn Fn(&Expression) -> Option<RuntimeValue>,
) -> Option<String> {
    inputs.string("title", constant)
}

/// The `options` the call lists, as values; None when it lists none or one of them is not constant.
fn input_options(
    inputs: &InputArguments,
    function: &str,
    environment: &HashMap<String, RuntimeValue>,
) -> Option<Vec<InputValue>> {
    let Expression::Tuple(values, _) = &inputs.find("options")?.value else {
        return None;
    };
    let options: Vec<InputValue> = values
        .iter()
        .filter_map(|v| input_value(v, function, environment))
        .collect();
    (options.len() == values.len() && !options.is_empty()).then_some(options)
}

fn input_value(
    expression: &Expression,
    function: &str,
    environment: &HashMap<String, RuntimeValue>,
) -> Option<InputValue> {
    if let Expression::Identifier(name, _) = expression
        && (function == "input.source"
            || (function == "input"
                && super::check::builtin_types::identifier(name).kind() == Some(ValueType::Float)))
    {
        return Some(InputValue::Source(name.clone()));
    }
    match constant_value(expression, environment)? {
        RuntimeValue::Int(value) => Some(InputValue::Int(value)),
        // An infinity is na to everything but arithmetic, so it is no input value (as the na it was).
        RuntimeValue::Float(value) if value.is_finite() => Some(InputValue::Float(value)),
        RuntimeValue::Bool(value) => Some(InputValue::Bool(value)),
        RuntimeValue::String(value) => Some(InputValue::String(value)),
        RuntimeValue::Color(value) => Some(InputValue::Color(value)),
        _ => None,
    }
}

// MARK: Libraries

struct ImportDeclaration {
    path: String,
    alias: String,
    range: SourceRange,
}

struct ScanResult {
    declarations: Vec<ImportDeclaration>,
    diagnostics: Vec<Diagnostic>,
}

fn scan_imports(source: &str) -> ScanResult {
    let mut declarations: Vec<ImportDeclaration> = Vec::new();
    let mut diagnostics = Vec::new();
    let mut offset = 0usize;
    for (index, line) in source.split('\n').enumerate() {
        let line_len = line.encode_utf16().count();
        let range = SourceRange::new(
            crate::SourcePosition::new(index + 1, 1, offset),
            crate::SourcePosition::new(index + 1, line_len + 1, offset + line_len),
        );
        offset += line_len + 1;
        if !line.starts_with("import ") && !line.starts_with("import\t") {
            continue;
        }
        let Some((path, alias)) = parse_import_line(line) else {
            diagnostics.push(Diagnostic::error(
                "PINE3042",
                DiagnosticCategory::Semantic,
                "An import reads: import user/Library/version [as alias].",
                range,
            ));
            continue;
        };
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() != 3
            || parts.iter().any(|p| p.is_empty())
            || !parts[2].chars().all(|c| c.is_ascii_digit())
        {
            diagnostics.push(Diagnostic::error(
                "PINE3042",
                DiagnosticCategory::Semantic,
                format!(
                    "'{path}' is not a library path: expected user/Library/version, e.g. me/Math/1."
                ),
                range,
            ));
            continue;
        }
        let alias = alias.unwrap_or_else(|| parts[1].to_owned());
        if declarations
            .iter()
            .any(|d| d.alias.as_str() == alias.as_str())
            || ALIAS_KEYWORDS.contains(&alias.as_str())
        {
            diagnostics.push(Diagnostic::error(
                "PINE3045",
                DiagnosticCategory::Semantic,
                format!("'{alias}' is already used and cannot be an import alias."),
                range,
            ));
        } else if let Some(violation) = identifier_rules::reserved(&alias) {
            // An alias is a name the script declares.
            diagnostics.push(Diagnostic::error(
                violation.code,
                DiagnosticCategory::Semantic,
                violation.message,
                range,
            ));
        } else {
            declarations.push(ImportDeclaration { path, alias, range });
        }
    }
    ScanResult {
        declarations,
        diagnostics,
    }
}

fn parse_import_line(line: &str) -> Option<(String, Option<String>)> {
    let rest = line
        .strip_prefix("import ")
        .or_else(|| line.strip_prefix("import\t"))?;
    let rest = rest.split("//").next().unwrap_or(rest).trim_end();
    let mut parts = rest.split_whitespace();
    let path = parts.next()?.to_owned();
    let alias = match parts.next() {
        None => None,
        Some("as") => Some(parts.next()?.to_owned()),
        Some(_) => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((path, alias))
}

const MAXIMUM_DEPTH: usize = 8;
/// Keywords an import alias cannot be, besides the words [`identifier_rules::reserved`] refuses.
const ALIAS_KEYWORDS: [&str; 6] = ["import", "export", "method", "type", "enum", "as"];

fn link_imports(
    declarations: &[ImportDeclaration],
    resolver: &dyn LibraryResolver,
    limits: Limits,
    stack: &[String],
) -> LinkResult {
    let mut imports = Vec::new();
    let mut diagnostics = Vec::new();
    for declaration in declarations {
        let fail = |code: &str,
                    message: String,
                    imports: &mut Vec<Import>,
                    diagnostics: &mut Vec<Diagnostic>| {
            diagnostics.push(Diagnostic::error(
                code,
                DiagnosticCategory::Semantic,
                message,
                declaration.range,
            ));
            imports.push(Import {
                path: declaration.path.clone(),
                alias: declaration.alias.clone(),
                library: None,
            });
        };
        if stack.contains(&declaration.path) {
            fail(
                "PINE3041",
                format!(
                    "Library '{}' imports itself, directly or through another library.",
                    declaration.path
                ),
                &mut imports,
                &mut diagnostics,
            );
            continue;
        }
        if stack.len() >= MAXIMUM_DEPTH {
            fail(
                "PINE3047",
                format!("Libraries import each other more than {MAXIMUM_DEPTH} levels deep."),
                &mut imports,
                &mut diagnostics,
            );
            continue;
        }
        let Some(source) = resolver.source_for_library(&declaration.path) else {
            fail(
                "PINE3040",
                format!("Library '{}' was not found.", declaration.path),
                &mut imports,
                &mut diagnostics,
            );
            continue;
        };
        let mut stack = stack.to_vec();
        stack.push(declaration.path.clone());
        let program = compile_internal(&source, limits, resolver, &stack);
        if program.declaration.script_type != ScriptType::Library {
            fail(
                "PINE3043",
                format!(
                    "'{}' is not a library: it does not declare library().",
                    declaration.path
                ),
                &mut imports,
                &mut diagnostics,
            );
            continue;
        }
        if let Some(problem) = program
            .diagnostics
            .iter()
            .find(|d| d.severity == crate::DiagnosticSeverity::Error)
        {
            if problem.code == "PINE3041" || problem.code == "PINE3047" {
                fail(
                    &problem.code,
                    problem.message.clone(),
                    &mut imports,
                    &mut diagnostics,
                );
            } else {
                fail(
                    "PINE3043",
                    format!(
                        "Library '{}' has errors (line {}: {}).",
                        declaration.path, problem.range.start.line, problem.message
                    ),
                    &mut imports,
                    &mut diagnostics,
                );
            }
            continue;
        }
        imports.push(Import {
            path: declaration.path.clone(),
            alias: declaration.alias.clone(),
            library: Some(Box::new(program)),
        });
    }
    LinkResult {
        imports,
        diagnostics,
    }
}

struct LinkResult {
    imports: Vec<Import>,
    diagnostics: Vec<Diagnostic>,
}

/// The namespaces whose members are builtin functions or variables.
pub(crate) fn is_builtin_namespace(alias: &str) -> bool {
    matches!(
        alias,
        "ta" | "math"
            | "str"
            | "array"
            | "matrix"
            | "map"
            | "color"
            | "request"
            | "ticker"
            | "timeframe"
            | "syminfo"
            | "input"
            | "strategy"
            | "chart"
            | "barstate"
            | "session"
            | "line"
            | "label"
            | "box"
            | "table"
            | "linefill"
            | "polyline"
            | "log"
            | "runtime"
            | "alert"
    )
}

fn validate_usage(statements: &[Statement], imports: &[Import]) -> Vec<Diagnostic> {
    let libraries: HashMap<&str, &CompiledProgram> = imports
        .iter()
        .filter_map(|entry| {
            entry
                .library
                .as_deref()
                .map(|library| (entry.alias.as_str(), library))
        })
        .collect();
    if libraries.is_empty() {
        return Vec::new();
    }
    let mut diagnostics = Vec::new();
    super::syntax::traversal::for_each_call(statements, &mut |name, range| {
        let Some((alias, rest)) = name.split_once('.') else {
            return;
        };
        let Some(library) = libraries.get(alias) else {
            return;
        };
        let member = rest.split('.').next().unwrap_or(rest);
        // A library imported under a builtin namespace's name (`TradingView/ta/14` as `ta`) only
        // shadows what it exports: any other `ta.*` is the builtin.
        if !library.exported_names.contains(member) && !is_builtin_namespace(alias) {
            diagnostics.push(Diagnostic::error(
                "PINE3044",
                DiagnosticCategory::Semantic,
                format!("'{alias}' does not export '{member}'."),
                range,
            ));
        }
    });
    diagnostics
}

// MARK: Named constants and structure (reduced until the symbol catalog + validator land)

pub fn is_named_constant(name: &str) -> bool {
    if builtins::color(name).is_some() || builtins::constant(name).is_some() {
        return true;
    }
    if Size::NAMED.iter().any(|s| s.pine_name() == Some(name)) {
        return true;
    }
    let line_styles = [
        LineStyle::Solid,
        LineStyle::Dotted,
        LineStyle::Dashed,
        LineStyle::ArrowLeft,
        LineStyle::ArrowRight,
        LineStyle::ArrowBoth,
    ];
    if line_styles.iter().any(|s| s.pine_name() == name) {
        return true;
    }
    let extends = [
        LineExtend::None,
        LineExtend::Left,
        LineExtend::Right,
        LineExtend::Both,
    ];
    if extends.iter().any(|s| s.pine_name() == name) {
        return true;
    }
    let locations = [
        MarkerLocation::AboveBar,
        MarkerLocation::BelowBar,
        MarkerLocation::Top,
        MarkerLocation::Bottom,
        MarkerLocation::Absolute,
    ];
    if locations.iter().any(|s| s.pine_name() == name) {
        return true;
    }
    let positions = [
        TablePosition::TopLeft,
        TablePosition::TopCenter,
        TablePosition::TopRight,
        TablePosition::MiddleLeft,
        TablePosition::MiddleCenter,
        TablePosition::MiddleRight,
        TablePosition::BottomLeft,
        TablePosition::BottomCenter,
        TablePosition::BottomRight,
    ];
    if positions.iter().any(|s| s.pine_name() == name) {
        return true;
    }
    let shapes = [
        MarkerShape::Xcross,
        MarkerShape::Cross,
        MarkerShape::Circle,
        MarkerShape::TriangleUp,
        MarkerShape::TriangleDown,
        MarkerShape::Flag,
        MarkerShape::ArrowUp,
        MarkerShape::ArrowDown,
        MarkerShape::LabelUp,
        MarkerShape::LabelDown,
        MarkerShape::Square,
        MarkerShape::Diamond,
    ];
    if shapes.iter().any(|s| s.pine_name() == name) {
        return true;
    }
    symbol_catalog::is_reserved_constant(name) || AlertFrequency::PINE_NAMES.contains(&name)
}

/// Structure validation (PINE3020–3024, PINE3048, PINE9003) is deferred until `PineSymbolCatalog`
/// lands; it composes the runtime's dispatch tables. For now it reports nothing.
fn structure_validate(
    statements: &[Statement],
    methods: &HashSet<String>,
    source: &str,
) -> Vec<Diagnostic> {
    structure_validator::validate(statements, methods, source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_annotation_may_have_blanks() {
        for header in [
            "//@version=6",
            "// @version=6",
            "// @version = 6",
            "//  @version =6 ",
        ] {
            let source = format!("{header}\nindicator(\"T\")\nplot(close)");
            let program = compile(&source, Limits::default(), &NoLibraries);
            assert!(program.is_valid(), "{header}: {:?}", program.diagnostics);
        }
        let program = compile(
            "// @version = 5\nindicator(\"T\")",
            Limits::default(),
            &NoLibraries,
        );
        assert!(program.diagnostics.iter().any(|d| d.code == "PINE0002"));
    }

    #[test]
    fn compile_enforces_the_supplied_source_limit() {
        let program = compile(
            "//@version=6\nindicator(\"Too long\")\nplot(close)",
            Limits {
                source_characters: 8,
                ..Limits::default()
            },
            &NoLibraries,
        );

        assert!(
            program
                .diagnostics
                .iter()
                .any(|item| item.code == "PINE8001")
        );
    }

    #[test]
    fn compile_enforces_the_supplied_token_limit() {
        let program = compile(
            "//@version=6\nindicator(\"Tokens\")\na = close + open\nplot(a)",
            Limits {
                tokens: 4,
                ..Limits::default()
            },
            &NoLibraries,
        );

        assert!(
            program
                .diagnostics
                .iter()
                .any(|item| item.code == "PINE8002")
        );
    }
}
