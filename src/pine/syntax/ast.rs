//! Pine Script abstract syntax tree: the node types `Parser` produces and the type
//! checker / runtime / editor consume. Mirrors `Pine/Language/AST/*.swift`.

use crate::pine::{SourceRange, ValueType};

/// A literal written in source. Runtime-only kinds (tuples, object handles) are not literals.
#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Color(u32),
    Na,
}

/// The family of builtins that evaluates a call, so that the interpreter can go straight to it
/// instead of asking each family in turn (`call_binding`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Scalar,
    Collection,
    Math,
    Strings,
    TaTable,
    TaExtra,
    /// The `ta.*` functions and `fixnan` that the session evaluates inline (`call_binding::INLINE`).
    TaInline,
    Drawings,
    Visuals,
    Strategy,
    /// `strategy.closedtrades.<property>(n)` and `strategy.opentrades.<property>(n)`.
    StrategyTrade,
    Alert,
    /// `indicator()`, `strategy()`, `library()` and the `input` functions.
    Input,
    /// A method of the variable at the call's head (`levels.push(x)`), which no builtin answers.
    Receiver,
}

/// What a call of a builtin function's name that is not (only) the builtin's may run.
#[derive(Clone, Debug, PartialEq)]
pub struct Overload {
    /// The declarations the type checker found the call can mean, each by the source offset where
    /// it starts: the ones above the call, in the program that holds it.
    pub declarations: Vec<usize>,
    /// Whether the builtin takes the call when the values fit none of them.
    pub or_builtin: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expression {
    Literal(Literal, SourceRange),
    Identifier(String, SourceRange),
    Unary {
        op: UnaryOperator,
        operand: Box<Expression>,
        range: SourceRange,
    },
    Binary {
        lhs: Box<Expression>,
        op: BinaryOperator,
        rhs: Box<Expression>,
        range: SourceRange,
    },
    Ternary {
        condition: Box<Expression>,
        when_true: Box<Expression>,
        when_false: Box<Expression>,
        range: SourceRange,
    },
    /// `site` numbers each call in source order; it keys per-call-site runtime state. `route` is
    /// set when the session is built, for a call nothing the script declares can capture. `target`
    /// is set then too, for a call the type checker resolved to one of the script's functions or
    /// methods (its position among the top-level functions): the session runs that function without
    /// looking the name up. For a dotted name (`levels.top()`) the part before the last dot is the
    /// receiver. `overload` is set on a call that a function of a builtin's name takes
    /// (`check::builtin_overloads`).
    Call {
        name: String,
        arguments: Vec<Argument>,
        /// What a constructor was given in `<…>`: the key and value of `map.new<K, V>()`, the
        /// element of `matrix.new<T>()`.
        type_arguments: Option<Box<[TypeRef]>>,
        site: usize,
        range: SourceRange,
        route: Option<Route>,
        target: Option<usize>,
        overload: Option<Box<Overload>>,
    },
    History {
        base: Box<Expression>,
        offset: Box<Expression>,
        range: SourceRange,
    },
    Tuple(Vec<Expression>, SourceRange),
    /// `array.get(a, i).field`: a field read from something that is not a plain variable path.
    Member {
        base: Box<Expression>,
        name: String,
        range: SourceRange,
    },
    /// A method called on something that is not a plain variable path.
    MethodCall {
        receiver: Box<Expression>,
        name: String,
        arguments: Vec<Argument>,
        site: usize,
        range: SourceRange,
        /// As for `Call`.
        target: Option<usize>,
    },
    /// `x = if …` / `x = switch …`: a block statement used for its value.
    Statement(Box<Statement>, SourceRange),
}

impl Expression {
    pub fn range(&self) -> SourceRange {
        match self {
            Self::Literal(_, range)
            | Self::Identifier(_, range)
            | Self::Unary { range, .. }
            | Self::Binary { range, .. }
            | Self::Ternary { range, .. }
            | Self::Call { range, .. }
            | Self::History { range, .. }
            | Self::Tuple(_, range)
            | Self::Member { range, .. }
            | Self::MethodCall { range, .. }
            | Self::Statement(_, range) => *range,
        }
    }
}

/// What a structure or a function gives where its last line gives nothing. Pine v6 has no `na`
/// bool, so a bool one gives `false`; the type checker says which these are. Kept small: every
/// block statement carries one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Blank {
    /// `na`.
    #[default]
    Na,
    /// A bool: `false`.
    False,
    /// A tuple of `len` elements; bit `i` of `bools` says element `i` is a bool.
    Tuple { bools: u32, len: u8 },
    /// The last line is a name the checker cannot type (an untyped parameter, or what is made of
    /// one): where nothing is given, the name's value at run time says whether it is a bool. Bit
    /// `i` of `params` says the name is parameter `i` of the function.
    Dynamic { params: u32 },
}

