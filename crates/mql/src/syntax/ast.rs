//! Arena-based AST. Every expression, statement, type and declaration carries its original span.

use crate::intern::Symbol;
use crate::span::Span;
use crate::syntax::token::{Keyword, Punct, Token};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ExprId(pub u32);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct StmtId(pub u32);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct TypeId(pub u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Primitive {
    Void,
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

impl Primitive {
    pub fn from_keyword(keyword: Keyword) -> Option<Self> {
        Some(match keyword {
            Keyword::Void => Self::Void,
            Keyword::Bool => Self::Bool,
            Keyword::Char => Self::Char,
            Keyword::Uchar => Self::Uchar,
            Keyword::Short => Self::Short,
            Keyword::Ushort => Self::Ushort,
            Keyword::Int => Self::Int,
            Keyword::Uint => Self::Uint,
            Keyword::Long => Self::Long,
            Keyword::Ulong => Self::Ulong,
            Keyword::Float => Self::Float,
            Keyword::Double => Self::Double,
            Keyword::String => Self::String,
            Keyword::Datetime => Self::Datetime,
            Keyword::Color => Self::Color,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Void => "void",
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
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Access {
    Public,
    Protected,
    Private,
}

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Protected => "protected",
            Self::Private => "private",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub is_static: bool,
    pub is_const: bool,
    pub is_extern: bool,
    pub is_virtual: bool,
    pub is_override: bool,
    pub is_final: bool,
    pub is_input: bool,
    pub is_sinput: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputOptionValue {
    String(Symbol),
    Int(i64),
    Float(f64),
    Ident(Symbol),
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputOption {
    pub key: Symbol,
    pub value: InputOptionValue,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArrayDim {
    pub size: Option<ExprId>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declarator {
    pub name: Symbol,
    pub is_reference: bool,
    pub is_pointer: bool,
    pub dims: Vec<ArrayDim>,
    pub init: Option<ExprId>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VarDecl {
    pub modifiers: Modifiers,
    pub type_id: TypeId,
    pub decls: Vec<Declarator>,
    pub input_options: Vec<InputOption>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub type_id: TypeId,
    pub name: Option<Symbol>,
    pub is_const: bool,
    pub is_reference: bool,
    pub is_pointer: bool,
    pub dims: Vec<ArrayDim>,
    pub default: Option<ExprId>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionName {
    Ident(Symbol),
    Operator(Symbol),
    Constructor,
    Destructor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemberInit {
    pub name: Symbol,
    pub args: Vec<ExprId>,
    pub value: Option<ExprId>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionDecl {
    /// Qualifiers before the final name (`A::B::f` has path `[A, B]` and name `f`).
    pub path: Vec<Symbol>,
    pub name: Symbol,
    pub name_kind: FunctionName,
    pub modifiers: Modifiers,
    pub return_type: Option<TypeId>,
    pub template_params: Vec<Symbol>,
    pub params: Vec<Param>,
    pub initializers: Vec<MemberInit>,
    pub body: Option<Vec<StmtId>>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BaseClass {
    pub access: Option<Access>,
    pub path: Vec<Symbol>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassDecl {
    pub name: Symbol,
    pub is_struct: bool,
    pub base: Option<BaseClass>,
    pub template_params: Vec<Symbol>,
    pub members: Vec<Item>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnumMember {
    pub name: Symbol,
    pub value: Option<ExprId>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnumDecl {
    pub name: Option<Symbol>,
    pub members: Vec<EnumMember>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypedefDecl {
    pub name: Symbol,
    pub target: TypeId,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NamespaceDecl {
    pub path: Vec<Symbol>,
    pub items: Vec<Item>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub name: Symbol,
    pub args: Vec<Token>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ItemKind {
    Function(FunctionDecl),
    Class(ClassDecl),
    Enum(EnumDecl),
    Variables(VarDecl),
    Typedef(TypedefDecl),
    Namespace(NamespaceDecl),
    InputGroup { title: Symbol },
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: ItemKind,
    pub span: Span,
    pub access: Option<Access>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FnPtrParam {
    pub type_id: TypeId,
    pub name: Option<Symbol>,
    pub is_const: bool,
    pub is_reference: bool,
    pub is_pointer: bool,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeKind {
    Primitive(Primitive),
    Named(Vec<Symbol>),
    Template {
        path: Vec<Symbol>,
        args: Vec<TypeId>,
    },
    FunctionPointer {
        ret: TypeId,
        params: Vec<FnPtrParam>,
        variadic: bool,
    },
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeExpr {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnaryOp {
    Plus,
    Minus,
    Not,
    BitNot,
    PreIncrement,
    PreDecrement,
    PostIncrement,
    PostDecrement,
}

impl UnaryOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Not => "!",
            Self::BitNot => "~",
            Self::PreIncrement | Self::PostIncrement => "++",
            Self::PreDecrement | Self::PostDecrement => "--",
        }
    }

    pub fn is_postfix(self) -> bool {
        matches!(self, Self::PostIncrement | Self::PostDecrement)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Shl,
    Shr,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    BitAnd,
    BitXor,
    BitOr,
    LogAnd,
    LogOr,
}

impl BinaryOp {
    pub fn from_punct(punct: Punct) -> Option<Self> {
        Some(match punct {
            Punct::Plus => Self::Add,
            Punct::Minus => Self::Sub,
            Punct::Star => Self::Mul,
            Punct::Slash => Self::Div,
            Punct::Percent => Self::Mod,
            Punct::Shl => Self::Shl,
            Punct::Shr => Self::Shr,
            Punct::Lt => Self::Lt,
            Punct::LtEq => Self::Le,
            Punct::Gt => Self::Gt,
            Punct::GtEq => Self::Ge,
            Punct::EqEq => Self::Eq,
            Punct::BangEq => Self::Ne,
            Punct::Amp => Self::BitAnd,
            Punct::Caret => Self::BitXor,
            Punct::Pipe => Self::BitOr,
            Punct::AmpAmp => Self::LogAnd,
            Punct::PipePipe => Self::LogOr,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Mod => "%",
            Self::Shl => "<<",
            Self::Shr => ">>",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::BitAnd => "&",
            Self::BitXor => "^",
            Self::BitOr => "|",
            Self::LogAnd => "&&",
            Self::LogOr => "||",
        }
    }

    /// Binding power for parenthesis-free pretty printing (higher binds tighter). Matches C/MQL5.
    pub fn precedence(self) -> u8 {
        match self {
            Self::LogOr => 1,
            Self::LogAnd => 2,
            Self::BitOr => 3,
            Self::BitXor => 4,
            Self::BitAnd => 5,
            Self::Eq | Self::Ne => 6,
            Self::Lt | Self::Le | Self::Gt | Self::Ge => 7,
            Self::Shl | Self::Shr => 8,
            Self::Add | Self::Sub => 9,
            Self::Mul | Self::Div | Self::Mod => 10,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    And,
    Or,
    Xor,
    Shl,
    Shr,
}

impl AssignOp {
    pub fn from_punct(punct: Punct) -> Option<Self> {
        Some(match punct {
            Punct::Eq => Self::Assign,
            Punct::PlusEq => Self::Add,
            Punct::MinusEq => Self::Sub,
            Punct::StarEq => Self::Mul,
            Punct::SlashEq => Self::Div,
            Punct::PercentEq => Self::Mod,
            Punct::AmpEq => Self::And,
            Punct::PipeEq => Self::Or,
            Punct::CaretEq => Self::Xor,
            Punct::ShlEq => Self::Shl,
            Punct::ShrEq => Self::Shr,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assign => "=",
            Self::Add => "+=",
            Self::Sub => "-=",
            Self::Mul => "*=",
            Self::Div => "/=",
            Self::Mod => "%=",
            Self::And => "&=",
            Self::Or => "|=",
            Self::Xor => "^=",
            Self::Shl => "<<=",
            Self::Shr => ">>=",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    Error,
    Int(u64),
    Float(f64),
    String(Symbol),
    Char(u16),
    Date(i64),
    Color(u32),
    Bool(bool),
    Null,
    Ident(Symbol),
    Qualified(Vec<Symbol>),
    Template {
        path: Vec<Symbol>,
        args: Vec<TypeId>,
    },
    This,
    Unary {
        op: UnaryOp,
        operand: ExprId,
    },
    Binary {
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
    },
    Assign {
        op: AssignOp,
        target: ExprId,
        value: ExprId,
    },
    Ternary {
        condition: ExprId,
        then_value: ExprId,
        else_value: ExprId,
    },
    Call {
        callee: ExprId,
        args: Vec<ExprId>,
    },
    Index {
        target: ExprId,
        index: ExprId,
    },
    Member {
        target: ExprId,
        name: Symbol,
    },
    New {
        type_id: TypeId,
        args: Vec<ExprId>,
        dims: Vec<ExprId>,
    },
    Cast {
        type_id: TypeId,
        value: ExprId,
    },
    SizeofType(TypeId),
    SizeofExpr(ExprId),
    InitList(Vec<ExprId>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SwitchCase {
    /// `None` is `default:`.
    pub label: Option<ExprId>,
    pub stmts: Vec<StmtId>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ForInit {
    Expr(ExprId),
    Decl(VarDecl),
}

#[derive(Clone, Debug, PartialEq)]
pub enum StmtKind {
    Error,
    Empty,
    Expr(ExprId),
    Decl(VarDecl),
    Block(Vec<StmtId>),
    If {
        condition: ExprId,
        then_branch: StmtId,
        else_branch: Option<StmtId>,
    },
    Switch {
        value: ExprId,
        cases: Vec<SwitchCase>,
    },
    For {
        init: Option<ForInit>,
        condition: Option<ExprId>,
        step: Option<ExprId>,
        body: StmtId,
    },
    While {
        condition: ExprId,
        body: StmtId,
    },
    DoWhile {
        body: StmtId,
        condition: ExprId,
    },
    Break,
    Continue,
    Return(Option<ExprId>),
    Delete(ExprId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyntaxTree {
    pub items: Vec<Item>,
    pub properties: Vec<Property>,
    pub exprs: Vec<Expr>,
    pub stmts: Vec<Stmt>,
    pub types: Vec<TypeExpr>,
}

impl SyntaxTree {
    pub fn expr(&self, id: ExprId) -> Option<&Expr> {
        self.exprs.get(id.0 as usize)
    }

    pub fn stmt(&self, id: StmtId) -> Option<&Stmt> {
        self.stmts.get(id.0 as usize)
    }

    pub fn type_expr(&self, id: TypeId) -> Option<&TypeExpr> {
        self.types.get(id.0 as usize)
    }
}
