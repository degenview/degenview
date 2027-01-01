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

/// Every non-test `.rs` file of `module` (`src/<module>/` or the single file `src/<module>.rs`),
/// relative to `src/`.
fn module_sources(module: &str) -> Vec<(String, String)> {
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
                if name != "tests" {
                    pending.push(path);
                }
            } else if name.ends_with(".rs") && !is_test_file {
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
    fn walk(root: &Path, dir: &Path, files: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir)
            .expect("source directory readable")
            .flatten()
        {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, files);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let relative = path
                    .strip_prefix(root)
                    .expect("under the root")
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((
                    relative,
                    fs::read_to_string(&path).expect("source readable"),
                ));
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("crates")
        .join(name)
        .join("src");
    let mut files = Vec::new();
    walk(&root, &root, &mut files);
    files.sort();
    files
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

/// How many sources a match may single out beside a catch-all. More than that is a table, where
/// the catch-all hides a source nobody thought of: say it in the source's record
/// (`degenview_market_core::market::profile`), match on `SourceKind`, or name every source.
const SOURCES_SINGLED_OUT: usize = 3;

/// The functions that sort more sources than that and leave the rest to a catch-all, and why. It
/// only gets shorter.
/// An entry stands for one place: by its function, so that moving a file changes nothing here.
const KNOWN_SOURCE_WILDCARDS: &[(&str, &str)] = &[
    (
        "asset_of",
        "the exchanges the flow panel knows; any other source has no flow to show",
    ),
    (
        "continuation",
        "the general rule is the venue's grammar; these write symbols it does not read",
    ),
    (
        "from_environment_with",
        "the keys of the sources that take one",
    ),
    (
        "for_source",
        "the picker's notices of sources that need keys",
    ),
    (
        "from_market",
        "how a row is named where its symbol is no name",
    ),
    ("holder", "the keys of the sources that take one"),
    (
        "instrument_on",
        "the wording for a pair written wrong; the match around it names every source",
    ),
    ("market", "the picker's market of a watchlist row"),
    (
        "market_kind",
        "the picker's tabs: could match on SourceKind",
    ),
    (
        "of",
        "words for a missing key; a source without its own is told of in general",
    ),
    ("open_market_settings", "the Settings page of a source"),
    ("open_script_settings", "the Settings page of a source"),
    ("pair_line", "the picker's second line"),
    ("serves_timeframe", "the alert sheet's timeframes"),
    ("settings_action", "the Settings page of a source"),
    (
        "stock_listing",
        "each asks its venue; any other source lists no stocks",
    ),
    (
        "trading_kind",
        "the picker's badge: could match on SourceKind",
    ),
];

/// How many sources there were when the catch-alls over them were last read.
const SOURCES_LOOKED_UP: usize = 35;

/// A `match`, `matches!` or `if let` that names some sources and lets the others fall through.
#[derive(Debug, Eq, PartialEq)]
struct SourceWildcard {
    function: String,
    sources: BTreeSet<String>,
}

/// Finds the [`SourceWildcard`]s of a file's production code. What compares with `==`, looks
/// into a list, is a `let … else`, or stands in another macro's arguments is not found.
#[derive(Default)]
struct SourceWildcards {
    functions: Vec<String>,
    found: Vec<SourceWildcard>,
}

impl SourceWildcards {
    fn of(source: &str) -> Vec<SourceWildcard> {
        let mut finder = Self::default();
        finder.visit_file(&syn::parse_file(source).expect("source is Rust"));
        finder.found
    }

    fn keep(&mut self, sources: BTreeSet<String>) {
        if !sources.is_empty() {
            let function = self.functions.last().cloned().unwrap_or_default();
            self.found.push(SourceWildcard { function, sources });
        }
    }
}

/// The sources a pattern names: `DataSource::Okx`, `Self::Okx` or an imported `Okx`. Another enum
/// with a variant of a source's name counts where it is written as `Self`.
fn sources_in(pattern: &syn::Pat) -> BTreeSet<String> {
    struct Names(BTreeSet<String>);
    impl Names {
        fn add(&mut self, name: String) {
            let known = degenview_market_core::DataSource::ALL
                .iter()
                .any(|source| format!("{source:?}") == name);
            if known {
                self.0.insert(name);
            }
        }
    }
    impl<'ast> Visit<'ast> for Names {
        fn visit_path(&mut self, node: &'ast syn::Path) {
            let segments: Vec<String> = node
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect();
            if let [.., owner, name] = &segments[..]
                && (owner == "DataSource" || owner == "Self")
            {
                self.add(name.clone());
            }
            visit::visit_path(self, node);
        }

        /// What a guard compares with is not part of the pattern.
        fn visit_pat_guard(&mut self, node: &'ast syn::PatGuard) {
            self.visit_pat(&node.pat);
        }

        fn visit_pat_ident(&mut self, node: &'ast syn::PatIdent) {
            self.add(node.ident.to_string());
            visit::visit_pat_ident(self, node);
        }
    }
    let mut names = Names(BTreeSet::new());
    names.visit_pat(pattern);
    names.0
}

/// Whether `pattern` takes whatever is left: `_`, a name, or a tuple or `Some` of them.
/// One with a guard does not: the compiler still asks for the rest.
fn takes_the_rest(pattern: &syn::Pat) -> bool {
    match pattern {
        syn::Pat::Wild(_) => true,
        syn::Pat::Ident(name) => {
            // A bare `None` reads as a name here, and takes nothing but itself.
            let binds = !name.ident.to_string().starts_with(char::is_uppercase);
            name.subpat.is_none() && binds
        }
        syn::Pat::Tuple(tuple) => tuple.elems.iter().all(takes_the_rest),
        syn::Pat::TupleStruct(inner) => {
            inner.path.is_ident("Some") && inner.elems.iter().all(takes_the_rest)
        }
        syn::Pat::Or(either) => either.cases.iter().any(takes_the_rest),
        syn::Pat::Paren(inner) => takes_the_rest(&inner.pat),
        _ => false,
    }
}

impl<'ast> Visit<'ast> for SourceWildcards {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        if !node.attrs.iter().any(is_cfg_test) {
            visit::visit_item_mod(self, node);
        }
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        if !node.attrs.iter().any(is_cfg_test) {
            self.functions.push(node.sig.ident.to_string());
            visit::visit_item_fn(self, node);
            self.functions.pop();
        }
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        if !node.attrs.iter().any(is_cfg_test) {
            self.functions.push(node.sig.ident.to_string());
            visit::visit_impl_item_fn(self, node);
            self.functions.pop();
        }
    }

    fn visit_expr_match(&mut self, node: &'ast syn::ExprMatch) {
        if node.arms.iter().any(|arm| takes_the_rest(&arm.pat)) {
            let named = node.arms.iter().flat_map(|arm| sources_in(&arm.pat));
            self.keep(named.collect());
        }
        visit::visit_expr_match(self, node);
    }

    fn visit_expr_let(&mut self, node: &'ast syn::ExprLet) {
        self.keep(sources_in(&node.pat));
        visit::visit_expr_let(self, node);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        if node.path.is_ident("matches") {
            let pattern = |input: syn::parse::ParseStream| {
                input.parse::<syn::Expr>()?;
                input.parse::<syn::Token![,]>()?;
                let pattern = syn::Pat::parse_multi_with_leading_vert(input)?;
                input.parse::<TokenStream>()?;
                Ok(pattern)
            };
            let pattern = syn::parse::Parser::parse2(pattern, node.tokens.clone())
                .expect("matches! takes a value and a pattern");
            self.keep(sources_in(&pattern));
        }
        visit::visit_macro(self, node);
    }
}

