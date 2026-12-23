//! Runtime values, arrays, object instances and lvalue resolution.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::check::types::{FunctionId, Type, TypeDefId};
use crate::intern::Symbol;

#[derive(Clone, Debug)]
pub struct ArrayValue {
    pub elements: Vec<Value>,
    pub as_series: bool,
    pub dynamic: bool,
    pub is_buffer: bool,
    pub default_element: Box<Value>,
}

#[derive(Clone, Debug)]
pub struct ObjectInstance {
    pub class_id: TypeDefId,
    pub fields: Vec<Value>,
    pub alive: bool,
}

#[derive(Clone, Debug)]
pub enum Value {
    Void,
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    String(String),
    Color(u32),
    Datetime(i64),
    Array(ArrayValue),
    Struct(TypeDefId, Vec<Value>),
    Object(Rc<RefCell<ObjectInstance>>),
    Function(FunctionId),
}

#[derive(Clone, Debug)]
pub enum LValue {
    Slot(Rc<RefCell<Value>>),
    ObjectField(Rc<RefCell<ObjectInstance>>, usize),
    StructField(Box<LValue>, usize),
    Index(Box<LValue>, usize),
}

impl Value {
    /// Creates a static-allocated array value (an array with a known/fixed size).
    pub fn array(elements: Vec<Value>) -> Self {
        Self::array_with_default(elements, false, Value::Int(0))
    }

    /// Creates a dynamic array value (`T name[]` without an initializer).
    pub fn dynamic_array(elements: Vec<Value>) -> Self {
        Self::array_with_default(elements, true, Value::Int(0))
    }

    pub fn array_with_default(elements: Vec<Value>, dynamic: bool, default_element: Value) -> Self {
        Self::Array(ArrayValue {
            elements,
            as_series: false,
            dynamic,
            is_buffer: false,
            default_element: Box::new(default_element),
        })
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            Self::Int(value) => Some(*value != 0),
            Self::Uint(value) => Some(*value != 0),
            Self::Float(value) => Some(*value != 0.0),
            Self::Color(value) => Some(*value != 0),
            Self::Datetime(value) => Some(*value != 0),
            Self::String(text) => Some(parse_number_prefix(text).is_some_and(|v| v != 0.0)),
            Self::Function(_) | Self::Object(_) => Some(true),
            Self::Null | Self::Void => Some(false),
            _ => None,
        }
    }

    pub fn truthy(&self) -> bool {
        self.as_bool().unwrap_or(false)
    }

    pub fn as_i128(&self) -> Option<i128> {
        match self {
            Self::Int(value) => Some(i128::from(*value)),
            Self::Uint(value) => Some(i128::from(*value)),
            Self::Bool(value) => Some(i128::from(*value)),
            Self::Color(value) => Some(i128::from(*value)),
            Self::Datetime(value) => Some(i128::from(*value)),
            Self::Float(value) if value.is_finite() => Some(*value as i128),
            Self::String(text) => parse_i128_prefix(text),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        self.as_i128()
            .and_then(|value| i64::try_from(value).ok())
            .or_else(|| self.as_f64().map(|value| value as i64))
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(value) => Some(*value as f64),
            Self::Uint(value) => Some(*value as f64),
            Self::Bool(value) => Some(if *value { 1.0 } else { 0.0 }),
            Self::Float(value) => Some(*value),
            Self::Color(value) => Some(f64::from(*value)),
            Self::Datetime(value) => Some(*value as f64),
            Self::String(text) => parse_number_prefix(text),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null | Self::Void)
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Void => "void",
            Self::Null => "null",
            Self::Bool(_) => "bool",
            Self::Int(_) => "integer",
            Self::Uint(_) => "unsigned",
            Self::Float(_) => "double",
            Self::String(_) => "string",
            Self::Color(_) => "color",
            Self::Datetime(_) => "datetime",
            Self::Array(_) => "array",
            Self::Struct(_, _) => "struct",
            Self::Object(_) => "object",
            Self::Function(_) => "function pointer",
        }
    }
}

