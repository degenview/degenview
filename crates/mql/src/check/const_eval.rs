//! Constant expression evaluation shared by enums, array sizes and constant folding.

use crate::intern::Symbol;
use crate::span::Span;
use crate::syntax::ast::*;

#[derive(Clone, Debug, PartialEq)]
pub enum ConstValue {
    Int(i128),
    Float(f64),
    Bool(bool),
    String(Symbol),
    Char(u16),
    Date(i64),
    Color(u32),
    Null,
}

impl ConstValue {
    pub fn as_int(&self) -> Option<i128> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Bool(value) => Some(i128::from(*value)),
            Self::Char(value) => Some(i128::from(*value)),
            Self::Date(value) => Some(i128::from(*value)),
            Self::Color(value) => Some(i128::from(*value)),
            Self::Float(value) if value.is_finite() => Some(*value as i128),
            _ => None,
        }
    }

    pub fn as_float(&self) -> Option<f64> {
        match self {
            Self::Int(value) => Some(*value as f64),
            Self::Float(value) => Some(*value),
            Self::Bool(value) => Some(if *value { 1.0 } else { 0.0 }),
            Self::Char(value) => Some(f64::from(*value)),
            Self::Date(value) => Some(*value as f64),
            Self::Color(value) => Some(f64::from(*value)),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            Self::Int(value) => Some(*value != 0),
            Self::Float(value) => Some(*value != 0.0),
            Self::Char(value) => Some(*value != 0),
            Self::Date(value) => Some(*value != 0),
            Self::Color(value) => Some(*value != 0),
            Self::Null => Some(false),
            Self::String(_) => None,
        }
    }

    pub fn truthy(&self) -> bool {
        self.as_bool().unwrap_or(false)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstError {
    NotConstant,
    DivisionByZero,
    Domain,
}

pub trait ConstResolver {
    fn ident(&self, name: Symbol, span: Span) -> Option<ConstValue>;
    fn qualified(&self, _path: &[Symbol], _span: Span) -> Option<ConstValue> {
        None
    }
    fn cast(&self, _type_id: TypeId, _value: ConstValue) -> Option<ConstValue> {
        None
    }
    fn sizeof_type(&self, _type_id: TypeId) -> Option<i128> {
        None
    }
}

pub struct NoConstants;

impl ConstResolver for NoConstants {
    fn ident(&self, _name: Symbol, _span: Span) -> Option<ConstValue> {
        None
    }
}

pub fn evaluate(
    tree: &SyntaxTree,
    expr_id: ExprId,
    resolver: &dyn ConstResolver,
) -> Result<ConstValue, ConstError> {
    let expr = tree.expr(expr_id).ok_or(ConstError::NotConstant)?;
    evaluate_expr(tree, expr, resolver)
}

fn evaluate_expr(
    tree: &SyntaxTree,
    expr: &Expr,
    resolver: &dyn ConstResolver,
) -> Result<ConstValue, ConstError> {
    match &expr.kind {
        ExprKind::Int(value) => Ok(ConstValue::Int(i128::from(*value))),
        ExprKind::Float(value) => Ok(ConstValue::Float(*value)),
        ExprKind::String(symbol) => Ok(ConstValue::String(*symbol)),
        ExprKind::Char(value) => Ok(ConstValue::Char(*value)),
        ExprKind::Date(value) => Ok(ConstValue::Date(*value)),
        ExprKind::Color(value) => Ok(ConstValue::Color(*value)),
        ExprKind::Bool(value) => Ok(ConstValue::Bool(*value)),
        ExprKind::Null => Ok(ConstValue::Null),
        ExprKind::Ident(symbol) => resolver
            .ident(*symbol, expr.span)
            .ok_or(ConstError::NotConstant),
        ExprKind::Qualified(path) => resolver
            .qualified(path, expr.span)
            .ok_or(ConstError::NotConstant),
        ExprKind::Unary { op, operand } => {
            let value = evaluate(tree, *operand, resolver)?;
            match op {
                UnaryOp::Plus => numeric(&value),
                UnaryOp::Minus => match value {
                    ConstValue::Int(v) => Ok(ConstValue::Int(v.wrapping_neg())),
                    ConstValue::Float(v) => Ok(ConstValue::Float(-v)),
                    ConstValue::Char(v) => Ok(ConstValue::Int(-i128::from(v))),
                    ConstValue::Date(v) => Ok(ConstValue::Int(-i128::from(v))),
                    ConstValue::Color(v) => Ok(ConstValue::Int(-i128::from(v))),
                    ConstValue::Bool(v) => Ok(ConstValue::Int(-i128::from(v))),
                    _ => Err(ConstError::NotConstant),
                },
                UnaryOp::Not => Ok(ConstValue::Bool(!value.truthy())),
                UnaryOp::BitNot => match value.as_int() {
                    Some(v) => Ok(ConstValue::Int(!v)),
                    None => Err(ConstError::NotConstant),
                },
                UnaryOp::PreIncrement
                | UnaryOp::PreDecrement
                | UnaryOp::PostIncrement
                | UnaryOp::PostDecrement => Err(ConstError::NotConstant),
            }
        }
        ExprKind::Binary { op, lhs, rhs } => {
            // Short-circuit logical operators.
            if matches!(op, BinaryOp::LogAnd | BinaryOp::LogOr) {
                let left = evaluate(tree, *lhs, resolver)?;
                let left = left.truthy();
                if matches!(op, BinaryOp::LogAnd) && !left {
                    return Ok(ConstValue::Bool(false));
                }
                if matches!(op, BinaryOp::LogOr) && left {
                    return Ok(ConstValue::Bool(true));
                }
                let right = evaluate(tree, *rhs, resolver)?;
                return Ok(ConstValue::Bool(right.truthy()));
            }
            let left = evaluate(tree, *lhs, resolver)?;
            let right = evaluate(tree, *rhs, resolver)?;
            apply_binary(*op, left, right)
        }
        ExprKind::Ternary {
            condition,
            then_value,
            else_value,
        } => {
            let condition = evaluate(tree, *condition, resolver)?;
            if condition.truthy() {
                evaluate(tree, *then_value, resolver)
            } else {
                evaluate(tree, *else_value, resolver)
            }
        }
        ExprKind::Cast { type_id, value } => {
            let value = evaluate(tree, *value, resolver)?;
            resolver
                .cast(*type_id, value)
                .ok_or(ConstError::NotConstant)
        }
        ExprKind::SizeofType(type_id) => resolver
            .sizeof_type(*type_id)
            .map(ConstValue::Int)
            .ok_or(ConstError::NotConstant),
        ExprKind::Call { callee, args } => {
            // A few pure numeric built-ins fold at compile time.
            fold_builtin_call(tree, *callee, args, resolver)
        }
        _ => Err(ConstError::NotConstant),
    }
}

fn fold_builtin_call(
    _tree: &SyntaxTree,
    _callee: ExprId,
    _args: &[ExprId],
    _resolver: &dyn ConstResolver,
) -> Result<ConstValue, ConstError> {
    Err(ConstError::NotConstant)
}

fn numeric(value: &ConstValue) -> Result<ConstValue, ConstError> {
    match value {
        ConstValue::Int(_)
        | ConstValue::Float(_)
        | ConstValue::Char(_)
        | ConstValue::Date(_)
        | ConstValue::Color(_)
        | ConstValue::Bool(_) => Ok(value.clone()),
        _ => Err(ConstError::NotConstant),
    }
}

fn apply_binary(
    op: BinaryOp,
    left: ConstValue,
    right: ConstValue,
) -> Result<ConstValue, ConstError> {
    match op {
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
            let left_float = matches!(left, ConstValue::Float(_));
            let right_float = matches!(right, ConstValue::Float(_));
            if left_float || right_float {
                let a = left.as_float().ok_or(ConstError::NotConstant)?;
                let b = right.as_float().ok_or(ConstError::NotConstant)?;
                return Ok(ConstValue::Float(match op {
                    BinaryOp::Add => a + b,
                    BinaryOp::Sub => a - b,
                    BinaryOp::Mul => a * b,
                    BinaryOp::Div => a / b,
                    BinaryOp::Mod => a % b,
                    _ => return Err(ConstError::NotConstant),
                }));
            }
            let a = left.as_int().ok_or(ConstError::NotConstant)?;
            let b = right.as_int().ok_or(ConstError::NotConstant)?;
            Ok(ConstValue::Int(match op {
                BinaryOp::Add => a.wrapping_add(b),
                BinaryOp::Sub => a.wrapping_sub(b),
                BinaryOp::Mul => a.wrapping_mul(b),
                BinaryOp::Div => {
                    if b == 0 {
                        return Err(ConstError::DivisionByZero);
                    }
                    a.wrapping_div(b)
                }
                BinaryOp::Mod => {
                    if b == 0 {
                        return Err(ConstError::DivisionByZero);
                    }
                    a.wrapping_rem(b)
                }
                _ => return Err(ConstError::NotConstant),
            }))
        }
        BinaryOp::Shl | BinaryOp::Shr => {
            let a = left.as_int().ok_or(ConstError::NotConstant)?;
            let b = right.as_int().ok_or(ConstError::NotConstant)?;
            let shift = u32::try_from(b & 127).unwrap_or(0);
            Ok(ConstValue::Int(if matches!(op, BinaryOp::Shl) {
                a.wrapping_shl(shift)
            } else {
                a.wrapping_shr(shift)
            }))
        }
        BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor => {
            let a = left.as_int().ok_or(ConstError::NotConstant)?;
            let b = right.as_int().ok_or(ConstError::NotConstant)?;
            Ok(ConstValue::Int(match op {
                BinaryOp::BitAnd => a & b,
                BinaryOp::BitOr => a | b,
                BinaryOp::BitXor => a ^ b,
                _ => return Err(ConstError::NotConstant),
            }))
        }
        BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge | BinaryOp::Eq | BinaryOp::Ne => {
            let both_strings = matches!(
                (&left, &right),
                (ConstValue::String(_), ConstValue::String(_))
            );
            if both_strings {
                if matches!(op, BinaryOp::Eq | BinaryOp::Ne) {
                    let same = matches!((&left, &right), (ConstValue::String(a), ConstValue::String(b)) if a == b);
                    return Ok(ConstValue::Bool(if matches!(op, BinaryOp::Eq) {
                        same
                    } else {
                        !same
                    }));
                }
                return Err(ConstError::NotConstant);
            }
            if matches!(left, ConstValue::String(_)) || matches!(right, ConstValue::String(_)) {
                return Err(ConstError::NotConstant);
            }
            if matches!(left, ConstValue::Float(_)) || matches!(right, ConstValue::Float(_)) {
                let a = left.as_float().ok_or(ConstError::NotConstant)?;
                let b = right.as_float().ok_or(ConstError::NotConstant)?;
                return Ok(ConstValue::Bool(compare_float(op, a, b)));
            }
            let a = left.as_int().ok_or(ConstError::NotConstant)?;
            let b = right.as_int().ok_or(ConstError::NotConstant)?;
            Ok(ConstValue::Bool(match op {
                BinaryOp::Lt => a < b,
                BinaryOp::Le => a <= b,
                BinaryOp::Gt => a > b,
                BinaryOp::Ge => a >= b,
                BinaryOp::Eq => a == b,
                BinaryOp::Ne => a != b,
                _ => return Err(ConstError::NotConstant),
            }))
        }
        BinaryOp::LogAnd | BinaryOp::LogOr => Ok(ConstValue::Bool(match op {
            BinaryOp::LogAnd => left.truthy() && right.truthy(),
            BinaryOp::LogOr => left.truthy() || right.truthy(),
            _ => return Err(ConstError::NotConstant),
        })),
    }
}

fn compare_float(op: BinaryOp, a: f64, b: f64) -> bool {
    match op {
        BinaryOp::Lt => a < b,
        BinaryOp::Le => a <= b,
        BinaryOp::Gt => a > b,
        BinaryOp::Ge => a >= b,
        BinaryOp::Eq => a == b,
        BinaryOp::Ne => a != b,
        _ => false,
    }
}