impl Blank {
    /// Of a tuple whose elements are bools where `bools` says; `na` when none is. Elements past
    /// the 32nd are not marked.
    pub fn tuple(bools: impl Iterator<Item = bool>) -> Self {
        let (mut mask, mut len) = (0u32, 0u8);
        for bool in bools {
            if bool && len < 32 {
                mask |= 1 << len;
            }
            len = len.saturating_add(1);
        }
        if mask == 0 {
            Self::Na
        } else {
            Self::Tuple { bools: mask, len }
        }
    }

    /// Whether element `index` of a tuple is a bool.
    pub fn is_bool_at(self, index: usize) -> bool {
        matches!(self, Self::Tuple { bools, .. } if index < 32 && bools & (1 << index) != 0)
    }

    /// What holds of a structure when one of its blocks gives `self` and another `other`: a bool
    /// from either makes it a bool.
    pub fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Na, other) => other,
            (Self::Dynamic { params }, Self::Dynamic { params: more }) => Self::Dynamic {
                params: params | more,
            },
            (Self::Dynamic { .. }, Self::Na) => self,
            (Self::Dynamic { .. }, other) => other,
            (
                Self::Tuple { bools, len },
                Self::Tuple {
                    bools: more,
                    len: longer,
                },
            ) => Self::Tuple {
                bools: bools | more,
                len: len.max(longer),
            },
            (kept, _) => kept,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Statement {
    Declaration {
        name: String,
        annotation: TypeAnnotation,
        /// The annotation with its element, key/value and user-type names, as written; None when
        /// the declaration has no type keyword. `annotation` only keeps the flat kind.
        type_ref: Option<TypeRef>,
        mode: DeclarationMode,
        value: Expression,
        range: SourceRange,
    },
    Assignment {
        name: String,
        op: AssignmentOperator,
        value: Expression,
        range: SourceRange,
    },
    /// `zone.top := value`, `box.zone.count += 1`: assignment to a field of a user-defined type.
    FieldAssignment {
        /// The whole path as one dotted `Identifier`: names and fields only.
        target: Expression,
        op: AssignmentOperator,
        value: Expression,
        range: SourceRange,
    },
    Expression(Expression),
    Conditional {
        condition: Expression,
        when_true: Vec<Statement>,
        when_false: Vec<Statement>,
        /// `when_false` is the chained `else if`, not an `else` block that holds an `if`.
        else_if: bool,
        range: SourceRange,
        blank: Blank,
    },
    /// `for i = from to end [by step]`
    ForRange {
        variable: String,
        from: Expression,
        to: Expression,
        step: Option<Expression>,
        body: Vec<Statement>,
        range: SourceRange,
        blank: Blank,
    },
    /// `for value in array`, `for [index, value] in array` or `for [key, value] in map`.
    ForIn {
        index: Option<String>,
        value: String,
        collection: Expression,
        body: Vec<Statement>,
        range: SourceRange,
        blank: Blank,
    },
    WhileLoop {
        condition: Expression,
        body: Vec<Statement>,
        range: SourceRange,
        blank: Blank,
    },
    /// `once [condition]`: runs its block the first time the condition holds on a closed bar and
    /// never again; without a condition it runs on the first bar.
    Once {
        condition: Option<Expression>,
        body: Vec<Statement>,
        range: SourceRange,
    },
    /// `switch subject` compares each arm's condition to the subject; `switch` without a
    /// subject takes the first arm whose condition is true.
    Switch {
        subject: Option<Expression>,
        arms: Vec<SwitchArm>,
        range: SourceRange,
        blank: Blank,
    },
    /// `[a, b] = expression`
    TupleDeclaration {
        names: Vec<String>,
        value: Expression,
        range: SourceRange,
    },
    LoopControl(LoopControl, SourceRange),
    /// `type Name` and its indented field lines.
    TypeDeclaration {
        name: String,
        fields: Vec<TypeField>,
        range: SourceRange,
    },
    /// `enum Name` and its indented member lines.
    EnumDeclaration {
        name: String,
        members: Vec<EnumMember>,
        range: SourceRange,
    },
    /// User-defined function or method. The body's last statement is the return value.
    Function {
        name: String,
        kind: FunctionKind,
        parameters: Vec<Parameter>,
        body: Vec<Statement>,
        range: SourceRange,
        blank: Blank,
    },
}

