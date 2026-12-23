//! MQL5 preprocessor: macros, conditional compilation, `#include`, `#property` and refusals for
//! `#import`, `#resource` and `#pragma`.
//!
//! Tokens keep spans in their original source files. Macro expansions point at the invocation
//! site in the original text; included files are separate [`crate::span::FileId`]s in the source
//! map. Conditional compilation supports `#ifdef`, `#ifndef`, `#if`, `#elif`, `#else`, `#endif`.

use std::collections::HashMap;

use crate::diagnostic::{Code, Diagnostic};
use crate::intern::{Interner, Symbol};
use crate::limits::Limits;
use crate::span::{FileId, SourceMap, Span};
use crate::syntax::ast::Property;
use crate::syntax::lexer::{Lexer, lex_fragment};
use crate::syntax::token::{Punct, Token, TokenKind};

/// Resolves `#include` paths without touching the file system inside the crate.
pub trait FileResolver {
    /// Return the source text of `path` included from the file named `including`.
    fn read(&self, path: &str, including: &str) -> Option<String>;
}

/// Default resolver: no include can be found.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFiles;

impl FileResolver for NoFiles {
    fn read(&self, _path: &str, _including: &str) -> Option<String> {
        None
    }
}

/// Shared default resolver instance so [`PreprocessOptions`] can borrow it with `'static`.
pub const NO_FILES: NoFiles = NoFiles;

impl<F> FileResolver for F
where
    F: Fn(&str, &str) -> Option<String>,
{
    fn read(&self, path: &str, including: &str) -> Option<String> {
        self(path, including)
    }
}

/// Options for preprocessing and parsing.
pub struct PreprocessOptions<'a> {
    pub files: &'a dyn FileResolver,
    pub debug: bool,
    pub build: u32,
    pub date: &'a str,
    pub datetime: &'a str,
    /// Name used for the root source in the source map and `__FILE__`.
    pub root_name: &'a str,
}

impl Default for PreprocessOptions<'_> {
    fn default() -> Self {
        Self {
            files: &NO_FILES,
            debug: false,
            build: 0,
            date: "1970.01.01",
            datetime: "1970.01.01 00:00:00",
            root_name: "<script>",
        }
    }
}

#[derive(Clone, Debug)]
struct Macro {
    params: Option<Vec<Symbol>>,
    body: Vec<Token>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Predefined {
    Mql5,
    File,
    Line,
    Date,
    Datetime,
    Build,
    Debug,
    Release,
    Function,
    FuncSig,
}

#[derive(Clone, Copy, Debug)]
struct CondState {
    parent_active: bool,
    active: bool,
    taken: bool,
    saw_else: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Preprocessed {
    pub tokens: Vec<Token>,
    pub properties: Vec<Property>,
}

struct Processor<'a, 'b> {
    interner: &'a mut Interner,
    sources: &'a mut SourceMap,
    diagnostics: &'a mut Vec<Diagnostic>,
    options: &'a PreprocessOptions<'b>,
    limits: &'a Limits,
    macros: HashMap<Symbol, Macro>,
    predefs: HashMap<Symbol, Predefined>,
    include_stack: Vec<String>,
    include_count: usize,
    expansion_count: usize,
    expansion_limit_reported: bool,
    output_tokens: Vec<Token>,
    properties: Vec<Property>,
    output_limit_reported: bool,
    skip_import: bool,
}

impl<'a, 'b> Processor<'a, 'b> {
    fn new(
        interner: &'a mut Interner,
        sources: &'a mut SourceMap,
        diagnostics: &'a mut Vec<Diagnostic>,
        options: &'a PreprocessOptions<'b>,
        limits: &'a Limits,
    ) -> Self {
        let mut predefs = HashMap::new();
        let table = [
            ("__MQL5__", Predefined::Mql5),
            ("__FILE__", Predefined::File),
            ("__LINE__", Predefined::Line),
            ("__DATE__", Predefined::Date),
            ("__DATETIME__", Predefined::Datetime),
            ("__MQLBUILD__", Predefined::Build),
            ("_DEBUG", Predefined::Debug),
            ("_RELEASE", Predefined::Release),
            ("__FUNCTION__", Predefined::Function),
            ("__FUNCSIG__", Predefined::FuncSig),
        ];
        for (name, kind) in table {
            let symbol = interner.intern(name);
            predefs.insert(symbol, kind);
        }
        Self {
            interner,
            sources,
            diagnostics,
            options,
            limits,
            macros: HashMap::new(),
            predefs,
            include_stack: Vec::new(),
            include_count: 0,
            expansion_count: 0,
            expansion_limit_reported: false,
            output_tokens: Vec::new(),
            properties: Vec::new(),
            output_limit_reported: false,
            skip_import: false,
        }
    }