pub fn default_value(
    ty: &Type,
    fields: &HashMap<TypeDefId, Vec<(Symbol, Type)>>,
    depth: usize,
) -> Value {
    if depth > 32 {
        return Value::Null;
    }
    match ty {
        Type::Void => Value::Void,
        Type::Bool => Value::Bool(false),
        Type::Char
        | Type::Uchar
        | Type::Short
        | Type::Ushort
        | Type::Int
        | Type::Long
        | Type::Datetime => Value::Int(0),
        Type::Uint | Type::Ulong => Value::Uint(0),
        Type::Float | Type::Double => Value::Float(0.0),
        Type::String => Value::String(String::new()),
        Type::Color => Value::Color(0),
        Type::Enum(_) => Value::Int(0),
        Type::Array(element) => Value::array_with_default(
            Vec::new(),
            true,
            default_value(element, fields, depth.saturating_add(1)),
        ),
        Type::Struct(id) => {
            if let Some(class_fields) = fields.get(id) {
                let values = class_fields
                    .iter()
                    .map(|(_, field_ty)| default_value(field_ty, fields, depth.saturating_add(1)))
                    .collect();
                // A class type in a variable is a reference (NULL until `new`); a plain struct is a
                // value. Both share Type::Struct; callers replace class defaults with NULL via
                // `is_class` where needed. Here a struct with fields is by value.
                Value::Struct(*id, values)
            } else {
                Value::Null
            }
        }
        Type::BuiltinStruct(builtin) => {
            let fields = match builtin {
                crate::check::types::BuiltinStruct::MqlRates => vec![
                    Value::Datetime(0),
                    Value::Float(0.0),
                    Value::Float(0.0),
                    Value::Float(0.0),
                    Value::Float(0.0),
                    Value::Int(0),
                    Value::Int(0),
                    Value::Int(0),
                ],
                crate::check::types::BuiltinStruct::MqlTick => vec![
                    Value::Datetime(0),
                    Value::Float(0.0),
                    Value::Float(0.0),
                    Value::Float(0.0),
                    Value::Uint(0),
                    Value::Int(0),
                    Value::Uint(0),
                    Value::Float(0.0),
                ],
                crate::check::types::BuiltinStruct::MqlDateTime => {
                    vec![Value::Int(0); 8]
                }
            };
            Value::Struct(0, fields)
        }
        Type::FunctionPointer { .. } | Type::Null | Type::Error | Type::Template(_) => Value::Null,
    }
}

pub fn fit_signed(value: i128, bits: u32) -> i64 {
    let bits = bits.min(64);
    let mask: u128 = if bits >= 64 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    };
    let low = (value as u128) & mask;
    if bits < 64 && (low & (1u128 << (bits - 1))) != 0 {
        ((low | !mask) as u64) as i64
    } else {
        low as i64
    }
}

pub fn fit_unsigned(value: i128, bits: u32) -> u64 {
    let bits = bits.min(64);
    let mask = if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    (value as u64) & mask
}

