//! Recursive-descent statement parser with a Pratt expression parser, ported from
//! `PineParser.swift` (+Declarations/+Enums/+Expressions/+Statements/+Types).

use std::collections::HashSet;

use super::ast::{
    Argument, AssignmentOperator, BinaryOperator, DeclarationMode, EnumMember, Expression,
    FunctionKind, Literal, LoopControl, Parameter, Qualifier, Statement, SwitchArm, TypeAnnotation,
    TypeField, TypeRef, UnaryOperator,
};
use super::token::SourcePosition;
use crate::compiler::program::StatementEnd;
use crate::{Diagnostic, DiagnosticCategory, Limits, SourceRange, Token, TokenKind, ValueType};

/// Ternary binds looser than every binary operator.
const TERNARY_BINDING_POWER: u8 = 5;
const UNARY_BINDING_POWER: u8 = 80;

pub struct Parser {
    tokens: Vec<Token>,
    index: usize,
    diagnostics: Vec<Diagnostic>,
    call_site: usize,
    limits: Limits,
    /// Statements and expression nodes parsed so far, against `Limits::ast_nodes`.
    node_count: usize,
    /// Set once the node limit is reported: the parse stops and reports nothing more.
    limit_hit: bool,
    export_ranges: Vec<SourceRange>,
    user_types: HashSet<String>,
    enum_types: HashSet<String>,
    annotated_type_name: Option<String>,
    /// Element (or key and value) types of the annotation `type_annotation` last read.
    annotated_arguments: Vec<TypeRef>,
    import_aliases: HashSet<String>,
    exported_names: HashSet<String>,
    /// Where each statement parsed so far ends, by the offset it starts at.
    statement_ends: Vec<StatementEnd>,
    /// Whether a variable called `na` is in sight here. Then `na` reads that variable, like any
    /// other name, and else the builtin, which the tree holds as a literal.
    na_declared: bool,
}

impl Parser {
    pub fn new(tokens: Vec<Token>, limits: Limits, import_aliases: HashSet<String>) -> Self {
        let mut user_types = HashSet::new();
        // TradingView's opaque built-in types scripts may name in signatures.
        user_types.insert("footprint".to_owned());
        user_types.insert("volume_row".to_owned());
        Self {
            tokens,
            index: 0,
            diagnostics: Vec::new(),
            call_site: 0,
            limits,
            node_count: 0,
            limit_hit: false,
            export_ranges: Vec::new(),
            user_types,
            enum_types: HashSet::new(),
            annotated_type_name: None,
            annotated_arguments: Vec::new(),
            import_aliases,
            exported_names: HashSet::new(),
            statement_ends: Vec::new(),
            na_declared: false,
        }
    }

    /// Reads `na` as a variable of the script from the start, for an expression parsed apart from
    /// the script (the debugger's watches) whose scope has one.
    pub fn with_na_declared(mut self) -> Self {
        self.na_declared = true;
        self
    }

    /// Numbers this parser's call sites from `base` instead of 1, so expressions parsed apart from
    /// the script (the debugger's watches) never share a call-site key with one of its calls.
    pub fn with_call_site_base(mut self, base: usize) -> Self {
        self.call_site = base;
        self
    }

    pub fn parse(&mut self) -> (Vec<Statement>, Vec<Diagnostic>) {
        let result = self.block(false);
        (result, std::mem::take(&mut self.diagnostics))
    }

    /// Where every statement ends, sorted by the offset it starts at. Statement ranges are
    /// start-anchored, so this is the only record of how far a block reaches.
    pub fn statement_ends(&self) -> Vec<StatementEnd> {
        let mut ends = self.statement_ends.clone();
        ends.sort_by_key(|end| end.offset);
        ends.dedup_by_key(|end| end.offset);
        ends
    }

    pub fn export_ranges(&self) -> &[SourceRange] {
        &self.export_ranges
    }

    pub fn exported_names(&self) -> &HashSet<String> {
        &self.exported_names
    }

    // MARK: Cursor

    fn current(&self) -> &Token {
        &self.tokens[self.index.min(self.tokens.len().saturating_sub(1))]
    }

    fn previous(&self) -> &Token {
        &self.tokens[self.index.saturating_sub(1)]
    }

    fn peek(&self, n: usize) -> Option<&Token> {
        self.tokens.get(self.index + n)
    }

    fn advance(&mut self) {
        self.index = self.index.saturating_add(1).min(self.tokens.len());
    }

    fn at(&self, kind: TokenKind) -> bool {
        self.current().kind == kind
    }

    fn take(&mut self, kind: TokenKind) -> bool {
        if self.at(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn take_word(&mut self, word: &str) -> bool {
        if matches!(&self.current().kind, TokenKind::Identifier(value) if value == word) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: TokenKind, message: &str) {
        if !self.take(kind) {
            self.error("PINE2008", message, self.current().range);
        }
    }

    fn error(&mut self, code: &str, message: impl Into<String>, range: SourceRange) {
        // Past the limit the tree is abandoned, so what follows would only be noise.
        if self.limit_hit {
            return;
        }
        self.diagnostics.push(Diagnostic::error(
            code,
            DiagnosticCategory::Syntax,
            message,
            range,
        ));
    }

    /// Counts `nodes` more against `Limits::ast_nodes`; true once the limit is passed, after
    /// reporting it the first time.
    fn over_node_limit(&mut self, nodes: usize) -> bool {
        self.node_count += nodes;
        if self.node_count <= self.limits.ast_nodes {
            return false;
        }
        if !self.limit_hit {
            let range = self.current().range;
            self.error("PINE8003", "AST node limit exceeded.", range);
            self.limit_hit = true;
        }
        true
    }

    // MARK: Scope

    /// Notes the variables declared here: they are in sight to the end of the enclosing `scoped`.
    fn declare<'n>(&mut self, names: impl IntoIterator<Item = &'n str>) {
        self.na_declared |= names.into_iter().any(|name| name == "na");
    }

    /// Runs `read` on a scope of its own: what it declares is out of sight after it.
    fn scoped<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let outside = self.na_declared;
        let out = read(self);
        self.na_declared = outside;
        out
    }

    // MARK: Blocks

    fn block(&mut self, until_dedent: bool) -> Vec<Statement> {
        let mut out = Vec::new();
        // Whether the statement above parsed, so that a line indented under it is a mistake of
        // its own. Under one that did not, the line may be the block that statement meant to open.
        let mut under_whole_statement = false;
        while !self.at(TokenKind::Eof)
            && !(until_dedent && self.at(TokenKind::Dedent))
            && !self.limit_hit
        {
            if self.take(TokenKind::Newline) {
                continue;
            }
            // A statement that opens a block has read it, with its indent.
            if self.take(TokenKind::Indent) {
                self.take(TokenKind::OverIndent);
                if under_whole_statement {
                    self.error(
                        "PINE2018",
                        "Unexpected indentation: the line above does not open a block.",
                        self.current().range,
                    );
                }
                // Read to its own end, so that it does not end this block.
                out.extend(self.block(true));
                continue;
            }
            if self.at(TokenKind::Dedent) {
                self.advance();
                continue;
            }
            let before = self.index;
            let reported = self.diagnostics.len();
            let parsed = self.statements_on_line();
            let parsed_len = parsed.len();
            let parsed_empty = parsed.is_empty();
            out.extend(parsed);
            if self.index == before {
                self.error("PINE2001", "Expected a statement.", self.current().range);
                self.advance();
            } else {
                self.end_statement(!parsed_empty);
            }
            under_whole_statement = self.diagnostics.len() == reported;
            while self.take(TokenKind::Newline) {}
            if self.over_node_limit(parsed_len) {
                break;
            }
        }
        if until_dedent {
            self.take(TokenKind::Dedent);
        }
        out
    }

    fn statements_on_line(&mut self) -> Vec<Statement> {
        let Some(first) = self.statement() else {
            return Vec::new();
        };
        let mut statements = vec![first];
        while self.take(TokenKind::Comma) {
            // A comma may end a line, with nothing after it.
            if self.at(TokenKind::Newline) || self.at(TokenKind::Dedent) || self.at(TokenKind::Eof)
            {
                break;
            }
            let Some(next) = self.statement() else {
                break;
            };
            statements.push(next);
        }
        statements
    }

    fn exported_statement(&mut self) -> Option<Statement> {
        self.export_ranges.push(self.previous().range);
        let exported = self.statement();
        if let Some(name) = exported.as_ref().and_then(exportable_name) {
            self.exported_names.insert(name.to_owned());
        }
        exported
    }

