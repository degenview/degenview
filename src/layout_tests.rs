//! The module layout `docs/agent-guides/core.md` asks for, checked so it cannot drift back:
//! a module with children is `foo/mod.rs` (never `foo.rs` beside `foo/`), three files that
//! share a prefix in one directory belong in a directory of their own, and no layer imports a
//! layer above it or draws outside the view layers.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, Ident, UseTree};

/// Every directory under `src/`, with the names of the `.rs` files and the subdirectories in it.
fn directories() -> Vec<(PathBuf, Vec<String>, Vec<String>)> {
    fn walk(dir: &Path, found: &mut Vec<(PathBuf, Vec<String>, Vec<String>)>) {
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for entry in fs::read_dir(dir)
            .expect("source directory readable")
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, found);
                dirs.push(name);
            } else if let Some(stem) = name.strip_suffix(".rs") {
                files.push(stem.to_owned());
            }
        }
        files.sort();
        dirs.sort();
        found.push((dir.to_path_buf(), files, dirs));
    }
    let mut found = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    found
}

#[test]
fn no_module_sits_beside_a_directory_of_the_same_name() {
    let mut offenders = Vec::new();
    for (dir, files, dirs) in directories() {
        for file in files.iter().filter(|file| dirs.contains(file)) {
            offenders.push(format!("{0}/{1}.rs beside {0}/{1}/", dir.display(), file));
        }
    }
    assert!(
        offenders.is_empty(),
        "move each into its directory as mod.rs:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn no_directory_holds_three_files_with_one_prefix() {
    let mut offenders = Vec::new();
    for (dir, files, _) in directories() {
        let mut by_prefix: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for file in files
            .iter()
            .map(String::as_str)
            .filter(|file| *file != "mod" && !file.ends_with("_tests"))
        {
            if let Some((prefix, _)) = file.split_once('_') {
                by_prefix.entry(prefix).or_default().push(file);
            }
        }
        for (prefix, group) in by_prefix.into_iter().filter(|(_, group)| group.len() >= 3) {
            offenders.push(format!(
                "{}: {} share the prefix `{prefix}_`",
                dir.display(),
                group.join(", ")
            ));
        }
    }
    assert!(
        offenders.is_empty(),
        "group them in a directory named for the prefix, without the prefix in the file names:\n{}",
        offenders.join("\n")
    );
}

/// The layers a top-level module may not import from (`docs/architecture/modules.md`): pure logic
/// knows nothing of I/O, coordinators or drawing; I/O knows nothing of coordinators or drawing; and
/// nothing below the app reaches up into it.
const FORBIDDEN_IMPORTS: &[(&str, &[&str])] = &[
    (
        "model",
        &[
            "app",
            "host",
            "mcp",
            "native_bridge",
            "pine_studio",
            "service",
            "store",
            "sync",
            "trading",
            "ui",
            "workspace",
        ],
    ),
    (
        "pine",
        &[
            "app",
            "host",
            "mcp",
            "native_bridge",
            "pine_studio",
            "service",
            "store",
            "sync",
            "trading",
            "ui",
            "workspace",
        ],
    ),
    (
        "service",
        &["app", "host", "mcp", "sync", "ui", "workspace"],
    ),
    // What `service/market` may import is `MARKET_MAY_IMPORT`, below.
    (
        "store",
        &["app", "host", "pine_studio", "service", "ui", "workspace"],
    ),
    ("sync", &["app", "host", "ui", "workspace"]),
    // What a record is and which tables sync: the store builds on it, so it may not need the store.
    ("sync/record", &["store"]),
    ("mcp", &["app", "ui", "workspace"]),
    ("trading", &["app", "ui", "workspace"]),
    ("host", &["app"]),
    ("ui", &["app"]),
    // Leaves every layer may use: they import nothing of the app's own.
    ("build_info", EVERY_MODULE),
    ("calendar", EVERY_MODULE),
    ("clock", EVERY_MODULE),
    // Writes dates with the calendar's arithmetic and imports nothing else.
    ("format", EVERY_MODULE_BUT_CALENDAR),
    ("i18n", EVERY_MODULE),
    ("lock", EVERY_MODULE),
    ("paths", EVERY_MODULE),
    // Chooses the renderer before anything else starts: it needs only the data directory, the build
    // id and the startup log.
    (
        "graphics",
        &[
            "app",
            "clock",
            "format",
            "host",
            "mcp",
            "model",
            "native_bridge",
            "pine",
            "pine_studio",
            "platform",
            "service",
            "store",
            "sync",
            "trading",
            "ui",
            "workspace",
        ],
    ),
    // Runs from the panic hook, before and after the store opens: it may not need either.
    (
        "crash_report",
        &[
            "app",
            "graphics",
            "host",
            "mcp",
            "pine_studio",
            "service",
            "store",
            "sync",
            "trading",
            "ui",
            "workspace",
        ],
    ),
];

/// Every top-level module but the calendar, for the leaf that writes dates with it.
const EVERY_MODULE_BUT_CALENDAR: &[&str] = &[
    "app",
    "build_info",
    "clock",
    "crash_report",
    "format",
    "graphics",
    "host",
    "i18n",
    "lock",
    "mcp",
    "model",
    "native_bridge",
    "paths",
    "pine",
    "pine_studio",
    "platform",
    "service",
    "store",
    "sync",
    "trading",
    "ui",
    "workspace",
];

/// Every top-level module, for the leaves that may import none of them.
const EVERY_MODULE: &[&str] = &[
    "app",
    "build_info",
    "calendar",
    "clock",
    "crash_report",
    "format",
    "graphics",
    "host",
    "i18n",
    "lock",
    "mcp",
    "model",
    "native_bridge",
    "paths",
    "pine",
    "pine_studio",
    "platform",
    "service",
    "store",
    "sync",
    "trading",
    "ui",
    "workspace",
];

/// Imports that break [`FORBIDDEN_IMPORTS`] today, as `(file under src/, module imported)`. Each is
/// a known debt with its fix planned in `docs/architecture-refactor/plan.md`; the list only
/// shrinks. An entry that no longer breaks the rule fails the test too, so it is removed with the
/// fix.
const KNOWN_LAYERING_DEBT: &[(&str, &str)] = &[];

/// The top-level modules a file's non-test code names through `crate::`, including those inside
/// a `use crate::{a::.., b::..}` group.
fn crate_imports(source: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let code = production_code(source);
    let mut rest = code.as_str();
    while let Some(at) = rest.find("crate::") {
        rest = &rest[at + "crate::".len()..];
        if let Some(group) = rest.strip_prefix('{') {
            // The group's top level only: `a::{x, y}` contributes `a`, not `x` or `y`.
            let mut depth = 0usize;
            let mut top = String::new();
            for ch in group.chars() {
                match ch {
                    '{' => depth += 1,
                    '}' if depth == 0 => break,
                    '}' => depth -= 1,
                    _ if depth == 0 => top.push(ch),
                    _ => {}
                }
            }
            for item in top.split(',') {
                let head = identifier(item.trim_start());
                if !head.is_empty() {
                    found.insert(head);
                }
            }
        } else {
            let head = identifier(rest);
            if !head.is_empty() {
                found.insert(head);
            }
        }
    }
    found
}

fn identifier(text: &str) -> String {
    text.chars()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .collect()
}

#[test]
fn every_module_names_each_module_of_the_crate() {
    let lib = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs"))
        .expect("lib.rs readable");
    let declared: BTreeSet<&str> = lib
        .lines()
        .filter_map(|line| line.strip_prefix("mod ")?.strip_suffix(';'))
        .filter(|module| !["alloc_count", "layout_tests"].contains(module))
        .collect();
    let listed: BTreeSet<&str> = EVERY_MODULE.iter().copied().collect();
    assert_eq!(declared, listed, "keep EVERY_MODULE in step with lib.rs");
}

/// Every non-test `.rs` file of `module` (`src/<module>/` or the single file `src/<module>.rs`),
/// relative to `src/`.
fn module_sources(module: &str) -> Vec<(String, String)> {
    sources(module, false)
}

/// Every `.rs` file of `module`, its tests included.
fn module_sources_with_tests(module: &str) -> Vec<(String, String)> {
    sources(module, true)
}

fn sources(module: &str, with_tests: bool) -> Vec<(String, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let single = src.join(format!("{module}.rs"));
    if single.is_file() {
        let text = fs::read_to_string(&single).expect("source readable");
        return vec![(format!("{module}.rs"), text)];
    }
    let mut files = Vec::new();
    let mut pending = vec![src.join(module)];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir)
            .expect("source directory readable")
            .flatten()
        {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_test_file = name == "tests.rs" || name.ends_with("_tests.rs");
            if path.is_dir() {
                if with_tests || name != "tests" {
                    pending.push(path);
                }
            } else if name.ends_with(".rs") && (with_tests || !is_test_file) {
                let relative = path
                    .strip_prefix(&src)
                    .expect("under src")
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = fs::read_to_string(&path).expect("source readable");
                files.push((relative, text));
            }
        }
    }
    files.sort();
    files
}