pub fn coerce(value: Value, target: &Type) -> Result<Value, String> {
    match target {
        Type::Error | Type::Template(_) => Ok(value),
        Type::Void => Ok(Value::Void),
        Type::Bool => {
            let result = value
                .as_bool()
                .ok_or_else(|| format!("cannot convert {} to bool", value.type_name()))?;
            Ok(Value::Bool(result))
        }
        Type::Char => coerce_signed(&value, 8),
        Type::Short => coerce_signed(&value, 16),
        Type::Int | Type::Enum(_) => coerce_signed(&value, 32),
        Type::Long | Type::Datetime => {
            let result = value
                .as_i64()
                .ok_or_else(|| format!("cannot convert {} to integer", value.type_name()))?;
            if matches!(target, Type::Datetime) {
                Ok(Value::Datetime(result))
            } else {
                Ok(Value::Int(result))
            }
        }
        Type::Uchar => coerce_unsigned(&value, 8),
        Type::Ushort => coerce_unsigned(&value, 16),
        Type::Uint => coerce_unsigned(&value, 32),
        Type::Ulong => coerce_unsigned(&value, 64),
        Type::Float => {
            let float = value
                .as_f64()
                .ok_or_else(|| format!("cannot convert {} to float", value.type_name()))?;
            Ok(Value::Float(f64::from(float as f32)))
        }
        Type::Double => {
            let float = value
                .as_f64()
                .ok_or_else(|| format!("cannot convert {} to double", value.type_name()))?;
            Ok(Value::Float(float))
        }
        Type::String => Ok(Value::String(match value {
            Value::String(text) => text,
            Value::Void | Value::Null => String::new(),
            Value::Bool(flag) => {
                if flag {
                    "true".to_owned()
                } else {
                    "false".to_owned()
                }
            }
            Value::Int(number) => number.to_string(),
            Value::Uint(number) => number.to_string(),
            Value::Float(number) => format_double_default(number),
            Value::Color(color) => crate::colors::color_to_string(color, true),
            Value::Datetime(time) => time.to_string(),
            other => return Err(format!("cannot convert {} to string", other.type_name())),
        })),
        Type::Color => {
            let number = value
                .as_i128()
                .ok_or_else(|| "cannot convert value to color".to_owned())?;
            Ok(Value::Color((number as u64 & 0xFFFF_FFFF) as u32))
        }
        Type::Array(element) => match value {
            Value::Array(mut array) => {
                // Arrays are usually dynamically built; leave element values as they are unless
                // a concrete element target requires coercion of a compatibly typed array.
                if matches!(**element, Type::Error) {
                    return Ok(Value::Array(array));
                }
                let _ = &mut array;
                Ok(Value::Array(array))
            }
            Value::Null => Ok(Value::dynamic_array(Vec::new())),
            other => Err(format!("cannot convert {} to an array", other.type_name())),
        },
        Type::Struct(target_id) => match value {
            Value::Object(object) => Ok(Value::Object(object)),
            Value::Null => Ok(Value::Null),
            Value::Struct(id, fields) => {
                if id == *target_id || id == 0 {
                    Ok(Value::Struct(*target_id, fields))
                } else {
                    Err("cannot convert between different struct types".to_owned())
                }
            }
            other => Err(format!(
                "cannot convert {} to a struct/class",
                other.type_name()
            )),
        },
        Type::FunctionPointer { .. } => match value {
            Value::Function(id) => Ok(Value::Function(id)),
            Value::Null => Ok(Value::Null),
            other => Err(format!(
                "cannot convert {} to a function pointer",
                other.type_name()
            )),
        },
        Type::Null => Ok(Value::Null),
        Type::BuiltinStruct(_) => match value {
            Value::Struct(_, fields) => Ok(Value::Struct(0, fields)),
            other => Err(format!(
                "cannot convert {} to a built-in struct",
                other.type_name()
            )),
        },
    }
}

fn coerce_signed(value: &Value, bits: u32) -> Result<Value, String> {
    let int = match value {
        Value::Float(number) => *number as i128,
        other => other
            .as_i128()
            .ok_or_else(|| format!("cannot convert {} to integer", other.type_name()))?,
    };
    Ok(Value::Int(fit_signed(int, bits)))
}

fn coerce_unsigned(value: &Value, bits: u32) -> Result<Value, String> {
    let int = match value {
        Value::Float(number) => *number as i128,
        other => other
            .as_i128()
            .ok_or_else(|| format!("cannot convert {} to unsigned integer", other.type_name()))?,
    };
    Ok(Value::Uint(fit_unsigned(int, bits)))
}

