//! Recursive-descent / precedence-climbing parser for MQL5.
//!
//! The parser recovers at declaration and statement boundaries so one file yields several
//! diagnostics and a usable partial tree. It owns an arena ([`SyntaxTree`]) and interns every
//! identifier in the shared [`Interner`].

use crate::diagnostic::{Code, Diagnostic};
use crate::intern::{Interner, Symbol};
use crate::limits::Limits;
use crate::span::Span;
use crate::syntax::ast::*;
use crate::syntax::token::{Keyword, Punct, Token, TokenKind};

const MAX_DIAGNOSTICS: usize = 200;

pub struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    pending_gt: Option<Token>,
    last_span: Span,
    interner: &'a mut Interner,
    diagnostics: &'a mut Vec<Diagnostic>,
    limits: &'a Limits,
    tree: SyntaxTree,
    depth: usize,
    stopped: bool,
    node_limit_reported: bool,
    nesting_reported: bool,
}

impl<'a> Parser<'a> {
    fn new(
        tokens: Vec<Token>,
        properties: Vec<Property>,
        interner: &'a mut Interner,
        diagnostics: &'a mut Vec<Diagnostic>,
        limits: &'a Limits,
    ) -> Self {
        let last_span = tokens.last().map_or(Span::dummy(), |token| {
            Span::point(token.span.file, token.span.end)
        });
        Self {
            tokens,
            pos: 0,
            pending_gt: None,
            last_span,
            interner,
            diagnostics,
            limits,
            tree: SyntaxTree {
                properties,
                ..SyntaxTree::default()
            },
            depth: 0,
            stopped: false,
            node_limit_reported: false,
            nesting_reported: false,
        }
    }

    // ---------------------------------------------------------------- token helpers