#[test]
fn no_layer_imports_a_layer_above_it() {
    let mut offenders = Vec::new();
    let mut found_debt = BTreeSet::new();
    for (module, forbidden) in FORBIDDEN_IMPORTS {
        for (file, text) in module_sources(module) {
            for import in crate_imports(&text) {
                // A module's own paths (`crate::format::…` inside `format.rs`) are no dependency.
                let own = module.split('/').next() == Some(import.as_str());
                if own || !forbidden.contains(&import.as_str()) {
                    continue;
                }
                if KNOWN_LAYERING_DEBT.contains(&(file.as_str(), import.as_str())) {
                    found_debt.insert((file.clone(), import));
                } else {
                    offenders.push(format!("{file} imports crate::{import}"));
                }
            }
        }
    }
    let settled: Vec<String> = KNOWN_LAYERING_DEBT
        .iter()
        .filter(|(file, import)| !found_debt.contains(&((*file).to_owned(), (*import).to_owned())))
        .map(|(file, import)| format!("(\"{file}\", \"{import}\")"))
        .collect();
    assert!(
        offenders.is_empty(),
        "move the code to the layer it belongs in (docs/architecture/modules.md):\n{}",
        offenders.join("\n")
    );
    assert!(
        settled.is_empty(),
        "these no longer break the layering; remove them from KNOWN_LAYERING_DEBT:\n{}",
        settled.join("\n")
    );
}

/// What `service/market` may not name, as the path of a module or item and what a venue has
/// instead (`service::market::ports`). A segment ending in `*` is a prefix: `fetch_*` is every
/// `service::fetch_…`. The implementations the app runs on are in `service::wiring`, which is
/// where they are named; `service::for_source` and the `service::fetch_*` functions answer from
/// them, so a venue that calls one reaches the app's own wiring from inside it.
const PORTED_GLOBALS: &[(&[&str], &str)] = &[
    (&["crate", "service", "net", "http"], "the Http port"),
    (&["crate", "service", "net", "agent"], "the Http port"),
    (
        &["crate", "service", "net", "rate_limit"],
        "a Pace of the Http port",
    ),
    (&["ureq"], "the Http port"),
    (
        &["crate", "service", "cache", "lookup"],
        "the CacheStore port",
    ),
    (&["crate", "service", "keychain"], "the Credentials port"),
    (&["std", "time", "SystemTime"], "the Clock port"),
    (
        &["crate", "service", "wiring"],
        "the context the venue is built with",
    ),
    (
        &["crate", "service", "for_source"],
        "the venue the caller holds",
    ),
    (
        &["crate", "service", "fetch_*"],
        "the venue or the fetch the caller holds",
    ),
];

/// Uses of [`PORTED_GLOBALS`] that are not behind a port yet, as `(file under src/, path named)`.
/// Empty: every venue is behind its ports. The list only shrinks, and an entry that no longer
/// matches fails the test too.
const KNOWN_UNPORTED: &[(&str, &str)] = &[];

/// A name a `use` brings in: the path it stands for, and the name it is known by (`None` for a
/// glob or `as _`).
struct Import {
    path: Vec<String>,
    local: Option<String>,
}

/// What reading a file as Rust finds.
struct Survey {
    /// The characters of its test-only code: an item, field, parameter, match arm, statement or
    /// expression that carries `#[cfg(test)]`, attribute included.
    test_only: Vec<(usize, usize)>,
    /// Every path the production code names, resolved: a `use` leaf as it is written out, and a
    /// path in the code through the names the file's `use`s gave its first segment (`use a::b as c;
    /// c::d()` names `a::b::d`), however many `use`s it takes. `self::` and `super::` are
    /// resolved from where the file, or the inline module, sits.
    named: Vec<Vec<String>>,
}

/// Reads `source` the way the compiler does, leaving out its test-only code. `module` is where the
/// file sits (`["crate", "service", "market", "okx"]`).
fn survey(source: &str, module: &[String]) -> Survey {
    survey_code(source, module, false)
}

/// [`survey`], with the test-only code read as well: what a module's tests name moves with it.
fn survey_with_tests(source: &str, module: &[String]) -> Survey {
    survey_code(source, module, true)
}

fn survey_code(source: &str, module: &[String], with_tests: bool) -> Survey {
    let file = syn::parse_file(source).expect("source is Rust");
    let mut lines = vec![0];
    let mut total = 0;
    for ch in source.chars() {
        total += 1;
        if ch == '\n' {
            lines.push(total);
        }
    }
    let mut reader = Reader {
        module: module.to_vec(),
        lines,
        with_tests,
        test_only: Vec::new(),
        imports: Vec::new(),
        written: Vec::new(),
    };
    if !with_tests && file.attrs.iter().any(is_cfg_test) {
        reader.test_only.push((0, total));
    } else {
        reader.visit_file(&file);
    }
    let Reader {
        test_only,
        imports,
        written,
        ..
    } = reader;
    let mut named = Vec::new();
    for (at, import) in imports.iter().enumerate() {
        named.extend(through_imports(
            &imports,
            import.path.clone(),
            &mut vec![at],
        ));
    }
    for path in written {
        named.extend(through_imports(&imports, path, &mut Vec::new()));
    }
    Survey { test_only, named }
}