    fn text(&self, token: Token) -> String {
        self.interner.resolve(token.text).to_owned()
    }

    fn predef_kind(&self, name: Symbol) -> Option<Predefined> {
        let kind = *self.predefs.get(&name)?;
        match kind {
            Predefined::Debug if !self.options.debug => None,
            Predefined::Release if self.options.debug => None,
            other => Some(other),
        }
    }

    fn is_defined(&self, name: Symbol) -> bool {
        self.predef_kind(name).is_some() || self.macros.contains_key(&name)
    }

    fn current_active(cond: &[CondState]) -> bool {
        cond.last().is_none_or(|state| state.active)
    }

    fn emit(&mut self, tokens: Vec<Token>) {
        for token in tokens {
            if self.output_tokens.len() >= self.limits.max_tokens {
                if !self.output_limit_reported {
                    self.output_limit_reported = true;
                    self.diagnostics.push(Diagnostic::error(
                        Code::SourceLimit,
                        token.span,
                        format!(
                            "preprocessed token limit of {} exceeded; the rest is ignored",
                            self.limits.max_tokens
                        ),
                    ));
                }
                return;
            }
            self.output_tokens.push(token);
        }
    }

    fn push_diag(&mut self, code: Code, span: Span, message: impl Into<String>) {
        self.diagnostics
            .push(Diagnostic::error(code, span, message));
    }

    fn process_tokens(&mut self, raw: &[Token], file: FileId, depth: usize) {
        let mut index = 0usize;
        let mut at_line_start = true;
        let mut cond: Vec<CondState> = Vec::new();
        while index < raw.len() {
            let Some(token) = raw.get(index).copied() else {
                break;
            };
            if token.kind == TokenKind::Eof {
                break;
            }
            if token.kind == TokenKind::Newline {
                index = index.saturating_add(1);
                at_line_start = true;
                continue;
            }
            if at_line_start && token.is_punct(Punct::Hash) {
                let hash = token;
                index = index.saturating_add(1);
                let mut line: Vec<Token> = Vec::new();
                while let Some(next) = raw.get(index).copied() {
                    if next.kind == TokenKind::Newline || next.kind == TokenKind::Eof {
                        break;
                    }
                    line.push(next);
                    index = index.saturating_add(1);
                }
                if raw
                    .get(index)
                    .is_some_and(|next| next.kind == TokenKind::Newline)
                {
                    index = index.saturating_add(1);
                }
                at_line_start = true;
                if self.skip_import {
                    if self.is_word(line.first().copied(), "import") && line.len() == 1 {
                        self.skip_import = false;
                    }
                    continue;
                }
                let mut directive_span = hash.span;
                if let Some(last) = line.last() {
                    directive_span = directive_span.merge(last.span);
                }
                self.handle_directive(&line, directive_span, depth, &mut cond, file);
                continue;
            }
            if self.skip_import {
                while let Some(next) = raw.get(index).copied() {
                    index = index.saturating_add(1);
                    if next.kind == TokenKind::Newline || next.kind == TokenKind::Eof {
                        break;
                    }
                }
                at_line_start = true;
                continue;
            }
            let mut line: Vec<Token> = Vec::new();
            while let Some(next) = raw.get(index).copied() {
                if next.kind == TokenKind::Newline || next.kind == TokenKind::Eof {
                    break;
                }
                line.push(next);
                index = index.saturating_add(1);
            }
            if raw
                .get(index)
                .is_some_and(|next| next.kind == TokenKind::Newline)
            {
                index = index.saturating_add(1);
                at_line_start = true;
            } else {
                at_line_start = false;
            }
            if Self::current_active(&cond) {
                let mut expanded = Vec::new();
                self.expand_into(&line, &[], 0, &mut expanded);
                self.emit(expanded);
            }
        }
        if !cond.is_empty() {
            let span = raw.last().map_or(Span::dummy(), |token| token.span);
            self.push_diag(
                Code::ConditionalBalance,
                span,
                "conditional compilation block is not closed with #endif",
            );
        }
    }