/// Every catch-all over the sources in the production code, with its file.
fn source_wildcards() -> Vec<(String, SourceWildcard)> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    for (dir, files, _) in directories() {
        let dir = dir.strip_prefix(manifest).expect("under the manifest");
        if dir.iter().any(|part| part == "tests") {
            continue;
        }
        for stem in files {
            if stem == "tests" || stem.ends_with("_tests") {
                continue;
            }
            let file = dir.join(format!("{stem}.rs"));
            let text = fs::read_to_string(manifest.join(&file)).expect("source readable");
            if !text.contains("DataSource") {
                continue;
            }
            let file = file.to_string_lossy().replace('\\', "/");
            found.extend(
                SourceWildcards::of(&text)
                    .into_iter()
                    .map(|wildcard| (file.clone(), wildcard)),
            );
        }
    }
    found.sort_by(|(a, one), (b, two)| (a, &one.function).cmp(&(b, &two.function)));
    found
}

/// `file function: Okx, Kraken`, one to a line.
fn listed<'a>(wildcards: impl IntoIterator<Item = &'a (String, SourceWildcard)>) -> String {
    wildcards
        .into_iter()
        .map(|(file, wildcard)| {
            let sources: Vec<&str> = wildcard.sources.iter().map(String::as_str).collect();
            format!("{file} {}: {}", wildcard.function, sources.join(", "))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn no_table_over_the_sources_ends_in_a_catch_all() {
    let tables: Vec<_> = source_wildcards()
        .into_iter()
        .filter(|(_, wildcard)| wildcard.sources.len() > SOURCES_SINGLED_OUT)
        .collect();
    // A second table in a function of a known name is a new one.
    let is_known = |wildcard: &SourceWildcard| {
        let called = |name: &str| name == wildcard.function;
        KNOWN_SOURCE_WILDCARDS.iter().any(|(name, _)| called(name))
            && tables
                .iter()
                .filter(|(_, other)| called(&other.function))
                .count()
                == 1
    };
    let offenders = listed(tables.iter().filter(|(_, wildcard)| !is_known(wildcard)));
    assert!(
        offenders.is_empty(),
        "a new source would fall into the catch-all unnoticed: put the fact in the source's \
         record (market/profile.rs), match on SourceKind, or name every source:\n{offenders}"
    );
    let settled: Vec<&str> = KNOWN_SOURCE_WILDCARDS
        .iter()
        .map(|(function, _)| *function)
        .filter(|function| !tables.iter().any(|(_, found)| found.function == *function))
        .collect();
    assert!(
        settled.is_empty(),
        "these no longer hide a source; remove them from KNOWN_SOURCE_WILDCARDS:\n{}",
        settled.join("\n")
    );
}

/// The compiler asks a new source for its record and for an arm in every exhaustive match. What it
/// cannot ask for is listed here once, when the source is added.
#[test]
fn a_new_source_is_looked_for_in_every_catch_all() {
    let sources = degenview_market_core::DataSource::ALL.len();
    assert!(
        sources == SOURCES_LOOKED_UP,
        "there are {sources} market sources now. These places single some out and treat every \
         other one alike: see whether the new one belongs in them, then set SOURCES_LOOKED_UP to \
         {sources}:\n{}",
        listed(&source_wildcards())
    );
}

#[test]
fn a_catch_all_over_the_sources_is_found_however_it_is_written() {
    let found = |body: &str| {
        let code = format!("impl DataSource {{ fn asks(self) -> bool {{ {body} }} }}");
        let wildcards = SourceWildcards::of(&code);
        assert!(wildcards.iter().all(|found| found.function == "asks"));
        wildcards
            .into_iter()
            .map(|found| found.sources.into_iter().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
    };
    for body in [
        "match self { Self::Okx | Self::Kraken => true, _ => false }",
        "match source { DataSource::Okx => true, DataSource::Kraken => true, other => other.x() }",
        "match source { Okx | Kraken => true, _ => false }",
        "match (source, 1) { (DataSource::Okx | DataSource::Kraken, 1) => true, (_, _) => false }",
        "match found { Some(DataSource::Okx | DataSource::Kraken) => true, Some(_) | None => false }",
        "matches!(source, DataSource::Okx | DataSource::Kraken if open)",
        "if let DataSource::Okx | DataSource::Kraken = source { true } else { false }",
    ] {
        assert_eq!(found(body), ["Kraken Okx"], "{body}");
    }
    for body in [
        // The compiler asks for the rest.
        "match self { Self::Okx => true, Self::Kraken => false }",
        "match self { Self::Okx => true, _ if open => true, Self::Kraken => false }",
        "match source { Some(DataSource::Okx | DataSource::Kraken) => true, None => false }",
        // Another enum's variants.
        "match exchange { Exchange::Binance => true, _ => false }",
    ] {
        assert!(found(body).is_empty(), "{body}");
    }
    assert!(
        SourceWildcards::of("#[cfg(test)] mod tests { fn f() { matches!(s, DataSource::Okx); } }")
            .is_empty()
    );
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
