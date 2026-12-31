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

/// The source roots of the workspace: the app's `src/` and each market crate's.
fn source_roots() -> Vec<PathBuf> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    vec![
        manifest.join("src"),
        manifest.join("crates/market-core/src"),
        manifest.join("crates/market/src"),
        manifest.join("crates/calendar/src"),
        manifest.join("crates/bars/src"),
        manifest.join("crates/pine/src"),
        manifest.join("crates/doji/src"),
    ]
}

/// Every directory under the source roots, with the names of the `.rs` files and the
/// subdirectories in it.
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
    for root in source_roots() {
        walk(&root, &mut found);
    }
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
        "service",
        &["app", "host", "mcp", "sync", "ui", "workspace"],
    ),
    (
        "store",
        &["app", "host", "pine_studio", "service", "ui", "workspace"],
    ),
    ("sync", &["app", "host", "ui", "workspace"]),
    // What a record is and which tables sync: the store builds on it, so it may not need the store.
    ("sync/record", &["store"]),
    ("mcp", &["app", "ui", "workspace"]),
    // The push API: the app drives it, and it knows nothing of the screens or of MCP.
    ("ingest", &["app", "host", "mcp", "ui", "workspace"]),
    // What the local servers share: it knows nothing of what is served.
    (
        "http_server",
        &[
            "app",
            "host",
            "ingest",
            "mcp",
            "service",
            "store",
            "sync",
            "ui",
            "workspace",
        ],
    ),
    ("trading", &["app", "ui", "workspace"]),
    ("host", &["app"]),
    ("ui", &["app"]),
    // Leaves every layer may use: they import nothing of the app's own.
    ("build_info", EVERY_MODULE),
    ("clock", EVERY_MODULE),
    ("format", EVERY_MODULE),
    ("i18n", EVERY_MODULE),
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

/// Every top-level module, for the leaves that may import none of them.
const EVERY_MODULE: &[&str] = &[
    "app",
    "build_info",
    "clock",
    "crash_report",
    "format",
    "graphics",
    "host",
    "http_server",
    "i18n",
    "ingest",
    "mcp",
    "model",
    "native_bridge",
    "paths",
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
        .filter(|module| *module != "layout_tests")
        .collect();
    let listed: BTreeSet<&str> = EVERY_MODULE.iter().copied().collect();
    assert_eq!(declared, listed, "keep EVERY_MODULE in step with lib.rs");
}