    fn is_word(&self, token: Option<Token>, word: &str) -> bool {
        token.is_some_and(|token| self.interner.resolve(token.text) == word)
    }

    fn handle_directive(
        &mut self,
        line: &[Token],
        span: Span,
        depth: usize,
        cond: &mut Vec<CondState>,
        file: FileId,
    ) {
        let Some(first) = line.first().copied() else {
            self.push_diag(Code::UnknownDirective, span, "empty preprocessor directive");
            return;
        };
        let name = self.text(first);
        let rest = line.get(1..).unwrap_or(&[]);
        let parent_active = Self::current_active(cond);

        match name.as_str() {
            "ifdef" | "ifndef" => {
                let inverted = name == "ifndef";
                let mut condition = false;
                if let Some(name_token) = rest.first().copied() {
                    if let TokenKind::Ident(symbol) = name_token.kind {
                        condition = self.is_defined(symbol);
                    } else if parent_active {
                        self.push_diag(
                            Code::MalformedConditional,
                            name_token.span,
                            "expected a macro name after #ifdef/#ifndef",
                        );
                    }
                } else if parent_active {
                    self.push_diag(
                        Code::MalformedConditional,
                        span,
                        "expected a macro name after #ifdef/#ifndef",
                    );
                }
                if inverted {
                    condition = !condition;
                }
                let active = parent_active && condition;
                cond.push(CondState {
                    parent_active,
                    active,
                    taken: active,
                    saw_else: false,
                });
            }
            "else" => {
                let Some(top) = cond.last_mut() else {
                    self.push_diag(
                        Code::ConditionalBalance,
                        span,
                        "#else without a matching #if",
                    );
                    return;
                };
                if top.saw_else {
                    self.push_diag(Code::ConditionalBalance, span, "duplicate #else");
                    top.active = false;
                    return;
                }
                top.saw_else = true;
                top.active = top.parent_active && !top.taken;
                if top.active {
                    top.taken = true;
                }
            }
            "endif" => {
                if cond.pop().is_none() {
                    self.push_diag(
                        Code::ConditionalBalance,
                        span,
                        "#endif without a matching #if",
                    );
                }
            }
            _ if !parent_active => {
                // Everything else is skipped inside an inactive branch.
            }
            "define" => self.handle_define(rest, span),
            "undef" => self.handle_undef(rest, span),
            "include" => self.handle_include(rest, span, file, depth),
            "property" => self.handle_property(rest, span),
            "import" => {
                self.push_diag(
                    Code::ImportRefused,
                    span,
                    "#import is not supported: scripts cannot load DLL or EX5 modules",
                );
                let has_path = rest
                    .first()
                    .is_some_and(|token| token.kind != TokenKind::Newline);
                if has_path {
                    self.skip_import = true;
                }
            }
            "resource" => {
                self.push_diag(
                    Code::ResourceRefused,
                    span,
                    "#resource is not supported: scripts cannot embed or read files",
                );
            }
            "pragma" => {
                self.push_diag(Code::PragmaRefused, span, "#pragma is not supported");
            }
            _ => {
                self.push_diag(
                    Code::UnknownDirective,
                    span,
                    format!("unknown preprocessor directive #{name}"),
                );
            }
        }
    }

