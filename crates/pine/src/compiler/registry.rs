//! The builtin functions DegenView runs, by name: whether there is one, and what runs it.
//!
//! The functions are declared once, in `builtins::table`, with the route of each. This module
//! indexes that table for the compiler, which asks "is this a builtin?", and for the interpreter,
//! which asks for the route (`call_binding`, `Session::call_by_name`).
//!
//! A namespace is **closed** when every function the runtime accepts in it is registered: a call to
//! another name there is a compile error (`name_check`), because it would fail the run at that line.
//! Everything else is open, and left to the runtime. A namespace is added to [`CLOSED`] only when
//! both guards in this module's tests pass: every registered name runs (registry ⊆ runtime), and every
//! `"ns.member"` the engine's source mentions is registered (runtime ⊆ registry). A false error on a
//! script that runs is worse than a missed typo, so a namespace that fails a guard stays open.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::symbol_catalog;
use crate::builtins::table::{self, Route};
use crate::outputs::LabelStyle;
use crate::outputs::drawings::FromName;
use crate::runtime::fast_hash::FastMap;
use crate::{builtins, builtins::array, builtins::ta::extra, compiler};

/// The namespaces whose functions are all registered.
///
/// `request` is not here: an unknown `request.*` already has its own error (`PINE9003`), and a second
/// one would list the same mistake twice. `log` is checked by `name_check` itself.
pub const CLOSED: &[&str] = &[
    "array",
    "map",
    "matrix",
    "math",
    "str",
    "ta",
    "line",
    "label",
    "box",
    "table",
    "linefill",
    "polyline",
    "input",
    "alert",
    "strategy",
    "color",
    "ticker",
    "timeframe",
    "runtime",
    "chart",
    "barstate",
    "session",
    "syminfo",
];

/// The namespaces whose *values* (variables and constants) are all known as well, so that reading
/// another name there is an error (`barstate.nosuch`). A subset of [`CLOSED`]: Pine adds variables
/// to `syminfo` and `strategy` over time, and a community script reading one that is not listed
/// (`syminfo.cftc_code`) must still compile, so those two, and `runtime`, stay open for values.
pub const CLOSED_VALUES: &[&str] = &[
    "array",
    "map",
    "matrix",
    "math",
    "str",
    "ta",
    "line",
    "label",
    "box",
    "table",
    "linefill",
    "polyline",
    "input",
    "alert",
    "color",
    "ticker",
    "timeframe",
    "chart",
    "barstate",
    "session",
];

/// Whether `namespace` is closed: an unregistered function in it is an error.
pub fn is_closed(namespace: &str) -> bool {
    CLOSED.contains(&namespace)
}

/// Whether reading an unregistered value in `namespace` is an error.
pub fn is_closed_for_values(namespace: &str) -> bool {
    CLOSED_VALUES.contains(&namespace)
}

/// What runs a call of the builtin `name`; `None` when no builtin has that name.
pub fn route_of(name: &str) -> Option<Route> {
    registry()
        .routes
        .get(name)
        .copied()
        .or_else(|| table::route_by_prefix(name))
}

/// Whether `name(…)` is a call of a builtin DegenView declares, a cast to a type included.
pub fn is_callable(name: &str) -> bool {
    // The `array.new_<type>` family is matched by prefix, not declared.
    registry().routes.contains_key(name) || array::handles(name)
}

/// Whether `name` is a builtin function DegenView runs. Not a cast to a type (`color(na)`,
/// `line(na)`): its name is the type's before it is a function's.
pub fn is_function(name: &str) -> bool {
    is_callable(name) && !route_of(name).is_some_and(Route::is_type_cast)
}

/// The collections of every drawing a script has made (`line.all`).
pub const DRAWING_COLLECTIONS: [&str; 6] = [
    "line.all",
    "label.all",
    "box.all",
    "table.all",
    "linefill.all",
    "polyline.all",
];

/// Whether `name` is a builtin variable or constant: a value a script reads, not a function it
/// calls. Unlike the functions these are not listed in one place (`builtins::color` and
/// `builtins::constant` are `match`es), so this asks each of the places that can supply one.
pub fn is_value(name: &str) -> bool {
    DRAWING_COLLECTIONS.contains(&name)
        || LabelStyle::from_name(name).is_some()
        || symbol_catalog::is_variable(name)
        || symbol_catalog::is_unimplemented_variable(name)
        || symbol_catalog::is_reserved_constant(name)
        || builtins::color(name).is_some()
        || builtins::constant(name).is_some()
        || compiler::is_named_constant(name)
        || extra::variable(name).is_some()
}

/// The builtin types whose functions can be called as methods of a value.
const METHOD_NAMESPACES: [&str; 10] = [
    "array", "map", "matrix", "line", "label", "box", "table", "linefill", "polyline", "str",
];

/// Whether `namespace.member` makes a value and takes none of its type (`array.from`,
/// `array.new_float`, `map.new`, `line.new`), which `x.new()` would hand no receiver. It asks only
/// the name, so a run can ask on every call.
pub fn is_constructor(namespace: &str, member: &str) -> bool {
    member.starts_with("new") || (namespace == "array" && member == "from")
}

/// Whether `namespace.member` can be called on a value of that builtin type: a function of the
/// namespace that takes one. Every judge of a method asks this or `is_constructor`.
pub fn is_method(namespace: &str, member: &str) -> bool {
    !is_constructor(namespace, member) && is_function(&format!("{namespace}.{member}"))
}