    fn end_statement(&mut self, report: bool) {
        if self.at(TokenKind::Newline)
            || self.at(TokenKind::Eof)
            || self.at(TokenKind::Dedent)
            || self.previous().kind == TokenKind::Dedent
        {
            return;
        }
        if report {
            self.error(
                "PINE2013",
                "Expected end of statement; found unexpected token.",
                self.current().range,
            );
        }
        self.skip_to_line_end();
    }

    fn skip_to_line_end(&mut self) {
        while !self.at(TokenKind::Newline)
            && !self.at(TokenKind::Dedent)
            && !self.at(TokenKind::Eof)
        {
            self.advance();
        }
    }

    // MARK: Statements

    fn statement(&mut self) -> Option<Statement> {
        let statement = self.statement_unrecorded()?;
        self.record_end(&statement);
        Some(statement)
    }

    /// Notes where `statement`, just parsed, ends: the end of the last token it consumed that is not
    /// layout (a dedent that closes its block, or the newline after it, is not part of it).
    fn record_end(&mut self, statement: &Statement) {
        let end = self.tokens[..self.index.min(self.tokens.len())]
            .iter()
            .rev()
            .find(|token| {
                !matches!(
                    token.kind,
                    TokenKind::Newline
                        | TokenKind::Indent
                        | TokenKind::OverIndent
                        | TokenKind::Dedent
                        | TokenKind::Eof
                )
            })
            .map_or(statement.range().end, |token| token.range.end);
        self.statement_ends.push(StatementEnd {
            offset: statement.range().start.offset,
            end,
        });
    }

    fn statement_unrecorded(&mut self) -> Option<Statement> {
        if self.take_word("export") {
            return self.exported_statement();
        }
        if self.is_type_declaration() {
            return self.type_declaration();
        }
        if self.is_enum_declaration() {
            return self.enum_declaration();
        }
        if self.is_method_definition() {
            return self.method_definition();
        }
        if self.skip_import_declaration() {
            return None;
        }
        if self.take(TokenKind::If) {
            return self.if_statement();
        }
        if self.take(TokenKind::For) {
            return self.for_statement();
        }
        if self.take(TokenKind::While) {
            return self.while_statement();
        }
        if self.take(TokenKind::Once) {
            return self.once_statement();
        }
        if self.take(TokenKind::Switch) {
            return self.switch_statement();
        }
        if self.is_tuple_declaration() {
            return self.tuple_declaration();
        }
        if self.take(TokenKind::Break) {
            return Some(Statement::LoopControl(
                LoopControl::Break,
                self.previous().range,
            ));
        }
        if self.take(TokenKind::Continue) {
            return Some(Statement::LoopControl(
                LoopControl::Continue,
                self.previous().range,
            ));
        }
        if self.is_function_definition() {
            return self.function_definition(FunctionKind::Function);
        }
        if let Some(declaration) = self.declaration() {
            return Some(declaration);
        }
        if self.is_field_assignment() {
            return self.field_assignment();
        }
        if let Some(assignment) = self.assignment() {
            return Some(assignment);
        }
        self.expression(0).map(Statement::Expression)
    }

    fn assignment(&mut self) -> Option<Statement> {
        let name = declared_name(self.current())?;
        let op = assignment_operator_from_token(&self.peek(1)?.kind)?;
        let range = self.current().range;
        self.advance();
        self.advance();
        let value = self.expression(0)?;
        Some(Statement::Assignment {
            name,
            op,
            value,
            range,
        })
    }

    fn begin_indented_block(&mut self, owner: &str) -> bool {
        self.take(TokenKind::Newline);
        if !self.take_block_indent() {
            self.error(
                "PINE2002",
                format!("Expected an indented block after {owner}."),
                self.current().range,
            );
            return false;
        }
        true
    }

    /// The indent that opens a block, which is one level deep.
    fn take_block_indent(&mut self) -> bool {
        if !self.take(TokenKind::Indent) {
            return false;
        }
        if self.take(TokenKind::OverIndent) {
            self.error(
                "PINE2019",
                "A block is indented by exactly four spaces or one tab more than the line that opens it.",
                self.current().range,
            );
        }
        true
    }

    fn indented_block(&mut self, owner: &str) -> Option<Vec<Statement>> {
        if !self.begin_indented_block(owner) {
            return None;
        }
        Some(self.scoped(|parser| parser.block(true)))
    }

    fn block_or_single_statement(&mut self, owner: &str) -> Option<Vec<Statement>> {
        if self.at(TokenKind::Newline) {
            return self.indented_block(owner);
        }
        let statements = self.scoped(Self::statements_on_line);
        if statements.is_empty() {
            None
        } else {
            Some(statements)
        }
    }

    fn if_statement(&mut self) -> Option<Statement> {
        let start = self.previous().range;
        let condition = self.expression(0)?;
        let when_true = self.indented_block("if")?;
        let mut when_false = Vec::new();
        let mut else_if = false;
        if self.take(TokenKind::Else) {
            if self.take(TokenKind::If) {
                else_if = true;
                if let Some(chained) = self.if_statement() {
                    self.record_end(&chained);
                    when_false = vec![chained];
                }
            } else {
                self.take(TokenKind::Newline);
                if self.take_block_indent() {
                    when_false = self.scoped(|parser| parser.block(true));
                }
            }
        }
        Some(Statement::Conditional {
            condition,
            when_true,
            when_false,
            else_if,
            range: start,
            blank: Default::default(),
        })
    }

    fn while_statement(&mut self) -> Option<Statement> {
        let start = self.previous().range;
        let condition = self.expression(0)?;
        let body = self.indented_block("while")?;
        Some(Statement::WhileLoop {
            condition,
            body,
            range: start,
            blank: Default::default(),
        })
    }

    fn once_statement(&mut self) -> Option<Statement> {
        let start = self.previous().range;
        let condition = if self.at(TokenKind::Newline) {
            None
        } else {
            Some(self.expression(0)?)
        };
        let body = self.indented_block("once")?;
        Some(Statement::Once {
            condition,
            body,
            range: start,
        })
    }

    fn switch_statement(&mut self) -> Option<Statement> {
        let start = self.previous().range;
        let mut subject = None;
        if !self.at(TokenKind::Newline) {
            subject = Some(self.expression(0)?);
        }
        if !self.begin_indented_block("switch") {
            return None;
        }
        let mut arms = Vec::new();
        while !self.at(TokenKind::Eof) && !self.at(TokenKind::Dedent) {
            if self.take(TokenKind::Newline) {
                continue;
            }
            let mut condition = None;
            if !self.take(TokenKind::Arrow) {
                let Some(value) = self.expression(0) else {
                    self.skip_to_line_end();
                    continue;
                };
                condition = Some(value);
                self.expect(TokenKind::Arrow, "Expected '=>' in switch arm.");
            }
            let body = self.block_or_single_statement("switch arm")?;
            arms.push(SwitchArm { condition, body });
            while self.take(TokenKind::Newline) {}
        }
        self.take(TokenKind::Dedent);
        Some(Statement::Switch {
            subject,
            arms,
            range: start,
            blank: Default::default(),
        })
    }

    fn for_statement(&mut self) -> Option<Statement> {
        let start = self.previous().range;
        let mut index_name = None;
        let value_name;
        if self.take(TokenKind::LeftBracket) {
            let first = self.loop_variable()?;
            self.expect(TokenKind::Comma, "Expected ',' in for...in destructuring.");
            let second = self.loop_variable()?;
            self.expect(TokenKind::RightBracket, "Expected ']'.");
            index_name = Some(first);
            value_name = second;
        } else {
            value_name = self.loop_variable()?;
        }
        if index_name.is_none() && self.take(TokenKind::Assign) {
            return self.for_range_tail(value_name, start);
        }
        if !self.take_word("in") {
            self.error(
                "PINE2010",
                "Expected '=' or 'in' in for loop.",
                self.current().range,
            );
            return None;
        }
        let collection = self.expression(0)?;
        let body = self.scoped(|parser| {
            let names = index_name.iter().chain([&value_name]);
            parser.declare(names.map(String::as_str));
            parser.indented_block("for")
        })?;
        Some(Statement::ForIn {
            index: index_name,
            value: value_name,
            collection,
            body,
            range: start,
            blank: Default::default(),
        })
    }

    /// A loop counter or element name, with the optional type in front of it
    /// (`for int i = …`, `for Zone z in zones`). A type is there only when another name follows,
    /// so `for int = 0 to 2` and `for float in values` name the counter or element `int`/`float`.
    fn loop_variable(&mut self) -> Option<String> {
        let typed = declared_name(self.current()).is_some()
            && self
                .peek(1)
                .is_some_and(|next| declared_name(next).is_some_and(|name| name != "in"));
        if typed {
            self.advance();
        }
        let Some(name) = declared_name(self.current()) else {
            self.error(
                "PINE2009",
                "Expected a loop variable.",
                self.current().range,
            );
            return None;
        };
        self.advance();
        Some(name)
    }