/// `path` with its first segment replaced by what an import stands for it, as every import that
/// is known by that name says. `entered` holds the imports being followed, so a name that is
/// imported under itself (`use a::b as b`) ends at the outer one.
fn through_imports(
    imports: &[Import],
    path: Vec<String>,
    entered: &mut Vec<usize>,
) -> Vec<Vec<String>> {
    let Some(first) = path.first() else {
        return vec![path];
    };
    let known_by_it: Vec<usize> = (0..imports.len())
        .filter(|at| !entered.contains(at) && imports[*at].local.as_ref() == Some(first))
        .collect();
    if known_by_it.is_empty() {
        return vec![path];
    }
    let mut resolved = Vec::new();
    for at in known_by_it {
        entered.push(at);
        for mut target in through_imports(imports, imports[at].path.clone(), entered) {
            target.extend(path[1..].iter().cloned());
            resolved.push(target);
        }
        entered.pop();
    }
    resolved
}

/// `#[cfg(test)]` and nothing else: `cfg(all(test, …))` and `cfg(not(test))` can be production.
fn is_cfg_test(attribute: &Attribute) -> bool {
    attribute.path().is_ident("cfg")
        && attribute
            .parse_args::<Ident>()
            .is_ok_and(|argument| argument == "test")
}

/// `path` as an absolute one when it starts at `self::` or `super::`.
fn absolute(module: &[String], path: Vec<String>) -> Vec<String> {
    match path.first().map(String::as_str) {
        Some("self") if path.len() > 1 => module
            .iter()
            .cloned()
            .chain(path.into_iter().skip(1))
            .collect(),
        Some("super") => {
            let up = path
                .iter()
                .take_while(|segment| *segment == "super")
                .count();
            let keep = module.len().saturating_sub(up);
            module[..keep]
                .iter()
                .cloned()
                .chain(path.into_iter().skip(up))
                .collect()
        }
        _ => path,
    }
}

/// The paths a macro's arguments name: the macro's own tokens are not parsed, so a path is a name
/// followed by `::` and names.
fn paths_in_tokens(tokens: TokenStream, found: &mut Vec<Vec<String>>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut at = 0;
    while at < trees.len() {
        match &trees[at] {
            TokenTree::Group(group) => {
                paths_in_tokens(group.stream(), found);
                at += 1;
            }
            TokenTree::Ident(first) => {
                let mut path = vec![first.to_string()];
                at += 1;
                while let [
                    TokenTree::Punct(one),
                    TokenTree::Punct(two),
                    TokenTree::Ident(next),
                    ..,
                ] = &trees[at..]
                {
                    if one.as_char() != ':' || two.as_char() != ':' {
                        break;
                    }
                    path.push(next.to_string());
                    at += 3;
                }
                found.push(path);
            }
            _ => at += 1,
        }
    }
}

/// Walks a file, leaving out what only tests use, and keeps what it needs to resolve the paths.
struct Reader {
    /// Where the code being read sits: the file's module, then the inline modules entered.
    module: Vec<String>,
    /// The index of the first character of each line, to turn a span into characters.
    lines: Vec<usize>,
    /// Whether test-only code is read like the rest.
    with_tests: bool,
    test_only: Vec<(usize, usize)>,
    imports: Vec<Import>,
    /// The paths the code writes, as written (after `self::` and `super::`).
    written: Vec<Vec<String>>,
}

impl Reader {
    /// Leaves `node` out when `attrs` make it test-only, and says so.
    fn is_test_only(&mut self, attrs: &[Attribute], node: &impl Spanned) -> bool {
        if self.with_tests || !attrs.iter().any(is_cfg_test) {
            return false;
        }
        let span = node.span();
        let from = self.lines[span.start().line - 1] + span.start().column;
        let to = self.lines[span.end().line - 1] + span.end().column;
        self.test_only.push((from, to));
        true
    }

    fn use_tree(&mut self, prefix: &[String], tree: &UseTree) {
        let mut import = |path: Vec<String>, local: Option<String>| {
            let path = absolute(&self.module, path);
            self.imports.push(Import { path, local });
        };
        let with = |name: &Ident| -> Vec<String> {
            prefix.iter().cloned().chain([name.to_string()]).collect()
        };
        match tree {
            UseTree::Path(inner) => {
                let deeper: Vec<String> = with(&inner.ident);
                self.use_tree(&deeper, &inner.tree);
            }
            UseTree::Name(name) if name.ident == "self" => {
                import(prefix.to_vec(), prefix.last().cloned());
            }
            UseTree::Name(name) => import(with(&name.ident), Some(name.ident.to_string())),
            UseTree::Rename(rename) => {
                let path = if rename.ident == "self" {
                    prefix.to_vec()
                } else {
                    with(&rename.ident)
                };
                let local = (rename.rename != "_").then(|| rename.rename.to_string());
                import(path, local);
            }
            UseTree::Glob(_) => import(
                prefix.iter().cloned().chain(["*".to_owned()]).collect(),
                None,
            ),
            UseTree::Group(group) => {
                for item in &group.items {
                    self.use_tree(prefix, item);
                }
            }
        }
    }
}

/// Overrides of [`Visit`] for every node that can carry attributes: the node and what is inside
/// it is skipped when it is test-only.
macro_rules! unless_test_only {
    ($($visit:ident: $node:ty,)*) => {$(
        fn $visit(&mut self, node: &'ast $node) {
            if !self.is_test_only(&node.attrs, node) {
                visit::$visit(self, node);
            }
        }
    )*};
}