/// Whether some builtin type has a method called `member`.
pub fn is_builtin_method(member: &str) -> bool {
    METHOD_NAMESPACES
        .iter()
        .any(|namespace| is_method(namespace, member))
}

/// The registered functions of `namespace`, for suggesting the name that was meant.
pub fn members(namespace: &str) -> &'static [String] {
    registry()
        .by_namespace
        .get(namespace)
        .map_or(&[], Vec::as_slice)
}

/// Every registered function, sorted: what the editor offers.
pub fn all_functions() -> &'static [String] {
    &registry().sorted
}

struct Registry {
    routes: FastMap<String, Route>,
    sorted: Vec<String>,
    by_namespace: HashMap<&'static str, Vec<String>>,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(build)
}

fn build() -> Registry {
    let routes: FastMap<String, Route> = table::declared().into_iter().collect();
    let mut sorted: Vec<String> = routes
        .iter()
        .filter(|(_, route)| !route.is_type_cast())
        .map(|(name, _)| name.clone())
        .collect();
    sorted.sort();
    let by_namespace = CLOSED
        .iter()
        .map(|namespace| {
            let prefix = format!("{namespace}.");
            let members = sorted
                .iter()
                .filter(|name| name.starts_with(&prefix))
                .cloned()
                .collect();
            (*namespace, members)
        })
        .collect();
    Registry {
        routes,
        sorted,
        by_namespace,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::symbol_catalog;
    use crate::compiler::{self, NoLibraries};
    use crate::fixtures::{bars, limits, symbol};
    use crate::runtime::session::{RunError, Session};

    /// How a one-line script fails when it runs, if it does.
    fn run_error(statement: &str) -> Option<crate::Diagnostic> {
        let source = format!("//@version=6\nindicator(\"T\")\n{statement}\n");
        let program = compiler::compile(&source, limits(), &NoLibraries);
        let mut session = Session::new(
            program,
            std::collections::HashMap::new(),
            limits(),
            Some(0.01),
            symbol(),
            None,
            None,
        );
        match session.evaluate(&bars(3, 60_000)) {
            Err(RunError::Script(diagnostic)) => Some(diagnostic),
            _ => None,
        }
    }

    /// Guard 1, registry ⊆ runtime: every registered function reaches the interpreter's own
    /// handling. Called with no arguments it may fail for many reasons (missing arguments, a
    /// strategy call in an indicator), but not as an unknown function.
    #[test]
    fn every_registered_function_is_one_the_runtime_knows() {
        let mut unknown = Vec::new();
        for name in all_functions() {
            if run_error(&format!("x = {name}()")).is_some_and(|d| d.code == "PINE4007") {
                unknown.push(name.clone());
            }
        }
        assert!(
            unknown.is_empty(),
            "registered but the runtime says unknown: {unknown:?}"
        );
    }

    /// Guard 1 for values: each variable the catalogue lists in a closed namespace reads without
    /// being undefined.
    #[test]
    fn every_listed_variable_is_one_the_runtime_knows() {
        let mut unknown = Vec::new();
        for name in symbol_catalog::VARIABLES {
            let namespace = name.split('.').next().unwrap();
            if !is_closed_for_values(namespace) || !name.contains('.') {
                continue;
            }
            if run_error(&format!("x = {name}")).is_some_and(|d| d.code == "PINE4008") {
                unknown.push(*name);
            }
        }
        assert!(
            unknown.is_empty(),
            "listed but the runtime says undefined: {unknown:?}"
        );
    }

    /// The `"ns.member"` string literals in the non-test source of this crate.
    fn mentioned_names() -> Vec<(String, String)> {
        fn visit(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    if name != "corpus" && name != "tests" {
                        visit(&path, out);
                    }
                } else if name.ends_with(".rs") && !name.ends_with("tests.rs") && name != "tests.rs"
                {
                    out.push(path);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        visit(&root, &mut files);
        let mut found = Vec::new();
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap_or(&text);
            let file_name = file.file_name().unwrap().to_string_lossy().into_owned();
            for piece in code.split('"').skip(1).step_by(2) {
                let is_name = !piece.is_empty()
                    && piece.contains('.')
                    && piece.chars().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.'
                    })
                    && !piece.starts_with('.')
                    && !piece.ends_with('.')
                    && !piece.ends_with('_');
                if is_name {
                    found.push((piece.to_owned(), file_name.clone()));
                }
            }
        }
        found
    }

    /// Guard 2, runtime ⊆ registry: a name the engine's source mentions in a closed namespace is a
    /// registered function, a variable or constant, or on this short list with the reason.
    const NOT_FUNCTIONS: &[(&str, &str)] = &[];

    #[test]
    fn every_name_the_engine_mentions_in_a_closed_namespace_is_registered() {
        let mut missing = Vec::new();
        let mut seen = 0;
        for (name, file) in mentioned_names() {
            let namespace = name.split('.').next().unwrap();
            if !is_closed(namespace) {
                continue;
            }
            seen += 1;
            if !is_function(&name)
                && !is_value(&name)
                && !NOT_FUNCTIONS.iter().any(|(allowed, _)| *allowed == name)
            {
                missing.push(format!("{name} ({file})"));
            }
        }
        assert!(seen > 150, "the scan found only {seen} names");
        missing.sort();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "mentioned but not registered: {missing:#?}"
        );
    }
}