    fn handle_define(&mut self, rest: &[Token], span: Span) {
        let Some(name_token) = rest.first().copied() else {
            self.push_diag(Code::MacroDefinition, span, "#define needs a macro name");
            return;
        };
        if !matches!(name_token.kind, TokenKind::Ident(_)) {
            self.push_diag(
                Code::MacroDefinition,
                name_token.span,
                "#define expects an identifier as the macro name",
            );
            return;
        }
        let name = name_token.text;
        if self.predefs.contains_key(&name) {
            self.push_diag(
                Code::PredefinedMacro,
                name_token.span,
                "predefined macro names cannot be redefined or undefined",
            );
            return;
        }
        let after_name = rest.get(1..).unwrap_or(&[]);
        let function_like = after_name.first().is_some_and(|token| {
            token.is_punct(Punct::LParen) && token.span.start == name_token.span.end
        });
        let macro_def = if function_like {
            // Parse parameter list up to the matching `)`.
            let mut params: Vec<Symbol> = Vec::new();
            let mut cursor = 1usize; // index in `rest` of the '('
            let mut closed_at: Option<usize> = None;
            let mut expect_param = true;
            cursor = cursor.saturating_add(1);
            while let Some(token) = rest.get(cursor).copied() {
                if token.is_punct(Punct::RParen) {
                    closed_at = Some(cursor);
                    break;
                }
                match token.kind {
                    TokenKind::Ident(symbol) => {
                        if !expect_param {
                            self.push_diag(
                                Code::MacroDefinition,
                                token.span,
                                "expected ',' or ')' in macro parameter list",
                            );
                            return;
                        }
                        if params.contains(&symbol) {
                            self.push_diag(
                                Code::MacroDefinition,
                                token.span,
                                "duplicate macro parameter name",
                            );
                            return;
                        }
                        if params.len() >= 8 {
                            self.push_diag(
                                Code::MacroDefinition,
                                token.span,
                                "a macro can have at most 8 parameters",
                            );
                            return;
                        }
                        params.push(symbol);
                        expect_param = false;
                    }
                    TokenKind::Punct(Punct::Comma) => {
                        if expect_param {
                            self.push_diag(
                                Code::MacroDefinition,
                                token.span,
                                "empty macro parameter",
                            );
                            return;
                        }
                        expect_param = true;
                    }
                    _ => {
                        self.push_diag(
                            Code::MacroDefinition,
                            token.span,
                            "invalid token in macro parameter list",
                        );
                        return;
                    }
                }
                cursor = cursor.saturating_add(1);
            }
            let Some(close) = closed_at else {
                self.push_diag(
                    Code::MacroDefinition,
                    span,
                    "macro parameter list is not closed",
                );
                return;
            };
            let body = rest.get(close.saturating_add(1)..).unwrap_or(&[]).to_vec();
            Macro {
                params: Some(params),
                body,
            }
        } else {
            Macro {
                params: None,
                body: after_name.to_vec(),
            }
        };
        if self.macros.contains_key(&name) {
            self.diagnostics.push(Diagnostic::warning(
                Code::MacroRedefined,
                name_token.span,
                "macro is redefined",
            ));
        }
        self.macros.insert(name, macro_def);
    }

    fn handle_undef(&mut self, rest: &[Token], span: Span) {
        let Some(name_token) = rest.first().copied() else {
            self.push_diag(Code::MacroDefinition, span, "#undef needs a macro name");
            return;
        };
        if !matches!(name_token.kind, TokenKind::Ident(_)) {
            self.push_diag(
                Code::MacroDefinition,
                name_token.span,
                "#undef expects an identifier as the macro name",
            );
            return;
        }
        if self.predefs.contains_key(&name_token.text) {
            self.push_diag(
                Code::PredefinedMacro,
                name_token.span,
                "predefined macro names cannot be redefined or undefined",
            );
            return;
        }
        self.macros.remove(&name_token.text);
    }

    fn handle_property(&mut self, rest: &[Token], span: Span) {
        let Some(name_token) = rest.first().copied() else {
            self.push_diag(
                Code::UnknownDirective,
                span,
                "#property needs a property name",
            );
            return;
        };
        let args = rest.get(1..).unwrap_or(&[]).to_vec();
        self.properties.push(Property {
            name: name_token.text,
            args,
            span,
        });
    }

