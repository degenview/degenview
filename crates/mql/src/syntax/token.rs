//! Token kinds and keywords of MQL5.

use crate::intern::Symbol;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Keyword {
    Break,
    Case,
    Class,
    Const,
    Continue,
    Default,
    Delete,
    Do,
    Else,
    Enum,
    Extern,
    False,
    Final,
    For,
    If,
    Input,
    Namespace,
    New,
    Null,
    Operator,
    Override,
    Private,
    Protected,
    Public,
    Return,
    Sinput,
    Sizeof,
    Static,
    Struct,
    Switch,
    Template,
    This,
    True,
    Typedef,
    Typename,
    Union,
    Virtual,
    Void,
    While,
    // Primitive type names.
    Bool,
    Char,
    Uchar,
    Short,
    Ushort,
    Int,
    Uint,
    Long,
    Ulong,
    Float,
    Double,
    String,
    Datetime,
    Color,
}

impl Keyword {
    pub fn from_spelling(text: &str) -> Option<Keyword> {
        Some(match text {
            "break" => Self::Break,
            "case" => Self::Case,
            "class" => Self::Class,
            "const" => Self::Const,
            "continue" => Self::Continue,
            "default" => Self::Default,
            "delete" => Self::Delete,
            "do" => Self::Do,
            "else" => Self::Else,
            "enum" => Self::Enum,
            "extern" => Self::Extern,
            "false" => Self::False,
            "final" => Self::Final,
            "for" => Self::For,
            "if" => Self::If,
            "input" => Self::Input,
            "namespace" => Self::Namespace,
            "new" => Self::New,
            "NULL" => Self::Null,
            "operator" => Self::Operator,
            "override" => Self::Override,
            "private" => Self::Private,
            "protected" => Self::Protected,
            "public" => Self::Public,
            "return" => Self::Return,
            "sinput" => Self::Sinput,
            "sizeof" => Self::Sizeof,
            "static" => Self::Static,
            "struct" => Self::Struct,
            "switch" => Self::Switch,
            "template" => Self::Template,
            "this" => Self::This,
            "true" => Self::True,
            "typedef" => Self::Typedef,
            "typename" => Self::Typename,
            "union" => Self::Union,
            "virtual" => Self::Virtual,
            "void" => Self::Void,
            "while" => Self::While,
            "bool" => Self::Bool,
            "char" => Self::Char,
            "uchar" => Self::Uchar,
            "short" => Self::Short,
            "ushort" => Self::Ushort,
            "int" => Self::Int,
            "uint" => Self::Uint,
            "long" => Self::Long,
            "ulong" => Self::Ulong,
            "float" => Self::Float,
            "double" => Self::Double,
            "string" => Self::String,
            "datetime" => Self::Datetime,
            "color" => Self::Color,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Break => "break",
            Self::Case => "case",
            Self::Class => "class",
            Self::Const => "const",
            Self::Continue => "continue",
            Self::Default => "default",
            Self::Delete => "delete",
            Self::Do => "do",
            Self::Else => "else",
            Self::Enum => "enum",
            Self::Extern => "extern",
            Self::False => "false",
            Self::Final => "final",
            Self::For => "for",
            Self::If => "if",
            Self::Input => "input",
            Self::Namespace => "namespace",
            Self::New => "new",
            Self::Null => "NULL",
            Self::Operator => "operator",
            Self::Override => "override",
            Self::Private => "private",
            Self::Protected => "protected",
            Self::Public => "public",
            Self::Return => "return",
            Self::Sinput => "sinput",
            Self::Sizeof => "sizeof",
            Self::Static => "static",
            Self::Struct => "struct",
            Self::Switch => "switch",
            Self::Template => "template",
            Self::This => "this",
            Self::True => "true",
            Self::Typedef => "typedef",
            Self::Typename => "typename",
            Self::Union => "union",
            Self::Virtual => "virtual",
            Self::Void => "void",
            Self::While => "while",
            Self::Bool => "bool",
            Self::Char => "char",
            Self::Uchar => "uchar",
            Self::Short => "short",
            Self::Ushort => "ushort",
            Self::Int => "int",
            Self::Uint => "uint",
            Self::Long => "long",
            Self::Ulong => "ulong",
            Self::Float => "float",
            Self::Double => "double",
            Self::String => "string",
            Self::Datetime => "datetime",
            Self::Color => "color",
        }
    }

    /// Whether this keyword names a primitive type (including `void`).
    pub fn is_primitive_type(self) -> bool {
        matches!(
            self,
            Self::Void
                | Self::Bool
                | Self::Char
                | Self::Uchar
                | Self::Short
                | Self::Ushort
                | Self::Int
                | Self::Uint
                | Self::Long
                | Self::Ulong
                | Self::Float
                | Self::Double
                | Self::String
                | Self::Datetime
                | Self::Color
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Punct {
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    PlusPlus,
    MinusMinus,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,
    ShlEq,
    ShrEq,
    Eq,
    EqEq,
    BangEq,
    Lt,
    Gt,
    LtEq,
    GtEq,
    AmpAmp,
    PipePipe,
    Bang,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Shl,
    Shr,
    Question,
    Colon,
    ColonColon,
    Semicolon,
    Comma,
    Dot,
    Ellipsis,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Hash,
    HashHash,
}

impl Punct {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Star => "*",
            Self::Slash => "/",
            Self::Percent => "%",
            Self::PlusPlus => "++",
            Self::MinusMinus => "--",
            Self::PlusEq => "+=",
            Self::MinusEq => "-=",
            Self::StarEq => "*=",
            Self::SlashEq => "/=",
            Self::PercentEq => "%=",
            Self::AmpEq => "&=",
            Self::PipeEq => "|=",
            Self::CaretEq => "^=",
            Self::ShlEq => "<<=",
            Self::ShrEq => ">>=",
            Self::Eq => "=",
            Self::EqEq => "==",
            Self::BangEq => "!=",
            Self::Lt => "<",
            Self::Gt => ">",
            Self::LtEq => "<=",
            Self::GtEq => ">=",
            Self::AmpAmp => "&&",
            Self::PipePipe => "||",
            Self::Bang => "!",
            Self::Amp => "&",
            Self::Pipe => "|",
            Self::Caret => "^",
            Self::Tilde => "~",
            Self::Shl => "<<",
            Self::Shr => ">>",
            Self::Question => "?",
            Self::Colon => ":",
            Self::ColonColon => "::",
            Self::Semicolon => ";",
            Self::Comma => ",",
            Self::Dot => ".",
            Self::Ellipsis => "...",
            Self::LParen => "(",
            Self::RParen => ")",
            Self::LBracket => "[",
            Self::RBracket => "]",
            Self::LBrace => "{",
            Self::RBrace => "}",
            Self::Hash => "#",
            Self::HashHash => "##",
        }
    }

    /// Precedence for operator overloading / pretty printing (higher binds tighter). 0 means not a
    /// binary operator.
    pub fn binary_precedence(self) -> u8 {
        match self {
            Self::PipePipe => 1,
            Self::AmpAmp => 2,
            Self::Pipe => 3,
            Self::Caret => 4,
            Self::Amp => 5,
            Self::EqEq | Self::BangEq => 6,
            Self::Lt | Self::Gt | Self::LtEq | Self::GtEq => 7,
            Self::Shl | Self::Shr => 8,
            Self::Plus | Self::Minus => 9,
            Self::Star | Self::Slash | Self::Percent => 10,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TokenKind {
    Ident(Symbol),
    Keyword(Keyword),
    Punct(Punct),
    IntLit(u64),
    FloatLit(f64),
    StringLit(Symbol),
    CharLit(u16),
    DateLit(i64),
    ColorLit(u32),
    Newline,
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: crate::span::Span,
    /// The original spelling (for `##` pasting, diagnostics and pretty-printing properties).
    pub text: Symbol,
}

impl Token {
    pub fn new(kind: TokenKind, span: crate::span::Span, text: Symbol) -> Self {
        Self { kind, span, text }
    }

    pub fn is_eof(self) -> bool {
        self.kind == TokenKind::Eof
    }

    pub fn is_punct(self, punct: Punct) -> bool {
        self.kind == TokenKind::Punct(punct)
    }

    pub fn is_keyword(self, keyword: Keyword) -> bool {
        self.kind == TokenKind::Keyword(keyword)
    }

    pub fn is_ident(self, symbol: Symbol) -> bool {
        self.kind == TokenKind::Ident(symbol)
    }
}