    fn for_range_tail(&mut self, variable: String, start: SourceRange) -> Option<Statement> {
        let from = self.expression(0)?;
        if !self.take_word("to") {
            self.error(
                "PINE2010",
                "Expected 'to' in for loop.",
                self.current().range,
            );
            return None;
        }
        let to = self.expression(0)?;
        let mut step = None;
        if self.take_word("by") {
            step = Some(self.expression(0)?);
        }
        let body = self.scoped(|parser| {
            parser.declare([variable.as_str()]);
            parser.indented_block("for")
        })?;
        Some(Statement::ForRange {
            variable,
            from,
            to,
            step,
            body,
            range: start,
            blank: Default::default(),
        })
    }

    fn is_tuple_declaration(&self) -> bool {
        if !self.at(TokenKind::LeftBracket) {
            return false;
        }
        let mut i = self.index + 1;
        let mut expect_name = true;
        while i < self.tokens.len() {
            match &self.tokens[i].kind {
                _ if expect_name && declared_name(&self.tokens[i]).is_some() => expect_name = false,
                TokenKind::Comma if !expect_name => expect_name = true,
                TokenKind::RightBracket => {
                    return !expect_name
                        && i + 1 < self.tokens.len()
                        && self.tokens[i + 1].kind == TokenKind::Assign;
                }
                _ => return false,
            }
            i += 1;
        }
        false
    }