    fn peek(&self) -> Option<Token> {
        if let Some(token) = self.pending_gt {
            return Some(token);
        }
        self.tokens.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<Token> {
        if let Some(token) = self.pending_gt {
            if offset == 0 {
                return Some(token);
            }
            return self
                .tokens
                .get(self.pos.saturating_add(offset - 1))
                .copied();
        }
        self.tokens.get(self.pos.saturating_add(offset)).copied()
    }

    fn at_eof(&self) -> bool {
        self.peek().is_none()
    }

    fn bump(&mut self) -> Option<Token> {
        if let Some(token) = self.pending_gt.take() {
            self.last_span = token.span;
            return Some(token);
        }
        let token = self.tokens.get(self.pos).copied()?;
        self.pos = self.pos.saturating_add(1);
        self.last_span = token.span;
        Some(token)
    }

    fn skip(&mut self) {
        match self.bump() {
            Some(_) | None => {}
        }
    }

    fn at_punct(&self, punct: Punct) -> bool {
        self.peek().is_some_and(|token| token.is_punct(punct))
    }

    fn at_keyword(&self, keyword: Keyword) -> bool {
        self.peek().is_some_and(|token| token.is_keyword(keyword))
    }

    fn eat_punct(&mut self, punct: Punct) -> bool {
        if self.at_punct(punct) {
            self.skip();
            true
        } else {
            false
        }
    }

    fn eat_keyword(&mut self, keyword: Keyword) -> bool {
        if self.at_keyword(keyword) {
            self.skip();
            true
        } else {
            false
        }
    }

    fn token_text(&self, token: Token) -> String {
        let text = self.interner.resolve(token.text);
        if text.is_empty() {
            match token.kind {
                TokenKind::Eof => "end of file".to_owned(),
                _ => "token".to_owned(),
            }
        } else {
            format!("'{text}'")
        }
    }

    fn describe_current(&self) -> String {
        self.peek()
            .map_or_else(|| "end of file".to_owned(), |token| self.token_text(token))
    }

    fn report(&mut self, code: Code, span: Span, message: impl Into<String>) {
        if self.diagnostics.len() >= MAX_DIAGNOSTICS {
            return;
        }
        self.diagnostics
            .push(Diagnostic::error(code, span, message));
    }

    fn expected(&mut self, what: &str) {
        let span = self.peek().map_or(self.eof_span(), |token| token.span);
        let found = self.describe_current();
        self.report(
            Code::ExpectedToken,
            span,
            format!("expected {what}, found {found}"),
        );
    }

    fn expect_punct(&mut self, punct: Punct) -> bool {
        if self.eat_punct(punct) {
            true
        } else {
            self.expected(&format!("'{}'", punct.as_str()));
            false
        }
    }

    fn expect_ident(&mut self, what: &str) -> Option<Token> {
        match self.peek() {
            Some(token) if matches!(token.kind, TokenKind::Ident(_)) => self.bump(),
            _ => {
                self.expected(what);
                None
            }
        }
    }

    fn eof_span(&self) -> Span {
        Span::point(self.last_span.file, self.last_span.end)
    }

    fn finish_span(&self, start: Span) -> Span {
        start.merge(self.last_span)
    }

    // ---------------------------------------------------------------- limits / depth

    fn enter(&mut self, span: Span) -> bool {
        if self.stopped {
            return false;
        }
        self.depth = self.depth.saturating_add(1);
        if self.depth > self.limits.max_nesting {
            self.depth = self.depth.saturating_sub(1);
            if !self.nesting_reported {
                self.nesting_reported = true;
                self.report(
                    Code::NestingLimit,
                    span,
                    format!(
                        "nesting limit of {} exceeded; the construct is not parsed",
                        self.limits.max_nesting
                    ),
                );
            }
            return false;
        }
        true
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn check_node_limit(&mut self, span: Span) -> bool {
        if self.stopped {
            return false;
        }
        let nodes = self.tree.exprs.len() + self.tree.stmts.len() + self.tree.types.len();
        if nodes >= self.limits.max_ast_nodes {
            self.stopped = true;
            if !self.node_limit_reported {
                self.node_limit_reported = true;
                self.report(
                    Code::NodeLimit,
                    span,
                    format!(
                        "syntax tree limit of {} nodes exceeded; the rest of the file is ignored",
                        self.limits.max_ast_nodes
                    ),
                );
            }
            return false;
        }
        true
    }

    // ---------------------------------------------------------------- arena

    fn push_expr(&mut self, expr: Expr) -> ExprId {
        let id = ExprId(u32::try_from(self.tree.exprs.len()).unwrap_or(u32::MAX));
        self.tree.exprs.push(expr);
        id
    }

    fn expr_node(&mut self, kind: ExprKind, start: Span) -> ExprId {
        let span = self.finish_span(start);
        self.push_expr(Expr { kind, span })
    }

    fn error_expr(&mut self, span: Span) -> ExprId {
        self.push_expr(Expr {
            kind: ExprKind::Error,
            span,
        })
    }

    fn push_stmt(&mut self, stmt: Stmt) -> StmtId {
        let id = StmtId(u32::try_from(self.tree.stmts.len()).unwrap_or(u32::MAX));
        self.tree.stmts.push(stmt);
        id
    }

    fn stmt_node(&mut self, kind: StmtKind, start: Span) -> StmtId {
        let span = self.finish_span(start);
        self.push_stmt(Stmt { kind, span })
    }

    fn error_stmt(&mut self, span: Span) -> StmtId {
        self.push_stmt(Stmt {
            kind: StmtKind::Error,
            span,
        })
    }

    fn error_type(&mut self, span: Span) -> TypeId {
        let id = TypeId(u32::try_from(self.tree.types.len()).unwrap_or(u32::MAX));
        self.tree.types.push(TypeExpr {
            kind: TypeKind::Error,
            span,
        });
        id
    }

    // ---------------------------------------------------------------- entry

    fn parse_file(&mut self) {
        while !self.at_eof() && !self.stopped {
            let before = self.pos;
            let before_pending = self.pending_gt.is_some();
            if self.eat_punct(Punct::Semicolon) {
                continue;
            }
            if let Some(item) = self.parse_top_item() {
                self.tree.items.push(item);
            }
            if self.pos == before && self.pending_gt.is_some() == before_pending && !self.stopped {
                self.skip();
            }
        }
    }

    fn parse_top_item(&mut self) -> Option<Item> {
        let start = self.peek().map_or(self.eof_span(), |token| token.span);
        if !self.check_node_limit(start) {
            return None;
        }
        if !self.enter(start) {
            self.skip();
            return None;
        }
        let item = self.parse_top_item_inner(start);
        self.leave();
        item
    }

    fn parse_top_item_inner(&mut self, start: Span) -> Option<Item> {
        let mut template_params = Vec::new();
        if self.at_keyword(Keyword::Template) {
            template_params = self.parse_template_params();
        }
        let mut access = None;
        let mut modifiers = Modifiers::default();
        self.parse_modifiers(&mut modifiers, &mut access);

        if self.at_keyword(Keyword::Input) || self.at_keyword(Keyword::Sinput) {
            return self.parse_input_declaration(start, modifiers);
        }
        if self.at_keyword(Keyword::Namespace) {
            return self.parse_namespace(start, access);
        }
        if self.at_keyword(Keyword::Class) || self.at_keyword(Keyword::Struct) {
            return self.parse_class(start, template_params, access);
        }
        if self.at_keyword(Keyword::Enum) {
            return self.parse_enum(start, access);
        }
        if self.at_keyword(Keyword::Typedef) {
            return self.parse_typedef(start, access);
        }
        // Out-of-line destructor definition: `C::~C() { ... }`.
        if self
            .peek()
            .is_some_and(|token| matches!(token.kind, TokenKind::Ident(_)))
            && self
                .peek_at(1)
                .is_some_and(|token| token.is_punct(Punct::ColonColon))
            && self
                .peek_at(2)
                .is_some_and(|token| token.is_punct(Punct::Tilde))
            && self
                .peek_at(3)
                .is_some_and(|token| matches!(token.kind, TokenKind::Ident(_)))
            && self
                .peek_at(4)
                .is_some_and(|token| token.is_punct(Punct::LParen))
        {
            let class_token = self.bump();
            self.skip(); // ::
            self.skip(); // ~
            self.skip(); // class name
            let class_name = class_token.map_or(Symbol::EMPTY, |token| token.text);
            return self.parse_function_after_name(
                start,
                vec![class_name],
                class_name,
                FunctionName::Destructor,
                modifiers,
                None,
                template_params,
                access,
            );
        }

        let Some(type_id) = self.parse_type() else {
            let span = self.peek().map_or(self.eof_span(), |token| token.span);
            self.report(
                Code::ExpectedDeclaration,
                span,
                format!("expected a declaration, found {}", self.describe_current()),
            );
            self.recover_item();
            return Some(Item {
                kind: ItemKind::Error,
                span: self.finish_span(start),
                access,
            });
        };

        // Operators after the return type: `int operator+(...)`.
        if self.at_keyword(Keyword::Operator) {
            let (name, name_kind) = self.parse_operator_name();
            return self.parse_function_after_name(
                start,
                Vec::new(),
                name,
                name_kind,
                modifiers,
                Some(type_id),
                template_params,
                access,
            );
        }

        // Function-pointer variable: `int (*fp)(int);`.
        if self.at_punct(Punct::LParen)
            && self
                .peek_at(1)
                .is_some_and(|token| token.is_punct(Punct::Star))
        {
            return self.parse_function_pointer_declaration(start, type_id, modifiers, access);
        }

        // Out-of-line method definition: the parsed path is the qualified name.
        if let Some(TypeExpr {
            kind: TypeKind::Named(path),
            span: type_span,
        }) = self.tree.type_expr(type_id).cloned()
            && self
                .peek()
                .is_some_and(|token| token.is_punct(Punct::LParen))
            && path.len() >= 2
        {
            let last = path.last().copied().unwrap_or(Symbol::EMPTY);
            let prefix = path
                .get(..path.len().saturating_sub(1))
                .unwrap_or(&[])
                .to_vec();
            let base_span = type_span;
            let base_kind = if path.len() == 2 && path.first() == path.get(1) {
                None
            } else {
                Some(self.push_named_type(prefix.clone(), base_span))
            };
            let kind = if base_kind.is_none() {
                FunctionName::Constructor
            } else {
                FunctionName::Ident(last)
            };
            return self.parse_function_after_name(
                start,
                prefix,
                last,
                kind,
                modifiers,
                base_kind,
                template_params,
                access,
            );
        }

        let (prefix_ref, prefix_ptr) = self.parse_pointer_prefix();
        let Some(name_token) = self.peek() else {
            self.expected("a declaration name");
            self.recover_item();
            return None;
        };
        if !matches!(name_token.kind, TokenKind::Ident(_)) {
            self.expected("a declaration name");
            self.recover_item();
            return None;
        }
        if self
            .peek_at(1)
            .is_some_and(|token| token.is_punct(Punct::LParen))
        {
            self.skip();
            return self.parse_function_after_name(
                start,
                Vec::new(),
                name_token.text,
                FunctionName::Ident(name_token.text),
                modifiers,
                Some(type_id),
                template_params,
                access,
            );
        }
        self.skip();
        let mut first_decl = self.parse_declarator_after_name(name_token);
        first_decl.is_reference |= prefix_ref;
        first_decl.is_pointer |= prefix_ptr;
        let mut decls = vec![first_decl];
        while self.eat_punct(Punct::Comma) {
            let Some(next) = self.parse_declarator_start() else {
                break;
            };
            decls.push(next);
        }
        if !self.expect_semicolon() {
            self.recover_item();
        }
        Some(Item {
            kind: ItemKind::Variables(VarDecl {
                modifiers,
                type_id,
                decls,
                input_options: Vec::new(),
                span: self.finish_span(start),
            }),
            span: self.finish_span(start),
            access,
        })
    }

    fn parse_modifiers(&mut self, modifiers: &mut Modifiers, access: &mut Option<Access>) {
        loop {
            match self.peek().map(|token| token.kind) {
                Some(TokenKind::Keyword(Keyword::Static)) => {
                    self.skip();
                    modifiers.is_static = true;
                }
                Some(TokenKind::Keyword(Keyword::Const)) => {
                    self.skip();
                    modifiers.is_const = true;
                }
                Some(TokenKind::Keyword(Keyword::Extern)) => {
                    self.skip();
                    modifiers.is_extern = true;
                }
                Some(TokenKind::Keyword(Keyword::Virtual)) => {
                    self.skip();
                    modifiers.is_virtual = true;
                }
                Some(TokenKind::Keyword(Keyword::Override)) => {
                    self.skip();
                    modifiers.is_override = true;
                }
                Some(TokenKind::Keyword(Keyword::Final)) => {
                    self.skip();
                    modifiers.is_final = true;
                }
                Some(TokenKind::Keyword(Keyword::Public)) => {
                    self.skip();
                    *access = Some(Access::Public);
                }
                Some(TokenKind::Keyword(Keyword::Protected)) => {
                    self.skip();
                    *access = Some(Access::Protected);
                }
                Some(TokenKind::Keyword(Keyword::Private)) => {
                    self.skip();
                    *access = Some(Access::Private);
                }
                _ => break,
            }
        }
    }

    fn parse_template_params(&mut self) -> Vec<Symbol> {
        let keyword = self.bump(); // template
        let mut params = Vec::new();
        if !self.expect_punct(Punct::Lt) {
            return params;
        }
        while !self.at_eof() && !self.at_punct(Punct::Gt) {
            if self.eat_punct(Punct::Gt) {
                break;
            }
            // `typename T` / `class T`; non-type parameters are accepted syntactically but kept
            // by name only.
            if self.at_keyword(Keyword::Typename) || self.at_keyword(Keyword::Class) {
                self.skip();
            }
            if let Some(name) = self.expect_ident("a template parameter name") {
                params.push(name.text);
            } else {
                // Skip to comma or '>'.
                while !self.at_eof() && !self.at_punct(Punct::Comma) && !self.at_punct(Punct::Gt) {
                    self.skip();
                }
            }
            if self.eat_punct(Punct::Comma) {
                continue;
            }
            break;
        }
        if !self.consume_template_close() {
            let span = keyword.map_or(self.eof_span(), |token| token.span);
            self.report(
                Code::ExpectedToken,
                span,
                "expected '>' to close the template parameter list",
            );
        }
        params
    }

    fn consume_template_close(&mut self) -> bool {
        match self.peek().map(|token| token.kind) {
            Some(TokenKind::Punct(Punct::Gt)) => {
                self.skip();
                true
            }
            Some(TokenKind::Punct(Punct::Shr)) => {
                let Some(shr) = self.bump() else {
                    return false;
                };
                let gt_text = self.interner.intern(">");
                let mid = shr.span.start.saturating_add(1).min(shr.span.end);
                let first = Token::new(
                    TokenKind::Punct(Punct::Gt),
                    Span::new(shr.span.file, shr.span.start, mid),
                    gt_text,
                );
                let second = Token::new(
                    TokenKind::Punct(Punct::Gt),
                    Span::new(shr.span.file, mid, shr.span.end),
                    gt_text,
                );
                // The first `>` is already consumed; the second stays pending.
                self.pending_gt = Some(second);
                let _ = first;
                self.last_span = shr.span;
                true
            }
            _ => false,
        }
    }

    fn parse_operator_name(&mut self) -> (Symbol, FunctionName) {
        let op_token = self.bump(); // operator
        let start = op_token.map_or(self.eof_span(), |token| token.span);
        let mut text = String::new();
        let mut consumed = 0usize;
        // `operator[]`, `operator()`, `operator=`, `operator+`, etc.
        if self.at_punct(Punct::LBracket)
            && self
                .peek_at(1)
                .is_some_and(|token| token.is_punct(Punct::RBracket))
        {
            self.skip();
            self.skip();
            text.push_str("[]");
            consumed += 2;
        } else if self.at_punct(Punct::LParen)
            && self
                .peek_at(1)
                .is_some_and(|token| token.is_punct(Punct::RParen))
        {
            self.skip();
            self.skip();
            text.push_str("()");
            consumed += 2;
        } else if let Some(token) = self.bump() {
            text.push_str(self.interner.resolve(token.text));
            consumed += 1;
        }
        let _ = (start, consumed);
        let symbol = self.interner.intern(&text);
        (symbol, FunctionName::Operator(symbol))
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_function_after_name(
        &mut self,
        start: Span,
        path: Vec<Symbol>,
        name: Symbol,
        name_kind: FunctionName,
        mut modifiers: Modifiers,
        return_type: Option<TypeId>,
        template_params: Vec<Symbol>,
        access: Option<Access>,
    ) -> Option<Item> {
        if !self.at_punct(Punct::LParen) {
            self.expected("'(' after a function name");
            self.recover_item();
            return None;
        }
        let params = self.parse_params();
        // Trailing method qualifiers: `const`, `override`, `final`.
        loop {
            if self.eat_keyword(Keyword::Const) {
                modifiers.is_const = true;
            } else if self.eat_keyword(Keyword::Override) {
                modifiers.is_override = true;
            } else if self.eat_keyword(Keyword::Final) {
                modifiers.is_final = true;
            } else {
                break;
            }
        }
        // Constructor initializer list: `: member(value), Base(value)`.
        let mut initializers = Vec::new();
        if self.eat_punct(Punct::Colon) {
            while let Some(name_token) = self.expect_ident("a member initializer name") {
                let init_start = name_token.span;
                let mut args = Vec::new();
                let mut value = None;
                if self.at_punct(Punct::LParen) {
                    self.skip();
                    args = self.parse_call_args_after_open();
                } else if self.eat_punct(Punct::Eq) {
                    value = Some(self.parse_assignment());
                }
                initializers.push(MemberInit {
                    name: name_token.text,
                    args,
                    value,
                    span: self.finish_span(init_start),
                });
                if !self.eat_punct(Punct::Comma) {
                    break;
                }
            }
        }
        let body = if self.at_punct(Punct::LBrace) {
            self.skip();
            let mut stmts = Vec::new();
            while !self.at_eof() && !self.at_punct(Punct::RBrace) && !self.stopped {
                let before = self.pos;
                let before_pending = self.pending_gt.is_some();
                let stmt = self.parse_stmt();
                stmts.push(stmt);
                if self.pos == before
                    && self.pending_gt.is_some() == before_pending
                    && !self.stopped
                {
                    self.skip();
                }
            }
            if self.at_punct(Punct::RBrace) {
                self.skip();
            } else {
                let span = self.peek().map_or(self.eof_span(), |token| token.span);
                self.report(
                    Code::UnexpectedEof,
                    span,
                    "function body is missing its closing '}'",
                );
            }
            Some(stmts)
        } else if self.eat_punct(Punct::Semicolon) {
            None
        } else {
            self.expected("a function body or ';'");
            self.recover_item();
            None
        };
        let span = self.finish_span(start);
        Some(Item {
            kind: ItemKind::Function(FunctionDecl {
                path,
                name,
                name_kind,
                modifiers,
                return_type,
                template_params,
                params,
                initializers,
                body,
                span,
            }),
            span,
            access,
        })
    }

    fn parse_params(&mut self) -> Vec<Param> {
        let mut params = Vec::new();
        if !self.expect_punct(Punct::LParen) {
            return params;
        }
        if self.at_punct(Punct::RParen) {
            self.skip();
            return params;
        }
        // `(void)` is an empty parameter list.
        if self.at_keyword(Keyword::Void)
            && self
                .peek_at(1)
                .is_some_and(|token| token.is_punct(Punct::RParen))
        {
            self.skip();
            self.skip();
            return params;
        }
        loop {
            if self.at_punct(Punct::RParen) || self.at_eof() || self.stopped {
                break;
            }
            let start = self.peek().map_or(self.eof_span(), |token| token.span);
            let mut is_const = false;
            if self.eat_keyword(Keyword::Const) {
                is_const = true;
            }
            let Some(type_id) = self.parse_type() else {
                self.expected("a parameter type");
                self.recover_until(&[Punct::Comma, Punct::RParen]);
                if self.eat_punct(Punct::Comma) {
                    continue;
                }
                break;
            };
            let mut is_reference = false;
            let mut is_pointer = false;
            while self.at_punct(Punct::Amp) || self.at_punct(Punct::Star) {
                if self.at_punct(Punct::Amp) {
                    is_reference = true;
                } else {
                    is_pointer = true;
                }
                self.skip();
            }
            let name = match self.peek() {
                Some(token) if matches!(token.kind, TokenKind::Ident(_)) => {
                    let token = self.bump();
                    token.map(|token| token.text)
                }
                _ => None,
            };
            let dims = self.parse_dims();
            let default = if self.eat_punct(Punct::Eq) {
                Some(self.parse_assignment())
            } else {
                None
            };
            let span = self.finish_span(start);
            params.push(Param {
                type_id,
                name,
                is_const,
                is_reference,
                is_pointer,
                dims,
                default,
                span,
            });
            if self.eat_punct(Punct::Comma) {
                continue;
            }
            break;
        }
        if !self.expect_punct(Punct::RParen) {
            self.recover_until(&[Punct::RParen]);
            self.eat_punct(Punct::RParen);
        }
        params
    }

    fn parse_dims(&mut self) -> Vec<ArrayDim> {
        let mut dims = Vec::new();
        while self.at_punct(Punct::LBracket) {
            let start = self.bump();
            let start_span = start.map_or(self.last_span, |token| token.span);
            let size = if self.at_punct(Punct::RBracket) {
                None
            } else {
                Some(self.parse_assignment())
            };
            self.expect_punct(Punct::RBracket);
            dims.push(ArrayDim {
                size,
                span: self.finish_span(start_span),
            });
        }
        dims
    }

    fn parse_pointer_prefix(&mut self) -> (bool, bool) {
        let mut is_reference = false;
        let mut is_pointer = false;
        while self.at_punct(Punct::Amp) || self.at_punct(Punct::Star) {
            if self.at_punct(Punct::Amp) {
                is_reference = true;
            } else {
                is_pointer = true;
            }
            self.skip();
        }
        (is_reference, is_pointer)
    }

    /// Parse one declarator: optional `&`/`*` prefix, a name, dims and initializer.
    fn parse_declarator_start(&mut self) -> Option<Declarator> {
        let (is_reference, is_pointer) = self.parse_pointer_prefix();
        let name_token = self.expect_ident("a declarator name")?;
        let mut decl = self.parse_declarator_after_name(name_token);
        decl.is_reference |= is_reference;
        decl.is_pointer |= is_pointer;
        Some(decl)
    }

    fn parse_declarator_after_name(&mut self, name_token: Token) -> Declarator {
        let start = name_token.span;
        let mut is_reference = false;
        let mut is_pointer = false;
        // Declarations like `int *p` already consumed prefix stars before the name in some
        // contexts; accept trailing qualifiers before dims/init too.
        while self.at_punct(Punct::Amp) || self.at_punct(Punct::Star) {
            if self.at_punct(Punct::Amp) {
                is_reference = true;
            } else {
                is_pointer = true;
            }
            self.skip();
        }
        let dims = self.parse_dims();
        let init = if self.eat_punct(Punct::Eq) {
            Some(self.parse_assignment())
        } else {
            None
        };
        Declarator {
            name: name_token.text,
            is_reference,
            is_pointer,
            dims,
            init,
            span: self.finish_span(start),
        }
    }

    fn parse_function_pointer_declaration(
        &mut self,
        start: Span,
        ret_type: TypeId,
        mut modifiers: Modifiers,
        access: Option<Access>,
    ) -> Option<Item> {
        // Current token is '('.
        self.skip(); // (
        if !self.eat_punct(Punct::Star) && !self.eat_punct(Punct::Amp) {
            self.expected("'*' in a function pointer declarator");
        }
        let Some(name_token) = self.expect_ident("a function pointer name") else {
            self.recover_item();
            return None;
        };
        self.expect_punct(Punct::RParen);
        if !self.at_punct(Punct::LParen) {
            self.expected("'(' for the function pointer parameter list");
            self.recover_item();
            return None;
        }
        let params = self.parse_fnptr_params();
        let fn_type_span = self.finish_span(start);
        let type_id = self.push_function_pointer_type(ret_type, params, fn_type_span);
        let mut declarator = self.parse_declarator_after_name(name_token);
        if self.eat_punct(Punct::Comma) {
            // Only one function pointer per declaration; parse extra variables as errors.
            while self
                .peek()
                .is_some_and(|token| matches!(token.kind, TokenKind::Ident(_)))
            {
                let extra = self.bump();
                if let Some(extra) = extra {
                    let _ = self.parse_declarator_after_name(extra);
                }
                if !self.eat_punct(Punct::Comma) {
                    break;
                }
            }
            modifiers.is_const = modifiers.is_const || false;
        }
        if !self.expect_semicolon() {
            self.recover_item();
        }
        let span = self.finish_span(start);
        declarator.span = declarator.span.merge(span);
        Some(Item {
            kind: ItemKind::Variables(VarDecl {
                modifiers,
                type_id,
                decls: vec![declarator],
                input_options: Vec::new(),
                span,
            }),
            span,
            access,
        })
    }

    fn parse_fnptr_params(&mut self) -> Vec<FnPtrParam> {
        let mut params = Vec::new();
        if !self.expect_punct(Punct::LParen) {
            return params;
        }
        if self.eat_punct(Punct::RParen) {
            return params;
        }
        loop {
            if self.at_punct(Punct::RParen) || self.at_eof() || self.stopped {
                break;
            }
            let start = self.peek().map_or(self.eof_span(), |token| token.span);
            let mut is_const = false;
            if self.eat_keyword(Keyword::Const) {
                is_const = true;
            }
            let Some(type_id) = self.parse_type() else {
                self.expected("a parameter type");
                self.recover_until(&[Punct::Comma, Punct::RParen]);
                if self.eat_punct(Punct::Comma) {
                    continue;
                }
                break;
            };
            let mut is_reference = false;
            let mut is_pointer = false;
            while self.at_punct(Punct::Amp) || self.at_punct(Punct::Star) {
                if self.at_punct(Punct::Amp) {
                    is_reference = true;
                } else {
                    is_pointer = true;
                }
                self.skip();
            }
            let name = match self.peek() {
                Some(token) if matches!(token.kind, TokenKind::Ident(_)) => {
                    self.bump().map(|token| token.text)
                }
                _ => None,
            };
            params.push(FnPtrParam {
                type_id,
                name,
                is_const,
                is_reference,
                is_pointer,
                span: self.finish_span(start),
            });
            if self.eat_punct(Punct::Comma) {
                continue;
            }
            break;
        }
        if !self.expect_punct(Punct::RParen) {
            self.recover_until(&[Punct::RParen]);
            self.eat_punct(Punct::RParen);
        }
        params
    }

    fn push_function_pointer_type(
        &mut self,
        ret: TypeId,
        params: Vec<FnPtrParam>,
        span: Span,
    ) -> TypeId {
        let id = TypeId(u32::try_from(self.tree.types.len()).unwrap_or(u32::MAX));
        self.tree.types.push(TypeExpr {
            kind: TypeKind::FunctionPointer {
                ret,
                params,
                variadic: false,
            },
            span,
        });
        id
    }

    fn push_named_type(&mut self, path: Vec<Symbol>, span: Span) -> TypeId {
        let id = TypeId(u32::try_from(self.tree.types.len()).unwrap_or(u32::MAX));
        self.tree.types.push(TypeExpr {
            kind: TypeKind::Named(path),
            span,
        });
        id
    }

    fn parse_input_declaration(&mut self, start: Span, mut modifiers: Modifiers) -> Option<Item> {
        let keyword = self.bump()?;
        let is_sinput = keyword.is_keyword(Keyword::Sinput);
        modifiers.is_input = !is_sinput;
        modifiers.is_sinput = is_sinput;

        // `input group "Title"` (the semicolon is optional).
        if let Some(next) = self.peek()
            && matches!(next.kind, TokenKind::Ident(_))
            && self.interner.resolve(next.text) == "group"
        {
            self.skip();
            let title = match self.peek() {
                Some(token) if matches!(token.kind, TokenKind::StringLit(_)) => match token.kind {
                    TokenKind::StringLit(symbol) => {
                        self.skip();
                        symbol
                    }
                    _ => Symbol::EMPTY,
                },
                _ => {
                    self.expected("a group title string");
                    Symbol::EMPTY
                }
            };
            let _ = self.eat_punct(Punct::Semicolon);
            let span = self.finish_span(start);
            return Some(Item {
                kind: ItemKind::InputGroup { title },
                span,
                access: None,
            });
        }

        let mut input_options = Vec::new();
        if self.at_punct(Punct::LParen) {
            self.skip();
            while !self.at_eof() && !self.at_punct(Punct::RParen) {
                let Some(key_token) = self.peek() else {
                    break;
                };
                if !matches!(key_token.kind, TokenKind::Ident(_)) {
                    self.expected("an input option name");
                    self.recover_until(&[Punct::Comma, Punct::RParen]);
                    if self.eat_punct(Punct::Comma) {
                        continue;
                    }
                    break;
                }
                self.skip();
                let option_start = key_token.span;
                if !self.expect_punct(Punct::Eq) {
                    self.recover_until(&[Punct::Comma, Punct::RParen]);
                    if self.eat_punct(Punct::Comma) {
                        continue;
                    }
                    break;
                }
                let value = match self.peek() {
                    Some(token) if matches!(token.kind, TokenKind::StringLit(_)) => {
                        let symbol = match token.kind {
                            TokenKind::StringLit(symbol) => symbol,
                            _ => Symbol::EMPTY,
                        };
                        self.skip();
                        InputOptionValue::String(symbol)
                    }
                    Some(token) if matches!(token.kind, TokenKind::IntLit(_)) => {
                        let value = match token.kind {
                            TokenKind::IntLit(value) => i64::try_from(value).unwrap_or(i64::MAX),
                            _ => 0,
                        };
                        self.skip();
                        InputOptionValue::Int(value)
                    }
                    Some(token) if matches!(token.kind, TokenKind::FloatLit(_)) => {
                        let value = match token.kind {
                            TokenKind::FloatLit(value) => value,
                            _ => 0.0,
                        };
                        self.skip();
                        InputOptionValue::Float(value)
                    }
                    Some(token) if matches!(token.kind, TokenKind::Ident(_)) => {
                        let symbol = token.text;
                        self.skip();
                        InputOptionValue::Ident(symbol)
                    }
                    _ => {
                        self.expected("an input option value");
                        InputOptionValue::Ident(Symbol::EMPTY)
                    }
                };
                input_options.push(InputOption {
                    key: key_token.text,
                    value,
                    span: self.finish_span(option_start),
                });
                if !self.eat_punct(Punct::Comma) {
                    break;
                }
            }
            self.expect_punct(Punct::RParen);
        }

        let Some(type_id) = self.parse_type() else {
            self.expected("a type after input");
            self.recover_item();
            return None;
        };
        let mut decls = Vec::new();
        loop {
            let Some(decl) = self.parse_declarator_start() else {
                self.recover_item();
                return None;
            };
            decls.push(decl);
            if self.eat_punct(Punct::Comma) {
                continue;
            }
            break;
        }
        if !self.expect_semicolon() {
            self.recover_item();
        }
        let span = self.finish_span(start);
        Some(Item {
            kind: ItemKind::Variables(VarDecl {
                modifiers,
                type_id,
                decls,
                input_options,
                span,
            }),
            span,
            access: None,
        })
    }

    fn parse_namespace(&mut self, start: Span, access: Option<Access>) -> Option<Item> {
        self.skip(); // namespace
        let mut path = Vec::new();
        loop {
            let Some(name) = self.expect_ident("a namespace name") else {
                self.recover_item();
                return None;
            };
            path.push(name.text);
            if !self.eat_punct(Punct::ColonColon) {
                break;
            }
        }
        if !self.expect_punct(Punct::LBrace) {
            self.recover_item();
            return None;
        }
        let mut items = Vec::new();
        while !self.at_eof() && !self.at_punct(Punct::RBrace) && !self.stopped {
            let before = self.pos;
            let before_pending = self.pending_gt.is_some();
            if let Some(item) = self.parse_top_item() {
                items.push(item);
            }
            if self.pos == before && self.pending_gt.is_some() == before_pending && !self.stopped {
                self.skip();
            }
        }
        if !self.expect_punct(Punct::RBrace) {
            self.expected("'}'");
        }
        self.eat_punct(Punct::Semicolon);
        let span = self.finish_span(start);
        Some(Item {
            kind: ItemKind::Namespace(NamespaceDecl { path, items, span }),
            span,
            access,
        })
    }

    fn parse_class(
        &mut self,
        start: Span,
        template_params: Vec<Symbol>,
        access: Option<Access>,
    ) -> Option<Item> {
        let keyword = self.bump()?;
        let is_struct = keyword.is_keyword(Keyword::Struct);
        let name = match self.expect_ident("a class name") {
            Some(token) => token.text,
            None => {
                self.recover_item();
                return None;
            }
        };
        let base = if self.eat_punct(Punct::Colon) {
            let base_start = self.peek().map_or(self.eof_span(), |token| token.span);
            let mut base_access = None;
            if self.eat_keyword(Keyword::Public) {
                base_access = Some(Access::Public);
            } else if self.eat_keyword(Keyword::Protected) {
                base_access = Some(Access::Protected);
            } else if self.eat_keyword(Keyword::Private) {
                base_access = Some(Access::Private);
            }
            let mut path = Vec::new();
            while let Some(segment) = self.expect_ident("a base class name") {
                path.push(segment.text);
                if !self.eat_punct(Punct::ColonColon) {
                    break;
                }
            }
            Some(BaseClass {
                access: base_access,
                path,
                span: self.finish_span(base_start),
            })
        } else {
            None
        };
        if !self.expect_punct(Punct::LBrace) {
            self.recover_item();
            return None;
        }
        let mut members = Vec::new();
        let mut current_access: Option<Access> = None;
        while !self.at_eof() && !self.at_punct(Punct::RBrace) && !self.stopped {
            let before = self.pos;
            let before_pending = self.pending_gt.is_some();
            // Access labels.
            if let Some(access) = self.peek_access_label() {
                self.skip();
                self.skip(); // ':'
                current_access = Some(access);
                continue;
            }
            let member_start = self.peek().map_or(self.eof_span(), |token| token.span);
            if let Some(mut item) = self.parse_class_member(member_start, name, is_struct) {
                if item.access.is_none() {
                    item.access = current_access;
                }
                members.push(item);
            }
            if self.pos == before && self.pending_gt.is_some() == before_pending && !self.stopped {
                self.skip();
            }
        }
        if !self.expect_punct(Punct::RBrace) {
            self.expected("'}'");
        }
        self.eat_punct(Punct::Semicolon);
        let span = self.finish_span(start);
        Some(Item {
            kind: ItemKind::Class(ClassDecl {
                name,
                is_struct,
                base,
                template_params,
                members,
                span,
            }),
            span,
            access,
        })
    }

    fn peek_access_label(&self) -> Option<Access> {
        let access = match self.peek()?.kind {
            TokenKind::Keyword(Keyword::Public) => Access::Public,
            TokenKind::Keyword(Keyword::Protected) => Access::Protected,
            TokenKind::Keyword(Keyword::Private) => Access::Private,
            _ => return None,
        };
        if self
            .peek_at(1)
            .is_some_and(|token| token.is_punct(Punct::Colon))
        {
            Some(access)
        } else {
            None
        }
    }

    fn parse_class_member(
        &mut self,
        start: Span,
        class_name: Symbol,
        _is_struct: bool,
    ) -> Option<Item> {
        if !self.enter(start) {
            self.skip();
            return None;
        }
        let result = self.parse_class_member_inner(start, class_name);
        self.leave();
        result
    }

    fn parse_class_member_inner(&mut self, start: Span, class_name: Symbol) -> Option<Item> {
        let mut template_params = Vec::new();
        if self.at_keyword(Keyword::Template) {
            template_params = self.parse_template_params();
        }
        let mut modifiers = Modifiers::default();
        let mut access = None;
        self.parse_modifiers(&mut modifiers, &mut access);

        if self.at_keyword(Keyword::Enum) {
            return self.parse_enum(start, access);
        }
        if self.at_keyword(Keyword::Class) || self.at_keyword(Keyword::Struct) {
            return self.parse_class(start, template_params, access);
        }
        if self.at_keyword(Keyword::Typedef) {
            return self.parse_typedef(start, access);
        }
        if self.at_keyword(Keyword::Input) || self.at_keyword(Keyword::Sinput) {
            return self.parse_input_declaration(start, modifiers);
        }

        // Destructor: `~ClassName(...)`.
        if self.at_punct(Punct::Tilde) {
            self.skip();
            let Some(_name) = self.expect_ident("a destructor name") else {
                self.recover_member();
                return None;
            };
            return self.parse_function_after_name(
                start,
                Vec::new(),
                class_name,
                FunctionName::Destructor,
                modifiers,
                None,
                template_params,
                access,
            );
        }
        // Operator without an explicit return type (not common but accepted).
        if self.at_keyword(Keyword::Operator) {
            let (name, name_kind) = self.parse_operator_name();
            return self.parse_function_after_name(
                start,
                Vec::new(),
                name,
                name_kind,
                modifiers,
                None,
                template_params,
                access,
            );
        }
        // Constructor: `ClassName(...)`.
        if matches!(self.peek().map(|token| token.kind), Some(TokenKind::Ident(name)) if name == class_name)
            && self
                .peek_at(1)
                .is_some_and(|token| token.is_punct(Punct::LParen))
        {
            self.skip();
            return self.parse_function_after_name(
                start,
                Vec::new(),
                class_name,
                FunctionName::Constructor,
                modifiers,
                None,
                template_params,
                access,
            );
        }
        // Qualified constructor/destructor definition: `C::C(...)` / `C::~C(...)`.
        if let Some((path, name_kind)) = self.try_qualified_constructor_or_destructor(class_name) {
            let name = path.last().copied().unwrap_or(class_name);
            return self.parse_function_after_name(
                start,
                path,
                name,
                name_kind,
                modifiers,
                None,
                template_params,
                access,
            );
        }

        let Some(type_id) = self.parse_type() else {
            let span = self.peek().map_or(self.eof_span(), |token| token.span);
            self.report(
                Code::ExpectedDeclaration,
                span,
                format!("expected a class member, found {}", self.describe_current()),
            );
            self.recover_member();
            return Some(Item {
                kind: ItemKind::Error,
                span: self.finish_span(start),
                access,
            });
        };
        if self.at_keyword(Keyword::Operator) {
            let (name, name_kind) = self.parse_operator_name();
            return self.parse_function_after_name(
                start,
                Vec::new(),
                name,
                name_kind,
                modifiers,
                Some(type_id),
                template_params,
                access,
            );
        }
        let (prefix_ref, prefix_ptr) = self.parse_pointer_prefix();
        let Some(name_token) = self.peek() else {
            self.expected("a member name");
            self.recover_member();
            return None;
        };
        if !matches!(name_token.kind, TokenKind::Ident(_)) {
            self.expected("a member name");
            self.recover_member();
            return None;
        }
        if self
            .peek_at(1)
            .is_some_and(|token| token.is_punct(Punct::LParen))
        {
            self.skip();
            return self.parse_function_after_name(
                start,
                Vec::new(),
                name_token.text,
                FunctionName::Ident(name_token.text),
                modifiers,
                Some(type_id),
                template_params,
                access,
            );
        }
        self.skip();
        let mut first = self.parse_declarator_after_name(name_token);
        first.is_reference |= prefix_ref;
        first.is_pointer |= prefix_ptr;
        let mut decls = vec![first];
        while self.eat_punct(Punct::Comma) {
            let Some(next) = self.parse_declarator_start() else {
                break;
            };
            decls.push(next);
        }
        if !self.expect_semicolon() {
            self.recover_member();
        }
        let span = self.finish_span(start);
        Some(Item {
            kind: ItemKind::Variables(VarDecl {
                modifiers,
                type_id,
                decls,
                input_options: Vec::new(),
                span,
            }),
            span,
            access,
        })
    }

    fn try_qualified_constructor_or_destructor(
        &mut self,
        class_name: Symbol,
    ) -> Option<(Vec<Symbol>, FunctionName)> {
        // Only handles `C::C(` and `C::~C(` where the class has no namespace path.
        if !matches!(self.peek().map(|token| token.kind), Some(TokenKind::Ident(name)) if name == class_name)
        {
            return None;
        }
        let second = self.peek_at(1)?;
        if !second.is_punct(Punct::ColonColon) {
            return None;
        }
        let third = self.peek_at(2)?;
        match third.kind {
            TokenKind::Ident(name) if name == class_name => {
                if self
                    .peek_at(3)
                    .is_some_and(|token| token.is_punct(Punct::LParen))
                {
                    self.skip();
                    self.skip();
                    self.skip();
                    Some((vec![class_name], FunctionName::Constructor))
                } else {
                    None
                }
            }
            TokenKind::Punct(Punct::Tilde) => {
                let fourth = self.peek_at(3)?;
                if matches!(fourth.kind, TokenKind::Ident(name) if name == class_name) {
                    self.skip();
                    self.skip();
                    self.skip();
                    self.skip();
                    Some((vec![class_name], FunctionName::Destructor))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn parse_enum(&mut self, start: Span, access: Option<Access>) -> Option<Item> {
        self.skip(); // enum
        let name = match self.peek() {
            Some(token) if matches!(token.kind, TokenKind::Ident(_)) => self.bump().map(|t| t.text),
            _ => None,
        };
        if !self.expect_punct(Punct::LBrace) {
            self.recover_item();
            return None;
        }
        let mut members = Vec::new();
        while !self.at_eof() && !self.at_punct(Punct::RBrace) && !self.stopped {
            let Some(name_token) = self.expect_ident("an enum member name") else {
                self.recover_until(&[Punct::Comma, Punct::RBrace]);
                if self.eat_punct(Punct::Comma) {
                    continue;
                }
                break;
            };
            let member_start = name_token.span;
            let value = if self.eat_punct(Punct::Eq) {
                Some(self.parse_assignment())
            } else {
                None
            };
            members.push(EnumMember {
                name: name_token.text,
                value,
                span: self.finish_span(member_start),
            });
            if self.eat_punct(Punct::Comma) {
                continue;
            }
            break;
        }
        self.expect_punct(Punct::RBrace);
        self.expect_semicolon();
        let span = self.finish_span(start);
        Some(Item {
            kind: ItemKind::Enum(EnumDecl {
                name,
                members,
                span,
            }),
            span,
            access,
        })
    }

    fn parse_typedef(&mut self, start: Span, access: Option<Access>) -> Option<Item> {
        self.skip(); // typedef
        let _ = self.eat_keyword(Keyword::Const);
        let Some(ret_type) = self.parse_type() else {
            self.expected("a typedef target type");
            self.recover_item();
            return None;
        };
        if self.at_punct(Punct::LParen) {
            self.skip();
            if !self.eat_punct(Punct::Star) {
                self.expected("'*' in a function pointer typedef");
            }
            let Some(name_token) = self.expect_ident("a typedef name") else {
                self.recover_item();
                return None;
            };
            self.expect_punct(Punct::RParen);
            let params = if self.at_punct(Punct::LParen) {
                self.parse_fnptr_params()
            } else {
                Vec::new()
            };
            if !self.expect_semicolon() {
                self.recover_item();
            }
            let span = self.finish_span(start);
            let fn_type = self.push_function_pointer_type(ret_type, params, span);
            return Some(Item {
                kind: ItemKind::Typedef(TypedefDecl {
                    name: name_token.text,
                    target: fn_type,
                    span,
                }),
                span,
                access,
            });
        }
        let Some(name_token) = self.expect_ident("a typedef name") else {
            self.recover_item();
            return None;
        };
        if !self.expect_semicolon() {
            self.recover_item();
        }
        let span = self.finish_span(start);
        Some(Item {
            kind: ItemKind::Typedef(TypedefDecl {
                name: name_token.text,
                target: ret_type,
                span,
            }),
            span,
            access,
        })
    }

    fn parse_type(&mut self) -> Option<TypeId> {
        let span = self.peek().map_or(self.eof_span(), |token| token.span);
        if !self.check_node_limit(span) || !self.enter(span) {
            return None;
        }
        let result = self.parse_type_inner();
        self.leave();
        result
    }

    fn parse_type_inner(&mut self) -> Option<TypeId> {
        let token = self.peek()?;
        let start = token.span;
        if let TokenKind::Keyword(keyword) = token.kind {
            if let Some(primitive) = Primitive::from_keyword(keyword) {
                self.skip();
                let id = TypeId(u32::try_from(self.tree.types.len()).unwrap_or(u32::MAX));
                self.tree.types.push(TypeExpr {
                    kind: TypeKind::Primitive(primitive),
                    span: start,
                });
                return Some(id);
            }
            return None;
        }
        if !matches!(token.kind, TokenKind::Ident(_)) {
            return None;
        }
        let mut path = Vec::new();
        while let Some(segment) = self.peek() {
            if !matches!(segment.kind, TokenKind::Ident(_)) {
                break;
            }
            self.skip();
            path.push(segment.text);
            if !self.eat_punct(Punct::ColonColon) {
                break;
            }
        }
        let kind = if self.at_punct(Punct::Lt) {
            self.skip();
            let mut args = Vec::new();
            if !self.at_punct(Punct::Gt) {
                loop {
                    if self.at_punct(Punct::Gt) || self.at_eof() || self.stopped {
                        break;
                    }
                    let Some(arg) = self.parse_type() else {
                        let span = self.peek().map_or(self.eof_span(), |token| token.span);
                        self.report(
                            Code::ExpectedToken,
                            span,
                            "expected a template argument type",
                        );
                        break;
                    };
                    args.push(arg);
                    if self.eat_punct(Punct::Comma) {
                        continue;
                    }
                    break;
                }
            }
            if !self.consume_template_close() {
                let span = self.peek().map_or(self.eof_span(), |token| token.span);
                self.report(
                    Code::ExpectedToken,
                    span,
                    "expected '>' to close the template arguments",
                );
            }
            TypeKind::Template { path, args }
        } else {
            TypeKind::Named(path)
        };
        let span = self.finish_span(start);
        let id = TypeId(u32::try_from(self.tree.types.len()).unwrap_or(u32::MAX));
        self.tree.types.push(TypeExpr { kind, span });
        Some(id)
    }

    // ---------------------------------------------------------------- statements

    fn parse_stmt(&mut self) -> StmtId {
        let start = self.peek().map_or(self.eof_span(), |token| token.span);
        if self.stopped || !self.check_node_limit(start) {
            return self.push_stmt(Stmt {
                kind: StmtKind::Error,
                span: start,
            });
        }
        if !self.enter(start) {
            if !self.at_eof() {
                self.skip();
            }
            return self.push_stmt(Stmt {
                kind: StmtKind::Error,
                span: start,
            });
        }
        let stmt = self.parse_stmt_inner(start);
        self.leave();
        stmt
    }

    fn parse_stmt_inner(&mut self, start: Span) -> StmtId {
        let Some(token) = self.peek() else {
            return self.error_stmt(start);
        };
        match token.kind {
            TokenKind::Punct(Punct::LBrace) => {
                self.skip();
                let mut stmts = Vec::new();
                while !self.at_eof() && !self.at_punct(Punct::RBrace) && !self.stopped {
                    let before = self.pos;
                    let before_pending = self.pending_gt.is_some();
                    stmts.push(self.parse_stmt());
                    if self.pos == before
                        && self.pending_gt.is_some() == before_pending
                        && !self.stopped
                    {
                        self.skip();
                    }
                }
                if self.at_punct(Punct::RBrace) {
                    self.skip();
                } else {
                    self.report(
                        Code::UnexpectedEof,
                        self.eof_span(),
                        "block is missing its closing '}'",
                    );
                }
                self.stmt_node(StmtKind::Block(stmts), start)
            }
            TokenKind::Punct(Punct::Semicolon) => {
                self.skip();
                self.stmt_node(StmtKind::Empty, start)
            }
            TokenKind::Keyword(Keyword::If) => {
                self.skip();
                self.expect_punct(Punct::LParen);
                let condition = self.parse_expr();
                self.expect_punct(Punct::RParen);
                let then_branch = self.parse_stmt();
                let else_branch = if self.eat_keyword(Keyword::Else) {
                    Some(self.parse_stmt())
                } else {
                    None
                };
                self.stmt_node(
                    StmtKind::If {
                        condition,
                        then_branch,
                        else_branch,
                    },
                    start,
                )
            }
            TokenKind::Keyword(Keyword::For) => {
                self.skip();
                self.expect_punct(Punct::LParen);
                let init = if self.eat_punct(Punct::Semicolon) {
                    None
                } else if self.looks_like_local_decl() {
                    let decl = self.parse_local_decl(true);
                    Some(ForInit::Decl(decl))
                } else {
                    let expr = self.parse_expr();
                    self.expect_semicolon();
                    Some(ForInit::Expr(expr))
                };
                let condition = if self.at_punct(Punct::Semicolon) {
                    None
                } else {
                    Some(self.parse_expr())
                };
                self.expect_punct(Punct::Semicolon);
                let step = if self.at_punct(Punct::RParen) {
                    None
                } else {
                    Some(self.parse_expr())
                };
                self.expect_punct(Punct::RParen);
                let body = self.parse_stmt();
                self.stmt_node(
                    StmtKind::For {
                        init,
                        condition,
                        step,
                        body,
                    },
                    start,
                )
            }
            TokenKind::Keyword(Keyword::While) => {
                self.skip();
                self.expect_punct(Punct::LParen);
                let condition = self.parse_expr();
                self.expect_punct(Punct::RParen);
                let body = self.parse_stmt();
                self.stmt_node(StmtKind::While { condition, body }, start)
            }
            TokenKind::Keyword(Keyword::Do) => {
                self.skip();
                let body = self.parse_stmt();
                if !self.eat_keyword(Keyword::While) {
                    self.expected("'while' after a do body");
                }
                self.expect_punct(Punct::LParen);
                let condition = self.parse_expr();
                self.expect_punct(Punct::RParen);
                self.expect_semicolon();
                self.stmt_node(StmtKind::DoWhile { body, condition }, start)
            }
            TokenKind::Keyword(Keyword::Switch) => self.parse_switch(start),
            TokenKind::Keyword(Keyword::Break) => {
                self.skip();
                self.expect_semicolon();
                self.stmt_node(StmtKind::Break, start)
            }
            TokenKind::Keyword(Keyword::Continue) => {
                self.skip();
                self.expect_semicolon();
                self.stmt_node(StmtKind::Continue, start)
            }
            TokenKind::Keyword(Keyword::Return) => {
                self.skip();
                let value = if self.at_punct(Punct::Semicolon) {
                    None
                } else {
                    Some(self.parse_expr())
                };
                self.expect_semicolon();
                self.stmt_node(StmtKind::Return(value), start)
            }
            TokenKind::Keyword(Keyword::Delete) => {
                self.skip();
                let value = self.parse_expr();
                self.expect_semicolon();
                self.stmt_node(StmtKind::Delete(value), start)
            }
            _ => {
                if self.looks_like_local_decl() {
                    let decl = self.parse_local_decl(true);
                    self.stmt_node(StmtKind::Decl(decl), start)
                } else {
                    let expr = self.parse_expr();
                    self.expect_semicolon();
                    self.stmt_node(StmtKind::Expr(expr), start)
                }
            }
        }
    }

    fn parse_switch(&mut self, start: Span) -> StmtId {
        self.skip(); // switch
        self.expect_punct(Punct::LParen);
        let value = self.parse_expr();
        self.expect_punct(Punct::RParen);
        if !self.expect_punct(Punct::LBrace) {
            let body = self.error_stmt(start);
            let _ = body;
            return self.stmt_node(
                StmtKind::Switch {
                    value,
                    cases: Vec::new(),
                },
                start,
            );
        }
        let mut cases: Vec<SwitchCase> = Vec::new();
        while !self.at_eof() && !self.at_punct(Punct::RBrace) && !self.stopped {
            let case_start = self.peek().map_or(self.eof_span(), |token| token.span);
            if self.at_keyword(Keyword::Case) || self.at_keyword(Keyword::Default) {
                let is_default = self.at_keyword(Keyword::Default);
                self.skip();
                let label = if is_default {
                    None
                } else {
                    Some(self.parse_expr())
                };
                self.expect_punct(Punct::Colon);
                let mut stmts = Vec::new();
                while !self.at_eof()
                    && !self.at_punct(Punct::RBrace)
                    && !self.at_keyword(Keyword::Case)
                    && !self.at_keyword(Keyword::Default)
                    && !self.stopped
                {
                    let before = self.pos;
                    let before_pending = self.pending_gt.is_some();
                    stmts.push(self.parse_stmt());
                    if self.pos == before
                        && self.pending_gt.is_some() == before_pending
                        && !self.stopped
                    {
                        self.skip();
                    }
                }
                cases.push(SwitchCase {
                    label,
                    stmts,
                    span: self.finish_span(case_start),
                });
            } else {
                let span = self.peek().map_or(self.eof_span(), |token| token.span);
                self.report(
                    Code::UnexpectedToken,
                    span,
                    "expected 'case', 'default' or '}' inside a switch",
                );
                let stray = self.parse_stmt();
                if let Some(last) = cases.last_mut() {
                    last.stmts.push(stray);
                } else {
                    cases.push(SwitchCase {
                        label: None,
                        stmts: vec![stray],
                        span,
                    });
                }
            }
        }
        self.expect_punct(Punct::RBrace);
        self.stmt_node(StmtKind::Switch { value, cases }, start)
    }

    fn parse_local_decl(&mut self, require_semicolon: bool) -> VarDecl {
        let start = self.peek().map_or(self.eof_span(), |token| token.span);
        let mut modifiers = Modifiers::default();
        let mut access = None;
        self.parse_modifiers(&mut modifiers, &mut access);
        let Some(type_id) = self.parse_type() else {
            self.expected("a variable type");
            if require_semicolon {
                self.expect_semicolon();
            }
            let span = self.finish_span(start);
            return VarDecl {
                modifiers,
                type_id: self.error_type(span),
                decls: Vec::new(),
                input_options: Vec::new(),
                span,
            };
        };
        let mut decls = Vec::new();
        loop {
            let Some(decl) = self.parse_declarator_start() else {
                self.expect_semicolon();
                break;
            };
            decls.push(decl);
            if self.eat_punct(Punct::Comma) {
                continue;
            }
            break;
        }
        if require_semicolon {
            self.expect_semicolon();
        }
        let span = self.finish_span(start);
        VarDecl {
            modifiers,
            type_id,
            decls,
            input_options: Vec::new(),
            span,
        }
    }

    fn expect_semicolon(&mut self) -> bool {
        if self.eat_punct(Punct::Semicolon) {
            return true;
        }
        self.expected("';'");
        // Recover to the end of the statement.
        while let Some(token) = self.peek() {
            if token.is_punct(Punct::Semicolon) {
                self.skip();
                break;
            }
            if token.is_punct(Punct::RBrace) || token.is_punct(Punct::LBrace) {
                break;
            }
            self.skip();
        }
        false
    }

    fn recover_item(&mut self) {
        let mut depth = 0usize;
        while let Some(token) = self.peek() {
            match token.kind {
                TokenKind::Punct(Punct::Semicolon) if depth == 0 => {
                    self.skip();
                    return;
                }
                TokenKind::Punct(Punct::LBrace) => {
                    depth = depth.saturating_add(1);
                    self.skip();
                }
                TokenKind::Punct(Punct::RBrace) => {
                    if depth == 0 {
                        return;
                    }
                    depth = depth.saturating_sub(1);
                    self.skip();
                }
                TokenKind::Keyword(keyword) if depth == 0 && is_item_start(keyword) => return,
                _ => {
                    self.skip();
                }
            }
        }
    }

    fn recover_member(&mut self) {
        self.recover_item();
    }

    fn recover_until(&mut self, stops: &[Punct]) {
        while let Some(token) = self.peek() {
            if token.kind == TokenKind::Punct(Punct::RBrace)
                || token.kind == TokenKind::Punct(Punct::LBrace)
            {
                return;
            }
            if let TokenKind::Punct(punct) = token.kind
                && stops.contains(&punct)
            {
                return;
            }
            self.skip();
        }
    }

    fn looks_like_local_decl(&self) -> bool {
        let Some(first) = self.peek() else {
            return false;
        };
        match first.kind {
            TokenKind::Keyword(keyword) => match keyword {
                Keyword::Static | Keyword::Const => true,
                other => Primitive::from_keyword(other).is_some() && other != Keyword::Void,
            },
            TokenKind::Ident(_) => {
                let mut index = 0usize;
                let mut segments = 0usize;
                loop {
                    let Some(token) = self.peek_at(index) else {
                        return false;
                    };
                    if !matches!(token.kind, TokenKind::Ident(_)) {
                        return false;
                    }
                    segments = segments.saturating_add(1);
                    index = index.saturating_add(1);
                    let Some(next) = self.peek_at(index) else {
                        return false;
                    };
                    if next.is_punct(Punct::ColonColon) {
                        index = index.saturating_add(1);
                        continue;
                    }
                    if next.is_punct(Punct::Lt) {
                        // Skip template arguments.
                        let mut depth = 1i32;
                        index = index.saturating_add(1);
                        let mut guard = 0usize;
                        while depth > 0 && guard < 4096 {
                            let Some(inner) = self.peek_at(index) else {
                                return false;
                            };
                            index = index.saturating_add(1);
                            guard = guard.saturating_add(1);
                            match inner.kind {
                                TokenKind::Punct(Punct::Lt) => depth = depth.saturating_add(1),
                                TokenKind::Punct(Punct::Gt) => depth = depth.saturating_sub(1),
                                TokenKind::Punct(Punct::Shr) => depth = depth.saturating_sub(2),
                                TokenKind::Punct(Punct::Semicolon)
                                | TokenKind::Punct(Punct::LBrace)
                                | TokenKind::Punct(Punct::RBrace) => return false,
                                _ => {}
                            }
                        }
                        if depth > 0 {
                            return false;
                        }
                        let Some(after) = self.peek_at(index) else {
                            return false;
                        };
                        return matches!(after.kind, TokenKind::Ident(_))
                            || after.is_punct(Punct::Amp)
                            || after.is_punct(Punct::Star)
                            || after.is_punct(Punct::LParen);
                    }
                    if segments == 0 {
                        return false;
                    }
                    return match next.kind {
                        TokenKind::Ident(_) => true,
                        TokenKind::Punct(Punct::Amp | Punct::Star) => self
                            .peek_at(index.saturating_add(1))
                            .is_some_and(|token| matches!(token.kind, TokenKind::Ident(_))),
                        TokenKind::Punct(Punct::LParen) => {
                            // Named-type function pointer: `Type (*name)(...)`.
                            self.peek_at(index.saturating_add(1))
                                .is_some_and(|token| token.is_punct(Punct::Star))
                                && self
                                    .peek_at(index.saturating_add(2))
                                    .is_some_and(|token| matches!(token.kind, TokenKind::Ident(_)))
                        }
                        _ => false,
                    };
                }
            }
            _ => false,
        }
    }

    // ---------------------------------------------------------------- expressions

    fn parse_expr(&mut self) -> ExprId {
        self.parse_assignment()
    }

    fn parse_assignment(&mut self) -> ExprId {
        let start = self.peek().map_or(self.eof_span(), |token| token.span);
        if self.stopped || !self.check_node_limit(start) {
            return self.error_expr(start);
        }
        if !self.enter(start) {
            if !self.at_eof() {
                self.skip();
            }
            return self.error_expr(start);
        }
        let result = self.parse_assignment_inner(start);
        self.leave();
        result
    }

    fn parse_assignment_inner(&mut self, start: Span) -> ExprId {
        let lhs = self.parse_ternary();
        if let Some(token) = self.peek()
            && let TokenKind::Punct(punct) = token.kind
            && let Some(op) = AssignOp::from_punct(punct)
        {
            self.skip();
            let value = self.parse_assignment();
            let mut span = self.finish_span(start);
            span = span.merge(self.tree.expr(lhs).map_or(start, |expr| expr.span));
            return self.push_expr(Expr {
                kind: ExprKind::Assign {
                    op,
                    target: lhs,
                    value,
                },
                span,
            });
        }
        lhs
    }

    fn parse_ternary(&mut self) -> ExprId {
        let start = self.peek().map_or(self.eof_span(), |token| token.span);
        let condition = self.parse_binary(1);
        if self.eat_punct(Punct::Question) {
            let then_value = self.parse_expr();
            let _ = self.expect_punct(Punct::Colon);
            let else_value = self.parse_assignment();
            return self.expr_node(
                ExprKind::Ternary {
                    condition,
                    then_value,
                    else_value,
                },
                start,
            );
        }
        condition
    }

    fn parse_binary(&mut self, min_precedence: u8) -> ExprId {
        let start = self.peek().map_or(self.eof_span(), |token| token.span);
        let mut lhs = self.parse_unary();
        while let Some(token) = self.peek() {
            let TokenKind::Punct(punct) = token.kind else {
                break;
            };
            let Some(op) = BinaryOp::from_punct(punct) else {
                break;
            };
            let precedence = op.precedence();
            if precedence < min_precedence {
                break;
            }
            self.skip();
            let rhs = self.parse_binary(precedence.saturating_add(1));
            let span = self.finish_span(start);
            lhs = self.push_expr(Expr {
                kind: ExprKind::Binary { op, lhs, rhs },
                span,
            });
        }
        lhs
    }

    fn parse_unary(&mut self) -> ExprId {
        let start = self.peek().map_or(self.eof_span(), |token| token.span);
        if self.stopped || !self.check_node_limit(start) {
            return self.error_expr(start);
        }
        if !self.enter(start) {
            if !self.at_eof() {
                self.skip();
            }
            return self.error_expr(start);
        }
        let result = self.parse_unary_inner(start);
        self.leave();
        result
    }

    fn parse_unary_inner(&mut self, start: Span) -> ExprId {
        let Some(token) = self.peek() else {
            return self.error_expr(start);
        };
        let prefix = match token.kind {
            TokenKind::Punct(Punct::Plus) => Some(UnaryOp::Plus),
            TokenKind::Punct(Punct::Minus) => Some(UnaryOp::Minus),
            TokenKind::Punct(Punct::Bang) => Some(UnaryOp::Not),
            TokenKind::Punct(Punct::Tilde) => Some(UnaryOp::BitNot),
            TokenKind::Punct(Punct::PlusPlus) => Some(UnaryOp::PreIncrement),
            TokenKind::Punct(Punct::MinusMinus) => Some(UnaryOp::PreDecrement),
            _ => None,
        };
        if let Some(op) = prefix {
            self.skip();
            let operand = self.parse_unary();
            return self.expr_node(ExprKind::Unary { op, operand }, start);
        }
        if self.at_keyword(Keyword::New) {
            return self.parse_new(start);
        }
        if self.at_keyword(Keyword::Sizeof) {
            return self.parse_sizeof(start);
        }
        if self.at_punct(Punct::LParen) && self.scan_cast_end() {
            self.skip(); // (
            if self.eat_keyword(Keyword::Const) {
                // const in a cast has no effect on the parsed type
            }
            let Some(type_id) = self.parse_type() else {
                self.expected("a type in a cast");
                return self.error_expr(start);
            };
            self.expect_punct(Punct::RParen);
            let value = self.parse_unary();
            return self.expr_node(ExprKind::Cast { type_id, value }, start);
        }
        self.parse_postfix()
    }

    fn scan_cast_end(&self) -> bool {
        // Current token is '('.
        let mut index = 1usize;
        let Some(mut token) = self.peek_at(index) else {
            return false;
        };
        if token.is_keyword(Keyword::Const) {
            index = index.saturating_add(1);
            let Some(next) = self.peek_at(index) else {
                return false;
            };
            token = next;
        }
        let primitive = matches!(token.kind, TokenKind::Keyword(keyword) if Primitive::from_keyword(keyword).is_some());
        if primitive {
            index = index.saturating_add(1);
        } else if matches!(token.kind, TokenKind::Ident(_)) {
            // Scan a path with optional template arguments.
            let mut segments = 0usize;
            loop {
                let Some(current) = self.peek_at(index) else {
                    return false;
                };
                if !matches!(current.kind, TokenKind::Ident(_)) {
                    return false;
                }
                segments = segments.saturating_add(1);
                index = index.saturating_add(1);
                let Some(next) = self.peek_at(index) else {
                    return false;
                };
                if next.is_punct(Punct::ColonColon) {
                    index = index.saturating_add(1);
                    continue;
                }
                if next.is_punct(Punct::Lt) {
                    let mut depth = 1i32;
                    index = index.saturating_add(1);
                    let mut guard = 0usize;
                    while depth > 0 && guard < 1024 {
                        let Some(inner) = self.peek_at(index) else {
                            return false;
                        };
                        index = index.saturating_add(1);
                        guard = guard.saturating_add(1);
                        match inner.kind {
                            TokenKind::Punct(Punct::Lt) => depth = depth.saturating_add(1),
                            TokenKind::Punct(Punct::Gt) => depth = depth.saturating_sub(1),
                            TokenKind::Punct(Punct::Shr) => depth = depth.saturating_sub(2),
                            _ => {}
                        }
                    }
                    if depth > 0 {
                        return false;
                    }
                }
                break;
            }
            if segments == 0 {
                return false;
            }
        } else {
            return false;
        }
        while self
            .peek_at(index)
            .is_some_and(|token| token.is_punct(Punct::Star))
        {
            index = index.saturating_add(1);
        }
        let Some(close) = self.peek_at(index) else {
            return false;
        };
        if !close.is_punct(Punct::RParen) {
            return false;
        }
        let Some(after) = self.peek_at(index.saturating_add(1)) else {
            return false;
        };
        if primitive {
            can_start_unary(after)
        } else {
            // For named types, avoid mistaking `(a) - b` for a cast.
            matches!(
                after.kind,
                TokenKind::Ident(_)
                    | TokenKind::IntLit(_)
                    | TokenKind::FloatLit(_)
                    | TokenKind::StringLit(_)
                    | TokenKind::CharLit(_)
                    | TokenKind::DateLit(_)
                    | TokenKind::ColorLit(_)
                    | TokenKind::Punct(
                        Punct::LParen
                            | Punct::Bang
                            | Punct::Tilde
                            | Punct::PlusPlus
                            | Punct::MinusMinus,
                    )
                    | TokenKind::Keyword(
                        Keyword::True
                            | Keyword::False
                            | Keyword::Null
                            | Keyword::This
                            | Keyword::New
                            | Keyword::Sizeof,
                    )
            )
        }
    }

    fn parse_new(&mut self, start: Span) -> ExprId {
        self.skip(); // new
        let Some(type_id) = self.parse_type() else {
            self.expected("a type after new");
            return self.error_expr(start);
        };
        let mut args = Vec::new();
        let mut dims = Vec::new();
        if self.eat_punct(Punct::LParen) {
            args = self.parse_call_args_after_open();
        }
        while self.eat_punct(Punct::LBracket) {
            if self.at_punct(Punct::RBracket) {
                self.skip();
            } else {
                dims.push(self.parse_assignment());
                self.expect_punct(Punct::RBracket);
            }
        }
        self.expr_node(
            ExprKind::New {
                type_id,
                args,
                dims,
            },
            start,
        )
    }

    fn looks_like_template_call(&self) -> bool {
        if !self.at_punct(Punct::Lt) {
            return false;
        }
        let mut depth: i32 = 1;
        let mut index = 1usize;
        while index < 1024 {
            let Some(token) = self.peek_at(index) else {
                return false;
            };
            match token.kind {
                TokenKind::Punct(Punct::Lt) => depth = depth.saturating_add(1),
                TokenKind::Punct(Punct::Gt) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return self.peek_at(index.saturating_add(1)).is_some_and(|after| {
                            after.is_punct(Punct::LParen) || after.is_punct(Punct::ColonColon)
                        });
                    }
                }
                TokenKind::Punct(Punct::Shr) => {
                    depth = depth.saturating_sub(2);
                    if depth <= 0 {
                        return self.peek_at(index.saturating_add(1)).is_some_and(|after| {
                            after.is_punct(Punct::LParen) || after.is_punct(Punct::ColonColon)
                        });
                    }
                }
                TokenKind::Punct(
                    Punct::Semicolon | Punct::LBrace | Punct::RBrace | Punct::RParen,
                )
                | TokenKind::Eof => return false,
                _ => {}
            }
            index = index.saturating_add(1);
        }
        false
    }

    fn parse_template_args_here(&mut self) -> Vec<TypeId> {
        let mut args = Vec::new();
        self.skip(); // '<'
        if !self.at_punct(Punct::Gt) {
            loop {
                if self.at_punct(Punct::Gt) || self.at_eof() || self.stopped {
                    break;
                }
                let Some(arg) = self.parse_type() else {
                    let span = self.peek().map_or(self.eof_span(), |token| token.span);
                    self.report(
                        Code::ExpectedToken,
                        span,
                        "expected a template argument type",
                    );
                    break;
                };
                args.push(arg);
                if self.eat_punct(Punct::Comma) {
                    continue;
                }
                break;
            }
        }
        if !self.consume_template_close() {
            let span = self.peek().map_or(self.eof_span(), |token| token.span);
            self.report(
                Code::ExpectedToken,
                span,
                "expected '>' to close the template arguments",
            );
        }
        args
    }

    fn parse_sizeof(&mut self, start: Span) -> ExprId {
        self.skip(); // sizeof
        if self.at_punct(Punct::LParen) {
            let is_type = self.peek_at(1).is_some_and(|inside| {
                matches!(inside.kind, TokenKind::Keyword(keyword) if Primitive::from_keyword(keyword).is_some())
            });
            if is_type {
                self.skip();
                if let Some(type_id) = self.parse_type() {
                    self.expect_punct(Punct::RParen);
                    return self.expr_node(ExprKind::SizeofType(type_id), start);
                }
            }
            self.skip();
            let value = self.parse_expr();
            self.expect_punct(Punct::RParen);
            return self.expr_node(ExprKind::SizeofExpr(value), start);
        }
        let value = self.parse_unary();
        self.expr_node(ExprKind::SizeofExpr(value), start)
    }

    fn parse_postfix(&mut self) -> ExprId {
        let start = self.peek().map_or(self.eof_span(), |token| token.span);
        let mut expr = self.parse_primary();
        while let Some(token) = self.peek() {
            match token.kind {
                TokenKind::Punct(Punct::LParen) => {
                    self.skip();
                    let args = self.parse_call_args_after_open();
                    let span = self.finish_span(start);
                    expr = self.push_expr(Expr {
                        kind: ExprKind::Call { callee: expr, args },
                        span,
                    });
                }
                TokenKind::Punct(Punct::LBracket) => {
                    self.skip();
                    let index = self.parse_expr();
                    self.expect_punct(Punct::RBracket);
                    let span = self.finish_span(start);
                    expr = self.push_expr(Expr {
                        kind: ExprKind::Index {
                            target: expr,
                            index,
                        },
                        span,
                    });
                }
                TokenKind::Punct(Punct::Dot) => {
                    self.skip();
                    let Some(member) = self.peek() else {
                        self.expected("a member name");
                        break;
                    };
                    if matches!(member.kind, TokenKind::Ident(_))
                        || matches!(member.kind, TokenKind::Keyword(_))
                    {
                        self.skip();
                        let name = if let TokenKind::Ident(symbol) = member.kind {
                            symbol
                        } else {
                            member.text
                        };
                        let span = self.finish_span(start);
                        expr = self.push_expr(Expr {
                            kind: ExprKind::Member { target: expr, name },
                            span,
                        });
                    } else {
                        self.expected("a member name");
                        break;
                    }
                }
                TokenKind::Punct(Punct::PlusPlus) => {
                    self.skip();
                    let span = self.finish_span(start);
                    expr = self.push_expr(Expr {
                        kind: ExprKind::Unary {
                            op: UnaryOp::PostIncrement,
                            operand: expr,
                        },
                        span,
                    });
                }
                TokenKind::Punct(Punct::MinusMinus) => {
                    self.skip();
                    let span = self.finish_span(start);
                    expr = self.push_expr(Expr {
                        kind: ExprKind::Unary {
                            op: UnaryOp::PostDecrement,
                            operand: expr,
                        },
                        span,
                    });
                }
                _ => break,
            }
        }
        expr
    }

    fn parse_call_args_after_open(&mut self) -> Vec<ExprId> {
        let mut args = Vec::new();
        while !self.at_eof() && !self.at_punct(Punct::RParen) && !self.stopped {
            let before = self.pos;
            let before_pending = self.pending_gt.is_some();
            let arg = self.parse_expr();
            args.push(arg);
            if self.eat_punct(Punct::Comma) {
                continue;
            }
            if self.pos == before && self.pending_gt.is_some() == before_pending {
                // No progress: consume one token to avoid spinning.
                if !self.at_punct(Punct::RParen) {
                    self.skip();
                }
            }
            break;
        }
        if !self.expect_punct(Punct::RParen) {
            self.recover_until(&[Punct::RParen]);
            self.eat_punct(Punct::RParen);
        }
        args
    }

    fn parse_primary(&mut self) -> ExprId {
        let start = self.peek().map_or(self.eof_span(), |token| token.span);
        if self.stopped || !self.check_node_limit(start) {
            return self.error_expr(start);
        }
        let Some(token) = self.peek() else {
            let span = self.eof_span();
            self.report(
                Code::ExpectedExpression,
                span,
                "expected an expression, found end of file",
            );
            return self.error_expr(span);
        };
        match token.kind {
            TokenKind::IntLit(value) => {
                self.skip();
                return self.push_expr(Expr {
                    kind: ExprKind::Int(value),
                    span: token.span,
                });
            }
            TokenKind::FloatLit(value) => {
                self.skip();
                return self.push_expr(Expr {
                    kind: ExprKind::Float(value),
                    span: token.span,
                });
            }
            TokenKind::StringLit(symbol) => {
                self.skip();
                let mut value = symbol;
                let mut span = token.span;
                // Adjacent string literals concatenate.
                while let Some(next) = self.peek() {
                    if let TokenKind::StringLit(next_symbol) = next.kind {
                        self.skip();
                        let left = self.interner.resolve(value).to_owned();
                        let right = self.interner.resolve(next_symbol).to_owned();
                        let joined = format!("{left}{right}");
                        value = self.interner.intern(&joined);
                        span = span.merge(next.span);
                    } else {
                        break;
                    }
                }
                return self.push_expr(Expr {
                    kind: ExprKind::String(value),
                    span,
                });
            }
            TokenKind::CharLit(value) => {
                self.skip();
                return self.push_expr(Expr {
                    kind: ExprKind::Char(value),
                    span: token.span,
                });
            }
            TokenKind::DateLit(value) => {
                self.skip();
                return self.push_expr(Expr {
                    kind: ExprKind::Date(value),
                    span: token.span,
                });
            }
            TokenKind::ColorLit(value) => {
                self.skip();
                return self.push_expr(Expr {
                    kind: ExprKind::Color(value),
                    span: token.span,
                });
            }
            TokenKind::Keyword(Keyword::True) => {
                self.skip();
                return self.push_expr(Expr {
                    kind: ExprKind::Bool(true),
                    span: token.span,
                });
            }
            TokenKind::Keyword(Keyword::False) => {
                self.skip();
                return self.push_expr(Expr {
                    kind: ExprKind::Bool(false),
                    span: token.span,
                });
            }
            TokenKind::Keyword(Keyword::Null) => {
                self.skip();
                return self.push_expr(Expr {
                    kind: ExprKind::Null,
                    span: token.span,
                });
            }
            TokenKind::Keyword(Keyword::This) => {
                self.skip();
                return self.push_expr(Expr {
                    kind: ExprKind::This,
                    span: token.span,
                });
            }
            TokenKind::Ident(_) => {
                let mut path = Vec::new();
                let symbol = match token.kind {
                    TokenKind::Ident(symbol) => symbol,
                    _ => Symbol::EMPTY,
                };
                self.skip();
                path.push(symbol);
                while self.at_punct(Punct::ColonColon) {
                    let Some(next) = self.peek_at(1) else {
                        break;
                    };
                    if matches!(next.kind, TokenKind::Ident(_)) {
                        self.skip();
                        self.skip();
                        path.push(next.text);
                    } else {
                        break;
                    }
                }
                let span = self.finish_span(start);
                if self.looks_like_template_call() {
                    let args = self.parse_template_args_here();
                    return self.push_expr(Expr {
                        kind: ExprKind::Template { path, args },
                        span: self.finish_span(start),
                    });
                }
                let kind = if path.len() == 1 {
                    ExprKind::Ident(symbol)
                } else {
                    ExprKind::Qualified(path)
                };
                return self.push_expr(Expr { kind, span });
            }
            TokenKind::Punct(Punct::ColonColon) => {
                self.skip();
                let mut path = Vec::new();
                if let Some(next) = self.peek()
                    && matches!(next.kind, TokenKind::Ident(_))
                {
                    self.skip();
                    path.push(next.text);
                }
                while self.at_punct(Punct::ColonColon) {
                    let Some(next) = self.peek_at(1) else {
                        break;
                    };
                    if matches!(next.kind, TokenKind::Ident(_)) {
                        self.skip();
                        self.skip();
                        path.push(next.text);
                    } else {
                        break;
                    }
                }
                let span = self.finish_span(start);
                let kind = if path.len() == 1 {
                    ExprKind::Ident(path.first().copied().unwrap_or(Symbol::EMPTY))
                } else if path.is_empty() {
                    ExprKind::Error
                } else {
                    ExprKind::Qualified(path)
                };
                return self.push_expr(Expr { kind, span });
            }
            TokenKind::Punct(Punct::LParen) => {
                self.skip();
                let expr = self.parse_expr();
                if !self.expect_punct(Punct::RParen) {
                    self.recover_until(&[Punct::RParen]);
                    self.eat_punct(Punct::RParen);
                }
                return expr;
            }
            TokenKind::Punct(Punct::LBrace) => {
                self.skip();
                let mut items = Vec::new();
                while !self.at_eof() && !self.at_punct(Punct::RBrace) && !self.stopped {
                    let before = self.pos;
                    let before_pending = self.pending_gt.is_some();
                    items.push(self.parse_assignment());
                    if self.eat_punct(Punct::Comma) {
                        continue;
                    }
                    if self.pos == before && self.pending_gt.is_some() == before_pending {
                        break;
                    }
                    break;
                }
                self.expect_punct(Punct::RBrace);
                return self.expr_node(ExprKind::InitList(items), start);
            }
            _ => {}
        }
        let span = token.span;
        self.report(
            Code::ExpectedExpression,
            span,
            format!("expected an expression, found {}", self.token_text(token)),
        );
        if !matches!(
            token.kind,
            TokenKind::Punct(
                Punct::Semicolon
                    | Punct::RParen
                    | Punct::RBracket
                    | Punct::RBrace
                    | Punct::Comma
                    | Punct::Colon
            )
        ) {
            self.skip();
        }
        self.error_expr(span)
    }
}

fn can_start_unary(token: Token) -> bool {
    matches!(
        token.kind,
        TokenKind::Ident(_)
            | TokenKind::IntLit(_)
            | TokenKind::FloatLit(_)
            | TokenKind::StringLit(_)
            | TokenKind::CharLit(_)
            | TokenKind::DateLit(_)
            | TokenKind::ColorLit(_)
            | TokenKind::Punct(
                Punct::LParen
                    | Punct::Plus
                    | Punct::Minus
                    | Punct::Bang
                    | Punct::Tilde
                    | Punct::PlusPlus
                    | Punct::MinusMinus,
            )
            | TokenKind::Keyword(
                Keyword::True
                    | Keyword::False
                    | Keyword::Null
                    | Keyword::This
                    | Keyword::New
                    | Keyword::Sizeof,
            )
    )
}

fn is_item_start(keyword: Keyword) -> bool {
    matches!(
        keyword,
        Keyword::Input
            | Keyword::Sinput
            | Keyword::Class
            | Keyword::Struct
            | Keyword::Enum
            | Keyword::Namespace
            | Keyword::Typedef
            | Keyword::Template
            | Keyword::Static
            | Keyword::Const
            | Keyword::Extern
            | Keyword::Virtual
            | Keyword::Override
            | Keyword::Final
    ) || Primitive::from_keyword(keyword).is_some()
}

/// Parse preprocessed tokens into a [`SyntaxTree`], appending diagnostics.
pub fn parse_tokens(
    tokens: Vec<Token>,
    properties: Vec<Property>,
    interner: &mut Interner,
    diagnostics: &mut Vec<Diagnostic>,
    limits: &Limits,
) -> SyntaxTree {
    let mut parser = Parser::new(tokens, properties, interner, diagnostics, limits);
    parser.parse_file();
    parser.tree
}
