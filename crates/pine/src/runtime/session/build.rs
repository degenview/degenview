//! Building a session from a compiled program: its functions, methods, types and inputs, the
//! builtin names the script declares itself, and the state before the first bar.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::{DEFAULT_MINTICK, STRATEGY_SERIES, Session};
use crate::Limits;
use crate::builtins::random::Generator;
use crate::compiler::program::{CompiledProgram, InputValue, SymbolInfo};
use crate::outputs::drawings;
use crate::runtime::fast_hash::FastMap;
use crate::runtime::reclaim::Reclaimer;
use crate::runtime::request::{Requests, RunningSeries};
use crate::runtime::state::RuntimeState;
use crate::runtime::support::{LibraryLinkage, SecurityDataProvider};
use crate::runtime::types::RuntimeFunction;
use crate::strategy::broker::Broker;
use crate::syntax::ast::{DeclarationMode, Expression, Statement};
use crate::syntax::rename;
use crate::syntax::traversal::for_each_statement_mut;

impl Session {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        program: CompiledProgram,
        inputs: HashMap<String, InputValue>,
        limits: Limits,
        mintick: Option<f64>,
        symbol: SymbolInfo,
        security_data: Option<Box<dyn SecurityDataProvider>>,
        visible_range: Option<(i64, i64)>,
    ) -> Self {
        let mut program = program;
        // First, so every pass after it judges variables, not the names the script wrote.
        rename_locals(&mut program, rename::Program::Script, &mut HashMap::new());
        crate::runtime::call_binding::hoist::lazy_history(&mut program);
        crate::runtime::call_binding::bind(&mut program);
        let supplied_mintick = mintick
            .or(symbol.min_tick)
            .filter(|m| *m > 0.0 && m.is_finite());
        let drawing_limits = drawings::DrawingLimits {
            max_lines: program.declaration.max_lines_count,
            max_labels: program.declaration.max_labels_count,
            max_boxes: program.declaration.max_boxes_count,
            max_polylines: program.declaration.max_polylines_count,
        };
        let mut loop_initialized = FastMap::default();
        loop_initializers(&mut program, &mut loop_initialized);
        let mut functions = FastMap::default();
        let mut callables = Vec::new();
        let mut methods: FastMap<String, Vec<RuntimeFunction>> = FastMap::default();
        let mut script_overloads: FastMap<String, Vec<RuntimeFunction>> = FastMap::default();
        let mut types = FastMap::default();
        let mut enums = FastMap::default();
        let linkage = LibraryLinkage::new(&program);
        for statement in &program.statements {
            match statement {
                Statement::TypeDeclaration { name, fields, .. } => {
                    types.insert(name.clone(), fields.clone());
                }
                Statement::EnumDeclaration { name, members, .. } => {
                    enums.insert(name.clone(), members.clone());
                }
                Statement::Function {
                    name,
                    parameters,
                    body,
                    blank,
                    ..
                } => {
                    let mut function = RuntimeFunction::new(
                        parameters
                            .iter()
                            .map(|p| linkage.canonical(p, "", &HashSet::new()))
                            .collect(),
                        body.clone(),
                        statement.range().start.offset,
                    );
                    function.blank = *blank;
                    callables.push(function.clone());
                    if let Some(previous) = functions.insert(name.clone(), function.clone()) {
                        let known: &mut Vec<RuntimeFunction> =
                            script_overloads.entry(name.clone()).or_default();
                        if known.is_empty() {
                            known.push(previous);
                        }
                        known.push(function.clone());
                    }
                    if program.method_names.contains(name) {
                        methods.entry(name.clone()).or_default().push(function);
                    }
                }
                _ => {}
            }
        }
        let declared_builtins = declared_builtin_names(&program.statements);
        // A library's functions are keyed `"<library>::<name>"`.
        let builtin_named = functions
            .keys()
            .map(String::as_str)
            .chain(
                linkage
                    .functions
                    .keys()
                    .map(|key| key.rsplit("::").next().unwrap_or(key)),
            )
            .filter(|name| crate::compiler::symbol_catalog::is_function(name))
            .map(str::to_owned)
            .collect();
        // Over the script's types and the imported ones, which are keyed `"<library>::<Name>"` here
        // and on the objects built from them.
        let varip_fields: Vec<(String, Vec<String>)> = types
            .iter()
            .chain(linkage.types.iter())
            .filter_map(|(name, fields)| {
                let kept: Vec<String> = fields
                    .iter()
                    .filter(|field| field.persistent)
                    .map(|field| field.name.clone())
                    .collect();
                (!kept.is_empty()).then(|| (name.clone(), kept))
            })
            .collect();
        let history_builtins =
            history_builtin_names(&program.statements, &linkage, &declared_builtins);
        let requests = Requests::new(&program, symbol.grid, security_data);
        let reclaim = Reclaimer::new(&program);
        let mut inputs = inputs;
        program.input_schema.type_values(&mut inputs);
        let input_ids = program.input_sites.clone();
        // A source input reads another series on every bar; every other input is one value.
        let constant: HashSet<usize> = input_ids
            .iter()
            .filter(|(_, id)| {
                program.input_schema.inputs.iter().any(|input| {
                    input.id == **id && !matches!(input.default_value, InputValue::Source(_))
                })
            })
            .map(|(site, _)| *site)
            .collect();
        let input_variables = input_variables(&program.statements, &constant);
        for input in &program.input_schema.inputs {
            inputs
                .entry(input.id.clone())
                .or_insert_with(|| input.default_value.clone());
        }
        let random_seed = Generator::clock_seed();
        let mut session = Self {
            program,
            inputs,
            limits,
            symbol,
            callables,
            builtin_named,
            functions: functions
                .into_iter()
                .chain(linkage.functions.clone())
                .collect(),
            overloads: script_overloads
                .into_iter()
                .chain(linkage.overloads.clone())
                .collect(),
            methods: {
                let mut merged = methods;
                for (name, funcs) in &linkage.methods {
                    merged
                        .entry(name.clone())
                        .or_default()
                        .extend(funcs.clone());
                }
                merged
            },
            types: {
                let mut merged = types;
                for (name, fields) in &linkage.types {
                    merged.entry(name.clone()).or_insert_with(|| fields.clone());
                }
                merged
            },
            enums: {
                let mut merged = enums;
                for (name, members) in &linkage.enums {
                    merged
                        .entry(name.clone())
                        .or_insert_with(|| members.clone());
                }
                merged
            },
            input_ids,
            input_variables,
            linkage,
            library_constants: FastMap::default(),
            constants_in_progress: HashSet::new(),
            uncommitted: false,
            working: RuntimeState::default(),
            series: RunningSeries::default(),
            requests,
            reclaim,
            intrabar: FastMap::default(),
            intrabar_objects: Vec::new(),
            intrabar_key: String::new(),
            slice_claims: Default::default(),
            halted: None,
            bulk_replay: false,
            varip_fields,
            last_open_time: None,
            theme: crate::compiler::program::ChartTheme::DARK,
            history_builtins,
            #[cfg(any(test, feature = "corpus"))]
            ignore_routes: false,
            last_bar_index: -1,
            last_bar_time: None,
            first_bar_time: None,
            loaded_history: None,
            now_ms: None,
            visible_range,
            last_committed_open_time: None,
            once_per_bar_ledger: HashSet::new(),
            emitted_alerts: Vec::new(),
            logs: crate::logs::LogSink::default(),
            mintick: supplied_mintick.unwrap_or(DEFAULT_MINTICK),
            footprints: Default::default(),
            alert_mode: false,
            fixed_bar_seconds: None,
            configured_timeframe: None,
            drawing_limits,
            supplied_mintick,
            unseeded: Generator::seeded(random_seed),
            random_seed,
            deadline_at: None,
            clock: Instant::now,
            cancellation: None,
            leaving: None,
            first_pass: None,
            loop_initialized,
            hooks: None,
        };
        session.working = session.fresh_state();
        session
    }

    pub(super) fn fresh_state(&self) -> RuntimeState {
        let mut broker = Broker::new(
            self.program
                .declaration
                .strategy
                .clone()
                .unwrap_or_default(),
        );
        broker.point_value = broker
            .settings
            .account_point_value(self.symbol.point_value, &self.symbol.currency);
        broker.quantity_step = self.symbol.min_contract;
        broker.grid = self.symbol.grid;
        RuntimeState {
            broker,
            ..RuntimeState::before_first_bar()
        }
    }
}