/// Parses a leading numeric prefix like MT5's string-to-double conversion: optional whitespace
/// and sign, decimal/scientific digits, `0x` hexadecimal integers, or `nan`/`inf` words. Trailing
/// text after the parsed prefix is ignored.
pub fn parse_number_prefix(text: &str) -> Option<f64> {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut index = 0usize;
    let mut negative = false;
    if let Some(first) = bytes.first() {
        if *first == b'+' {
            index = 1;
        } else if *first == b'-' {
            negative = true;
            index = 1;
        }
    }
    let rest = trimmed.get(index..)?;
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("nan") {
        let value = f64::NAN;
        return Some(if negative { -value } else { value });
    }
    if lower.starts_with("inf") {
        let value = f64::INFINITY;
        return Some(if negative { -value } else { value });
    }
    if lower.starts_with("0x") {
        let hex = rest.get(2..)?;
        let mut value = 0.0f64;
        let mut digits = 0usize;
        for ch in hex.chars() {
            let Some(digit) = ch.to_digit(16) else {
                break;
            };
            value = value * 16.0 + f64::from(digit);
            digits += 1;
        }
        if digits == 0 {
            return Some(0.0);
        }
        return Some(if negative { -value } else { value });
    }
    let bytes = rest.as_bytes();
    let mut end = 0usize;
    let mut digits = 0usize;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
        digits += 1;
    }
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    let exponent_start = end;
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        end += 1;
        if matches!(bytes.get(end), Some(b'+' | b'-')) {
            end += 1;
        }
        let digit_start = end;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        if end == digit_start {
            end = exponent_start;
        }
    }
    let mut number = rest.get(..end)?.parse::<f64>().ok()?;
    if negative {
        number = -number;
    }
    Some(number)
}

/// Parses a leading signed decimal integer (with optional whitespace), saturating at the signed
/// 64-bit range like MT5 `StringToInteger`. Returns `None` when there are no digits.
pub fn parse_i64_prefix_saturating(text: &str) -> Option<i64> {
    let trimmed = text.trim_start();
    let bytes = trimmed.as_bytes();
    let mut index = 0usize;
    let mut negative = false;
    if let Some(first) = bytes.first() {
        if *first == b'+' {
            index = 1;
        } else if *first == b'-' {
            negative = true;
            index = 1;
        }
    }
    let mut digits = 0usize;
    let mut magnitude: u128 = 0;
    const MAX: u128 = i64::MAX as u128;
    const MIN_MAG: u128 = (i64::MAX as u128) + 1;
    let limit = if negative { MIN_MAG } else { MAX };
    while let Some(byte) = bytes.get(index) {
        if !byte.is_ascii_digit() {
            break;
        }
        digits += 1;
        let digit = u128::from(byte - b'0');
        magnitude = magnitude
            .saturating_mul(10)
            .saturating_add(digit)
            .min(limit);
        index += 1;
    }
    if digits == 0 {
        return None;
    }
    let signed = if negative {
        if magnitude >= MIN_MAG {
            i64::MIN
        } else {
            -(magnitude as i64)
        }
    } else {
        magnitude as i64
    };
    Some(signed)
}

/// Legacy helper for values that are parsed into a wide integer (implicit string conversions).
pub fn parse_i128_prefix(text: &str) -> Option<i128> {
    parse_i64_prefix_saturating(text).map(i128::from)
}

/// Default double formatting used by `Print`, `Alert`, `Comment`, `PrintFormat("%s")` and implicit
/// double-to-string conversion, matching the measured MT5 representation:
/// fixed notation for decimal exponents in `[-6, 16]`, scientific otherwise, with a compact
/// fixed fallback for small values that fit in nine decimal places; integer-valued doubles keep
/// `.0`; NaN keeps its sign (`-nan`/`nan`).
pub fn format_double_default(value: f64) -> String {
    if value.is_nan() {
        return if value.is_sign_negative() {
            "-nan".to_owned()
        } else {
            "nan".to_owned()
        };
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        };
    }
    let negative = value.is_sign_negative();
    let magnitude = value.abs();
    let scientific = if magnitude == 0.0 {
        false
    } else if magnitude >= 1e17 {
        true
    } else if magnitude < 1e-6 {
        let fixed = format!("{magnitude}");
        fixed
            .split_once('.')
            .map_or(0, |(_, fraction)| fraction.len())
            > 9
    } else {
        false
    };
    if scientific {
        let mut out = scientific_short(magnitude);
        if negative {
            out.insert(0, '-');
        }
        out
    } else {
        let mut out = format!("{magnitude}");
        if !out.contains('.') {
            out.push_str(".0");
        }
        if negative {
            out.insert(0, '-');
        }
        out
    }
}