impl<'ast> Visit<'ast> for Reader {
    unless_test_only! {
        visit_item_const: syn::ItemConst,
        visit_item_enum: syn::ItemEnum,
        visit_item_extern_crate: syn::ItemExternCrate,
        visit_item_fn: syn::ItemFn,
        visit_item_foreign_mod: syn::ItemForeignMod,
        visit_item_impl: syn::ItemImpl,
        visit_item_macro: syn::ItemMacro,
        visit_item_static: syn::ItemStatic,
        visit_item_struct: syn::ItemStruct,
        visit_item_trait: syn::ItemTrait,
        visit_item_trait_alias: syn::ItemTraitAlias,
        visit_item_type: syn::ItemType,
        visit_item_union: syn::ItemUnion,
        visit_impl_item_const: syn::ImplItemConst,
        visit_impl_item_fn: syn::ImplItemFn,
        visit_impl_item_macro: syn::ImplItemMacro,
        visit_impl_item_type: syn::ImplItemType,
        visit_trait_item_const: syn::TraitItemConst,
        visit_trait_item_fn: syn::TraitItemFn,
        visit_trait_item_macro: syn::TraitItemMacro,
        visit_trait_item_type: syn::TraitItemType,
        visit_foreign_item_fn: syn::ForeignItemFn,
        visit_foreign_item_macro: syn::ForeignItemMacro,
        visit_foreign_item_static: syn::ForeignItemStatic,
        visit_foreign_item_type: syn::ForeignItemType,
        visit_field: syn::Field,
        visit_variant: syn::Variant,
        visit_arm: syn::Arm,
        visit_field_value: syn::FieldValue,
        visit_field_pat: syn::FieldPat,
        visit_local: syn::Local,
        visit_stmt_macro: syn::StmtMacro,
        visit_bare_fn_arg: syn::BareFnArg,
        visit_pat_type: syn::PatType,
        visit_receiver: syn::Receiver,
        visit_type_param: syn::TypeParam,
        visit_lifetime_param: syn::LifetimeParam,
        visit_const_param: syn::ConstParam,
        visit_expr_array: syn::ExprArray,
        visit_expr_assign: syn::ExprAssign,
        visit_expr_async: syn::ExprAsync,
        visit_expr_await: syn::ExprAwait,
        visit_expr_binary: syn::ExprBinary,
        visit_expr_block: syn::ExprBlock,
        visit_expr_break: syn::ExprBreak,
        visit_expr_call: syn::ExprCall,
        visit_expr_cast: syn::ExprCast,
        visit_expr_closure: syn::ExprClosure,
        visit_expr_const: syn::ExprConst,
        visit_expr_continue: syn::ExprContinue,
        visit_expr_field: syn::ExprField,
        visit_expr_for_loop: syn::ExprForLoop,
        visit_expr_group: syn::ExprGroup,
        visit_expr_if: syn::ExprIf,
        visit_expr_index: syn::ExprIndex,
        visit_expr_infer: syn::ExprInfer,
        visit_expr_let: syn::ExprLet,
        visit_expr_lit: syn::ExprLit,
        visit_expr_loop: syn::ExprLoop,
        visit_expr_macro: syn::ExprMacro,
        visit_expr_match: syn::ExprMatch,
        visit_expr_method_call: syn::ExprMethodCall,
        visit_expr_paren: syn::ExprParen,
        visit_expr_path: syn::ExprPath,
        visit_expr_range: syn::ExprRange,
        visit_expr_raw_addr: syn::ExprRawAddr,
        visit_expr_reference: syn::ExprReference,
        visit_expr_repeat: syn::ExprRepeat,
        visit_expr_return: syn::ExprReturn,
        visit_expr_struct: syn::ExprStruct,
        visit_expr_try: syn::ExprTry,
        visit_expr_try_block: syn::ExprTryBlock,
        visit_expr_tuple: syn::ExprTuple,
        visit_expr_unary: syn::ExprUnary,
        visit_expr_unsafe: syn::ExprUnsafe,
        visit_expr_while: syn::ExprWhile,
        visit_expr_yield: syn::ExprYield,
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        if self.is_test_only(&node.attrs, node) {
            return;
        }
        self.module.push(node.ident.to_string());
        visit::visit_item_mod(self, node);
        self.module.pop();
    }

    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        if !self.is_test_only(&node.attrs, node) {
            self.use_tree(&[], &node.tree);
        }
    }

    fn visit_path(&mut self, node: &'ast syn::Path) {
        let path = node
            .segments
            .iter()
            .map(|segment| segment.ident.to_string());
        self.written.push(absolute(&self.module, path.collect()));
        visit::visit_path(self, node);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        visit::visit_macro(self, node);
        let mut inside = Vec::new();
        paths_in_tokens(node.tokens.clone(), &mut inside);
        self.written
            .extend(inside.into_iter().map(|path| absolute(&self.module, path)));
    }
}

/// The source without its `#[cfg(test)]` code (a test module, inline or declared with `mod
/// tests;`, a helper only tests use, a field, a parameter, a match arm or a statement), and with
/// comment lines left out (doc links name other layers without depending on them). Tests import
/// fixtures from anywhere; what follows a test item is still production code.
fn production_code(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut kept = String::new();
    let mut copied = 0;
    for (from, to) in survey(source, &[]).test_only {
        kept.extend(&chars[copied..from]);
        copied = to;
    }
    kept.extend(&chars[copied..]);
    kept.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The forbidden paths `source` names, as written in [`PORTED_GLOBALS`] (`a::b::c`), with what to
/// ask instead. A glob import of a module that holds a forbidden one counts.
fn ported_globals_named(source: &str, module: &[String]) -> BTreeMap<String, &'static str> {
    let mut found = BTreeMap::new();
    for path in survey(source, module).named {
        for (forbidden, port) in PORTED_GLOBALS {
            let glob = path.last().is_some_and(|last| last == "*");
            let head: &[String] = if glob { &path[..path.len() - 1] } else { &path };
            let matches = forbidden.iter().enumerate().all(|(index, wanted)| {
                match (head.get(index), wanted.strip_suffix('*')) {
                    (Some(segment), Some(prefix)) => segment.starts_with(prefix),
                    (Some(segment), None) => segment == wanted,
                    // A glob stops short: it brings in what is below it.
                    (None, _) => glob,
                }
            });
            if matches {
                found.insert(forbidden.join("::"), *port);
            }
        }
    }
    found
}

/// The module a file under `src/` declares: `service/market/okx.rs` is `crate::service::market::okx`
/// and `service/market/ports/mod.rs` is `crate::service::market::ports`.
fn module_of(file: &str) -> Vec<String> {
    let mut module = vec!["crate".to_owned()];
    module.extend(file.trim_end_matches(".rs").split('/').map(str::to_owned));
    if module.last().is_some_and(|last| last == "mod") {
        module.pop();
    }
    module
}

/// What a layer may not name, as `(module under src/, path, what it does instead)`. Unlike
/// [`FORBIDDEN_IMPORTS`] these are paths of any crate, and a path counts however it is written (a
/// `use`, a group, an alias or in the code). The service layer draws nothing: a job that wants a
/// frame calls the [`Notify`](crate::service::notify::Notify) it was given. The views' use of the
/// market code is [`VIEWS_MAY_NAME_OF_THE_MARKET`].
const FORBIDDEN_PATHS: &[(&str, &[&str], &str)] = &[
    ("service", &["egui"], "call a Notify to ask for a frame"),
    ("service", &["eframe"], "call a Notify to ask for a frame"),
    (
        "service/discovery",
        &["crate", "service", "market", "coingecko"],
        "ask the venue's capability (`for_source(..).coins()`), not its module",
    ),
    (
        "service/image",
        &["crate", "service", "market", "coingecko"],
        "ask the venue's capability (`for_source(..).coins()`), not its module",
    ),
];

/// Uses of [`FORBIDDEN_PATHS`] that remain, as `(file under src/, path named)`. These hand egui
/// the pictures it shows (decoded images, textures, image loaders, the Screenshot Studio's
/// pixels), which is drawing, and are to move into `ui/`. The list only shrinks, and an entry that
/// no longer matches fails the test too.
const KNOWN_FORBIDDEN_PATHS: &[(&str, &str)] = &[
    ("service/annotation/asset_host.rs", "eframe"),
    ("service/annotation/ingest.rs", "eframe"),
    ("service/cache/control.rs", "eframe"),
    ("service/image/loader.rs", "eframe"),
    ("service/snapshot/export.rs", "eframe"),
    ("service/snapshot/job.rs", "eframe"),
    ("service/snapshot/providers/imgbb.rs", "eframe"),
    ("service/snapshot/providers/mod.rs", "eframe"),
    ("service/snapshot/raster.rs", "eframe"),
    ("service/snapshot/upload.rs", "eframe"),
];