    fn handle_include(&mut self, rest: &[Token], span: Span, file: FileId, depth: usize) {
        let Some(first) = rest.first().copied() else {
            self.push_diag(
                Code::MalformedInclude,
                span,
                "#include needs a file name in \"quotes\" or <angle brackets>",
            );
            return;
        };
        let path = match first.kind {
            TokenKind::StringLit(symbol) => self.interner.resolve(symbol).to_owned(),
            TokenKind::Punct(Punct::Lt) => {
                let mut text = String::new();
                let mut closed = false;
                for token in rest.get(1..).unwrap_or(&[]) {
                    if token.is_punct(Punct::Gt) {
                        closed = true;
                        break;
                    }
                    text.push_str(self.interner.resolve(token.text));
                }
                if !closed {
                    self.push_diag(
                        Code::MalformedInclude,
                        span,
                        "#include <...> is missing its closing '>'",
                    );
                    return;
                }
                text
            }
            _ => {
                self.push_diag(
                    Code::MalformedInclude,
                    first.span,
                    "#include needs a file name in \"quotes\" or <angle brackets>",
                );
                return;
            }
        };
        if path.is_empty() {
            self.push_diag(Code::MalformedInclude, span, "#include file name is empty");
            return;
        }
        if depth >= self.limits.max_include_depth {
            self.push_diag(
                Code::IncludeDepthExceeded,
                span,
                format!(
                    "include depth limit of {} exceeded",
                    self.limits.max_include_depth
                ),
            );
            return;
        }
        if self.include_stack.iter().any(|name| name == &path) {
            self.push_diag(
                Code::IncludeCycle,
                span,
                format!("include cycle through \"{path}\""),
            );
            return;
        }
        self.include_count = self.include_count.saturating_add(1);
        if self.include_count > self.limits.max_includes {
            self.push_diag(
                Code::IncludeLimitExceeded,
                span,
                format!(
                    "include limit of {} files exceeded",
                    self.limits.max_includes
                ),
            );
            return;
        }
        let including = self.sources.name(file).to_owned();
        let Some(text) = self.options.files.read(&path, &including) else {
            self.push_diag(
                Code::IncludeNotFound,
                span,
                format!("cannot find included file \"{path}\""),
            );
            return;
        };
        let Some(text) = crate::source_limit(
            &text,
            self.limits.max_source_bytes,
            span.merge(span),
            self.diagnostics,
        ) else {
            return;
        };
        let id = self.sources.add(path.clone(), text.clone());
        let raw = Lexer::new(text.as_str(), id).run(self.interner, self.diagnostics, self.limits);
        self.include_stack.push(path);
        self.process_tokens(&raw, id, depth.saturating_add(1));
        self.include_stack.pop();
    }

    fn expand_predefined(&mut self, kind: Predefined, token: Token) -> Token {
        let (kind, text) = match kind {
            Predefined::Mql5 => (TokenKind::IntLit(1), "1".to_owned()),
            Predefined::File => {
                let name = self.sources.name(token.span.file).to_owned();
                let symbol = self.interner.intern(&name);
                (TokenKind::StringLit(symbol), format!("\"{name}\""))
            }
            Predefined::Line => {
                let line = self
                    .sources
                    .file(token.span.file)
                    .map_or(1, |file| file.line_col(token.span.start).0);
                let number = u64::from(line);
                (TokenKind::IntLit(number), number.to_string())
            }
            Predefined::Date => {
                let symbol = self.interner.intern(self.options.date);
                (
                    TokenKind::StringLit(symbol),
                    format!("\"{}\"", self.options.date),
                )
            }
            Predefined::Datetime => {
                let symbol = self.interner.intern(self.options.datetime);
                (
                    TokenKind::StringLit(symbol),
                    format!("\"{}\"", self.options.datetime),
                )
            }
            Predefined::Build => {
                let value = u64::from(self.options.build);
                (TokenKind::IntLit(value), value.to_string())
            }
            Predefined::Debug | Predefined::Release => (TokenKind::IntLit(1), "1".to_owned()),
            Predefined::Function | Predefined::FuncSig => {
                let symbol = self.interner.intern("");
                (TokenKind::StringLit(symbol), "\"\"".to_owned())
            }
        };
        let symbol = self.interner.intern(&text);
        Token::new(kind, token.span, symbol)
    }