fn scientific_short(magnitude: f64) -> String {
    let raw = format!("{magnitude:e}");
    patch_exponent(&raw)
}

pub(crate) fn patch_exponent(text: &str) -> String {
    let Some(index) = text.find(['e', 'E']) else {
        return text.to_owned();
    };
    let (mantissa, exponent_part) = text.split_at(index);
    let letter = if text[index..].starts_with('E') {
        'E'
    } else {
        'e'
    };
    let exponent = exponent_part
        .get(1..)
        .and_then(|digits| digits.parse::<i32>().ok())
        .unwrap_or(0);
    let sign = if exponent < 0 { '-' } else { '+' };
    let digits = exponent.unsigned_abs().to_string();
    let padded = if digits.len() < 2 {
        format!("0{digits}")
    } else {
        digits
    };
    format!("{mantissa}{letter}{sign}{padded}")
}

/// True when the exact binary value is a tie at `digits` decimal places (so rounding away from
/// zero differs from ties-to-even).
fn exact_decimal_tie(value: f64, digits: i32) -> bool {
    let bits = value.abs().to_bits();
    let exponent_bits = ((bits >> 52) & 0x7FF) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    if exponent_bits == 0 {
        if fraction == 0 {
            return false;
        }
        let trailing = fraction.trailing_zeros() as i32;
        let k = -1074 + trailing;
        k == -(digits + 1)
    } else {
        let mantissa = fraction | (1u64 << 52);
        let trailing = mantissa.trailing_zeros() as i32;
        let k = (exponent_bits - 1023 - 52) + trailing;
        k == -(digits + 1)
    }
}

fn add_one_decimal_digits(digits: &str) -> String {
    let mut bytes = digits.as_bytes().to_vec();
    let mut index = bytes.len();
    let mut carry = true;
    while index > 0 && carry {
        index -= 1;
        if let Some(byte) = bytes.get_mut(index) {
            if *byte == b'9' {
                *byte = b'0';
            } else {
                *byte += 1;
                carry = false;
            }
        }
    }
    if carry {
        bytes.insert(0, b'1');
    }
    String::from_utf8(bytes).unwrap_or_default()
}

fn fixed_half_away(value: f64, digits: usize) -> String {
    let magnitude = value.abs();
    let out = if exact_decimal_tie(magnitude, digits as i32) {
        let floor_text = format!("{:.*}", digits + 1, magnitude);
        let compact: String = floor_text.chars().filter(|ch| *ch != '.').collect();
        let prefix = compact.get(..compact.len().saturating_sub(1)).unwrap_or("");
        let incremented = add_one_decimal_digits(prefix);
        if digits == 0 {
            incremented
        } else {
            let split = incremented.len().saturating_sub(digits);
            let (whole, fraction) = incremented.split_at(split.min(incremented.len()));
            if fraction.is_empty() {
                format!("{whole}.{}", "0".repeat(digits))
            } else {
                format!("{whole}.{fraction}")
            }
        }
    } else {
        format!("{:.*}", digits, magnitude)
    };
    if value.is_sign_negative() {
        format!("-{out}")
    } else {
        out
    }
}