/// Whether `source` names `forbidden` or anything below it, however it is written.
fn names_path(source: &str, module: &[String], forbidden: &[&str]) -> bool {
    survey(source, module)
        .named
        .iter()
        .any(|path| reaches(path, forbidden))
}

/// Whether a resolved `path` names `target` or something below it. A glob reaches whatever its
/// head is a prefix of (`use crate::service::*;` reaches `crate::service::market`).
fn reaches(path: &[String], target: &[&str]) -> bool {
    let glob = path.last().is_some_and(|last| last == "*");
    let head = if glob { &path[..path.len() - 1] } else { path };
    let shared = head.len().min(target.len());
    let below_the_glob = glob && head.len() < target.len();
    let inside = head.len() >= target.len();
    (below_the_glob || inside) && head[..shared] == target[..shared]
}

#[test]
fn a_forbidden_path_is_found_however_it_is_written() {
    let market = ["crate", "service", "market"];
    let names = |source: &str| names_path(source, &module_of("ui/chart/mod.rs"), &market);
    assert!(names("use crate::service::market::cmc::LatestReading;"));
    assert!(names("use crate::service::{ProviderError, market::error};"));
    assert!(names(
        "use crate::service as s;\nfn f() { s::market::fx(); }"
    ));
    assert!(names("fn f() { crate::service::market::fx(); }"));
    assert!(names("use crate::service::*;\nfn f() { market::fx(); }"));
    assert!(!names("#[cfg(test)]\nuse crate::service::market::fx;"));
    assert!(!names("use crate::service::{ProviderError, fetch_klines};"));
    assert!(!names("use crate::model::market::cmc;"));
    // A bound that captures a lifetime is no import.
    assert!(!names(
        "fn f<'a>() -> impl Iterator<Item = u8> + use<'a> { x() }"
    ));
}

#[test]
fn layers_name_only_what_they_may() {
    let mut offenders = Vec::new();
    let mut found_debt = BTreeSet::new();
    for (module, forbidden, instead) in FORBIDDEN_PATHS {
        let named = forbidden.join("::");
        for (file, text) in module_sources(module) {
            if !names_path(&text, &module_of(&file), forbidden) {
                continue;
            }
            if KNOWN_FORBIDDEN_PATHS.contains(&(file.as_str(), named.as_str())) {
                found_debt.insert((file, named.clone()));
            } else {
                offenders.push(format!("{file} names `{named}`: {instead}"));
            }
        }
    }
    let settled: Vec<String> = KNOWN_FORBIDDEN_PATHS
        .iter()
        .filter(|(file, path)| !found_debt.contains(&((*file).to_owned(), (*path).to_owned())))
        .map(|(file, path)| format!("(\"{file}\", \"{path}\")"))
        .collect();
    assert!(
        offenders.is_empty(),
        "a layer names what belongs to another (docs/architecture/modules.md):\n{}",
        offenders.join("\n")
    );
    assert!(
        settled.is_empty(),
        "these no longer name it; remove them from KNOWN_FORBIDDEN_PATHS:\n{}",
        settled.join("\n")
    );
}

/// What the views may name of `service::market`: the types it defines for the answers they show (a
/// search hit, a prediction market's event, why a provider failed) and for a request they make.
/// The venues, their capabilities and their ports are the services' to know: a view asks a
/// `service::` function, a host or `service::discovery`.
const VIEWS_MAY_NAME_OF_THE_MARKET: &[&[&str]] = &[
    &["crate", "service", "market", "error", "ErrorKind"],
    &["crate", "service", "market", "error", "ProviderError"],
    &[
        "crate",
        "service",
        "market",
        "venue",
        "candles",
        "CandleRequest",
    ],
    &["crate", "service", "market", "venue", "candles", "Span"],
    &["crate", "service", "market", "venue", "search", "EventInfo"],
    &[
        "crate",
        "service",
        "market",
        "venue",
        "search",
        "EventStats",
    ],
    &[
        "crate",
        "service",
        "market",
        "venue",
        "search",
        "NAME_SEPARATOR",
    ],
    &[
        "crate",
        "service",
        "market",
        "venue",
        "search",
        "SearchResult",
    ],
];

#[test]
fn views_name_only_the_types_the_market_defines_for_them() {
    let market = ["crate", "service", "market"];
    let mut offenders = Vec::new();
    for module in VIEW_MODULES {
        for (file, text) in module_sources(module) {
            for path in survey(&text, &module_of(&file)).named {
                let allowed = VIEWS_MAY_NAME_OF_THE_MARKET
                    .iter()
                    .any(|allowed| reaches(&path, allowed));
                if reaches(&path, &market) && !allowed {
                    offenders.push(format!("{file} names `{}`", path.join("::")));
                }
            }
        }
    }
    offenders.sort();
    offenders.dedup();
    assert!(
        offenders.is_empty(),
        "a view asks a `service::` function, a host or `service::discovery`; the venues are the \
         services' to know (VIEWS_MAY_NAME_OF_THE_MARKET):\n{}",
        offenders.join("\n")
    );
}

#[test]
fn venues_reach_the_world_only_through_their_ports() {
    let mut offenders = Vec::new();
    let mut found_debt = BTreeSet::new();
    for (file, text) in module_sources("service/market") {
        for (global, port) in ported_globals_named(&text, &module_of(&file)) {
            if KNOWN_UNPORTED.contains(&(file.as_str(), global.as_str())) {
                found_debt.insert((file.clone(), global));
            } else {
                offenders.push(format!("{file} names `{global}`: ask {port}"));
            }
        }
    }
    let settled: Vec<String> = KNOWN_UNPORTED
        .iter()
        .filter(|(file, global)| !found_debt.contains(&((*file).to_owned(), (*global).to_owned())))
        .map(|(file, global)| format!("(\"{file}\", \"{global}\")"))
        .collect();
    assert!(
        offenders.is_empty(),
        "a venue is given its ports (docs/agent-guides/market-data.md):\n{}",
        offenders.join("\n")
    );
    assert!(
        settled.is_empty(),
        "these are behind a port now; remove them from KNOWN_UNPORTED:\n{}",
        settled.join("\n")
    );
}

/// What the market code is built from and may name of the rest of the app, as module paths: the
/// pure types (`model::market`: sources, timeframes, candles and their buckets, symbols, quotes;
/// `model::exchange`; the order book, liquidation and taker-flow models) and the two leaves they
/// stand on (`calendar`, `lock`). The root re-exports of `model` are the types of `model::market`
/// under a shorter name. Nothing here knows I/O, i18n, a view or another layer.
///
/// This is the set that moves into the crate of pure market types, and `service::market` is what
/// moves into the crate of venues, which depends on it and on nothing else of the app. The app
/// depends on both: it asks the venues through their ports and capabilities and answers them with
/// its wiring (`service::wiring`).
const MARKET_CORE: &[&[&str]] = &[
    &["crate", "calendar"],
    &["crate", "lock"],
    &["crate", "model", "market"],
    &["crate", "model", "exchange"],
    &["crate", "model", "depth"],
    &["crate", "model", "liquidation"],
    &["crate", "model", "taker_flow"],
    &["crate", "model", "DataSource"],
    &["crate", "model", "InstrumentId"],
    &["crate", "model", "Kline"],
    &["crate", "model", "Listing"],
    &["crate", "model", "PmSeries"],
    &["crate", "model", "TimeUnit"],
    &["crate", "model", "Timeframe"],
    &["crate", "model", "VenueSymbol"],
];