/// Starts the name of a declaration the session adds to its own copy of the program
/// (`call_binding::hoist`). No script can write it, and nothing that shows names, stops at
/// statements or times them (the debugger, the profiler) includes such a declaration.
pub const SYNTHETIC: char = '\u{1}';

impl Statement {
    /// Whether the session added this statement: it is not in the script's text.
    pub fn is_synthetic(&self) -> bool {
        matches!(self, Self::Declaration { name, .. } if name.starts_with(SYNTHETIC))
    }

    /// Where the checker's [`Blank`] goes; None for a statement that is never used for a value.
    pub fn blank_mut(&mut self) -> Option<&mut Blank> {
        match self {
            Self::Conditional { blank, .. }
            | Self::ForRange { blank, .. }
            | Self::ForIn { blank, .. }
            | Self::WhileLoop { blank, .. }
            | Self::Switch { blank, .. }
            | Self::Function { blank, .. } => Some(blank),
            _ => None,
        }
    }

    /// Whether this is a `for`, `for … in` or `while` loop.
    pub fn is_loop(&self) -> bool {
        matches!(
            self,
            Self::ForRange { .. } | Self::ForIn { .. } | Self::WhileLoop { .. }
        )
    }

    /// See [`Blank`].
    pub fn blank(&self) -> Blank {
        match self {
            Self::Conditional { blank, .. }
            | Self::ForRange { blank, .. }
            | Self::ForIn { blank, .. }
            | Self::WhileLoop { blank, .. }
            | Self::Switch { blank, .. }
            | Self::Function { blank, .. } => *blank,
            _ => Blank::Na,
        }
    }

