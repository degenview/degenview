//! A clean-room MQL5 indicator engine for [DegenView](https://github.com/degenview/degenview).
//!
//! The engine is pure: no drawing, no file system, no network, no clock of its own and no words for
//! a person. The application supplies bars, symbol and timeframe data through a host trait and
//! receives neutral outputs (plots, chart objects, alerts, print lines).
//!
//! Stage 1 is the front end: preprocessor, lexer, parser, diagnostics, pretty printer and symbol
//! catalogue. The design and supported subset are in `docs/design.md`.
//!
//! Nothing here panics on script input. Non-test code denies `unwrap`, `expect`, panics, indexing
//! and ignored results; every result that matters is `#[must_use]`.

#![cfg_attr(
    not(test),
    deny(
        unused_must_use,
        clippy::let_underscore_must_use,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

pub mod check;
pub mod colors;
pub mod diagnostic;
pub mod indicator;
pub mod intern;
pub mod limits;
pub mod lower;
pub mod preprocessor;
pub mod runtime;
pub mod scope;
pub mod span;
pub mod symbols;
pub mod syntax;

pub use check::{CheckResult, CheckedProgram, check};
pub use diagnostic::{Code, Diagnostic, Severity};
pub use intern::{Interner, Symbol};
pub use limits::Limits;
pub use lower::{LoweredProgram, lower};
pub use preprocessor::{FileResolver, NoFiles, PreprocessOptions, Preprocessed, preprocess};
pub use runtime::{CallArg, FixedHost, Host, Interpreter, RuntimeOutput, Value};
pub use span::{FileId, SourceFile, SourceMap, Span};
pub use symbols::{BUILTIN_CONSTANTS, BUILTIN_FUNCTIONS, KEYWORDS, SymbolCatalog};
pub use syntax::SyntaxTree;
pub use syntax::ast;
pub use syntax::pretty::print as pretty_print;
pub use syntax::{Keyword, Punct, Token, TokenKind};

/// Options for one [`parse`] call.
#[derive(Clone)]
pub struct ParseOptions<'a> {
    pub files: &'a dyn FileResolver,
    pub debug: bool,
    pub build: u32,
    pub date: &'a str,
    pub datetime: &'a str,
    pub root_name: &'a str,
    pub limits: Limits,
}

impl Default for ParseOptions<'_> {
    fn default() -> Self {
        Self {
            files: &preprocessor::NO_FILES,
            debug: false,
            build: 0,
            date: "1970.01.01",
            datetime: "1970.01.01 00:00:00",
            root_name: "<script>",
            limits: Limits::DEFAULT,
        }
    }
}

/// Everything one parse produced. Diagnostics refer to `source_map` through spans.
#[derive(Clone, Debug)]
pub struct ParseResult {
    pub source_map: SourceMap,
    pub interner: Interner,
    pub tree: SyntaxTree,
    pub diagnostics: Vec<Diagnostic>,
}

impl ParseResult {
    /// True when no diagnostic has error severity (warnings may still be present).
    pub fn is_ok(&self) -> bool {
        !self.diagnostics.iter().any(Diagnostic::is_error)
    }

    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(|d| d.is_error())
    }

    pub fn warnings(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
    }

    /// Names declared by the file plus the static keyword/builtin lists.
    pub fn symbol_catalog(&self) -> SymbolCatalog {
        SymbolCatalog::from_tree(&self.tree, &self.interner)
    }

    /// Render all diagnostics as plain text with source lines.
    pub fn render_diagnostics(&self) -> String {
        let mut out = String::new();
        for diagnostic in &self.diagnostics {
            out.push_str(&diagnostic.render(&self.source_map));
            out.push('\n');
        }
        out
    }

    /// Parse the pretty-printed form of this tree (for round-trip tests).
    pub fn reparse_printed(&self) -> ParseResult {
        let printed = syntax::pretty::print(&self.tree, &self.interner);
        parse(&printed, &ParseOptions::default())
    }

    /// Run scope resolution and type checking over this parse.
    pub fn check(&self) -> CheckResult {
        check(&self.tree, &self.interner)
    }
}

/// Parse MQL5 source: preprocess, lex and parse with recovery.
#[must_use]
pub fn parse(source: &str, options: &ParseOptions<'_>) -> ParseResult {
    let mut source_map = SourceMap::new();
    let mut interner = Interner::new();
    let mut diagnostics = Vec::new();
    let preprocess_options = PreprocessOptions {
        files: options.files,
        debug: options.debug,
        build: options.build,
        date: options.date,
        datetime: options.datetime,
        root_name: options.root_name,
    };
    let preprocessed = preprocess(
        source,
        &preprocess_options,
        &options.limits,
        &mut interner,
        &mut source_map,
        &mut diagnostics,
    );
    let tree = grammar_parse(
        preprocessed.tokens,
        preprocessed.properties,
        &mut interner,
        &mut diagnostics,
        &options.limits,
    );
    ParseResult {
        source_map,
        interner,
        tree,
        diagnostics,
    }
}

fn grammar_parse(
    tokens: Vec<syntax::Token>,
    properties: Vec<ast::Property>,
    interner: &mut Interner,
    diagnostics: &mut Vec<Diagnostic>,
    limits: &Limits,
) -> SyntaxTree {
    syntax::parser::parse_tokens(tokens, properties, interner, diagnostics, limits)
}

/// Truncate `text` to `max_bytes` at a character boundary and report a `SourceLimit` diagnostic
/// when it was too large. Always returns the text to process.
pub(crate) fn source_limit(
    text: &str,
    max_bytes: usize,
    span: Span,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<String> {
    if text.len() <= max_bytes {
        return Some(text.to_owned());
    }
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    diagnostics.push(Diagnostic::error(
        crate::diagnostic::Code::SourceLimit,
        span,
        format!("source size limit of {max_bytes} bytes exceeded; the file is truncated"),
    ));
    Some(text.get(..end).unwrap_or("").to_owned())
}