    fn expand_into(
        &mut self,
        input: &[Token],
        disabled: &[Symbol],
        depth: usize,
        out: &mut Vec<Token>,
    ) {
        if depth > self.limits.max_macro_depth {
            if !self.expansion_limit_reported {
                self.expansion_limit_reported = true;
                let span = input.first().map_or(Span::dummy(), |token| token.span);
                self.push_diag(
                    Code::MacroExpansionLimit,
                    span,
                    format!(
                        "macro expansion depth limit of {} exceeded",
                        self.limits.max_macro_depth
                    ),
                );
            }
            out.extend_from_slice(input);
            return;
        }
        if self.expansion_count >= self.limits.max_macro_expansions {
            if !self.expansion_limit_reported {
                self.expansion_limit_reported = true;
                let span = input.first().map_or(Span::dummy(), |token| token.span);
                self.push_diag(
                    Code::MacroExpansionLimit,
                    span,
                    format!(
                        "macro expansion limit of {} exceeded",
                        self.limits.max_macro_expansions
                    ),
                );
            }
            out.extend_from_slice(input);
            return;
        }
        let mut index = 0usize;
        while let Some(token) = input.get(index).copied() {
            index = index.saturating_add(1);
            if token.kind == TokenKind::Newline {
                continue;
            }
            if let TokenKind::Ident(symbol) = token.kind
                && !disabled.contains(&symbol)
            {
                if let Some(kind) = self.predef_kind(symbol) {
                    out.push(self.expand_predefined(kind, token));
                    continue;
                }
                if let Some(macro_def) = self.macros.get(&symbol).cloned() {
                    if let Some(params) = macro_def.params.clone() {
                        let open_index = index.saturating_sub(1);
                        let has_open = input
                            .get(index)
                            .is_some_and(|next| next.is_punct(Punct::LParen));
                        if !has_open {
                            out.push(token);
                            continue;
                        }
                        let (args, after, closed) = parse_macro_args(input, index);
                        if !closed {
                            self.push_diag(
                                Code::MacroArguments,
                                token.span,
                                "macro invocation is missing its closing ')'",
                            );
                            out.push(token);
                            out.extend_from_slice(
                                input.get(open_index.saturating_add(1)..).unwrap_or(&[]),
                            );
                            return;
                        }
                        let mut args = args;
                        if params.len() == 1 && args.is_empty() {
                            args.push(Vec::new());
                        }
                        if args.len() != params.len() {
                            self.push_diag(
                                Code::MacroArguments,
                                token.span,
                                format!(
                                    "macro expects {} argument(s) but {} were given",
                                    params.len(),
                                    args.len()
                                ),
                            );
                            out.push(token);
                            out.extend_from_slice(input.get(index..after).unwrap_or(&[]));
                            index = after;
                            continue;
                        }
                        self.expansion_count = self.expansion_count.saturating_add(1);
                        let mut next_disabled = disabled.to_vec();
                        next_disabled.push(symbol);
                        let mut expanded_args: Vec<Vec<Token>> = Vec::with_capacity(args.len());
                        for arg in &args {
                            let mut expanded = Vec::new();
                            self.expand_into(
                                arg,
                                &next_disabled,
                                depth.saturating_add(1),
                                &mut expanded,
                            );
                            expanded_args.push(expanded);
                        }
                        let mut substituted: Vec<Token> = Vec::new();
                        for body_token in &macro_def.body {
                            if let TokenKind::Ident(param) = body_token.kind
                                && let Some(position) =
                                    params.iter().position(|name| *name == param)
                            {
                                if let Some(expanded) = expanded_args.get(position) {
                                    substituted.extend_from_slice(expanded);
                                }
                                continue;
                            }
                            substituted.push(Token {
                                kind: body_token.kind,
                                span: token.span,
                                text: body_token.text,
                            });
                        }
                        let pasted = self.paste_tokens(substituted, token.span);
                        self.expand_into(&pasted, &next_disabled, depth.saturating_add(1), out);
                        index = after;
                        continue;
                    }
                    // Object-like macro.
                    self.expansion_count = self.expansion_count.saturating_add(1);
                    let mut next_disabled = disabled.to_vec();
                    next_disabled.push(symbol);
                    let remapped: Vec<Token> = macro_def
                        .body
                        .iter()
                        .map(|body_token| Token {
                            kind: body_token.kind,
                            span: token.span,
                            text: body_token.text,
                        })
                        .collect();
                    let pasted = self.paste_tokens(remapped, token.span);
                    self.expand_into(&pasted, &next_disabled, depth.saturating_add(1), out);
                    continue;
                }
            }
            out.push(token);
        }
    }

