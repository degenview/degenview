//! Types and conversion rules of the checked program.

use std::fmt;

use crate::intern::{Interner, Symbol};
use crate::syntax::ast::Primitive;

pub type TypeDefId = u32;
pub type FunctionId = u32;
pub type GlobalId = u32;
pub type LocalId = u32;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum BuiltinStruct {
    MqlRates,
    MqlTick,
    MqlDateTime,
}

impl BuiltinStruct {
    pub fn name(self) -> &'static str {
        match self {
            Self::MqlRates => "MqlRates",
            Self::MqlTick => "MqlTick",
            Self::MqlDateTime => "MqlDateTime",
        }
    }

    pub fn field_type(self, name: &str) -> Option<Type> {
        Some(match (self, name) {
            (Self::MqlRates, "time") => Type::Datetime,
            (Self::MqlRates, "open" | "high" | "low" | "close") => Type::Double,
            (Self::MqlRates, "tick_volume" | "real_volume") => Type::Long,
            (Self::MqlRates, "spread") => Type::Int,
            (Self::MqlTick, "time") => Type::Datetime,
            (Self::MqlTick, "bid" | "ask" | "last") => Type::Double,
            (Self::MqlTick, "volume") => Type::Ulong,
            (Self::MqlTick, "time_msc") => Type::Long,
            (Self::MqlTick, "flags") => Type::Uint,
            (Self::MqlTick, "volume_real") => Type::Double,
            (
                Self::MqlDateTime,
                "year" | "mon" | "day" | "hour" | "min" | "sec" | "day_of_week" | "day_of_year",
            ) => Type::Int,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    /// Error or unresolved: compatible with everything to stop cascades.
    Error,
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
    Enum(TypeDefId),
    /// A user struct or class (objects are references in MQL5).
    Struct(TypeDefId),
    Array(Box<Type>),
    FunctionPointer {
        ret: Box<Type>,
        params: Vec<Type>,
        variadic: bool,
    },
    BuiltinStruct(BuiltinStruct),
    Null,
    /// A template parameter has no fixed type until instantiation; used while checking a template
    /// body so valid generic code is not rejected.
    Template(Symbol),
}

impl Type {
    pub fn from_primitive(primitive: Primitive) -> Self {
        match primitive {
            Primitive::Void => Self::Void,
            Primitive::Bool => Self::Bool,
            Primitive::Char => Self::Char,
            Primitive::Uchar => Self::Uchar,
            Primitive::Short => Self::Short,
            Primitive::Ushort => Self::Ushort,
            Primitive::Int => Self::Int,
            Primitive::Uint => Self::Uint,
            Primitive::Long => Self::Long,
            Primitive::Ulong => Self::Ulong,
            Primitive::Float => Self::Float,
            Primitive::Double => Self::Double,
            Primitive::String => Self::String,
            Primitive::Datetime => Self::Datetime,
            Primitive::Color => Self::Color,
        }
    }

    pub fn array(self, dimensions: usize) -> Self {
        (0..dimensions).fold(self, |inner, _| Type::Array(Box::new(inner)))
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error)
    }

    pub fn is_template(&self) -> bool {
        matches!(self, Self::Template(_))
    }

    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            Self::Bool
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
                | Self::Datetime
                | Self::Color
                | Self::Enum(_)
        )
    }

    pub fn is_integer(&self) -> bool {
        matches!(
            self,
            Self::Bool
                | Self::Char
                | Self::Uchar
                | Self::Short
                | Self::Ushort
                | Self::Int
                | Self::Uint
                | Self::Long
                | Self::Ulong
                | Self::Datetime
                | Self::Color
                | Self::Enum(_)
        )
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Self::Float | Self::Double)
    }

    pub fn is_void(&self) -> bool {
        matches!(self, Self::Void)
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    pub fn array_depth(&self) -> usize {
        let mut depth = 0;
        let mut current = self;
        while let Self::Array(inner) = current {
            depth += 1;
            current = inner;
        }
        depth
    }

    pub fn element_type(&self) -> Option<&Type> {
        match self {
            Self::Array(inner) => Some(inner),
            _ => None,
        }
    }

    pub fn is_truthy_compatible(&self) -> bool {
        matches!(self, Self::Error | Self::Template(_))
            || self.is_numeric()
            || matches!(
                self,
                Self::Struct(_) | Self::FunctionPointer { .. } | Self::Null | Self::String
            )
    }

    /// Implicit conversion (assignment, argument passing, return).
    pub fn assignable_from(&self, from: &Type, table: &dyn TypeRelations) -> bool {
        if matches!(self, Self::Error | Self::Template(_))
            || matches!(from, Self::Error | Self::Template(_))
        {
            return true;
        }
        if self == from {
            return true;
        }
        match (from, self) {
            (Self::Null, Self::Struct(_) | Self::FunctionPointer { .. } | Self::String) => true,
            (_, Self::Template(_)) | (Self::Template(_), _) => true,
            (Self::Array(a), Self::Array(b)) => a.assignable_from(b, table),
            (Self::Struct(from_id), Self::Struct(to_id)) => table.is_derived_from(*from_id, *to_id),
            (
                Self::FunctionPointer {
                    ret: r1,
                    params: p1,
                    variadic: v1,
                },
                Self::FunctionPointer {
                    ret: r2,
                    params: p2,
                    variadic: v2,
                },
            ) => {
                v1 == v2
                    && r1.assignable_from(r2, table)
                    && p1.len() == p2.len()
                    && p1
                        .iter()
                        .zip(p2.iter())
                        .all(|(to, from)| to.assignable_from(from, table))
            }
            // Numeric-like values convert implicitly in MQL5 (possible loss of precision is a
            // warning there, not an error).
            (from, to) if from.is_numeric() && to.is_numeric() => true,
            // MQL5 converts strings and numbers implicitly with warning 93/94 (measured on
            // MetaEditor 5.0.0.6416: `Helper("text")` and `int f(){return "text";}` compile).
            (from, to)
                if (matches!(from, Self::String) && to.is_numeric())
                    || (from.is_numeric() && matches!(to, Self::String)) =>
            {
                true
            }
            _ => false,
        }
    }

    pub fn castable_to(&self, target: &Type, table: &dyn TypeRelations) -> bool {
        if matches!(self, Self::Error | Self::Template(_))
            || matches!(target, Self::Error | Self::Template(_))
        {
            return true;
        }
        if target.assignable_from(self, table) || self.assignable_from(target, table) {
            return true;
        }
        if matches!(target, Self::Void) {
            return true;
        }
        if self.is_numeric() && target.is_numeric() {
            return true;
        }
        if matches!(self, Self::Struct(_) | Self::Null) && matches!(target, Self::Struct(_)) {
            return true;
        }
        if matches!(self, Self::String) || matches!(target, Self::String) {
            return false;
        }
        matches!(self, Self::FunctionPointer { .. })
            && matches!(target, Self::FunctionPointer { .. })
    }

    pub fn numeric_result(lhs: &Type, rhs: &Type, table: &dyn TypeRelations) -> Type {
        if lhs.is_error() || rhs.is_error() {
            return Type::Error;
        }
        if lhs.is_template() {
            return lhs.clone();
        }
        if rhs.is_template() {
            return rhs.clone();
        }
        if matches!(lhs, Type::Double) || matches!(rhs, Type::Double) {
            return Type::Double;
        }
        if matches!(lhs, Type::Float) || matches!(rhs, Type::Float) {
            return Type::Float;
        }
        if matches!(lhs, Type::String) || matches!(rhs, Type::String) {
            return Type::String;
        }
        let _ = table;
        // Preserve the wider integer-like type, with enum/color/datetime widening toward int.
        let rank = |ty: &Type| match ty {
            Type::Bool => 0,
            Type::Char => 1,
            Type::Uchar => 2,
            Type::Short => 3,
            Type::Ushort => 4,
            Type::Int => 5,
            Type::Uint => 6,
            Type::Long => 7,
            Type::Ulong => 8,
            Type::Datetime => 9,
            Type::Color => 10,
            Type::Enum(_) => 11,
            _ => 0,
        };
        let l_rank = rank(lhs);
        let r_rank = rank(rhs);
        let winner = if l_rank >= r_rank { lhs } else { rhs };
        match winner {
            Type::Bool => Type::Int,
            Type::Char | Type::Uchar | Type::Short | Type::Ushort | Type::Int | Type::Uint => {
                Type::Int
            }
            Type::Long | Type::Ulong | Type::Datetime | Type::Color | Type::Enum(_) => Type::Long,
            other => other.clone(),
        }
    }

    pub fn display(&self, interner: &Interner, names: &dyn Fn(TypeDefId) -> String) -> String {
        match self {
            Type::Error => "<error>".to_owned(),
            Type::Void => "void".to_owned(),
            Type::Bool => "bool".to_owned(),
            Type::Char => "char".to_owned(),
            Type::Uchar => "uchar".to_owned(),
            Type::Short => "short".to_owned(),
            Type::Ushort => "ushort".to_owned(),
            Type::Int => "int".to_owned(),
            Type::Uint => "uint".to_owned(),
            Type::Long => "long".to_owned(),
            Type::Ulong => "ulong".to_owned(),
            Type::Float => "float".to_owned(),
            Type::Double => "double".to_owned(),
            Type::String => "string".to_owned(),
            Type::Datetime => "datetime".to_owned(),
            Type::Color => "color".to_owned(),
            Type::Enum(id) => names(*id),
            Type::Struct(id) => names(*id),
            Type::Array(inner) => format!("{}[]", inner.display(interner, names)),
            Type::FunctionPointer {
                ret,
                params,
                variadic,
            } => {
                let args: Vec<String> = params
                    .iter()
                    .map(|param| param.display(interner, names))
                    .collect();
                let tail = if *variadic { ", ..." } else { "" };
                format!(
                    "{}({}{})",
                    ret.display(interner, names),
                    args.join(", "),
                    tail
                )
            }
            Type::BuiltinStruct(builtin) => builtin.name().to_owned(),
            Type::Null => "NULL".to_owned(),
            Type::Template(symbol) => interner.resolve(*symbol).to_owned(),
        }
    }
}

impl fmt::Display for BuiltinStruct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Read-only view of type relationships used by conversions.
pub trait TypeRelations {
    fn is_derived_from(&self, child: TypeDefId, parent: TypeDefId) -> bool;
}