/// The directories and files under `src/` that [`MARKET_CORE`] is made of.
const MARKET_CORE_FILES: &[&str] = &[
    "calendar",
    "lock",
    "model/market",
    "model/exchange",
    "model/depth",
    "model/liquidation",
    "model/taker_flow",
];

/// What neither the core nor the venues may name, whichever crate it is in: drawing, the network
/// and the file system are the app's, reached through a port.
const MARKET_NEVER_NAMES: &[&[&str]] = &[
    &["egui"],
    &["eframe"],
    &["tungstenite"],
    &["ureq"],
    &["std", "fs"],
    &["std", "net"],
    &["std", "process"],
];

/// Whether `path` is `allowed` or something inside it (a glob counts only when it is inside).
fn is_within(path: &[String], allowed: &[&str]) -> bool {
    let glob = path.last().is_some_and(|last| last == "*");
    let head = if glob { &path[..path.len() - 1] } else { path };
    head.len() >= allowed.len() && head[..allowed.len()] == *allowed
}

/// What `source`, at `module`, names of the crate outside `inside` (the module it belongs to) and
/// outside [`MARKET_CORE`], and of [`MARKET_NEVER_NAMES`], tests included.
fn names_beyond_the_market(source: &str, module: &[String], inside: &[&str]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for path in survey_with_tests(source, module).named {
        let never = MARKET_NEVER_NAMES.iter().any(|name| reaches(&path, name));
        let crate_path = path.first().is_some_and(|first| first == "crate");
        // `pub(crate)` names the crate and nothing in it.
        let only_visibility = path.len() == 1;
        let allowed =
            is_within(&path, inside) || MARKET_CORE.iter().any(|core| is_within(&path, core));
        if never || (crate_path && !only_visibility && !allowed) {
            found.insert(path.join("::"));
        }
    }
    found
}