    fn paste_tokens(&mut self, substituted: Vec<Token>, call_span: Span) -> Vec<Token> {
        let mut result: Vec<Token> = Vec::new();
        let mut index = 0usize;
        while let Some(token) = substituted.get(index).copied() {
            index = index.saturating_add(1);
            if token.is_punct(Punct::HashHash) {
                let Some(left) = result.pop() else {
                    self.push_diag(Code::TokenPaste, call_span, "'##' has no token on its left");
                    continue;
                };
                let Some(right) = substituted.get(index).copied() else {
                    self.push_diag(
                        Code::TokenPaste,
                        call_span,
                        "'##' has no token on its right",
                    );
                    result.push(left);
                    continue;
                };
                index = index.saturating_add(1);
                let left_text = self.interner.resolve(left.text).to_owned();
                let right_text = self.interner.resolve(right.text).to_owned();
                let combined = format!("{left_text}{right_text}");
                let (mut lexed, lex_diagnostics) = lex_fragment(&combined, self.interner);
                if lex_diagnostics.is_empty() && lexed.len() == 1 {
                    if let Some(mut pasted) = lexed.pop() {
                        pasted.span = call_span;
                        result.push(pasted);
                    }
                } else {
                    self.push_diag(
                        Code::TokenPaste,
                        call_span,
                        format!(
                            "'##' cannot paste '{left_text}' and '{right_text}' into one token"
                        ),
                    );
                    result.push(left);
                    result.push(right);
                }
            } else {
                result.push(token);
            }
        }
        result
    }
}

/// Parse macro arguments starting at the token after an opening `(`.
/// Returns `(arguments, index after the closing ')', was_closed)`.
fn parse_macro_args(input: &[Token], open_paren_index: usize) -> (Vec<Vec<Token>>, usize, bool) {
    let mut args: Vec<Vec<Token>> = Vec::new();
    let mut current: Vec<Token> = Vec::new();
    let mut depth: usize = 0;
    let mut saw_any = false;
    let mut index = open_paren_index.saturating_add(1);
    loop {
        let Some(token) = input.get(index).copied() else {
            if !current.is_empty() {
                args.push(current);
            }
            return (args, index, false);
        };
        index = index.saturating_add(1);
        match token.kind {
            TokenKind::Punct(Punct::LParen | Punct::LBracket | Punct::LBrace) => {
                depth = depth.saturating_add(1);
                current.push(token);
                saw_any = true;
            }
            TokenKind::Punct(Punct::RParen) => {
                if depth == 0 {
                    if !saw_any && current.is_empty() && args.is_empty() {
                        return (Vec::new(), index, true);
                    }
                    args.push(current);
                    return (args, index, true);
                }
                depth = depth.saturating_sub(1);
                current.push(token);
            }
            TokenKind::Punct(Punct::RBracket | Punct::RBrace) => {
                depth = depth.saturating_sub(1);
                current.push(token);
            }
            TokenKind::Punct(Punct::Comma) if depth == 0 => {
                args.push(std::mem::take(&mut current));
                saw_any = true;
            }
            _ => {
                current.push(token);
                saw_any = true;
            }
        }
    }
}

/// Preprocess `source` (root file already registered under `root_name` in `sources`).
pub fn preprocess(
    source: &str,
    options: &PreprocessOptions<'_>,
    limits: &Limits,
    interner: &mut Interner,
    sources: &mut SourceMap,
    diagnostics: &mut Vec<Diagnostic>,
) -> Preprocessed {
    let truncated =
        crate::source_limit(source, limits.max_source_bytes, Span::dummy(), diagnostics);
    let text = truncated.unwrap_or_default();
    let root = sources.add(options.root_name, text.clone());
    let raw = Lexer::new(text.as_str(), root).run(interner, diagnostics, limits);
    let mut processor = Processor::new(interner, sources, diagnostics, options, limits);
    processor.include_stack.push(options.root_name.to_owned());
    processor.process_tokens(&raw, root, 0);
    processor.include_stack.pop();
    Preprocessed {
        tokens: processor.output_tokens,
        properties: processor.properties,
    }
}