    fn tuple_declaration(&mut self) -> Option<Statement> {
        let range = self.current().range;
        self.advance();
        let mut names = Vec::new();
        while let Some(name) = declared_name(self.current()) {
            names.push(name);
            self.advance();
            if !self.take(TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::RightBracket, "Expected ']'.");
        self.expect(TokenKind::Assign, "Expected '='.");
        let value = self.expression(0)?;
        self.declare(names.iter().map(String::as_str));
        Some(Statement::TupleDeclaration {
            names,
            value,
            range,
        })
    }

    fn is_function_definition(&self) -> bool {
        if declared_name(self.current()).is_none() {
            return false;
        }
        if self.peek(1).is_none_or(|t| t.kind != TokenKind::LeftParen) {
            return false;
        }
        let mut depth = 0;
        let mut i = self.index + 1;
        while i < self.tokens.len() {
            match &self.tokens[i].kind {
                TokenKind::LeftParen => depth += 1,
                TokenKind::RightParen => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1 < self.tokens.len()
                            && self.tokens[i + 1].kind == TokenKind::Arrow;
                    }
                }
                TokenKind::Newline | TokenKind::Eof => return false,
                _ => {}
            }
            i += 1;
        }
        false
    }

    fn function_definition(&mut self, kind: FunctionKind) -> Option<Statement> {
        let name = declared_name(self.current())?;
        let range = self.current().range;
        self.advance();
        self.expect(TokenKind::LeftParen, "Expected '('.");
        let mut parameters = Vec::new();
        if !self.at(TokenKind::RightParen) {
            loop {
                let parameter = self.function_parameter()?;
                parameters.push(parameter);
                if !self.take(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(TokenKind::RightParen, "Expected ')'.");
        self.expect(TokenKind::Arrow, "Expected '=>'.");
        let body = self.scoped(|parser| {
            parser.declare(parameters.iter().map(|parameter| parameter.name.as_str()));
            parser.block_or_single_statement("function declaration")
        })?;
        Some(Statement::Function {
            name,
            kind,
            parameters,
            body,
            range,
            blank: Default::default(),
        })
    }

    /// The type annotation at the cursor with its name and generic arguments, if there is one.
    fn annotated_type_ref(&mut self) -> Option<TypeRef> {
        self.type_annotation().map(|kind| TypeRef {
            kind,
            name: if kind == ValueType::Object {
                self.annotated_type_name.clone()
            } else {
                None
            },
            arguments: std::mem::take(&mut self.annotated_arguments),
        })
    }

    fn function_parameter(&mut self) -> Option<Parameter> {
        let qualifier = self.skip_qualifier();
        // A type keyword with nothing after it but the end of the parameter is the name
        // (`f(int) => int`). Behind a qualifier it is a type that lacks its name, which TradingView
        // refuses (CE10147, measured 2026-12-06) and this parser, as it always did, lets pass.
        let named_by_keyword = qualifier.is_none()
            && matches!(self.current().kind, TokenKind::TypeKeyword(_))
            && self.peek(1).is_some_and(|next| {
                matches!(
                    next.kind,
                    TokenKind::Comma | TokenKind::RightParen | TokenKind::Assign
                )
            });
        let type_ref = if named_by_keyword {
            None
        } else {
            self.annotated_type_ref()
        };
        let Some(name) = declared_name(self.current()) else {
            self.error(
                "PINE2011",
                "Expected a parameter name.",
                self.current().range,
            );
            return None;
        };
        self.advance();
        let mut default_value = None;
        if self.take(TokenKind::Assign) {
            default_value = self.expression(0);
        }
        Some(Parameter {
            slot: name.clone(),
            name,
            type_ref,
            qualifier,
            default_value,
        })
    }

    // MARK: Expressions

    fn expression(&mut self, min_bp: u8) -> Option<Expression> {
        if self.over_node_limit(1) {
            return None;
        }
        let token = self.current().clone();
        self.advance();
        // A structure used for its value: `x = if …`, `x = for …`.
        let held = match token.kind {
            TokenKind::If => Some(self.if_statement()),
            TokenKind::Switch => Some(self.switch_statement()),
            TokenKind::For => Some(self.for_statement()),
            TokenKind::While => Some(self.while_statement()),
            _ => None,
        };
        if let Some(held) = held {
            let block = held?;
            self.record_end(&block);
            return Some(Expression::Statement(Box::new(block), token.range));
        }
        let mut lhs = self.prefix_expression(&token)?;
        loop {
            match self.extend(lhs, min_bp) {
                Extension::Extended(grown) => {
                    if self.over_node_limit(1) {
                        return None;
                    }
                    lhs = grown;
                }
                Extension::Finished(done) => return Some(done),
            }
        }
    }

    fn prefix_expression(&mut self, token: &Token) -> Option<Expression> {
        match &token.kind {
            TokenKind::Number {
                value,
                is_integer,
                int,
            } => Some(self.number_literal(*value, *is_integer, *int, token.range)),
            TokenKind::Color(value) => {
                Some(Expression::Literal(Literal::Color(*value), token.range))
            }
            TokenKind::String(value) => Some(Expression::Literal(
                Literal::String(value.clone()),
                token.range,
            )),
            TokenKind::Bool(value) => Some(Expression::Literal(Literal::Bool(*value), token.range)),
            // A call is the builtin function's or a script function's, whatever a variable is.
            TokenKind::Na if self.na_declared || self.at(TokenKind::LeftParen) => {
                Some(Expression::Identifier("na".to_owned(), token.range))
            }
            TokenKind::Na => Some(Expression::Literal(Literal::Na, token.range)),
            TokenKind::Identifier(name) => Some(Expression::Identifier(name.clone(), token.range)),
            TokenKind::TypeKeyword(kind) => Some(Expression::Identifier(
                value_type_name(*kind).to_owned(),
                token.range,
            )),
            TokenKind::Minus | TokenKind::Plus | TokenKind::Not => {
                let op = unary_operator_from_token(&token.kind)?;
                let operand = self.expression(UNARY_BINDING_POWER)?;
                Some(Expression::Unary {
                    op,
                    operand: Box::new(operand),
                    range: token.range,
                })
            }
            TokenKind::LeftParen => {
                let inner = self.expression(0)?;
                self.expect(TokenKind::RightParen, "Expected ')'.");
                Some(inner)
            }
            TokenKind::LeftBracket => Some(self.tuple_literal(token.range)),
            _ => {
                self.error("PINE2003", "Expected an expression.", token.range);
                None
            }
        }
    }

    fn number_literal(
        &mut self,
        value: f64,
        integer: bool,
        int: Option<i64>,
        range: SourceRange,
    ) -> Expression {
        if !integer {
            return Expression::Literal(Literal::Float(value), range);
        }
        if let Some(int) = int {
            return Expression::Literal(Literal::Int(int), range);
        }
        self.error("PINE2014", "Integer literal is out of range.", range);
        Expression::Literal(Literal::Float(value), range)
    }

    fn tuple_literal(&mut self, range: SourceRange) -> Expression {
        let mut values = Vec::new();
        if !self.at(TokenKind::RightBracket) {
            loop {
                if let Some(value) = self.expression(0) {
                    values.push(value);
                }
                if !self.take(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(TokenKind::RightBracket, "Expected ']'.");
        Expression::Tuple(values, range)
    }

    fn extend(&mut self, lhs: Expression, min_bp: u8) -> Extension {
        if self.take(TokenKind::Dot) {
            return self.member_access(lhs);
        }
        if matches!(&lhs, Expression::Identifier(name, _) if name == "array.new")
            && self.at(TokenKind::Less)
        {
            return self.generic_array_constructor(lhs);
        }
        if matches!(&lhs, Expression::Identifier(name, _) if name == "map.new")
            && self.at(TokenKind::Less)
        {
            return self.generic_map_constructor(lhs);
        }
        if matches!(&lhs, Expression::Identifier(name, _) if name == "matrix.new")
            && self.at(TokenKind::Less)
        {
            return self.generic_matrix_constructor(lhs);
        }
        if self.take(TokenKind::LeftParen) {
            return self.call_suffix(lhs);
        }
        if self.take(TokenKind::LeftBracket) {
            return self.history_suffix(lhs);
        }
        if min_bp <= TERNARY_BINDING_POWER && self.take(TokenKind::Question) {
            return self.ternary_suffix(lhs);
        }
        self.binary_suffix(lhs, min_bp)
    }

    fn member_access(&mut self, lhs: Expression) -> Extension {
        let member = match declared_name(self.current()) {
            Some(member) => member,
            None => {
                self.error("PINE2004", "Expected member name.", self.current().range);
                return Extension::Finished(lhs);
            }
        };
        // The whole access is what a diagnostic points at: `array.resize`, not only `array`.
        let to_member = |range: SourceRange, member_end: SourcePosition| SourceRange {
            start: range.start,
            end: member_end,
        };
        let member_end = self.current().range.end;
        self.advance();
        if let Expression::Identifier(base, range) = lhs {
            return Extension::Extended(Expression::Identifier(
                format!("{base}.{member}"),
                to_member(range, member_end),
            ));
        }
        let range = to_member(lhs.range(), member_end);
        Extension::Extended(Expression::Member {
            base: Box::new(lhs),
            name: member,
            range,
        })
    }

    fn generic_array_constructor(&mut self, lhs: Expression) -> Extension {
        self.advance();
        let Some(element) = self.type_argument() else {
            return Extension::Finished(lhs);
        };
        self.expect(TokenKind::Greater, "Expected '>'.");
        let range = lhs.range();
        if !self.take(TokenKind::LeftParen) {
            self.error("PINE2008", "Expected '('.", self.current().range);
            return Extension::Finished(lhs);
        }
        self.call_suffix(Expression::Identifier(
            format!("array.new_{element}"),
            range,
        ))
    }

    fn generic_map_constructor(&mut self, lhs: Expression) -> Extension {
        self.advance();
        let key = self.template_argument();
        self.expect(
            TokenKind::Comma,
            "Expected ',' between the key and value types.",
        );
        let value = self.template_argument();
        self.expect(TokenKind::Greater, "Expected '>'.");
        if !self.take(TokenKind::LeftParen) {
            self.error("PINE2008", "Expected '('.", self.current().range);
            return Extension::Finished(lhs);
        }
        let mut call = self.call_suffix(lhs);
        if let (
            Extension::Extended(Expression::Call { type_arguments, .. }),
            Some(key),
            Some(value),
        ) = (&mut call, key, value)
        {
            *type_arguments = Some(Box::new([key, value]));
        }
        call
    }

    fn generic_matrix_constructor(&mut self, lhs: Expression) -> Extension {
        self.advance();
        let element = self.template_argument();
        self.expect(TokenKind::Greater, "Expected '>'.");
        if !self.take(TokenKind::LeftParen) {
            self.error("PINE2008", "Expected '('.", self.current().range);
            return Extension::Finished(lhs);
        }
        let range = lhs.range();
        let mut call = self.call_suffix(lhs);
        let is_bool = element
            .as_ref()
            .is_some_and(|element| element.kind == ValueType::Bool);
        if let (Extension::Extended(Expression::Call { type_arguments, .. }), Some(element)) =
            (&mut call, element)
        {
            *type_arguments = Some(Box::new([element]));
        }
        // A bool matrix nothing was put in holds `false`, so it is built as if given that: v6 has
        // no `na` bool.
        if is_bool && let Extension::Extended(Expression::Call { arguments, .. }) = &mut call {
            let positional = arguments.iter().filter(|a| a.name.is_none()).count();
            let named = arguments
                .iter()
                .any(|a| a.name.as_deref() == Some("initial_value"));
            if positional < 3 && !named {
                arguments.push(Argument {
                    name: Some("initial_value".to_owned()),
                    value: Expression::Literal(Literal::Bool(false), range),
                    name_range: None,
                });
            }
        }
        call
    }

    fn call_suffix(&mut self, lhs: Expression) -> Extension {
        let arguments = self.call_arguments();
        self.expect(TokenKind::RightParen, "Expected ')'.");
        match lhs {
            Expression::Member { base, name, range } => {
                self.call_site += 1;
                Extension::Extended(Expression::MethodCall {
                    receiver: base,
                    name,
                    arguments,
                    site: self.call_site,
                    range,
                    target: None,
                })
            }
            Expression::Identifier(name, range) => {
                self.call_site += 1;
                Extension::Extended(Expression::Call {
                    name,
                    arguments,
                    type_arguments: None,
                    site: self.call_site,
                    range,
                    route: None,
                    target: None,
                })
            }
            other => {
                self.error(
                    "PINE2006",
                    "Only named functions can be called.",
                    other.range(),
                );
                Extension::Finished(other)
            }
        }
    }

    fn call_arguments(&mut self) -> Vec<Argument> {
        let mut arguments = Vec::new();
        if self.at(TokenKind::RightParen) {
            return arguments;
        }
        loop {
            let label_range = self.current().range;
            let name = self.argument_name();
            let Some(value) = self.expression(0) else {
                break;
            };
            arguments.push(Argument {
                name: name.clone(),
                value,
                name_range: name.map(|_| label_range),
            });
            if !self.take(TokenKind::Comma) {
                break;
            }
        }
        arguments
    }

    fn argument_name(&mut self) -> Option<String> {
        if self.peek(1).is_none_or(|t| t.kind != TokenKind::Assign) {
            return None;
        }
        let name = declared_name(self.current())?;
        self.advance();
        self.advance();
        Some(name)
    }

    fn history_suffix(&mut self, lhs: Expression) -> Extension {
        let Some(offset) = self.expression(0) else {
            return Extension::Finished(lhs);
        };
        self.expect(TokenKind::RightBracket, "Expected ']'.");
        let range = lhs.range();
        Extension::Extended(Expression::History {
            base: Box::new(lhs),
            offset: Box::new(offset),
            range,
        })
    }

    fn ternary_suffix(&mut self, lhs: Expression) -> Extension {
        let Some(when_true) = self.expression(0) else {
            self.error(
                "PINE2007",
                "Malformed ternary expression.",
                self.current().range,
            );
            return Extension::Finished(lhs);
        };
        if !self.take(TokenKind::Colon) {
            self.error(
                "PINE2007",
                "Malformed ternary expression.",
                self.current().range,
            );
            return Extension::Finished(lhs);
        }
        let Some(when_false) = self.expression(0) else {
            self.error(
                "PINE2007",
                "Malformed ternary expression.",
                self.current().range,
            );
            return Extension::Finished(lhs);
        };
        let range = lhs.range();
        Extension::Extended(Expression::Ternary {
            condition: Box::new(lhs),
            when_true: Box::new(when_true),
            when_false: Box::new(when_false),
            range,
        })
    }

    fn binary_suffix(&mut self, lhs: Expression, min_bp: u8) -> Extension {
        let Some(op) = binary_operator_from_token(&self.current().kind) else {
            return Extension::Finished(lhs);
        };
        if op.binding_power().0 < min_bp {
            return Extension::Finished(lhs);
        }
        self.advance();
        let Some(rhs) = self.expression(op.binding_power().1) else {
            return Extension::Finished(lhs);
        };
        let range = lhs.range();
        Extension::Extended(Expression::Binary {
            lhs: Box::new(lhs),
            op,
            rhs: Box::new(rhs),
            range,
        })
    }

    // MARK: Declarations

    fn declaration(&mut self) -> Option<Statement> {
        let start = self.index;
        let mut mode = DeclarationMode::Ordinary;
        if self.take(TokenKind::Var) {
            mode = DeclarationMode::Variable;
        } else if self.take(TokenKind::Varip) {
            mode = DeclarationMode::Intrabar;
        }
        let qualifier = self.skip_qualifier();
        let kind = self.type_annotation();
        let type_ref = kind.map(|kind| TypeRef {
            kind,
            name: if kind == ValueType::Object {
                self.annotated_type_name.clone()
            } else {
                None
            },
            arguments: std::mem::take(&mut self.annotated_arguments),
        });
        let Some((name, range, token_count)) = self.declaration_target() else {
            self.index = start;
            return None;
        };
        for _ in 0..=token_count {
            self.advance();
        }
        let value = self.expression(0)?;
        self.declare([name.as_str()]);
        Some(Statement::Declaration {
            name,
            annotation: TypeAnnotation { kind, qualifier },
            type_ref,
            mode,
            value,
            range,
        })
    }

    fn declaration_target(&self) -> Option<(String, SourceRange, usize)> {
        let mut name = declared_name(self.current())?;
        let mut range = self.current().range;
        let mut count = 1;
        while self.peek(count).is_some_and(|t| t.kind == TokenKind::Dot) {
            let Some(next) = self.peek(count + 1) else {
                break;
            };
            let TokenKind::Identifier(part) = &next.kind else {
                break;
            };
            name.push('.');
            name.push_str(part);
            range.end = next.range.end;
            count += 2;
        }
        if self.peek(count).is_none_or(|t| t.kind != TokenKind::Assign) {
            return None;
        }
        Some((name, range, count))
    }

    fn type_annotation(&mut self) -> Option<ValueType> {
        self.annotated_type_name = None;
        self.annotated_arguments.clear();
        let kind;
        match &self.current().kind {
            TokenKind::TypeKeyword(value) => kind = *value,
            TokenKind::Identifier(alias)
                if self.import_aliases.contains(alias) && self.is_library_type_annotation() =>
            {
                let alias = alias.clone();
                self.advance();
                self.advance();
                if let TokenKind::Identifier(name) = &self.current().kind {
                    self.annotated_type_name = Some(format!("{alias}.{name}"));
                }
                self.advance();
                return Some(ValueType::Object);
            }
            TokenKind::Identifier(word) if word == "chart" && self.is_chart_point_annotation() => {
                self.advance();
                self.advance();
                self.advance();
                self.annotated_type_name = Some("chart.point".to_owned());
                return Some(ValueType::Object);
            }
            TokenKind::Identifier(word) => {
                if let Some(value) = object_type(word) {
                    kind = value;
                } else if self.user_types.contains(word) || self.enum_types.contains(word) {
                    kind = ValueType::Object;
                    self.annotated_type_name = Some(word.clone());
                } else {
                    return None;
                }
            }
            _ => return None,
        }
        let next = self.peek(1)?;
        // A type, then the name it types (`float x`, `int int`).
        if next.kind.declared_name().is_some() {
            self.advance();
            return Some(kind);
        }
        if next.kind == TokenKind::LeftBracket
            && self
                .peek(2)
                .is_some_and(|t| t.kind == TokenKind::RightBracket)
        {
            // `float[]` is an array of floats; `array[]`, `matrix[]` and `map[]` are nothing.
            if is_collection_type(kind) {
                let message = format!("\"{}\" is not a valid type keyword.", value_type_name(kind));
                self.error("CE10025", &message, self.current().range);
            }
            self.advance();
            self.advance();
            self.advance();
            // `float[]`: the annotated type is the element.
            self.annotated_arguments = vec![TypeRef {
                kind,
                name: self.annotated_type_name.take(),
                arguments: Vec::new(),
            }];
            return Some(ValueType::Array);
        }
        if kind == ValueType::Array && next.kind == TokenKind::Less {
            self.advance();
            self.advance();
            let element = self.annotated_element(ValueType::Array);
            self.expect(TokenKind::Greater, "Expected '>'.");
            self.annotated_arguments = element.into_iter().collect();
            return Some(ValueType::Array);
        }
        if kind == ValueType::Matrix && next.kind == TokenKind::Less {
            self.advance();
            self.advance();
            let element = self.annotated_element(ValueType::Matrix);
            self.expect(TokenKind::Greater, "Expected '>'.");
            self.annotated_arguments = element.into_iter().collect();
            return Some(ValueType::Matrix);
        }
        if kind == ValueType::Map && next.kind == TokenKind::Less {
            self.advance();
            self.advance();
            let key = self.template_argument();
            self.expect(
                TokenKind::Comma,
                "Expected ',' between the key and value types.",
            );
            let value = self.template_argument();
            self.expect(TokenKind::Greater, "Expected '>'.");
            self.annotated_arguments = key.into_iter().chain(value).collect();
            return Some(ValueType::Map);
        }
        None
    }

    fn is_library_type_annotation(&self) -> bool {
        self.peek(1).is_some_and(|t| t.kind == TokenKind::Dot)
            && self
                .peek(2)
                .is_some_and(|t| matches!(&t.kind, TokenKind::Identifier(_)))
            && self
                .peek(3)
                .is_some_and(|t| t.kind.declared_name().is_some())
    }

    fn is_chart_point_annotation(&self) -> bool {
        self.peek(1).is_some_and(|t| t.kind == TokenKind::Dot)
            && self
                .peek(2)
                .is_some_and(|t| matches!(&t.kind, TokenKind::Identifier(word) if word == "point"))
            && self
                .peek(3)
                .is_some_and(|t| t.kind.declared_name().is_some())
    }

    /// The text of a type used as a generic argument, for `array.new<float>` (`array.new_float`).
    fn type_argument(&mut self) -> Option<String> {
        let reference = self.template_argument()?;
        Some(
            reference
                .name
                .unwrap_or_else(|| value_type_name(reference.kind).to_owned()),
        )
    }

    /// The element of an `array<…>` or `matrix<…>` annotation: `template_argument` with the
    /// message TradingView gives there.
    fn annotated_element(&mut self, container: ValueType) -> Option<TypeRef> {
        let range = self.current().range;
        let reference = self.type_reference()?;
        if is_collection_type(reference.kind) {
            let container = if container == ValueType::Matrix {
                "Matrix"
            } else {
                "Arrays"
            };
            let element = value_type_name(reference.kind);
            let message = format!("{container} of type {element} are not supported.");
            self.error("CE10025", &message, range);
        }
        Some(reference)
    }

    /// A type argument of an `array`, `matrix` or `map`: `type_reference`, refusing a collection.
    /// TradingView cannot store a collection in a collection (`array<array<float>>`); the way round
    /// is a user-defined type with the inner collection as a field.
    fn template_argument(&mut self) -> Option<TypeRef> {
        let range = self.current().range;
        let reference = self.type_reference()?;
        if is_collection_type(reference.kind) {
            self.error(
                "CE10025",
                "Cannot use a collection in a type template of another collection. Create a user-defined type with that collection as a field and use it instead.",
                range,
            );
        }
        Some(reference)
    }

    /// A type written inside `<…>`: a keyword, a collection with its own arguments, or a (dotted)
    /// user type.
    fn type_reference(&mut self) -> Option<TypeRef> {
        let (kind, mut word) = match &self.current().kind {
            TokenKind::TypeKeyword(kind) => (*kind, value_type_name(*kind).to_owned()),
            TokenKind::Identifier(name) => match object_type(name) {
                Some(kind) => (kind, name.clone()),
                None => (ValueType::Object, name.clone()),
            },
            _ => {
                self.error("PINE2012", "Expected a type.", self.current().range);
                return None;
            }
        };
        self.advance();
        while self.at(TokenKind::Dot) {
            let Some(next) = self.peek(1) else { break };
            let TokenKind::Identifier(part) = &next.kind else {
                break;
            };
            word.push('.');
            word.push_str(part);
            self.advance();
            self.advance();
        }
        let mut arguments = Vec::new();
        if self.take(TokenKind::Less) {
            let argument = |parser: &mut Self| match kind {
                ValueType::Array | ValueType::Matrix => parser.annotated_element(kind),
                ValueType::Map => parser.template_argument(),
                _ => parser.type_reference(),
            };
            arguments.extend(argument(self));
            while self.take(TokenKind::Comma) {
                arguments.extend(argument(self));
            }
            self.expect(TokenKind::Greater, "Expected '>'.");
        }
        Some(TypeRef {
            kind,
            name: (kind == ValueType::Object).then_some(word),
            arguments,
        })
    }

    fn skip_qualifier(&mut self) -> Option<Qualifier> {
        let TokenKind::Identifier(word) = &self.current().kind else {
            return None;
        };
        let qualifier = qualifier_from_name(word)?;
        // In front of a type or of the name itself; anywhere else the word is a name.
        self.peek(1)?.kind.declared_name()?;
        self.advance();
        Some(qualifier)
    }

    fn skip_import_declaration(&mut self) -> bool {
        let is_import = matches!(&self.current().kind, TokenKind::Identifier(word) if word == "import")
            && self
                .peek(1)
                .is_some_and(|t| matches!(&t.kind, TokenKind::Identifier(_)));
        if !is_import {
            return false;
        }
        self.skip_to_line_end();
        true
    }

    // MARK: Enums

    fn is_enum_declaration(&self) -> bool {
        let Some(name) = self.peek(1) else {
            return false;
        };
        let Some(end) = self.peek(2) else {
            return false;
        };
        matches!(&self.current().kind, TokenKind::Identifier(word) if word == "enum")
            && matches!(&name.kind, TokenKind::Identifier(_))
            && end.kind == TokenKind::Newline
    }

    fn enum_declaration(&mut self) -> Option<Statement> {
        self.advance();
        let TokenKind::Identifier(name) = &self.current().kind else {
            return None;
        };
        let name = name.clone();
        let range = self.current().range;
        self.advance();
        self.enum_types.insert(name.clone());
        let owner = format!("enum {name}");
        if !self.begin_indented_block(&owner) {
            return None;
        }
        let mut members = Vec::new();
        while !self.at(TokenKind::Eof) && !self.at(TokenKind::Dedent) {
            if self.take(TokenKind::Newline) {
                continue;
            }
            let Some(member) = self.enum_member() else {
                self.skip_to_line_end();
                continue;
            };
            members.push(member);
            if !self.at(TokenKind::Newline)
                && !self.at(TokenKind::Dedent)
                && !self.at(TokenKind::Eof)
            {
                self.error(
                    "PINE2013",
                    "Expected end of statement; found unexpected token.",
                    self.current().range,
                );
                self.skip_to_line_end();
            }
        }
        self.take(TokenKind::Dedent);
        Some(Statement::EnumDeclaration {
            name,
            members,
            range,
        })
    }

    fn enum_member(&mut self) -> Option<EnumMember> {
        let Some(name) = declared_name(self.current()) else {
            self.error(
                "PINE2015",
                "Expected an enum member name.",
                self.current().range,
            );
            return None;
        };
        let range = self.current().range;
        self.advance();
        if !self.take(TokenKind::Assign) {
            return Some(EnumMember {
                name: name.clone(),
                title: name,
                range,
            });
        }
        let TokenKind::String(title) = &self.current().kind else {
            self.error(
                "PINE2017",
                "An enum title must be a string literal.",
                self.current().range,
            );
            return None;
        };
        let title = title.clone();
        self.advance();
        Some(EnumMember { name, title, range })
    }

    // MARK: Types

    fn is_type_declaration(&self) -> bool {
        let Some(name) = self.peek(1) else {
            return false;
        };
        let Some(end) = self.peek(2) else {
            return false;
        };
        matches!(&self.current().kind, TokenKind::Identifier(word) if word == "type")
            && matches!(&name.kind, TokenKind::Identifier(_))
            && end.kind == TokenKind::Newline
    }

    fn type_declaration(&mut self) -> Option<Statement> {
        self.advance();
        let TokenKind::Identifier(name) = &self.current().kind else {
            return None;
        };
        let name = name.clone();
        let range = self.current().range;
        self.advance();
        self.user_types.insert(name.clone());
        let owner = format!("type {name}");
        if !self.begin_indented_block(&owner) {
            return None;
        }
        let mut fields = Vec::new();
        while !self.at(TokenKind::Eof) && !self.at(TokenKind::Dedent) {
            if self.take(TokenKind::Newline) {
                continue;
            }
            let Some(field) = self.type_field() else {
                self.skip_to_line_end();
                continue;
            };
            fields.push(field);
            if !self.at(TokenKind::Newline)
                && !self.at(TokenKind::Dedent)
                && !self.at(TokenKind::Eof)
            {
                self.error(
                    "PINE2013",
                    "Expected end of statement; found unexpected token.",
                    self.current().range,
                );
                self.skip_to_line_end();
            }
        }
        self.take(TokenKind::Dedent);
        Some(Statement::TypeDeclaration {
            name,
            fields,
            range,
        })
    }

    fn type_field(&mut self) -> Option<TypeField> {
        let persistent = self.take(TokenKind::Varip);
        self.skip_qualifier();
        let type_ref = self.annotated_type_ref();
        let Some(name) = declared_name(self.current()) else {
            self.error("PINE2015", "Expected a field name.", self.current().range);
            return None;
        };
        let range = self.current().range;
        self.advance();
        let mut default_value = None;
        if self.take(TokenKind::Assign) {
            default_value = Some(self.expression(0)?);
        }
        Some(TypeField {
            name,
            type_ref,
            default_value,
            persistent,
            range,
        })
    }

    /// Whether the line assigns to a field: what stands before the operator ends in `.name`, or the
    /// line begins with a dotted name.
    fn is_field_assignment(&self) -> bool {
        let starts_dotted = matches!(&self.current().kind, TokenKind::Identifier(_))
            && self.peek(1).is_some_and(|t| t.kind == TokenKind::Dot);
        let mut depth = 0;
        for (past, token) in self.tokens[self.index..].iter().enumerate() {
            match &token.kind {
                TokenKind::LeftParen | TokenKind::LeftBracket => depth += 1,
                TokenKind::RightParen | TokenKind::RightBracket => depth -= 1,
                TokenKind::Newline | TokenKind::Eof | TokenKind::Indent | TokenKind::Dedent => {
                    return false;
                }
                TokenKind::Comma if depth == 0 => return false,
                _ => {
                    if depth == 0 && assignment_operator_from_token(&token.kind).is_some() {
                        return starts_dotted
                            || past >= 2
                                && self.tokens[self.index + past - 2].kind == TokenKind::Dot;
                    }
                }
            }
        }
        false
    }

    fn field_assignment(&mut self) -> Option<Statement> {
        let range = self.current().range;
        let target = self.expression(0)?;
        let Some(op) = assignment_operator_from_token(&self.current().kind) else {
            self.error(
                "PINE2013",
                "Expected end of statement; found unexpected token.",
                self.current().range,
            );
            return None;
        };
        self.advance();
        let value = self.expression(0)?;
        let target = match field_path(&target) {
            // Parentheses around a part of the path say nothing: one name, as written without.
            Some(path) if path.contains('.') => Expression::Identifier(path, target.range()),
            // A field of what a call, a conditional or a history read gives.
            None if matches!(target, Expression::Member { .. }) => {
                self.error(
                    "CE10137",
                    "Unable to determine the object for the field assignment. Try putting the \
                     object into a separate variable before assigning values to its fields.",
                    target.range(),
                );
                return None;
            }
            _ => {
                self.error(
                    "PINE2016",
                    "Only a variable or a field can be assigned to.",
                    target.range(),
                );
                return None;
            }
        };
        Some(Statement::FieldAssignment {
            target,
            op,
            value,
            range,
        })
    }

    fn is_method_definition(&self) -> bool {
        let Some(name) = self.peek(1) else {
            return false;
        };
        matches!(&self.current().kind, TokenKind::Identifier(word) if word == "method")
            && declared_name(name).is_some()
            && self.peek(2).is_some_and(|t| t.kind == TokenKind::LeftParen)
    }

    fn method_definition(&mut self) -> Option<Statement> {
        self.advance();
        self.function_definition(FunctionKind::Method)
    }
}

/// The name `token` declares, see `TokenKind::declared_name`.
fn declared_name(token: &Token) -> Option<String> {
    token.kind.declared_name().map(str::to_owned)
}

/// The dotted name a chain of names and fields spells, `None` where anything else is in it.
fn field_path(expression: &Expression) -> Option<String> {
    match expression {
        Expression::Identifier(name, _) => Some(name.clone()),
        Expression::Member { base, name, .. } => Some(format!("{}.{name}", field_path(base)?)),
        _ => None,
    }
}

/// What one round of the postfix/infix loop produced.
enum Extension {
    Extended(Expression),
    Finished(Expression),
}

fn exportable_name(statement: &Statement) -> Option<&str> {
    match statement {
        Statement::Function { name, .. }
        | Statement::Declaration { name, .. }
        | Statement::TypeDeclaration { name, .. }
        | Statement::EnumDeclaration { name, .. } => Some(name),
        _ => None,
    }
}

fn value_type_name(kind: ValueType) -> &'static str {
    kind.name()
}

fn is_collection_type(kind: ValueType) -> bool {
    matches!(kind, ValueType::Array | ValueType::Matrix | ValueType::Map)
}

fn object_type(name: &str) -> Option<ValueType> {
    match name {
        "line" => Some(ValueType::Line),
        "label" => Some(ValueType::Label),
        "box" => Some(ValueType::Box),
        "table" => Some(ValueType::Table),
        "array" => Some(ValueType::Array),
        "linefill" => Some(ValueType::Linefill),
        "polyline" => Some(ValueType::Polyline),
        "map" => Some(ValueType::Map),
        "matrix" => Some(ValueType::Matrix),
        _ => None,
    }
}

fn qualifier_from_name(name: &str) -> Option<Qualifier> {
    match name {
        "const" => Some(Qualifier::Constant),
        "input" => Some(Qualifier::Input),
        "simple" => Some(Qualifier::Simple),
        "series" => Some(Qualifier::Series),
        _ => None,
    }
}

fn unary_operator_from_token(kind: &TokenKind) -> Option<UnaryOperator> {
    match kind {
        TokenKind::Minus => Some(UnaryOperator::Negate),
        TokenKind::Plus => Some(UnaryOperator::Plus),
        TokenKind::Not => Some(UnaryOperator::Not),
        _ => None,
    }
}

fn binary_operator_from_token(kind: &TokenKind) -> Option<BinaryOperator> {
    match kind {
        TokenKind::Or => Some(BinaryOperator::Or),
        TokenKind::And => Some(BinaryOperator::And),
        TokenKind::Equal => Some(BinaryOperator::Equal),
        TokenKind::NotEqual => Some(BinaryOperator::NotEqual),
        TokenKind::Less => Some(BinaryOperator::Less),
        TokenKind::LessEqual => Some(BinaryOperator::LessEqual),
        TokenKind::Greater => Some(BinaryOperator::Greater),
        TokenKind::GreaterEqual => Some(BinaryOperator::GreaterEqual),
        TokenKind::Plus => Some(BinaryOperator::Add),
        TokenKind::Minus => Some(BinaryOperator::Subtract),
        TokenKind::Star => Some(BinaryOperator::Multiply),
        TokenKind::Slash => Some(BinaryOperator::Divide),
        TokenKind::Percent => Some(BinaryOperator::Modulo),
        TokenKind::Power => Some(BinaryOperator::Power),
        _ => None,
    }
}

fn assignment_operator_from_token(kind: &TokenKind) -> Option<AssignmentOperator> {
    match kind {
        TokenKind::Reassign => Some(AssignmentOperator::Reassign),
        TokenKind::PlusAssign => Some(AssignmentOperator::Compound(BinaryOperator::Add)),
        TokenKind::MinusAssign => Some(AssignmentOperator::Compound(BinaryOperator::Subtract)),
        TokenKind::StarAssign => Some(AssignmentOperator::Compound(BinaryOperator::Multiply)),
        TokenKind::SlashAssign => Some(AssignmentOperator::Compound(BinaryOperator::Divide)),
        TokenKind::PercentAssign => Some(AssignmentOperator::Compound(BinaryOperator::Modulo)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Lexer;
    use crate::syntax::traversal;

    fn parse(source: &str) -> (Vec<Statement>, Vec<Diagnostic>) {
        let lexer = Lexer::new(source);
        let lexed = lexer.lex();
        let mut parser = Parser::new(lexed.tokens, Limits::default(), HashSet::new());
        parser.parse()
    }

    #[test]
    fn parses_a_declaration() {
        let (statements, diagnostics) = parse("x = 1\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(matches!(
            statements.as_slice(),
            [Statement::Declaration { name, .. }] if name == "x"
        ));
    }

    #[test]
    fn parses_operator_precedence() {
        let (statements, diagnostics) = parse("a = 1 + 2 * 3\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Statement::Declaration { value, .. } = &statements[0] else {
            panic!("expected declaration");
        };
        // `1 + (2 * 3)` — the top-level operator is `+`.
        assert!(matches!(
            value,
            Expression::Binary {
                op: BinaryOperator::Add,
                ..
            }
        ));
    }

    /// TradingView's compiler takes a type's keyword for the name of a counter, an element and a
    /// tuple element (2026-12-04); a keyword in front of another name is still that name's type.
    #[test]
    fn a_type_keyword_can_name_a_loop_variable_or_tuple_element() {
        fn loop_names(statement: &Statement) -> (Option<&str>, &str) {
            match statement {
                Statement::ForRange { variable, .. } => (None, variable),
                Statement::ForIn { index, value, .. } => (index.as_deref(), value),
                other => panic!("not a loop: {other:?}"),
            }
        }
        for (source, expected) in [
            ("for int = 0 to 2\n    x = 1\n", (None, "int")),
            ("for int i = 0 to 2\n    x = 1\n", (None, "i")),
            ("for int int = 0 to 2\n    x = 1\n", (None, "int")),
            ("for float in a\n    x = 1\n", (None, "float")),
            ("for float f in a\n    x = 1\n", (None, "f")),
            // TradingView refuses a type before an element (CE10159, 2026-12-06); here it is
            // still read, as it always was, and never taken for the name.
            ("for Zone z in a\n    x = 1\n", (None, "z")),
            ("for [int, b] in a\n    x = 1\n", (Some("int"), "b")),
            ("for [i, string] in a\n    x = 1\n", (Some("i"), "string")),
            ("for [int i, float f] in a\n    x = 1\n", (Some("i"), "f")),
        ] {
            let (statements, diagnostics) = parse(source);
            assert!(diagnostics.is_empty(), "{source:?}: {diagnostics:?}");
            assert_eq!(loop_names(&statements[0]), expected, "{source:?}");
        }
        for (source, expected) in [
            ("[int, b] = f()\n", ["int", "b"]),
            ("[a, bool] = f()\n", ["a", "bool"]),
            ("[color, string] = f()\n", ["color", "string"]),
        ] {
            let (statements, diagnostics) = parse(source);
            assert!(diagnostics.is_empty(), "{source:?}: {diagnostics:?}");
            assert!(
                matches!(
                    statements.as_slice(),
                    [Statement::TupleDeclaration { names, .. }] if names == &expected
                ),
                "{source:?}: {statements:?}"
            );
        }
        for (source, expected) in [
            ("f(int) => 1\n", vec!["int"]),
            ("f(int int) => 1\n", vec!["int"]),
            ("f(int = 3, float x) => 1\n", vec!["int", "x"]),
            ("f(float x, int) => 1\n", vec!["x", "int"]),
            ("f(series int int) => 1\n", vec!["int"]),
            ("f(array<int> string) => 1\n", vec!["string"]),
            ("f(float x, string y = \"\") => 1\n", vec!["x", "y"]),
        ] {
            let (statements, diagnostics) = parse(source);
            assert!(diagnostics.is_empty(), "{source:?}: {diagnostics:?}");
            let [Statement::Function { parameters, .. }] = statements.as_slice() else {
                panic!("{source:?}: {statements:?}");
            };
            let names: Vec<&str> = parameters.iter().map(|p| p.name.as_str()).collect();
            assert_eq!(names, expected, "{source:?}");
        }
        // Not a name: a keyword that is not a type's, or a literal.
        for source in ["for if = 0 to 2\n    x = 1\n", "[1, b] = f()\n"] {
            let (_, diagnostics) = parse(source);
            assert!(!diagnostics.is_empty(), "{source:?}");
        }
    }

    #[test]
    fn na_is_a_name_where_a_variable_of_it_is_in_sight_and_a_literal_elsewhere() {
        for (source, names, literals) in [
            ("x = na\n", 0, 1),
            ("na = 1\nx = na\n", 1, 0),
            ("na = 1\nna += na\n", 1, 0),
            ("na = na\n", 0, 1),
            ("float na = 1\nx = na[1]\n", 1, 0),
            ("[na, b] = f()\nx = -na\n", 1, 0),
            // Out of sight after its block, its loop or its function.
            ("if c\n    na = 1\n    x = na\ny = na\n", 1, 1),
            ("if c\n    na = 1\nelse\n    x = na\n", 0, 1),
            ("x = if c\n    na = 1\n    na\nelse\n    na\n", 1, 1),
            ("switch\n    c => na = 1, x = na\n    => na\n", 1, 1),
            ("for na = 0 to 2\n    x = na\ny = na\n", 1, 1),
            ("for int na = 0 to 2\n    x = na\n", 1, 0),
            ("for [i, na] in a\n    x = na\ny = na\n", 1, 1),
            ("f(na) => na + 1\ny = na\n", 1, 1),
            ("f(series float na) =>\n    na + 1\ny = na\n", 1, 1),
            // A loop's bounds and collection are read before its variable is there.
            ("for na = na to na\n    x = 1\n", 0, 2),
            ("for na in f(na)\n    x = 1\n", 0, 1),
            // A call never reads the variable, and a label is none.
            ("na = 1\nx = na(close)\n", 0, 0),
            ("na = 1\nx = f(na = 2)\n", 0, 0),
        ] {
            let (statements, diagnostics) = parse(source);
            assert!(diagnostics.is_empty(), "{source:?}: {diagnostics:?}");
            let mut found = (0, 0);
            traversal::for_each_identifier(&statements, &mut |name, _| {
                found.0 += usize::from(name == "na");
            });
            traversal::for_each_literal(&statements, &mut |literal, _| {
                found.1 += usize::from(*literal == Literal::Na);
            });
            assert_eq!(found, (names, literals), "{source:?}");
        }
    }

    /// What TradingView's compiler takes as the object of a field assignment (v6, 2026-12-04).
    #[test]
    fn a_field_assignment_target_is_one_path_of_names() {
        for (line, path) in [
            ("h.inner.v := 2", "h.inner.v"),
            ("(h).inner.v := 2", "h.inner.v"),
            ("(h.inner).v := 2", "h.inner.v"),
            ("((h).inner).v += 2", "h.inner.v"),
        ] {
            let (statements, diagnostics) = parse(&format!("{line}\n"));
            assert!(diagnostics.is_empty(), "{line}: {diagnostics:?}");
            assert!(
                matches!(
                    statements.as_slice(),
                    [Statement::FieldAssignment {
                        target: Expression::Identifier(name, _),
                        ..
                    }] if name == path
                ),
                "{line}: {statements:?}"
            );
        }
    }

    /// TradingView, CE10137: a call, a conditional or a history read anywhere in the object.
    #[test]
    fn a_field_of_anything_else_cannot_be_assigned() {
        for line in [
            "a.get(0).v := 2",
            "array.get(a, 0).v := 2",
            "a.first().v += 2",
            "P.new(1).v := 2",
            "hs.get(0).inner.v := 2",
            "h.inner.copy().v := 2",
            "f().v := 2",
            "(a.get(0)).v := 2",
            "(hs.get(0)).inner.v := 2",
            "(close > open ? h : h).inner.v := 2",
            "(h[1]).inner.v := 2",
            "(h.inner[1]).v := 2",
        ] {
            let (_, diagnostics) = parse(&format!("{line}\nx = 1\n"));
            let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
            assert_eq!(codes, ["CE10137"], "{line}: {diagnostics:?}");
        }
    }

    #[test]
    fn a_parenthesized_target_as_a_whole_is_not_a_field_assignment() {
        for line in ["(h.inner.v) := 2", "(x) := 2", "array.get(a, 0) := 2"] {
            let (statements, diagnostics) = parse(&format!("{line}\n"));
            assert!(!diagnostics.is_empty(), "{line}: {statements:?}");
        }
    }

    #[test]
    fn parses_a_call_with_arguments() {
        let (statements, diagnostics) = parse("plot(ta.sma(close, length = 14))\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Statement::Expression(Expression::Call {
            name, arguments, ..
        }) = &statements[0]
        else {
            panic!("expected call");
        };
        assert_eq!(name, "plot");
        assert_eq!(arguments.len(), 1);
    }

    #[test]
    fn parses_an_if_block() {
        let source = "if close > 0\n    plot(close)\n";
        let (statements, diagnostics) = parse(source);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(matches!(
            statements.as_slice(),
            [Statement::Conditional { when_true, when_false, .. }]
                if when_true.len() == 1 && when_false.is_empty()
        ));
    }

    #[test]
    fn a_dotted_name_spans_the_whole_name() {
        let (statements, diagnostics) = parse("array.resize(a, 5)\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let Statement::Expression(Expression::Call { name, range, .. }) = &statements[0] else {
            panic!("expected call");
        };
        assert_eq!(name, "array.resize");
        assert_eq!((range.start.column, range.end.column), (1, 13));
        assert_eq!((range.start.offset, range.end.offset), (0, 12));
    }

    #[test]
    fn a_longer_dotted_name_and_a_member_of_a_call_span_what_they_read() {
        let (statements, _) =
            parse("x = strategy.closedtrades.profit(0)\ny = array.get(a, 0).top\n");
        let Statement::Declaration { value, .. } = &statements[0] else {
            panic!("expected declaration");
        };
        let Expression::Call { name, range, .. } = value else {
            panic!("expected call, got {value:?}");
        };
        assert_eq!(name, "strategy.closedtrades.profit");
        assert_eq!(range.end.offset - range.start.offset, name.len());
        let Statement::Declaration { value, .. } = &statements[1] else {
            panic!("expected declaration");
        };
        let Expression::Member { range, .. } = value else {
            panic!("expected member, got {value:?}");
        };
        // From the start of `array.get(a, 0)` to the end of `.top`.
        assert_eq!(
            range.end.offset - range.start.offset,
            "array.get(a, 0).top".len()
        );
    }

    #[test]
    fn a_plain_name_keeps_its_range() {
        let (statements, _) = parse("plot(close)\n");
        let Statement::Expression(Expression::Call { range, .. }) = &statements[0] else {
            panic!("expected call");
        };
        assert_eq!((range.start.offset, range.end.offset), (0, 4));
    }

    #[test]
    fn an_integer_literal_keeps_every_bit_up_to_i64_max() {
        let (statements, diagnostics) = parse("a = 9007199254740993\nb = 9223372036854775807\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let ints: Vec<i64> = statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::Declaration {
                    value: Expression::Literal(Literal::Int(value), _),
                    ..
                } => Some(*value),
                _ => None,
            })
            .collect();
        assert_eq!(ints, vec![9_007_199_254_740_993, i64::MAX]);
    }

    #[test]
    fn an_integer_literal_past_i64_is_out_of_range() {
        let (_, diagnostics) = parse("a = 9223372036854775808\n");
        assert!(
            diagnostics.iter().any(|d| d.code == "PINE2014"),
            "{diagnostics:?}"
        );
    }

    fn parse_with_node_limit(source: &str, ast_nodes: usize) -> Vec<Diagnostic> {
        let lexed = Lexer::new(source).lex();
        let mut parser = Parser::new(
            lexed.tokens,
            Limits {
                ast_nodes,
                ..Limits::default()
            },
            HashSet::new(),
        );
        parser.parse().1
    }

    fn only_limit_error(diagnostics: &[Diagnostic]) -> bool {
        diagnostics.len() == 1 && diagnostics[0].code == "PINE8003"
    }

    #[test]
    fn a_deep_expression_counts_against_the_node_limit() {
        let source = format!("x = {}1{}\n", "(".repeat(100), ")".repeat(100));
        assert!(only_limit_error(&parse_with_node_limit(&source, 50)));
        assert!(parse_with_node_limit(&source, 5_000).is_empty());
    }

    #[test]
    fn a_wide_argument_list_counts_against_the_node_limit() {
        let arguments = vec!["1"; 200].join(", ");
        let source = format!("plot(math.max({arguments}))\n");
        assert!(only_limit_error(&parse_with_node_limit(&source, 50)));
        assert!(parse_with_node_limit(&source, 5_000).is_empty());
    }

    #[test]
    fn a_long_chain_of_operators_counts_against_the_node_limit() {
        let source = format!("x = {}\n", vec!["a"; 300].join(" + "));
        assert!(only_limit_error(&parse_with_node_limit(&source, 100)));
    }

    #[test]
    fn many_statements_still_hit_the_node_limit() {
        let source = "x = 1\n".repeat(100);
        assert!(only_limit_error(&parse_with_node_limit(&source, 50)));
    }

    #[test]
    fn a_nested_block_past_the_limit_reports_it_once() {
        let body = "    y = 1\n".repeat(100);
        let source = format!("if true\n{body}z = 2\n");
        assert!(only_limit_error(&parse_with_node_limit(&source, 50)));
    }

    #[test]
    fn the_default_node_limit_admits_a_script_at_the_token_limit() {
        // Every node consumes a token, so the default must stay above what the token limit allows.
        assert!(Limits::default().ast_nodes >= Limits::default().tokens);
        // About 46,000 tokens in one wide, shallow call.
        let source = format!("f({})\n", vec!["a"; 23_000].join(", "));
        let lexed = Lexer::new(&source).lex();
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        let mut parser = Parser::new(lexed.tokens, Limits::default(), HashSet::new());
        let (_, diagnostics) = parser.parse();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }
}