/// Every `.rs` file under `dir`, as its path relative to `root` with `/` and its text, sorted. A
/// directory that is gone fails the test that reads it.
fn rust_files(root: &Path, dir: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries = fs::read_dir(&dir)
            .unwrap_or_else(|error| panic!("{} is not readable: {error}", dir.display()));
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let relative = path
                    .strip_prefix(root)
                    .expect("under the root")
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

/// Every `.rs` file of `module` (`src/<module>/` or the single file `src/<module>.rs`), tests
/// included, relative to `src/`.
fn module_sources_with_tests(module: &str) -> Vec<(String, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let single = src.join(format!("{module}.rs"));
    if single.is_file() {
        let text = fs::read_to_string(&single).expect("source readable");
        return vec![(format!("{module}.rs"), text)];
    }
    rust_files(&src, &src.join(module))
}

/// [`module_sources_with_tests`] without the files only tests use.
fn module_sources(module: &str) -> Vec<(String, String)> {
    let is_test_file = |file: &str| {
        file.split('/').any(|part| part == "tests")
            || file.ends_with("/tests.rs")
            || file.ends_with("_tests.rs")
    };
    module_sources_with_tests(module)
        .into_iter()
        .filter(|(file, _)| !is_test_file(file))
        .collect()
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

/// A name a `use` brings in: the path it stands for, and the name it is known by (`None` for a
/// glob or `as _`).
struct Import {
    path: Vec<String>,
    local: Option<String>,
    /// The module the `use` stands in.
    module: Vec<String>,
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
    /// Each name a `use` gives the module it stands in, as other files can write it, and what it
    /// stands for (`use trading::Hub as H;` in `crate::host` is `crate::host::H`, `trading::Hub`).
    /// A glob is one too: `use trading::*;` there is `crate::host::*`, `trading::*`.
    aliases: Vec<(Vec<String>, Vec<String>)>,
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
    let mut aliases = Vec::new();
    for (at, import) in imports.iter().enumerate() {
        let glob = import.path.last().filter(|last| *last == "*");
        let Some(local) = import.local.as_ref().or(glob) else {
            continue;
        };
        let known_as: Vec<String> = import.module.iter().chain([local]).cloned().collect();
        for target in through_imports(&imports, import.path.clone(), &mut vec![at]) {
            aliases.push((known_as.clone(), target));
        }
    }
    Survey {
        test_only,
        named,
        aliases,
    }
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
            self.imports.push(Import {
                path,
                local,
                module: self.module.clone(),
            });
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
        visit_named_arg: syn::NamedArg,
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

/// The module a file under a source root declares: `service/net/http.rs` is
/// `crate::service::net::http` and `service/net/proxy/mod.rs` is `crate::service::net::proxy`;
/// in a market crate `okx/quotes.rs` is `crate::okx::quotes`.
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
/// frame calls the [`Notify`](crate::service::notify::Notify) it was given. The layers below the
/// service do not know the venues (`degenview_market`), as they do not know `service`. The views' use
/// of the venues is [`VIEWS_MAY_NAME_OF_THE_MARKET`].
const FORBIDDEN_PATHS: &[(&str, &[&str], &str)] = &[
    ("service", &["egui"], "call a Notify to ask for a frame"),
    ("service", &["eframe"], "call a Notify to ask for a frame"),
    (
        "crash_report",
        &["degenview_market"],
        VENUES_ARE_THE_SERVICES,
    ),
    ("graphics", &["degenview_market"], VENUES_ARE_THE_SERVICES),
    ("model", &["degenview_market"], VENUES_ARE_THE_SERVICES),
    ("store", &["degenview_market"], VENUES_ARE_THE_SERVICES),
];

/// Why a layer below the service may not name the venues.
const VENUES_ARE_THE_SERVICES: &str = "the venues are the services' to know: take the market's pure types from `degenview_market_core`";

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
    let market = ["degenview_market"];
    let names = |source: &str| names_path(source, &module_of("ui/chart/mod.rs"), &market);
    assert!(names("use degenview_market::cmc::LatestReading;"));
    assert!(names("use degenview_market::{error, venue::Venue};"));
    assert!(names(
        "use degenview_market as venues;\nfn f() { venues::fx(); }"
    ));
    assert!(names("fn f() { degenview_market::fx(); }"));
    assert!(names("use degenview_market::*;"));
    assert!(!names("#[cfg(test)]\nuse degenview_market::fx;"));
    assert!(!names("use crate::service::{ProviderError, fetch_klines};"));
    assert!(!names("use degenview_market_core::market::cmc;"));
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

/// What the views may name of `degenview_market`: the types it defines for the answers they show (a
/// search hit, a prediction market's event, why a provider failed) and for a request they make.
/// The venues, their capabilities and their ports are the services' to know: a view asks a
/// `service::` function, a host or `service::discovery`.
const VIEWS_MAY_NAME_OF_THE_MARKET: &[&[&str]] = &[
    &["degenview_market", "error", "ErrorKind"],
    &["degenview_market", "error", "ProviderError"],
    &["degenview_market", "venue", "candles", "CandleRequest"],
    &["degenview_market", "venue", "candles", "Span"],
    &["degenview_market", "venue", "options", "OptionChain"],
    &["degenview_market", "venue", "options", "OptionQuote"],
    &["degenview_market", "venue", "search", "EventInfo"],
    &["degenview_market", "venue", "search", "EventStats"],
    &["degenview_market", "venue", "search", "NAME_SEPARATOR"],
    &["degenview_market", "venue", "search", "SearchResult"],
    &["degenview_market", "venue", "search", "StockListing"],
];

/// Whether `path` is `allowed` or something inside it (a glob counts only when it is inside).
fn is_within(path: &[String], allowed: &[&str]) -> bool {
    let glob = path.last().is_some_and(|last| last == "*");
    let head = if glob { &path[..path.len() - 1] } else { path };
    head.len() >= allowed.len() && head[..allowed.len()] == *allowed
}

/// What `source`, a file of a view at `module`, names of `degenview_market` beyond
/// [`VIEWS_MAY_NAME_OF_THE_MARKET`], as the paths are written. A glob is within an allowed type only
/// when it is inside it, so `use degenview_market::*;` is never allowed.
fn market_beyond_what_views_may_name(source: &str, module: &[String]) -> BTreeSet<String> {
    let market = ["degenview_market"];
    survey(source, module)
        .named
        .into_iter()
        .filter(|path| reaches(path, &market))
        .filter(|path| {
            !VIEWS_MAY_NAME_OF_THE_MARKET
                .iter()
                .any(|allowed| is_within(path, allowed))
        })
        .map(|path| path.join("::"))
        .collect()
}

#[test]
fn views_name_only_the_types_the_market_defines_for_them() {
    let mut offenders = Vec::new();
    for module in VIEW_MODULES {
        for (file, text) in module_sources(module) {
            for name in market_beyond_what_views_may_name(&text, &module_of(&file)) {
                offenders.push(format!("{file} names `{name}`"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "a view asks a `service::` function, a host or `service::discovery`; the venues are the \
         services' to know (VIEWS_MAY_NAME_OF_THE_MARKET):\n{}",
        offenders.join("\n")
    );
}

#[test]
fn a_view_naming_the_market_is_found_however_it_is_written() {
    let at = module_of("ui/chart/mod.rs");
    let beyond = |source: &str| {
        market_beyond_what_views_may_name(source, &at)
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert!(beyond("use degenview_market::error::ProviderError;").is_empty());
    assert!(beyond("use degenview_market::{error::ErrorKind, venue::candles::Span};").is_empty());
    assert!(beyond("fn f(e: degenview_market::venue::search::SearchResult) {}").is_empty());
    assert_eq!(beyond("use degenview_market::*;"), ["degenview_market::*"]);
    assert_eq!(
        beyond("use degenview_market::venue::*;"),
        ["degenview_market::venue::*"]
    );
    assert_eq!(
        beyond("use degenview_market::venue::search::*;"),
        ["degenview_market::venue::search::*"]
    );
    assert_eq!(
        beyond("use degenview_market as venues;\nfn f() { venues::fx(); }"),
        ["degenview_market", "degenview_market::fx"]
    );
    assert_eq!(
        beyond("use degenview_market::cmc::LatestReading;"),
        ["degenview_market::cmc::LatestReading"]
    );
    assert!(beyond("#[cfg(test)]\nuse degenview_market::venues::Venues;").is_empty());
    assert!(beyond("use degenview_market_core::market::cmc;").is_empty());
}

/// What the market crates (the pure types and the venues) may not name, and what a venue has
/// instead. The app's own modules, drawing and the network are out of their reach by what they
/// depend on (`the_market_crates_depend_on_no_io_crate`); these are in `std`, which every crate has.
/// A venue reaches the file system through the `CacheStore` and `Credentials` ports, the network
/// through `Http` and the time through `Clock`, so each runs in a test on recorded answers.
const MARKET_CRATES_NEVER_NAME: &[(&[&str], &str)] = &[
    (&["std", "fs"], "the CacheStore or Credentials port"),
    (&["std", "net"], "the Http port"),
    (&["std", "process"], "a port the app implements"),
    (&["std", "time", "SystemTime"], "the Clock port"),
];

/// What each crate under `crates/` may depend on, by name, whatever the section of its
/// `Cargo.toml`: plain data formats and error derives, and for the venues the pure types. A network, async, drawing
/// or i18n crate is added to the app, behind a port, never here.
const MARKET_CRATE_DEPENDENCIES: &[(&str, &[&str])] = &[
    ("alert-core", &["serde"]),
    // Chart kinds, the bars they construct and alert text: pure arithmetic over the market types.
    ("bars", &["degenview-market-core", "serde", "serde_json"]),
    // The economic calendar: the provider's JSON over a port the app implements.
    (
        "calendar",
        &["degenview-market-core", "serde", "serde_json", "thiserror"],
    ),
    // The chart's axes and grid: pure arithmetic over a calendar, which the core already has,
    // and the saved form of the grid.
    (
        "chart-core",
        &["degenview-market-core", "serde", "serde_json"],
    ),
    // Formats and mapping: bytes in, observations out, on any target.
    (
        "data",
        &[
            // Behind the `parquet` feature, which a browser build leaves off.
            "bytes",
            "parquet",
            "degenview-data-core",
            "degenview-market-core",
            "jiff",
            "serde",
            "serde_json",
            "thiserror",
            // Parses addresses as browsers do; no sockets in it.
            "url",
        ],
    ),
    (
        "data-core",
        // jiff: the time zone database, pure Rust and built in, so it works in a browser too.
        &[
            "degenview-market-core",
            "jiff",
            "serde",
            "serde_json",
            "thiserror",
        ],
    ),
    // The one native crate: observations in a SQLite file, which a phone app can use too.
    (
        "data-sqlite",
        &[
            // For its benchmark only.
            "degenview-data",
            "degenview-data-core",
            "degenview-market-core",
            "rusqlite",
            "serde_json",
        ],
    ),
    // The assistant: its conversation, tool loop and the Claude Code stream. The model, the tools and
    // the process are ports the app implements, so it names no network, async or i18n crate.
    ("doji", &["serde", "serde_json", "thiserror"]),
    (
        "market",
        &[
            "degenview-data-core",
            "degenview-market-core",
            "serde",
            "serde_json",
            "thiserror",
            // Unpacks and checks the history files an exchange publishes; pure data.
            "flate2",
            "sha2",
            "zip",
        ],
    ),
    ("market-core", &["serde", "serde_json", "thiserror"]),
    // The Pine engine: the market and chart-kind crates, the time zone database, and the saved JSON of
    // its values. No drawing, network or i18n crate.
    (
        "pine",
        &[
            "degenview-alert-core",
            "degenview-bars",
            "degenview-market-core",
            "jiff",
            "serde",
            "serde_json",
            "thiserror",
        ],
    ),
];

/// The crates written to run anywhere, a browser included, and what they may not name besides:
/// threads do not start there and `Instant::now` panics. The host runs the work and says the time.
const PORTABLE_CRATES: &[&str] = &["alert-core", "calendar", "data", "data-core", "doji"];
/// The crates that keep files, and so may name the file system. None opens a socket.
const FILE_CRATES: &[&str] = &["data-sqlite"];
/// The crates whose tests read files of the source tree (the Pine corpus, the scripts it commits);
/// their production code is held to the same rule as the rest.
const FILE_READING_TESTS: &[&str] = &["pine"];
/// The files that read the wall clock, because what they serve is the time itself: Pine's `timenow`
/// and the `{{timenow}}` of a realtime alert.
const CLOCK_READERS: &[(&str, &str)] = &[("pine", "time/mod.rs")];
const PORTABLE_CRATES_NEVER_NAME: &[(&[&str], &str)] = &[
    (&["std", "thread"], "the host to run the work"),
    (&["std", "time", "Instant"], "the caller for the time"),
];

/// The directories under `crates/`, each a crate of the workspace, so a crate added there is
/// checked by the guards below without being listed.
fn workspace_crates() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("crates"))
        .expect("crates directory readable")
        .flatten()
        .filter(|entry| entry.path().join("Cargo.toml").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The `.rs` files of a market crate under `crates/<name>/src`, tests included, relative to it.
fn crate_sources(name: &str) -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("crates")
        .join(name)
        .join("src");
    rust_files(&root, &root)
}

/// What `source`, a file of a market crate at `module`, names of [`MARKET_CRATES_NEVER_NAME`] (as
/// written there, `a::b::c`), with what to ask instead, however the path is written.
fn world_named(source: &str, module: &[String]) -> BTreeMap<String, &'static str> {
    let mut found = BTreeMap::new();
    for path in survey_with_tests(source, module).named {
        for (forbidden, instead) in MARKET_CRATES_NEVER_NAME {
            if reaches(&path, forbidden) {
                found.insert(forbidden.join("::"), *instead);
            }
        }
    }
    found
}

#[test]
fn the_market_crates_reach_the_world_only_through_ports() {
    let mut offenders = Vec::new();
    for name in workspace_crates() {
        for (file, text) in crate_sources(&name) {
            for (global, instead) in world_named(&text, &module_of(&file)) {
                if global == "std::fs" && FILE_CRATES.contains(&name.as_str()) {
                    continue;
                }
                if global == "std::time::SystemTime"
                    && CLOCK_READERS.contains(&(name.as_str(), file.as_str()))
                {
                    continue;
                }
                if global == "std::fs"
                    && FILE_READING_TESTS.contains(&name.as_str())
                    && (file.starts_with("tests/")
                        || file.ends_with("tests.rs")
                        || !survey(&text, &module_of(&file))
                            .named
                            .iter()
                            .any(|path| reaches(path, &["std", "fs"])))
                {
                    continue;
                }
                offenders.push(format!(
                    "crates/{name}/src/{file} names `{global}`: ask {instead}"
                ));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "a venue is given its ports and the pure types import nothing of the world \
         (docs/agent-guides/market-data.md):\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_portable_crates_start_no_threads_and_read_no_clock() {
    let mut offenders = Vec::new();
    for name in PORTABLE_CRATES {
        for (file, text) in crate_sources(name) {
            for path in survey_with_tests(&text, &module_of(&file)).named {
                for (forbidden, instead) in PORTABLE_CRATES_NEVER_NAME {
                    if reaches(&path, forbidden) {
                        offenders.push(format!(
                            "crates/{name}/src/{file} names `{}`: ask {instead}",
                            forbidden.join("::")
                        ));
                    }
                }
            }
        }
    }
    assert!(offenders.is_empty(), "{}", offenders.join("\n"));
}

#[test]
fn the_world_is_found_however_it_is_written() {
    let at = module_of("okx/quotes.rs");
    let names = |source: &str| world_named(source, &at).into_keys().collect::<Vec<_>>();
    assert_eq!(names("use std::fs;"), ["std::fs"]);
    assert_eq!(
        names("use std::{fs::File, net::TcpStream};"),
        ["std::fs", "std::net"]
    );
    assert_eq!(
        names("use std::net as socket;\nfn f() { socket::TcpStream::connect(a); }"),
        ["std::net"]
    );
    assert_eq!(
        names("use std::time::{Duration, SystemTime};\nfn f() { SystemTime::now(); }"),
        ["std::time::SystemTime"]
    );
    assert_eq!(names("fn f() { std::process::exit(1); }"), ["std::process"]);
    // What is no dependency: a duration, a message, a comment.
    assert!(
        names(
            "use std::time::{Duration, Instant};\n\
             // use std::fs;\n\
             const WHY: &str = \"std::net::TcpStream\";\n\
             fn f<'a>(x: &'a str) -> char { '\"' }"
        )
        .is_empty()
    );
}

/// `line` up to the first `#` that is not inside a quoted string.
fn without_comment(line: &str) -> &str {
    let mut quote = None;
    for (at, ch) in line.char_indices() {
        match (quote, ch) {
            (None, '"' | '\'') => quote = Some(ch),
            (Some(open), _) if ch == open => quote = None,
            (None, '#') => return &line[..at],
            _ => {}
        }
    }
    line
}

/// The parts of a dotted TOML key (`target.'cfg(unix)'.dependencies.foo`), quotes removed.
fn key_parts(key: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quote = None;
    for ch in key.chars() {
        match (quote, ch) {
            (None, '"' | '\'') => quote = Some(ch),
            (Some(open), _) if ch == open => quote = None,
            (None, '.') => parts.push(String::new()),
            (None, ch) if ch.is_whitespace() => {}
            _ => parts.last_mut().expect("one part").push(ch),
        }
    }
    parts
}

/// The names of the dependencies a `Cargo.toml` declares, in `dependencies`, `dev-dependencies`
/// and `build-dependencies` tables however they are written: the table of them
/// (`[dependencies]`, `[target.'cfg(..)'.dev-dependencies]`), a table of one (`[dependencies.ureq]`),
/// and a key in either (`ureq = ..`, `ureq.workspace = true`, a value over several lines).
fn declared_dependencies(manifest: &str) -> BTreeSet<String> {
    const TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];
    let mut found = BTreeSet::new();
    let mut in_table_of_dependencies = false;
    // How many brackets and braces the value being read has open.
    let mut open = 0i32;
    for line in manifest.lines().map(|line| without_comment(line).trim()) {
        if open == 0
            && let Some(header) = line.strip_prefix('[')
        {
            let header = header.trim_start_matches('[').trim_end_matches(']');
            let parts = key_parts(header);
            in_table_of_dependencies = false;
            if let Some(at) = parts
                .iter()
                .position(|part| TABLES.contains(&part.as_str()))
            {
                match &parts[at + 1..] {
                    [] => in_table_of_dependencies = true,
                    [name, ..] => {
                        found.insert(name.clone());
                    }
                }
            }
            continue;
        }
        if open == 0
            && in_table_of_dependencies
            && let Some((key, _)) = line.split_once('=')
        {
            found.insert(key_parts(key).swap_remove(0));
        }
        let mut quote = None;
        for ch in line.chars() {
            match (quote, ch) {
                (None, '"' | '\'') => quote = Some(ch),
                (Some(open_quote), _) if ch == open_quote => quote = None,
                (None, '[' | '{') => open += 1,
                (None, ']' | '}') => open -= 1,
                _ => {}
            }
        }
    }
    found
}

#[test]
fn the_market_crates_depend_on_no_io_crate() {
    let mut offenders = Vec::new();
    for name in workspace_crates() {
        let Some((_, allowed)) = MARKET_CRATE_DEPENDENCIES
            .iter()
            .find(|(listed, _)| *listed == name)
        else {
            offenders.push(format!(
                "crates/{name} is not in MARKET_CRATE_DEPENDENCIES: say what it may depend on"
            ));
            continue;
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("crates")
            .join(&name)
            .join("Cargo.toml");
        let manifest = fs::read_to_string(&path).expect("manifest readable");
        for dependency in declared_dependencies(&manifest) {
            if !allowed.contains(&dependency.as_str()) {
                offenders.push(format!("crates/{name} depends on `{dependency}`"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "the market crates stand on plain data crates and the core, and reach the network, the \
         clock, the credentials and the cache through ports the app implements \
         (MARKET_CRATE_DEPENDENCIES, docs/agent-guides/market-data.md):\n{}",
        offenders.join("\n")
    );
    let listed: Vec<&str> = MARKET_CRATE_DEPENDENCIES
        .iter()
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        listed,
        workspace_crates(),
        "MARKET_CRATE_DEPENDENCIES names every crate under crates/, and only those"
    );
}

#[test]
fn the_dependencies_a_manifest_declares_are_read_however_they_are_written() {
    let names = |manifest: &str| {
        declared_dependencies(manifest)
            .into_iter()
            .collect::<Vec<_>>()
    };
    // Every table, a key with `.workspace`, a comment on a line and on a header.
    assert_eq!(
        names(
            "[package]\nname = \"x\"\n\n[dependencies] # the ones that ship\nserde.workspace = true\n\
             # a comment = 1\nureq = { version = \"3\" } # ureq = 2\n\n[features]\nfake = []\n\n\
             [target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n\n[dev-dependencies]\nsyn = \"2\"\n\n\
             [build-dependencies]\ncc = \"1\"\n"
        ),
        ["cc", "libc", "serde", "syn", "ureq"]
    );
    // A table of its own for one dependency, plain or for a target, and its keys are no dependencies.
    assert_eq!(
        names(
            "[dependencies.ureq]\nversion = \"3\"\nfeatures = [\"socks-proxy\"]\n\n\
             [target.'cfg(unix)'.dependencies.foo]\nversion = \"1\"\n\n\
             [dev-dependencies.syn]\nworkspace = true\n"
        ),
        ["foo", "syn", "ureq"]
    );
    // A value over several lines: what is inside it is no key. A dotted key names its first part.
    assert_eq!(
        names(
            "[dependencies]\nobjc2 = { version = \"0.6\", features = [\n    \"NSView\",\n] }\n\
             features = { workspace = true }\nrmcp.version = \"3\"\n\
             [lib]\ndoctest = false\n"
        ),
        ["features", "objc2", "rmcp"]
    );
    assert!(names("[package]\nname = \"x\"\n[features]\nureq = []\n").is_empty());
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
fn venues_are_built_only_by_the_wiring_and_tests() {
    let mut offenders = Vec::new();
    for module in EVERY_MODULE {
        for (file, text) in module_sources(module) {
            if file != "service/wiring/mod.rs" && production_code(&text).contains("Venues::new(") {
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

/// What opens a connection, looks a name up or builds an HTTP client. Only `service/net` may:
/// it is where the proxy and the DNS setting are applied (docs/network-proxy.md), so a request
/// made anywhere else would go past both.
const CONNECTORS: &[&[&str]] = &[
    &["ureq", "Agent", "config_builder"],
    &["ureq", "Agent", "new_with_config"],
    &["ureq", "Agent", "new_with_defaults"],
    &["ureq", "Agent", "with_parts"],
    &["ureq", "config", "Config"],
    &["ureq", "agent"],
    &["ureq", "delete"],
    &["ureq", "get"],
    &["ureq", "head"],
    &["ureq", "patch"],
    &["ureq", "post"],
    &["ureq", "put"],
    &["std", "net", "TcpStream", "connect"],
    &["std", "net", "TcpStream", "connect_timeout"],
    &["std", "net", "ToSocketAddrs"],
    &["tungstenite", "client_tls"],
    &["tungstenite", "connect"],
];

/// The connector `source` names, if it names one.
fn connector_named(source: &str, module: &[String]) -> Option<String> {
    let named = survey(source, module).named;
    CONNECTORS
        .iter()
        .find(|connector| named.iter().any(|path| reaches(path, connector)))
        .map(|connector| connector.join("::"))
}

#[test]
fn only_the_network_layer_opens_connections() {
    let mut offenders = Vec::new();
    for module in EVERY_MODULE {
        for (file, text) in module_sources(module) {
            if file.starts_with("service/net/") {
                continue;
            }
            if let Some(connector) = connector_named(&text, &module_of(&file)) {
                offenders.push(format!("{file} names `{connector}`"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "build the agent with `service::net::agent` (`for_url` or `FollowingAgent`), so the proxy \
         and DNS settings apply:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn a_connector_is_found_however_it_is_written() {
    let found = |source: &str| connector_named(source, &module_of("service/fx/mod.rs")).is_some();
    assert!(found("fn f() { ureq::get(\"https://example.com\"); }"));
    assert!(found(
        "use ureq::Agent;\nfn f() { Agent::new_with_defaults(); }"
    ));
    assert!(found(
        "use ureq::Agent as Client;\nfn f() { Client::config_builder(); }"
    ));
    assert!(found("use std::net::ToSocketAddrs;"));
    assert!(found(
        "use std::net::TcpStream;\nfn f() { TcpStream::connect(\"a:1\"); }"
    ));
    assert!(!found("use ureq::Agent;\nstruct S { agent: Agent }"));
    assert!(!found("fn f(e: ureq::Error) {}"));
    assert!(!found(
        "#[cfg(test)]\nmod tests { fn f() { ureq::get(\"x\"); } }"
    ));
}

/// Modules that never draw: they hand views data and take actions back, so no egui surface (a
/// `Ui`, a window or a panel) appears in them. A `Context` to request a repaint or upload a texture
/// is fine.
const NON_DRAWING_MODULES: &[&str] = &[
    "host", "mcp", "model", "service", "store", "sync", "trading",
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

/// The `metatrader5` crate can sign in, start the terminal and place orders; the app only reads.
/// One file names it, so what it may call is checked in one place.
#[test]
fn the_metatrader_terminal_is_only_read() {
    const ONLY: &str = "service/metatrader/terminal.rs";
    const NEVER: &[&str] = &["order_send", "order_check", ".login(", "launch("];
    for module in EVERY_MODULE {
        for (file, text) in module_sources(module) {
            let code = production_code(&text);
            if file == ONLY {
                for call in NEVER {
                    assert!(!code.contains(call), "{ONLY} must not use `{call}`");
                }
            } else {
                assert!(
                    !code.contains("metatrader5::"),
                    "{file} names the metatrader5 crate; only {ONLY} may"
                );
            }
        }
    }
}

/// What leads to a live broker: the crate, the hosts that hold it, the layer the order tickets
/// stand on, and the keys. The workspace's side of it is [`workspace_trading`].
const BROKER_PATHS: &[&[&str]] = &[
    &["degenview_brokers"],
    &["crate", "host", "broker"],
    &["crate", "host", "trading"],
    &["crate", "service", "keychain", "broker_secrets"],
    &["crate", "service", "net", "proxy", "broker"],
    &["crate", "trading"],
];

/// The same by name, wherever it stands in the text: a field or a method needs no path, and a glob
/// hides where a type came from.
const BROKER_NAMES: &[&str] = &[
    "BrokerCommands",
    "BrokerHost",
    "BrokerOverlayAction",
    "LiveOrderRequest",
    "TradingBackend",
    "TradingHub",
    "broker_host",
    "degenview_brokers",
    "trading_hub",
];

/// The names of what scripts, alerts, webhooks, MCP clients and the assistant reach. Every directory
/// and file under `src/` with one of these names is in [`KEPT_FROM_BROKERS`].
const REACHED_BY_SCRIPTS_AND_AGENTS: &[&str] = &[
    "alert",
    "alerts",
    "doji",
    "llm",
    "mcp",
    "pine",
    "pine_studio",
    "webhook",
];

/// Where nothing may lead to a live broker, tests included. The crates under `crates/` are kept
/// from the broker crate by [`MARKET_CRATE_DEPENDENCIES`].
const KEPT_FROM_BROKERS: &[&str] = &[
    "app/alert",
    "app/mcp",
    "app/pine",
    "bin/degenview-alert-agent",
    "host/alert",
    "host/doji",
    "host/mcp",
    "host/pine",
    "http_server",
    "ingest",
    "mcp",
    "model/alert",
    "model/doji",
    "model/mcp",
    "model/pine",
    "model/webhook",
    "pine_studio",
    "service/alert",
    "service/doji",
    "service/keychain/ai_keys",
    "service/keychain/mcp_seal",
    "service/keychain/webhook_secrets",
    "service/llm",
    "service/webhook",
    "store/alert",
    "store/doji",
    "store/mcp",
    "store/pine",
    "store/sync/alert",
    "store/webhook",
    "sync/engine/apply/alert",
    "ui/alert",
    "ui/doji",
    "ui/mcp",
    "ui/pine",
    "ui/settings/ai",
    "ui/settings/mcp",
    "ui/settings/pine_studio",
    "ui/webhook",
    "workspace/alerts",
    "workspace/pine",
];

/// The ways to a broker that are read from the source, besides [`BROKER_PATHS`] and
/// [`BROKER_NAMES`].
#[derive(Default)]
struct WaysToABroker {
    /// The names other files can write for something under [`BROKER_PATHS`] ([`broker_aliases`]).
    aliases: Vec<Vec<String>>,
    /// What a chart workspace does with a live order ([`workspace_trading`]).
    methods: BTreeSet<String>,
}

/// `module::path`, for a path that starts at a module beside the `use` (`use trading::Hub;`).
fn beside(known_as: &[String], path: &[String]) -> Vec<String> {
    let module = &known_as[..known_as.len() - 1];
    module.iter().chain(path).cloned().collect()
}

/// The names other files can write for something under [`BROKER_PATHS`], because a `use` somewhere in
/// the app brought it into its module (`pub use trading::TradingHub as Hub;` in `host/mod.rs` makes
/// it `crate::host::Hub`), however many times it is passed on, by a glob as well. A glob of a broker
/// path itself gives no names here; [`no_glob_hides_what_leads_to_a_broker`] forbids it. `files` are
/// `(path under src/, text)`.
fn broker_aliases(files: &[(String, String)]) -> Vec<Vec<String>> {
    let (globs, aliases): (Vec<_>, Vec<_>) = files
        .iter()
        .flat_map(|(file, text)| survey(text, &module_of(file)).aliases)
        .partition(|(_, target)| target.last().is_some_and(|last| last == "*"));
    let mut found: Vec<Vec<String>> = Vec::new();
    loop {
        let named = aliases
            .iter()
            .filter(|(known_as, target)| {
                leads_to_a_broker(target, &found)
                    || leads_to_a_broker(&beside(known_as, target), &found)
            })
            .map(|(known_as, _)| known_as.clone());
        let through_globs = globs.iter().flat_map(|(known_as, target)| {
            let in_module = beside(known_as, target);
            found
                .iter()
                .filter(move |alias| {
                    is_brought_in(alias, target) || is_brought_in(alias, &in_module)
                })
                .filter_map(|alias| alias.last().cloned())
                .map(|name| beside(known_as, &[name]))
        });
        let more: BTreeSet<Vec<String>> = named
            .chain(through_globs)
            .filter(|known_as| !leads_to_a_broker(known_as, &found))
            .collect();
        if more.is_empty() {
            return found;
        }
        found.extend(more);
    }
}

/// Whether the glob `path` brings in the name `alias` stands for: a name of that very module.
fn is_brought_in(alias: &[String], path: &[String]) -> bool {
    path.last().is_some_and(|last| last == "*")
        && alias.len() == path.len()
        && alias[..alias.len() - 1] == path[..path.len() - 1]
}

/// Whether a resolved `path` names something under [`BROKER_PATHS`] or one of `aliases`.
fn leads_to_a_broker(path: &[String], aliases: &[Vec<String>]) -> bool {
    BROKER_PATHS.iter().any(|door| reaches(path, door))
        || aliases
            .iter()
            .any(|alias| path.starts_with(alias) || is_brought_in(alias, path))
}

/// The methods `workspace/trade` gives a chart workspace, in the texts of its files. The alerts and
/// the Pine side of a workspace are part of it, so the compiler lets them call these. Paper trading's
/// (`paper.rs`) are no way to a broker.
fn workspace_trading(files: &[(String, String)]) -> BTreeSet<String> {
    let mut methods = BTreeSet::new();
    for (_, text) in files
        .iter()
        .filter(|(file, _)| !file.ends_with("/paper.rs"))
    {
        let file = syn::parse_file(text).expect("source is Rust");
        for item in file.items {
            let syn::Item::Impl(block) = item else {
                continue;
            };
            let syn::Type::Path(of) = &*block.self_ty else {
                continue;
            };
            if !of.path.is_ident("ChartWorkspace") {
                continue;
            }
            methods.extend(block.items.iter().filter_map(|item| match item {
                syn::ImplItem::Fn(method) if !matches!(method.vis, syn::Visibility::Inherited) => {
                    Some(method.sig.ident.to_string())
                }
                _ => None,
            }));
        }
    }
    methods
}

/// Every identifier in `tokens`, a macro's arguments included and comments and strings not.
fn identifiers(tokens: TokenStream, found: &mut BTreeSet<String>) {
    for tree in tokens {
        match tree {
            TokenTree::Group(group) => identifiers(group.stream(), found),
            TokenTree::Ident(ident) => {
                found.insert(ident.to_string());
            }
            _ => {}
        }
    }
}

/// What `source`, a file at `module`, names that leads to a live broker, its tests included.
fn broker_named(source: &str, module: &[String], ways: &WaysToABroker) -> BTreeSet<String> {
    let paths = survey_with_tests(source, module)
        .named
        .into_iter()
        .filter(|path| leads_to_a_broker(path, &ways.aliases))
        .map(|path| path.join("::"));
    let names = BROKER_NAMES
        .iter()
        .filter(|name| source.contains(*name))
        .map(|name| (*name).to_owned());
    let mut written = BTreeSet::new();
    identifiers(source.parse().expect("source is Rust"), &mut written);
    // `self.trade`, the workspace's own trading state.
    let in_workspace = module.get(1).is_some_and(|layer| layer == "workspace");
    let methods = written
        .into_iter()
        .filter(|name| ways.methods.contains(name) || (in_workspace && name == "trade"));
    paths.chain(names).chain(methods).collect()
}

fn app_sources() -> Vec<(String, String)> {
    EVERY_MODULE
        .iter()
        .flat_map(|module| module_sources(module))
        .collect()
}

/// Live trading has no path to scripts, alerts, webhooks, MCP or the assistant
/// (docs/broker-trading.md). A future automated-trading feature needs its own design and its own
/// permission, not a side door through one of these.
#[test]
fn nothing_that_scripts_or_agents_reach_can_touch_a_broker() {
    let ways = WaysToABroker {
        aliases: broker_aliases(&app_sources()),
        methods: workspace_trading(&module_sources("workspace/trade")),
    };
    assert!(
        ways.methods.contains("open_live_ticket"),
        "the workspace's trading methods are not where they were"
    );
    let mut offenders = Vec::new();
    for area in KEPT_FROM_BROKERS {
        let files = module_sources_with_tests(area);
        assert!(
            !files.is_empty(),
            "{area} holds no source: where did it go?"
        );
        for (file, text) in files {
            for name in broker_named(&text, &module_of(&file), &ways) {
                offenders.push(format!("{file} names `{name}`"));
            }
        }
    }
    // Settings passes the trading hub on, for the choices about paper trading, and no more.
    const THE_HUB: &[&str] = &[
        "TradingHub",
        "crate::host::trading::TradingHub",
        "trading_hub",
    ];
    for (file, text) in module_sources("host/settings") {
        for name in broker_named(&production_code(&text), &module_of(&file), &ways) {
            if !THE_HUB.contains(&name.as_str()) {
                offenders.push(format!("{file} names `{name}`"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "live trading is out of reach of scripts and agents (docs/broker-trading.md):\n{}",
        offenders.join("\n")
    );
}

/// A glob of what leads to a broker gives its module names that are written nowhere, so nothing could
/// tell what another module takes from it. Inside the trading modules themselves it hides nothing.
#[test]
fn no_glob_hides_what_leads_to_a_broker() {
    let mut offenders = Vec::new();
    for (file, text) in app_sources() {
        let module = module_of(&file);
        if BROKER_PATHS.iter().any(|door| is_within(&module, door)) {
            continue;
        }
        for glob in broker_globs(&text, &module) {
            offenders.push(format!("{file} has `use {glob}`"));
        }
    }
    assert!(
        offenders.is_empty(),
        "name what is used of the trading modules:\n{}",
        offenders.join("\n")
    );
}

/// The globs in `source`, a file at `module`, that take everything from inside [`BROKER_PATHS`].
fn broker_globs(source: &str, module: &[String]) -> BTreeSet<String> {
    survey(source, module)
        .aliases
        .into_iter()
        .filter(|(_, target)| target.last().is_some_and(|last| last == "*"))
        .filter(|(known_as, target)| {
            [target.clone(), beside(known_as, target)]
                .iter()
                .any(|path| BROKER_PATHS.iter().any(|door| is_within(path, door)))
        })
        .map(|(_, target)| target.join("::"))
        .collect()
}

/// A new directory or file that says by its name that scripts or agents reach it is guarded too.
#[test]
fn every_place_scripts_or_agents_reach_is_kept_from_brokers() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut missing = BTreeSet::new();
    for (file, _) in rust_files(&src, &src) {
        let parts: Vec<&str> = file.trim_end_matches(".rs").split('/').collect();
        let Some(at) = parts
            .iter()
            .position(|part| REACHED_BY_SCRIPTS_AND_AGENTS.contains(part))
        else {
            continue;
        };
        let place = parts[..=at].join("/");
        if !KEPT_FROM_BROKERS
            .iter()
            .any(|area| place == *area || place.starts_with(&format!("{area}/")))
        {
            missing.insert(place);
        }
    }
    assert!(
        missing.is_empty(),
        "add these to KEPT_FROM_BROKERS: {missing:?}"
    );
}

#[test]
fn a_way_to_a_broker_is_found_however_it_is_written() {
    let at = module_of("host/mcp/paper.rs");
    let ways = WaysToABroker::default();
    let found = |source: &str| !broker_named(source, &at, &ways).is_empty();
    for source in [
        "use degenview_brokers::Side;",
        "use crate::host::broker::Connection;",
        "use crate::host::{paper::PaperHost, trading as t};",
        "use crate::{host::{broker as b}, clock};",
        "use crate::trading as desk;\nfn f() { desk::confirm::needs_review(); }",
        "use super::super::trading::Venue;",
        "use crate::host::*;",
        "fn f() { crate::service::keychain::broker_secrets::store(); }",
        "fn f(app: &App) { app.trading_hub.connect_enabled(); }",
        "fn f() { let _ = format!(\"{}\", crate::trading::money::sum()); }",
        "#[cfg(test)]\nmod tests { use crate::trading::draft; }",
        "use crate::{\r\n    clock,\r\n    trading::draft,\r\n};\r\n",
    ] {
        assert!(found(source), "{source}");
    }
    for source in [
        "use crate::host::paper::PaperHost;",
        "use crate::host::tradingview::Start;",
        "use crate::model::paper::PaperOrderSide;",
        "// Nothing here reaches a broker, and live trading is out of reach.",
    ] {
        assert!(!found(source), "{source}");
    }
}

#[test]
fn a_way_to_a_broker_is_found_through_another_module() {
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let aliases = broker_aliases(&[
        file("host/mod.rs", "pub use trading::Venue as Desk;"),
        file("workspace/mod.rs", "pub use crate::host::Desk;"),
        file(
            "model/mod.rs",
            "pub use crate::{workspace::{Desk as Table}, clock};",
        ),
        file("format.rs", "pub use crate::host::paper::PaperHost;"),
        file("clock.rs", "pub use crate::host::*;"),
    ]);
    let ways = WaysToABroker {
        aliases,
        ..Default::default()
    };
    let found = |source: &str| !broker_named(source, &module_of("mcp/tools.rs"), &ways).is_empty();
    assert!(found("use crate::host::Desk;"));
    assert!(found("use crate::workspace::{ChartWorkspace, Desk as D};"));
    assert!(found("fn f() { crate::model::Table::open(); }"));
    assert!(found("use crate::model::*;"));
    assert!(found("use crate::clock::Desk;"));
    assert!(!found("use crate::format::PaperHost;"));
    assert!(!found("use crate::format::*;"));
    assert!(!found("use crate::workspace::ChartWorkspace;"));
}

#[test]
fn a_glob_of_the_trading_modules_is_found() {
    let globs = |source: &str| !broker_globs(source, &module_of("host/mod.rs")).is_empty();
    assert!(globs("pub use crate::trading::*;"));
    assert!(globs("pub use trading::*;"));
    assert!(globs("use crate::{clock, trading::model::*};"));
    assert!(globs("use degenview_brokers as b;\nuse b::*;"));
    assert!(!globs("use crate::trading::model::VenueInfo;"));
    assert!(!globs("pub use tradingview::*;"));
}

#[test]
fn the_workspaces_own_way_to_a_broker_is_found() {
    let ways = WaysToABroker {
        methods: workspace_trading(&[
            (
                "workspace/trade/broker.rs".to_owned(),
                "impl ChartWorkspace {\n\
                 pub(in crate::workspace) fn apply_broker_overlay_actions(&mut self) {}\n\
                 fn active_broker(&self) {}\n}"
                    .to_owned(),
            ),
            (
                "workspace/trade/paper.rs".to_owned(),
                "impl ChartWorkspace { pub(in crate::workspace) fn sync_paper_quotes(&self) {} }"
                    .to_owned(),
            ),
        ]),
        ..Default::default()
    };
    let named = |source: &str| {
        broker_named(source, &module_of("workspace/pine/mod.rs"), &ways)
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        named("fn f(w: &mut ChartWorkspace) { w.apply_broker_overlay_actions(all()); }"),
        ["apply_broker_overlay_actions"]
    );
    assert_eq!(
        named("impl ChartWorkspace { fn f(&mut self) { self.trade.open_panel(); } }"),
        ["trade"]
    );
    assert!(named("// a trade\nfn f(w: &W) { w.sync_paper_quotes(\"trade\"); }").is_empty());
}

/// The screens never hold a broker's runtime: what a connected broker is asked goes through
/// `trading::broker::commands::BrokerCommands`, whose answers they poll, and what it says is read
/// through `TradingBackend` and `TradingHub::prefs`. Only Settings ▸ Brokers manages connections, so
/// only it holds the host.
#[test]
fn the_screens_never_hold_a_brokers_runtime() {
    let mut offenders = Vec::new();
    for module in ["ui", "workspace"] {
        for (file, text) in module_sources(module) {
            if file.contains("gallery") || file.contains("test_support") {
                continue;
            }
            let code = production_code(&text);
            for name in ["BrokerRuntime", "host.runtime("] {
                if code.contains(name) {
                    offenders.push(format!(
                        "{file} names `{name}`: ask the broker through `BrokerCommands`"
                    ));
                }
            }
            for name in ["BrokerHost", "BrokerSnapshot"] {
                if file != "ui/settings/brokers.rs" && code.contains(name) {
                    offenders.push(format!(
                        "{file} names `{name}`: read the venue through `TradingBackend`"
                    ));
                }
            }
        }
    }
    assert!(offenders.is_empty(), "{}", offenders.join("\n"));
}