    /// Where the statement starts, as the parser ranged it. Ranges are start-anchored: a
    /// declaration is ranged at its name, a block statement at its keyword, an expression
    /// statement at its first token.
    pub fn range(&self) -> SourceRange {
        match self {
            Self::Declaration { range, .. }
            | Self::Assignment { range, .. }
            | Self::FieldAssignment { range, .. }
            | Self::Conditional { range, .. }
            | Self::ForRange { range, .. }
            | Self::ForIn { range, .. }
            | Self::WhileLoop { range, .. }
            | Self::Once { range, .. }
            | Self::Switch { range, .. }
            | Self::TupleDeclaration { range, .. }
            | Self::TypeDeclaration { range, .. }
            | Self::EnumDeclaration { range, .. }
            | Self::Function { range, .. }
            | Self::LoopControl(_, range) => *range,
            Self::Expression(expression) => expression.range(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnaryOperator {
    Negate,
    Plus,
    Not,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BinaryOperator {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    Power,
}

impl BinaryOperator {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Or => "or",
            Self::And => "and",
            Self::Equal => "==",
            Self::NotEqual => "!=",
            Self::Less => "<",
            Self::LessEqual => "<=",
            Self::Greater => ">",
            Self::GreaterEqual => ">=",
            Self::Add => "+",
            Self::Subtract => "-",
            Self::Multiply => "*",
            Self::Divide => "/",
            Self::Modulo => "%",
            Self::Power => "**",
        }
    }

    pub fn is_comparison(self) -> bool {
        matches!(
            self,
            Self::Equal
                | Self::NotEqual
                | Self::Less
                | Self::LessEqual
                | Self::Greater
                | Self::GreaterEqual
        )
    }

    /// Pratt-parser binding powers. `power` is right-associative.
    pub fn binding_power(self) -> (u8, u8) {
        match self {
            Self::Or => (10, 11),
            Self::And => (20, 21),
            Self::Equal | Self::NotEqual => (30, 31),
            Self::Less | Self::LessEqual | Self::Greater | Self::GreaterEqual => (40, 41),
            Self::Add | Self::Subtract => (50, 51),
            Self::Multiply | Self::Divide | Self::Modulo => (60, 61),
            Self::Power => (70, 70),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssignmentOperator {
    /// `:=`
    Reassign,
    /// `+=`, `-=`, `*=`, `/=`
    Compound(BinaryOperator),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DeclarationMode {
    #[default]
    Ordinary,
    Variable,
    Intrabar,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoopControl {
    Break,
    Continue,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Qualifier {
    Constant,
    Input,
    Simple,
    Series,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TypeAnnotation {
    pub kind: Option<ValueType>,
    pub qualifier: Option<Qualifier>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Argument {
    pub name: Option<String>,
    pub value: Expression,
    /// Where the `name =` label sits, for diagnostics about the argument itself.
    pub name_range: Option<SourceRange>,
}

/// How many bars back a history offset reaches. TradingView drops the fraction, toward zero:
/// `close[1.9]` is `close[1]`, `close[-0.5]` is `close`. The cast saturates, and an offset that far
/// back reaches no bar. The one rule for the runtime and for what reads offsets before a run.
pub fn history_bars(offset: f64) -> i64 {
    offset.trunc() as i64
}

impl Literal {
    /// The [`history_bars`] of a number written as an offset.
    pub fn history_bars(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Float(n) if n.is_finite() => Some(history_bars(*n)),
            _ => None,
        }
    }
}

/// What a `Statement::Function` was declared with: `name(…) =>` or `method name(…) =>`. A method is
/// the same callable with its first parameter as the receiver of `receiver.name(…)`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FunctionKind {
    Function,
    Method,
}

/// A type as a parameter was annotated with it: `float`, `array<float>`, `map<string, Zone>`,
/// `Zone`, `lib.Zone`, `chart.point`.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeRef {
    pub kind: ValueType,
    /// The script-defined type, enum, library type or `chart.point` when `kind` is `Object`.
    pub name: Option<String>,
    /// The element type of an array or matrix, the key and value types of a map.
    pub arguments: Vec<TypeRef>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    /// The name the call labels the argument with (`f(length = 3)`) and the editor shows.
    pub name: String,
    /// The variable the parameter is in the function's body. `name` until the session renames the
    /// declarations that share a name (`syntax::rename`).
    pub slot: String,
    /// None when the parameter has no type keyword (`double(x) => …`).
    pub type_ref: Option<TypeRef>,
    /// `const`, `input`, `simple` or `series` as written; None when the parameter has no qualifier.
    pub qualifier: Option<Qualifier>,
    pub default_value: Option<Expression>,
}

/// The names declared with `method` at the top level of `statements`.
pub fn method_names(statements: &[Statement]) -> std::collections::HashSet<String> {
    statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Function {
                name,
                kind: FunctionKind::Method,
                ..
            } => Some(name.clone()),
            _ => None,
        })
        .collect()
}

impl Parameter {
    pub fn kind(&self) -> Option<ValueType> {
        self.type_ref.as_ref().map(|reference| reference.kind)
    }

    pub fn type_name(&self) -> Option<&str> {
        self.type_ref.as_ref()?.name.as_deref()
    }
}

/// One `switch` arm; a nil condition is the default (`=> value`) arm.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitchArm {
    pub condition: Option<Expression>,
    pub body: Vec<Statement>,
}

/// One field of a script-defined `type`: `[type] name [= default]`.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeField {
    pub name: String,
    pub type_ref: Option<TypeRef>,
    pub default_value: Option<Expression>,
    /// Declared `varip`: the field keeps its value across the ticks of a realtime bar, where the
    /// object's other fields roll back.
    pub persistent: bool,
    /// The field's name in the source.
    pub range: SourceRange,
}

impl TypeField {}

/// One member of a script-defined `enum`: `name [= "title"]`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnumMember {
    pub name: String,
    pub title: String,
    /// The member's name in the source.
    pub range: SourceRange,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_binding_power_precedence() {
        assert!(
            BinaryOperator::Power.binding_power().0 > BinaryOperator::Multiply.binding_power().0
        );
        assert!(BinaryOperator::Multiply.binding_power().0 > BinaryOperator::Add.binding_power().0);
        assert!(BinaryOperator::Add.binding_power().0 > BinaryOperator::Equal.binding_power().0);
        assert!(BinaryOperator::Equal.binding_power().0 > BinaryOperator::And.binding_power().0);
        assert!(BinaryOperator::And.binding_power().0 > BinaryOperator::Or.binding_power().0);
        // Power is right-associative.
        assert_eq!(BinaryOperator::Power.binding_power(), (70, 70));
    }

    #[test]
    fn expression_range_is_preserved() {
        let range = SourceRange::ZERO;
        let expr = Expression::Identifier("x".to_owned(), range);
        assert_eq!(expr.range(), range);
    }
}