#[test]
fn the_market_code_names_only_itself_and_the_core() {
    let mut offenders = Vec::new();
    for (file, text) in module_sources_with_tests("service/market") {
        for name in
            names_beyond_the_market(&text, &module_of(&file), &["crate", "service", "market"])
        {
            offenders.push(format!("{file} names `{name}`"));
        }
    }
    assert!(
        offenders.is_empty(),
        "service::market is built from MARKET_CORE and itself, so it can move into a crate of its \
         own (docs/agent-guides/market-data.md): what it needs of the app is a port, a capability \
         or a type it defines; a test of the app's wiring is the app's:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_core_names_only_itself() {
    let mut offenders = Vec::new();
    for module in MARKET_CORE_FILES {
        let inside: Vec<&str> = ["crate"].into_iter().chain(module.split('/')).collect();
        for (file, text) in module_sources_with_tests(module) {
            for name in names_beyond_the_market(&text, &module_of(&file), &inside) {
                offenders.push(format!("{file} names `{name}`"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "the core is pure: it imports no i18n, format, service, host, view or other model, only \
         MARKET_CORE (docs/agent-guides/market-data.md). Words for its types are in \
         `model::labels`:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn what_the_market_may_not_name_is_found_however_it_is_written() {
    let at = module_of("service/market/okx/quotes.rs");
    let beyond = |source: &str| {
        names_beyond_the_market(source, &at, &["crate", "service", "market"])
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert!(beyond("use crate::model::market::bucket::FoldPlan;").is_empty());
    assert!(beyond("use crate::model::{DataSource, Kline, Timeframe};").is_empty());
    assert!(beyond("use crate::service::market::error::ProviderError;").is_empty());
    assert!(beyond("use super::wire::result_of;\nfn f() { crate::lock::lock(&m); }").is_empty());
    assert!(beyond("pub(crate) fn f() {}").is_empty());
    assert_eq!(
        beyond("use crate::service::net::ws::Session;"),
        ["crate::service::net::ws::Session"]
    );
    assert_eq!(
        beyond("use crate::{model::PriceFormat, i18n::tr};"),
        ["crate::i18n::tr", "crate::model::PriceFormat"]
    );
    assert_eq!(
        beyond("use crate::service as app;\nfn f() { app::fetch_klines(); }"),
        ["crate::service", "crate::service::fetch_klines"]
    );
    assert_eq!(beyond("use crate::model::*;"), ["crate::model::*"]);
    assert_eq!(
        beyond("#[cfg(test)]\nmod tests { use crate::service::wiring::venues; }"),
        ["crate::service::wiring::venues"]
    );
    assert_eq!(beyond("fn f() { egui::Ui::new(); }"), ["egui::Ui::new"]);
    assert_eq!(beyond("use std::fs;"), ["std::fs"]);
}

/// The app's engines that run on the venues: the quote engine, the candle feed, the depth,
/// liquidation and taker-flow feeds, the lease and thread runner they share, and what is offered
/// over every venue before a market is chosen (`discovery`). They ask the venues; a venue
/// defines what it gives them (the capability traits and the types those mention, in
/// `service::market::venue`) and never names one, so the engines can change and the venues move out
/// of the app with them untouched.
const ENGINES_ABOVE_THE_VENUES: &[&[&str]] = &[
    &["crate", "service", "depth"],
    &["crate", "service", "discovery"],
    &["crate", "service", "liquidation"],
    &["crate", "service", "live"],
    &["crate", "service", "stream"],
    &["crate", "service", "taker_flow"],
    &["crate", "service", "watchlist_quotes"],
];

/// The engines `source` names, as the path of their module (`a::b::c`), however it is written (a
/// `use`, a group, an alias, a relative path or the path in the code). A glob import of a module
/// that holds an engine names it, as it does for [`ported_globals_named`].
fn engines_named(source: &str, module: &[String]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for path in survey(source, module).named {
        for engine in ENGINES_ABOVE_THE_VENUES {
            if reaches(&path, engine) {
                found.insert(engine.join("::"));
            }
        }
    }
    found
}

#[test]
fn venues_do_not_import_the_engines_built_on_them() {
    let mut offenders = Vec::new();
    for (file, text) in module_sources("service/market") {
        for engine in engines_named(&text, &module_of(&file)) {
            offenders.push(format!(
                "{file} names `{engine}`: the venue defines what the engine asks of it"
            ));
        }
    }
    assert!(
        offenders.is_empty(),
        "an engine depends on the venues, never the other way round \
         (docs/agent-guides/market-data.md):\n{}",
        offenders.join("\n")
    );
}

#[test]
fn an_engine_is_found_through_braces_aliases_and_relative_names() {
    let found = |source: &str| {
        engines_named(source, &module_of("service/market/bybit/quotes.rs"))
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found("use crate::service::watchlist_quotes::provider::bybit_ticker;"),
        ["crate::service::watchlist_quotes"]
    );
    assert_eq!(
        found("use crate::service::{depth::DepthVenue, stream::Worker};"),
        ["crate::service::depth", "crate::service::stream"]
    );
    assert_eq!(
        found("use crate::service::taker_flow as flow;\nfn f() { flow::trade_socket(); }"),
        ["crate::service::taker_flow"]
    );
    assert_eq!(
        found("fn f() { super::super::super::liquidation::LiquidationFeed::start(); }"),
        ["crate::service::liquidation"],
        "this file is in `market::bybit`, so three `super`s reach `service`"
    );
    // A glob brings in what is below it, however many `super`s it takes to reach.
    assert_eq!(
        found("use super::super::super::*;\nfn f() { stream::Worker::new(); }"),
        [
            "crate::service::depth",
            "crate::service::discovery",
            "crate::service::liquidation",
            "crate::service::live",
            "crate::service::stream",
            "crate::service::taker_flow",
            "crate::service::watchlist_quotes",
        ]
    );
    assert_eq!(
        found("use crate::service::*;"),
        [
            "crate::service::depth",
            "crate::service::discovery",
            "crate::service::liquidation",
            "crate::service::live",
            "crate::service::stream",
            "crate::service::taker_flow",
            "crate::service::watchlist_quotes",
        ]
    );
    assert_eq!(
        found("use crate::service::stream::*;"),
        ["crate::service::stream"]
    );
    // Test-only code is left out at any depth, and what follows it is still read.
    assert_eq!(
        found(
            "struct S {\n\
                 #[cfg(test)]\n\
                 seen: u8,\n\
                 feed: crate::service::live::LiveFeed,\n\
             }"
        ),
        ["crate::service::live"],
        "a field ends at its comma, not at the struct's brace"
    );
    assert_eq!(
        found(
            "fn f(#[cfg(test)] p: u8, w: u8) { crate::service::stream::Worker::new(); }\n\
             #[cfg(test)]\n\
             fn g(a: u8) { crate::service::depth::Book::new(); }"
        ),
        ["crate::service::stream"],
        "a parameter ends at its comma, not at the parenthesis"
    );
    assert_eq!(
        found(
            "fn f(x: u8) -> u8 {\n\
                 match x {\n\
                     #[cfg(test)]\n\
                     0 => 1,\n\
                     _ => crate::service::stream::go(),\n\
                 }\n\
             }"
        ),
        ["crate::service::stream"],
        "an arm without braces ends at its comma"
    );
    assert_eq!(
        found(
            "#[cfg(test)]\n\
             use crate::service::depth::Book;\n\
             fn f() {\n\
                 #[cfg(test)]\n\
                 crate::service::taker_flow::trade_socket();\n\
                 #[cfg(test)]\n\
                 let _ = crate::service::liquidation::feed();\n\
                 crate::service::live::start();\n\
             }"
        ),
        ["crate::service::live"]
    );
    assert_eq!(
        found("#[cfg(all(test, unix))]\nfn f() { crate::service::stream::go(); }"),
        ["crate::service::stream"],
        "only `cfg(test)` itself is a test"
    );
    // A `use` starts at what an earlier `use` imported, in whichever order they are written.
    assert_eq!(
        found("use crate::service;\nuse service::stream::Worker;\nfn f() { Worker::new(); }"),
        ["crate::service::stream"]
    );
    assert_eq!(
        found("use service::stream::Worker;\nuse crate::service;\nfn f() { Worker::new(); }"),
        ["crate::service::stream"]
    );
    assert_eq!(
        found("use crate::service as s;\nuse s::depth as d;\nfn f() { d::Book::new(); }"),
        ["crate::service::depth"]
    );
    assert_eq!(
        found("use crate::service::stream as stream;\nfn f() { stream::go(); }"),
        ["crate::service::stream"],
        "a name imported under itself is not followed forever"
    );
    // Macro arguments are paths too, and so is a module declared inline.
    assert_eq!(
        found("fn f() { println!(\"{:?}\", crate::service::stream::Worker::new()); }"),
        ["crate::service::stream"]
    );
    assert_eq!(
        found("mod inner { use super::super::super::super::depth::Book; }"),
        ["crate::service::depth"],
        "an inline module is one `super` further from `service`"
    );
    // The venues' own modules that read alike are no engine.
    assert!(
        found(
            "use super::*;\n\
             use crate::service::market::*;\n\
             use super::depth::Book;\n\
             use crate::service::market::venue::depth::DepthVenue;\n\
             use crate::service::market::venue::streams::CandleStream;\n\
             use crate::service::market::venue::socket::Session;"
        )
        .is_empty()
    );
}

#[test]
fn production_code_leaves_out_only_the_test_items() {
    let source = "use a::b;\n\
        #[cfg(test)]\n\
        mod tests;\n\
        use crate::service::depth::DepthFeed;\n\
        // use crate::service::stream;\n\
        #[cfg(test)]\n\
        mod more {\n\
            const BRACE: &str = \"}\";\n\
            use crate::service::taker_flow;\n\
        }\n\
        #[cfg(test)]\n\
        use crate::service::liquidation;\n\
        struct S {\n\
            #[cfg(test)]\n\
            seen: u8,\n\
        }\n\
        #[cfg(test)]\n\
        fn helper() -> [u8; 2] { [0; 2] }\n\
        struct Fields {\n\
            #[cfg(test)]\n\
            probe: Probe,\n\
            feed: Feed,\n\
        }\n\
        fn params(#[cfg(test)] spy: Spy, kept_param: u8) {}\n\
        fn arms(x: u8) -> u8 {\n\
            match x {\n\
                #[cfg(test)]\n\
                0 => spied(),\n\
                _ => kept_arm(),\n\
            }\n\
        }\n\
        fn statements() {\n\
            #[cfg(test)]\n\
            let seen = spied_statement();\n\
            #[cfg(test)]\n\
            spied_call();\n\
            kept_statement();\n\
            let _ = Point { #[cfg(test)] spied_field: 0, kept_field: 1 };\n\
        }\n\
        #[cfg(all(test, unix))]\n\
        fn only_some_tests() {}\n\
        #[cfg(not(test))]\n\
        fn not_a_test() {}\n\
        fn kept() {}";
    let code = production_code(source);
    assert!(code.contains("use a::b;"));
    assert!(
        code.contains("use crate::service::depth::DepthFeed;"),
        "what follows `mod tests;` is production code"
    );
    assert!(code.contains("fn kept() {}") && code.contains("struct S {"));
    for left_out in [
        "taker_flow",
        "liquidation",
        "helper",
        "BRACE",
        "service::stream",
        "probe",
        "Probe",
        "spy",
        "spied",
        "seen",
    ] {
        assert!(
            !code.contains(left_out),
            "{left_out} is not production code"
        );
    }
    // What stays: the next field, parameter, arm and statement, and the `cfg`s that are not
    // exactly `cfg(test)`.
    for kept in [
        "feed: Feed",
        "kept_param",
        "kept_arm()",
        "kept_statement()",
        "kept_field",
        "only_some_tests",
        "not_a_test",
    ] {
        assert!(code.contains(kept), "{kept} is production code");
    }
}

#[test]
fn the_detection_follows_a_path_through_braces_aliases_and_relative_names() {
    let found = |source: &str| ported_globals_named(source, &module_of("service/market/okx.rs"));
    let names = |source: &str| found(source).into_keys().collect::<Vec<_>>();
    // A braced import, with the other names beside it.
    assert_eq!(
        names("use crate::service::net::http::{Retry, get_text};"),
        ["crate::service::net::http"]
    );
    assert_eq!(
        names("use crate::service::cache::lookup::{self, Hit};"),
        ["crate::service::cache::lookup"]
    );
    // A group of modules, a rename, and the module reached through its parent.
    assert_eq!(
        names("use crate::service::net::{http, rate_limit as limits};"),
        [
            "crate::service::net::http",
            "crate::service::net::rate_limit"
        ]
    );
    assert_eq!(
        names("use crate::service::net;\nfn f() { net::http::get_text(); }"),
        ["crate::service::net::http"]
    );
    // An alias for a module, used where the call is.
    assert_eq!(
        names("use crate::service::net::http as transport;\nfn f() { transport::get_text(); }"),
        ["crate::service::net::http"]
    );
    // The path written out in the code, relative paths and external crates.
    assert_eq!(
        names("fn f() { let _ = crate::service::keychain::api_keys::cmc_api_key(); }"),
        ["crate::service::keychain"]
    );
    assert_eq!(
        names("fn f() { let _ = super::super::net::http::get_text; }"),
        ["crate::service::net::http"],
        "this file is in `market`, so two `super`s reach `service`"
    );
    assert_eq!(
        names("use super::super::keychain::api_keys;"),
        ["crate::service::keychain"]
    );
    assert_eq!(names("fn f() { ureq::get(url); }"), ["ureq"]);
    assert_eq!(
        names("use std::time::{Duration, SystemTime};\nfn f() { SystemTime::now(); }"),
        ["std::time::SystemTime"]
    );
    // The production wiring, whether by its function or its module.
    assert_eq!(
        names("use crate::service::{self, for_source};\nfn f() { service::fetch_klines(); }"),
        ["crate::service::fetch_*", "crate::service::for_source"]
    );
    assert_eq!(
        names("use crate::service::wiring::venues;"),
        ["crate::service::wiring"]
    );
    // A glob brings in what is below it.
    assert_eq!(
        names("use crate::service::net::*;"),
        [
            "crate::service::net::agent",
            "crate::service::net::http",
            "crate::service::net::rate_limit"
        ]
    );
    // What is no dependency: the ports, a message, a comment, a lifetime and a char.
    assert!(
        found(
            "use super::ports::http::{Http, Request};\n\
             use crate::service::market::url::encode_component;\n\
             // use crate::service::net::http;\n\
             /* crate::service::keychain */\n\
             const WHY: &str = \"crate::service::net::http::get_text\";\n\
             const RAW: &str = r#\"ureq::get\"#;\n\
             fn f<'a>(x: &'a str) -> char { '\"' }"
        )
        .is_empty()
    );
}

#[test]
fn venues_are_built_only_by_the_wiring_and_tests() {
    let mut offenders = Vec::new();
    for module in EVERY_MODULE {
        for (file, text) in module_sources(module) {
            if file != "service/wiring/mod.rs"
                && file != "service/market/venues.rs"
                && production_code(&text).contains("Venues::new(")
            {
                offenders.push(file);
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "a second set of venues holds catalogs the cache clearing never reaches; ask \
         `service::wiring::venues()`:\n{}",
        offenders.join("\n")
    );
}

/// Modules that never draw: they hand views data and take actions back, so no egui surface (a
/// `Ui`, a window or a panel) appears in them. A `Context` to request a repaint or upload a texture
/// is fine.
const NON_DRAWING_MODULES: &[&str] = &[
    "host", "mcp", "model", "pine", "service", "store", "sync", "trading",
];

/// What drawing code names.
const DRAWING_SURFACES: &[&str] = &[
    "egui::Ui",
    "&mut Ui",
    "egui::Window",
    "egui::Area",
    "egui::Modal",
    "egui::CentralPanel",
    "egui::SidePanel",
    "egui::TopBottomPanel",
];

/// Files under [`NON_DRAWING_MODULES`] that draw today, each planned to move into `ui/` in
/// `docs/architecture-refactor/plan.md`. The list only shrinks.
const KNOWN_DRAWING_DEBT: &[&str] = &[];

#[test]
fn nothing_outside_the_view_layers_draws() {
    let mut offenders = Vec::new();
    let mut drawing = BTreeSet::new();
    for module in NON_DRAWING_MODULES {
        for (file, text) in module_sources(module) {
            let code = production_code(&text);
            if !DRAWING_SURFACES
                .iter()
                .any(|surface| code.contains(surface))
            {
                continue;
            }
            if KNOWN_DRAWING_DEBT.contains(&file.as_str()) {
                drawing.insert(file);
            } else {
                offenders.push(file);
            }
        }
    }
    let settled: Vec<&str> = KNOWN_DRAWING_DEBT
        .iter()
        .copied()
        .filter(|file| !drawing.contains(*file))
        .collect();
    assert!(
        offenders.is_empty(),
        "views belong in ui/; hand the view data and take its actions back:\n{}",
        offenders.join("\n")
    );
    assert!(
        settled.is_empty(),
        "these no longer draw; remove them from KNOWN_DRAWING_DEBT:\n{}",
        settled.join("\n")
    );
}

/// The view layers: they hold the `work_queue::Pending` a host or service handed them and never
/// start background work of their own (`docs/agent-guides/core.md`, Background work).
const VIEW_MODULES: &[&str] = &["pine_studio", "ui"];

/// What starting background work by hand looks like.
const OWN_THREADS: &[&str] = &[
    "thread::spawn",
    "thread::Builder",
    "mpsc::channel",
    "mpsc::sync_channel",
];

/// Views that run a thread of their own, each with the reason `Pending` does not fit.
const KNOWN_OWN_THREADS: &[(&str, &str)] = &[(
    "pine_studio/ai/mod.rs",
    "the assistant's run streams many progress events and can be cancelled; Pending carries one answer",
)];

#[test]
fn views_start_no_background_work_of_their_own() {
    let mut offenders = Vec::new();
    let mut found = BTreeSet::new();
    for module in VIEW_MODULES {
        for (file, text) in module_sources(module) {
            let code = production_code(&text);
            if !OWN_THREADS.iter().any(|pattern| code.contains(pattern)) {
                continue;
            }
            if KNOWN_OWN_THREADS.iter().any(|(known, _)| *known == file) {
                found.insert(file);
            } else {
                offenders.push(file);
            }
        }
    }
    let settled: Vec<&str> = KNOWN_OWN_THREADS
        .iter()
        .map(|(file, _)| *file)
        .filter(|file| !found.contains(*file))
        .collect();
    assert!(
        offenders.is_empty(),
        "run the job through service::work_queue (start, start_for, start_search) and poll the Pending:\n{}",
        offenders.join("\n")
    );
    assert!(
        settled.is_empty(),
        "these no longer start threads; remove them from KNOWN_OWN_THREADS:\n{}",
        settled.join("\n")
    );
}