/// `DoubleToString`: non-negative `digits` gives a fixed representation (clamped to 16 decimals)
/// with ties rounded away from zero; negative `digits` gives scientific notation with at most 16
/// mantissa decimals (ties to even, as measured) and a signed, zero-padded exponent.
pub fn double_to_string(value: f64, digits: i32) -> String {
    if !value.is_finite() {
        return format_double_default(value);
    }
    if digits >= 0 {
        let places = digits.min(16) as usize;
        fixed_half_away(value, places)
    } else {
        let precision = digits.saturating_neg().min(16) as usize;
        let raw = format!("{:.*e}", precision, value);
        patch_exponent(&raw)
    }
}

/// `NormalizeDouble`: rounds the decimal value to `digits` places, ties away from zero, with the
/// small tolerance MT5 uses in the scaled domain (`FLT_EPSILON`). Negative digits leave the value
/// unchanged; zero results drop the sign.
pub fn normalize_double(value: f64, digits: i32) -> f64 {
    if !value.is_finite() || digits < 0 {
        return value;
    }
    let places = digits.min(15);
    let scale = 10f64.powi(places);
    if scale == 0.0 || !scale.is_finite() {
        return value;
    }
    let scaled = value.abs() * scale;
    if !scaled.is_finite() {
        return value;
    }
    let rounded = (scaled + 0.5 + f64::from(f32::EPSILON)).floor() / scale;
    if rounded == 0.0 {
        0.0
    } else if value.is_sign_negative() {
        -rounded
    } else {
        rounded
    }
}

/// Days from 1970-01-01 for a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month, day)
}

pub fn builtin_struct_field_index(
    builtin: crate::check::types::BuiltinStruct,
    name: &str,
) -> Option<usize> {
    use crate::check::types::BuiltinStruct;
    Some(match (builtin, name) {
        (BuiltinStruct::MqlRates, "time") => 0,
        (BuiltinStruct::MqlRates, "open") => 1,
        (BuiltinStruct::MqlRates, "high") => 2,
        (BuiltinStruct::MqlRates, "low") => 3,
        (BuiltinStruct::MqlRates, "close") => 4,
        (BuiltinStruct::MqlRates, "tick_volume") => 5,
        (BuiltinStruct::MqlRates, "real_volume") => 6,
        (BuiltinStruct::MqlRates, "spread") => 7,
        (BuiltinStruct::MqlTick, "time") => 0,
        (BuiltinStruct::MqlTick, "bid") => 1,
        (BuiltinStruct::MqlTick, "ask") => 2,
        (BuiltinStruct::MqlTick, "last") => 3,
        (BuiltinStruct::MqlTick, "volume") => 4,
        (BuiltinStruct::MqlTick, "time_msc") => 5,
        (BuiltinStruct::MqlTick, "flags") => 6,
        (BuiltinStruct::MqlTick, "volume_real") => 7,
        (BuiltinStruct::MqlDateTime, "year") => 0,
        (BuiltinStruct::MqlDateTime, "mon") => 1,
        (BuiltinStruct::MqlDateTime, "day") => 2,
        (BuiltinStruct::MqlDateTime, "hour") => 3,
        (BuiltinStruct::MqlDateTime, "min") => 4,
        (BuiltinStruct::MqlDateTime, "sec") => 5,
        (BuiltinStruct::MqlDateTime, "day_of_week") => 6,
        (BuiltinStruct::MqlDateTime, "day_of_year") => 7,
        _ => return None,
    })
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Void, Self::Void) | (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Uint(a), Self::Uint(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => a.to_bits() == b.to_bits(),
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Color(a), Self::Color(b)) => a == b,
            (Self::Datetime(a), Self::Datetime(b)) => a == b,
            (Self::Function(a), Self::Function(b)) => a == b,
            (Self::Array(a), Self::Array(b)) => {
                a.as_series == b.as_series && a.elements == b.elements
            }
            (Self::Struct(id_a, fields_a), Self::Struct(id_b, fields_b)) => {
                id_a == id_b && fields_a == fields_b
            }
            (Self::Object(a), Self::Object(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}