/// Gives the locals and parameters of the program and of each library it imports that share a name
/// with anything else a name of their own (`syntax::rename`), so the variable table, keyed by name,
/// never holds two variables of one name at once. `libraries` numbers the libraries by path: one
/// imported twice is renamed the same both times, so whichever copy runs reads the names the other
/// declares.
fn rename_locals(
    program: &mut CompiledProgram,
    kind: rename::Program,
    libraries: &mut HashMap<String, usize>,
) {
    rename::plan(
        &program.statements,
        &crate::compiler::symbol_catalog::is_variable,
        &|name| crate::runtime::call_binding::is_declared_call(program, name),
        kind,
    )
    .apply(&mut program.statements);
    for import in &mut program.imports {
        if let Some(library) = &mut import.library {
            let next = libraries.len() + 1;
            let number = *libraries.entry(import.path.clone()).or_insert(next);
            rename_locals(library, rename::Program::Library(number), libraries);
        }
    }
}

/// The variables the input calls at `sites` declare in `statements`, by the names the renamed
/// tree gives them: a local that shares an input's written name has one of its own.
fn input_variables(statements: &[Statement], sites: &HashSet<usize>) -> HashSet<String> {
    let mut variables = HashSet::new();
    for statement in statements {
        if let Statement::Declaration {
            name,
            value: Expression::Call { site, .. },
            ..
        } = statement
            && sites.contains(site)
        {
            variables.insert(name.clone());
        }
        for block in crate::syntax::traversal::blocks_within(statement) {
            variables.extend(input_variables(block, sites));
        }
    }
    variables
}

