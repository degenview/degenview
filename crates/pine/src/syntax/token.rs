//! Token and source-location types shared by the lexer, parser and diagnostics.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ValueType {
    Int,
    Float,
    Bool,
    String,
    Color,
    Line,
    Label,
    Box,
    Table,
    Linefill,
    Polyline,
    Array,
    Object,
    Map,
    Matrix,
    Time,
}

impl ValueType {
    /// The source spelling of the type, for diagnostics (`int`, `float`, …).
    pub fn name(self) -> &'static str {
        match self {
            Self::Int => "int",
            Self::Float => "float",
            Self::Bool => "bool",
            Self::String => "string",
            Self::Color => "color",
            Self::Line => "line",
            Self::Label => "label",
            Self::Box => "box",
            Self::Table => "table",
            Self::Linefill => "linefill",
            Self::Polyline => "polyline",
            Self::Array => "array",
            Self::Object => "object",
            Self::Map => "map",
            Self::Matrix => "matrix",
            Self::Time => "time",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct SourcePosition {
    pub line: usize,
    pub column: usize,
    /// UTF-16 code-unit offset, matching AppKit's `NSRange` convention.
    pub offset: usize,
}

impl SourcePosition {
    pub const fn new(line: usize, column: usize, offset: usize) -> Self {
        Self {
            line,
            column,
            offset,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SourceRange {
    pub start: SourcePosition,
    pub end: SourcePosition,
}

impl SourceRange {
    pub const ZERO: Self = Self {
        start: SourcePosition::new(1, 1, 0),
        end: SourcePosition::new(1, 1, 0),
    };

    pub const fn new(start: SourcePosition, end: SourcePosition) -> Self {
        Self { start, end }
    }
}

impl Default for SourceRange {
    fn default() -> Self {
        Self::ZERO
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DiagnosticCategory {
    Lexical,
    Syntax,
    Semantic,
    Unsupported,
    Resource,
    Runtime,
    Cancellation,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, thiserror::Error)]
#[error("{code} at {}:{}: {message}", range.start.line, range.start.column)]
pub struct Diagnostic {
    pub code: String,
    pub severity: DiagnosticSeverity,
    pub category: DiagnosticCategory,
    pub message: String,
    pub range: SourceRange,
}

impl Diagnostic {
    /// The code of a run that ended because a provider did not answer for a series the script asks
    /// for: a failure of the provider's that may pass, not of the script.
    pub const NO_ANSWER: &str = "PINE4047";

    pub fn is_no_answer(&self) -> bool {
        self.code == Self::NO_ANSWER
    }

    pub fn error(
        code: impl Into<String>,
        category: DiagnosticCategory,
        message: impl Into<String>,
        range: SourceRange,
    ) -> Self {
        Self {
            code: code.into(),
            severity: DiagnosticSeverity::Error,
            category,
            message: message.into(),
            range,
        }
    }

    pub fn id(&self) -> String {
        format!("{}:{}:{}", self.code, self.range.start.offset, self.message)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// A runaway-input guard rather than a Pine language rule.
    pub source_characters: usize,
    pub tokens: usize,
    /// Statements plus expression nodes the parser builds; the parse stops with `PINE8003` past it.
    pub ast_nodes: usize,
    pub instructions_per_bar: usize,
    pub call_depth: usize,
    /// The longest one evaluation may take, over all its bars.
    pub deadline_seconds: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            source_characters: 500_000,
            tokens: 50_000,
            // Every node consumes a token, so statements plus expression nodes stay under twice the
            // token limit: this never refuses a script the token limit lets through.
            ast_nodes: 100_000,
            instructions_per_bar: 20_000_000,
            call_depth: 64,
            // A history can be 99,000 bars, over which an ordinary script takes a while.
            deadline_seconds: 40.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Identifier(String),
    /// `int` is the exact value of an integer literal (`None` when it does not fit an `i64`);
    /// `value` is the nearest float, and the only value of a float literal.
    Number {
        value: f64,
        is_integer: bool,
        int: Option<i64>,
    },
    String(String),
    Bool(bool),
    Color(u32),
    Na,
    Newline,
    Indent,
    Dedent,
    /// Follows an `Indent` that is more than one level (four spaces or a tab) deep.
    OverIndent,
    Eof,
    LeftParen,
    RightParen,
    LeftBracket,
    RightBracket,
    Comma,
    Dot,
    Question,
    Colon,
    Assign,
    Reassign,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Power,
    PlusAssign,
    MinusAssign,
    StarAssign,
    SlashAssign,
    PercentAssign,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
    Not,
    If,
    Else,
    Var,
    Varip,
    For,
    Break,
    Continue,
    While,
    Once,
    Switch,
    TypeKeyword(ValueType),
    Arrow,
}

impl TokenKind {
    /// The name this token gives a variable, loop counter, tuple element, function or method: an
    /// identifier, or the keyword of a type, which TradingView lets name any of them (`int = 1`,
    /// `for int = 0 to 2`, `[int, b] = f()`, `int(x) => …`). Everything that decides which token
    /// names a declaration asks this, the parser and the editor's symbol table alike.
    pub fn declared_name(&self) -> Option<&str> {
        match self {
            Self::Identifier(name) => Some(name),
            Self::TypeKeyword(kind) => Some(kind.name()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub range: SourceRange,
}

impl Token {
    pub fn new(kind: TokenKind, range: SourceRange) -> Self {
        Self { kind, range }
    }
}