/// Collects the names of `program` and its libraries that `var x = for …` (or `while`, `for … in`)
/// declares, with where each such loop starts.
fn loop_initializers(program: &mut CompiledProgram, found: &mut FastMap<String, Vec<usize>>) {
    for_each_statement_mut(&mut program.statements, &mut |statement| {
        if let Statement::Declaration {
            name,
            mode,
            value: Expression::Statement(held, _),
            ..
        } = statement
            && *mode != DeclarationMode::Ordinary
            && held.is_loop()
        {
            found
                .entry(name.clone())
                .or_default()
                .push(held.range().start.offset);
        }
    });
    for import in &mut program.imports {
        if let Some(library) = &mut import.library {
            loop_initializers(library, found);
        }
    }
}

/// The builtin variable names (`low`, `time`) that `statements` declare anew anywhere: a global, a
/// local, a loop counter or a tuple element.
fn declared_builtin_names(statements: &[Statement]) -> Vec<String> {
    fn visit(statements: &[Statement], found: &mut Vec<String>) {
        for statement in statements {
            let names: Vec<&str> = match statement {
                Statement::Declaration { name, .. } => vec![name],
                Statement::TupleDeclaration { names, .. } => {
                    names.iter().map(String::as_str).collect()
                }
                Statement::ForRange { variable, .. } => vec![variable],
                Statement::ForIn { index, value, .. } => index
                    .as_deref()
                    .into_iter()
                    .chain([value.as_str()])
                    .collect(),
                _ => Vec::new(),
            };
            for name in names {
                if crate::compiler::symbol_catalog::is_variable(name)
                    && !found.iter().any(|n| n == name)
                {
                    found.push(name.to_owned());
                }
            }
            for block in crate::syntax::traversal::blocks_within(statement) {
                visit(block, found);
            }
        }
    }
    let mut found = Vec::new();
    visit(statements, &mut found);
    found
}

/// The builtin variables `statements` read a history of that `commit_histories` does not record
/// itself: `open`, `close` and the other series it always keeps are left out, and so is a name the
/// script declares anew (it is then an ordinary variable). The bodies of the functions and methods
/// the script imports are read too, and the constants of the libraries it links: a library reads the
/// same builtin trails as the script.
fn history_builtin_names(
    statements: &[Statement],
    linkage: &LibraryLinkage,
    shadowed: &[String],
) -> Vec<String> {
    const ALWAYS_RECORDED: [&str; 11] = [
        "open",
        "high",
        "low",
        "close",
        "volume",
        "hl2",
        "hlc3",
        "ohlc4",
        "time",
        "time_close",
        "bar_index",
    ];
    let mut names: Vec<String> = Vec::new();
    let mut note = |name: &str| {
        if (crate::compiler::symbol_catalog::is_variable(name)
            || crate::compiler::registry::DRAWING_COLLECTIONS.contains(&name))
            && !ALWAYS_RECORDED.contains(&name)
            && !STRATEGY_SERIES.contains(&name)
            && !shadowed.iter().any(|shadow| shadow == name)
            && !names.iter().any(|known| known == name)
        {
            names.push(name.to_owned());
        }
    };
    crate::syntax::traversal::for_each_history_identifier(statements, &mut note);
    let functions = linkage
        .functions
        .values()
        .chain(linkage.methods.values().flatten())
        .chain(linkage.overloads.values().flatten());
    for function in functions {
        crate::syntax::traversal::for_each_history_identifier(&function.body, &mut note);
    }
    for constants in linkage.constants.values() {
        for expression in constants.values() {
            crate::syntax::traversal::for_each_history_identifier_in_expression(
                expression, &mut note,
            );
        }
    }
    names
}
