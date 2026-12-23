//! Built-in functions implemented by the stage 3 runtime.

use super::chart::{
    ChartObject, object_property_name, object_property_supported, object_type_name,
    object_type_supported,
};
use super::host::{Bar, Host};
use super::indicator::{BufferBinding, IndicatorHandle};
use super::interpreter::{CallArg, Interpreter, RuntimeOutput, runtime_error};
use super::value::*;
use crate::diagnostic::{Code, Diagnostic};
use crate::lower::{BuiltinId, StringMethodId};
use crate::runtime::value::patch_exponent;
use crate::span::Span;
use crate::{ParseOptions, parse};

pub(crate) fn ref_args(id: BuiltinId) -> &'static [usize] {
    match id {
        BuiltinId::ArrayResize
        | BuiltinId::ArraySetAsSeries
        | BuiltinId::ArrayInitialize
        | BuiltinId::ArrayFill
        | BuiltinId::ArraySort
        | BuiltinId::ArrayInsert
        | BuiltinId::ArrayRemove
        | BuiltinId::ArrayReverse
        | BuiltinId::ArraySwap
        | BuiltinId::ArrayFree => &[0],
        BuiltinId::ArrayCopy => &[0],
        BuiltinId::StringReplace
        | BuiltinId::StringSetCharacter
        | BuiltinId::StringFill
        | BuiltinId::StringReserve
        | BuiltinId::StringInit
        | BuiltinId::StringTrimLeft
        | BuiltinId::StringTrimRight
        | BuiltinId::StringToLower
        | BuiltinId::StringToUpper => &[0],
        BuiltinId::StringSplit => &[2],
        BuiltinId::StringToCharArray | BuiltinId::StringToShortArray | BuiltinId::TimeToStruct => {
            &[1]
        }
        BuiltinId::CharArrayToString | BuiltinId::ShortArrayToString => &[],
        BuiltinId::ColorToPRGB => &[1, 2, 3],
        BuiltinId::SetIndexBuffer => &[1],
        BuiltinId::SymbolInfoTick => &[1],
        BuiltinId::CopyRates
        | BuiltinId::CopyTime
        | BuiltinId::CopyOpen
        | BuiltinId::CopyHigh
        | BuiltinId::CopyLow
        | BuiltinId::CopyClose
        | BuiltinId::CopyTickVolume
        | BuiltinId::CopyRealVolume
        | BuiltinId::CopySpread
        | BuiltinId::CopyBuffer => &[4],
        _ => &[],
    }
}

fn invalid(span: Span, message: impl Into<String>) -> Diagnostic {
    runtime_error(Code::RuntimeInvalidArguments, span, message)
}

fn value_at(args: &[CallArg], index: usize, span: Span) -> Result<&Value, Diagnostic> {
    args.get(index)
        .map(|arg| &arg.value)
        .ok_or_else(|| invalid(span, format!("missing argument {}", index + 1)))
}

fn value_mut(args: &mut [CallArg], index: usize, span: Span) -> Result<&mut Value, Diagnostic> {
    args.get_mut(index)
        .map(|arg| &mut arg.value)
        .ok_or_else(|| invalid(span, format!("missing argument {}", index + 1)))
}

fn number(args: &[CallArg], index: usize, span: Span) -> Result<f64, Diagnostic> {
    value_at(args, index, span)?
        .as_f64()
        .ok_or_else(|| invalid(span, format!("argument {} must be numeric", index + 1)))
}

fn integer(args: &[CallArg], index: usize, span: Span) -> Result<i64, Diagnostic> {
    value_at(args, index, span)?
        .as_i64()
        .ok_or_else(|| invalid(span, format!("argument {} must be an integer", index + 1)))
}

fn optional_integer(
    args: &[CallArg],
    index: usize,
    default: i64,
    span: Span,
) -> Result<i64, Diagnostic> {
    if index < args.len() {
        integer(args, index, span)
    } else {
        Ok(default)
    }
}

fn string(args: &[CallArg], index: usize, span: Span) -> Result<String, Diagnostic> {
    match value_at(args, index, span)? {
        Value::String(text) => Ok(text.clone()),
        Value::Null | Value::Void => Ok(String::new()),
        other => Ok(other.as_text().unwrap_or("").to_owned()),
    }
}

fn array_mut(
    args: &mut [CallArg],
    index: usize,
    span: Span,
) -> Result<&mut ArrayValue, Diagnostic> {
    match args.get_mut(index).map(|arg| &mut arg.value) {
        Some(Value::Array(array)) => Ok(array),
        _ => Err(invalid(
            span,
            format!("argument {} must be an array", index + 1),
        )),
    }
}

fn array_ref(args: &[CallArg], index: usize, span: Span) -> Result<&ArrayValue, Diagnostic> {
    match value_at(args, index, span)? {
        Value::Array(array) => Ok(array),
        _ => Err(invalid(
            span,
            format!("argument {} must be an array", index + 1),
        )),
    }
}

fn set_array_value(target: &mut Value, elements: Vec<Value>) {
    let (dynamic, as_series, is_buffer, default_element) = match target {
        Value::Array(array) => (
            array.dynamic,
            array.as_series,
            array.is_buffer,
            (*array.default_element).clone(),
        ),
        _ => (true, false, false, Value::String(String::new())),
    };
    *target = Value::Array(ArrayValue {
        elements,
        as_series,
        dynamic,
        is_buffer,
        default_element: Box::new(default_element),
    });
}

fn set_series_array(target: &mut Value, elements: Vec<Value>, default: Value) {
    let (dynamic, as_series, is_buffer) = match target {
        Value::Array(array) => (array.dynamic, array.as_series, array.is_buffer),
        _ => (true, false, false),
    };
    *target = Value::Array(ArrayValue {
        elements,
        as_series,
        dynamic,
        is_buffer,
        default_element: Box::new(default),
    });
}

fn set_text(target: &mut Value, text: String) {
    *target = Value::String(text);
}

fn color_component(text: &str) -> i64 {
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
    let rest = trimmed.get(index..).unwrap_or("");
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("0x") {
        let mut value: u64 = 0;
        let mut digits = 0usize;
        for ch in rest.get(2..).unwrap_or("").chars() {
            let Some(digit) = ch.to_digit(16) else { break };
            value = value.saturating_mul(16).saturating_add(u64::from(digit));
            digits += 1;
        }
        if digits == 0 {
            return 0;
        }
        return if negative {
            -(value as i64)
        } else {
            value as i64
        };
    }
    let mut value: u64 = 0;
    let mut digits = 0usize;
    for ch in rest.chars() {
        let Some(digit) = ch.to_digit(10) else { break };
        value = value.saturating_mul(10).saturating_add(u64::from(digit));
        digits += 1;
    }
    if digits == 0 {
        return 0;
    }
    if negative {
        -(value as i64)
    } else {
        value as i64
    }
}

pub(crate) fn invoke(
    interp: &mut Interpreter<'_>,
    id: BuiltinId,
    args: &mut [CallArg],
    span: Span,
) -> Result<Value, Diagnostic> {
    use BuiltinId::*;
    match id {
        // ------------------------------------------------------------------ math
        MathAbs => Ok(Value::Float(number(args, 0, span)?.abs())),
        MathArccos => Ok(Value::Float(number(args, 0, span)?.acos())),
        MathArcsin => Ok(Value::Float(number(args, 0, span)?.asin())),
        MathArctan => Ok(Value::Float(number(args, 0, span)?.atan())),
        MathCeil => Ok(Value::Float(number(args, 0, span)?.ceil())),
        MathCos => Ok(Value::Float(number(args, 0, span)?.cos())),
        MathExp => Ok(Value::Float(number(args, 0, span)?.exp())),
        MathFloor => Ok(Value::Float(number(args, 0, span)?.floor())),
        MathLog => Ok(Value::Float(number(args, 0, span)?.ln())),
        MathLog10 => Ok(Value::Float(number(args, 0, span)?.log10())),
        MathMax => Ok(Value::Float(
            number(args, 0, span)?.max(number(args, 1, span)?),
        )),
        MathMin => Ok(Value::Float(
            number(args, 0, span)?.min(number(args, 1, span)?),
        )),
        MathMod => {
            let a = number(args, 0, span)?;
            let b = number(args, 1, span)?;
            Ok(Value::Float(if b == 0.0 { f64::NAN } else { a % b }))
        }
        MathPow => Ok(Value::Float(
            number(args, 0, span)?.powf(number(args, 1, span)?),
        )),
        MathRand => Ok(Value::Int((interp.next_random() % 32768) as i64)),
        MathRound => Ok(Value::Float(number(args, 0, span)?.round())),
        MathSin => Ok(Value::Float(number(args, 0, span)?.sin())),
        MathSqrt => {
            let value = number(args, 0, span)?;
            Ok(Value::Float(if value < 0.0 {
                -f64::NAN
            } else {
                value.sqrt()
            }))
        }
        MathSrand => {
            let seed = integer(args, 0, span)?;
            interp.set_random_seed(seed as u64);
            Ok(Value::Void)
        }
        MathTan => Ok(Value::Float(number(args, 0, span)?.tan())),
        MathIsValidNumber => Ok(Value::Bool(number(args, 0, span)?.is_finite())),

        // ------------------------------------------------------------------ strings
        StringLen => Ok(Value::Int(string(args, 0, span)?.chars().count() as i64)),
        StringSubstr => {
            let text = string(args, 0, span)?;
            let start = integer(args, 1, span)?;
            let length = optional_integer(args, 2, -1, span)?;
            let chars: Vec<char> = text.chars().collect();
            if start < 0 || start as usize >= chars.len() {
                return Ok(Value::String(String::new()));
            }
            let start_index = start as usize;
            let end = if length < 0 {
                chars.len()
            } else {
                start_index.saturating_add(length as usize).min(chars.len())
            };
            let result: String = chars.get(start_index..end).unwrap_or(&[]).iter().collect();
            Ok(Value::String(result))
        }
        StringFind => {
            let text = string(args, 0, span)?;
            let needle = string(args, 1, span)?;
            let start = optional_integer(args, 2, 0, span)?.max(0) as usize;
            let text_chars: Vec<char> = text.chars().collect();
            let needle_chars: Vec<char> = needle.chars().collect();
            if needle_chars.is_empty() {
                return Ok(Value::Int(start.min(text_chars.len()) as i64));
            }
            let mut found = -1i64;
            if start < text_chars.len() && needle_chars.len() <= text_chars.len() {
                for index in start..=text_chars.len().saturating_sub(needle_chars.len()) {
                    if text_chars
                        .get(index..index.saturating_add(needle_chars.len()))
                        .is_some_and(|slice| slice == needle_chars.as_slice())
                    {
                        found = index as i64;
                        break;
                    }
                }
            }
            Ok(Value::Int(found))
        }
        StringReplace => {
            let text = string(args, 0, span)?;
            let find = string(args, 1, span)?;
            let replacement = string(args, 2, span)?;
            if find.is_empty() {
                return Ok(Value::Int(0));
            }
            let count = text.matches(&find).count() as i64;
            let replaced = text.replace(&find, &replacement);
            *value_mut(args, 0, span)? = Value::String(replaced);
            Ok(Value::Int(count))
        }
        StringSplit => {
            let text = string(args, 0, span)?;
            let separator = separator_text(value_at(args, 1, span)?);
            let parts: Vec<Value> = if separator.is_empty() {
                text.chars()
                    .map(|ch| Value::String(ch.to_string()))
                    .collect()
            } else {
                text.split(&separator)
                    .map(|part| Value::String(part.to_owned()))
                    .collect()
            };
            let count = parts.len() as i64;
            if args.len() > 2 {
                set_array_value(value_mut(args, 2, span)?, parts);
            }
            Ok(Value::Int(count))
        }
        StringFormat => {
            let format = string(args, 0, span)?;
            let values: Vec<Value> = args.iter().skip(1).map(|arg| arg.value.clone()).collect();
            Ok(Value::String(format_mql(&format, &values, span)?))
        }
        StringConcatenate => {
            let mut out = String::new();
            for arg in args.iter() {
                out.push_str(&interp.value_to_string(&arg.value)?);
            }
            Ok(Value::String(out))
        }
        StringTrimLeft => {
            let text = string(args, 0, span)?;
            let trimmed = text.trim_start();
            let removed = text.chars().count().saturating_sub(trimmed.chars().count()) as i64;
            set_text(value_mut(args, 0, span)?, trimmed.to_owned());
            Ok(Value::Int(removed))
        }
        StringTrimRight => {
            let text = string(args, 0, span)?;
            let trimmed = text.trim_end();
            let removed = text.chars().count().saturating_sub(trimmed.chars().count()) as i64;
            set_text(value_mut(args, 0, span)?, trimmed.to_owned());
            Ok(Value::Int(removed))
        }
        StringToLower => {
            let text = string(args, 0, span)?;
            set_text(value_mut(args, 0, span)?, text.to_lowercase());
            Ok(Value::Bool(true))
        }
        StringToUpper => {
            let text = string(args, 0, span)?;
            set_text(value_mut(args, 0, span)?, text.to_uppercase());
            Ok(Value::Bool(true))
        }
        StringGetCharacter => {
            let text = string(args, 0, span)?;
            let index = integer(args, 1, span)?.max(0) as usize;
            let code = text.chars().nth(index).map_or(0, |ch| ch as u32);
            Ok(Value::Int(i64::from(code as u16)))
        }
        StringSetCharacter => {
            let text = string(args, 0, span)?;
            let index = integer(args, 1, span)?.max(0) as usize;
            let code = integer(args, 2, span)?.max(0) as u32;
            let mut chars: Vec<char> = text.chars().collect();
            if index < chars.len() {
                if let Some(slot) = chars.get_mut(index) {
                    *slot = char::from_u32(code).unwrap_or('\u{FFFD}');
                }
                let updated: String = chars.into_iter().collect();
                set_text(value_mut(args, 0, span)?, updated);
                Ok(Value::Int(1))
            } else {
                Ok(Value::Int(0))
            }
        }
        // MQL's StringBufferLen reports allocator capacity, which is not reproducible in this
        // engine; return 0 for literal-like strings and byte length is documented as an approximation.
        StringBufferLen => Ok(Value::Int(string(args, 0, span)?.len() as i64)),
        StringFill => {
            let text = string(args, 0, span)?;
            let ch = char::from_u32(integer(args, 1, span)?.max(0) as u32).unwrap_or('\u{FFFD}');
            let count = text.chars().count();
            if count.saturating_mul(ch.len_utf8()) > interp.limits.max_memory_bytes {
                return Ok(Value::Bool(false));
            }
            let filled: String = std::iter::repeat_n(ch, count.min(10_000_000)).collect();
            set_text(value_mut(args, 0, span)?, filled);
            Ok(Value::Bool(true))
        }
        StringReserve => Ok(Value::Bool(true)),
        StringInit => {
            let count = integer(args, 1, span)?.max(0) as usize;
            let ch = if args.len() > 2 {
                char::from_u32(integer(args, 2, span)?.max(0) as u32).unwrap_or('\u{FFFD}')
            } else {
                '\0'
            };
            if count.saturating_mul(ch.len_utf8()) > interp.limits.max_memory_bytes {
                return Ok(Value::Bool(false));
            }
            let text: String = std::iter::repeat_n(ch, count.min(10_000_000)).collect();
            set_text(value_mut(args, 0, span)?, text);
            Ok(Value::Bool(true))
        }
        StringCompare => {
            let a = string(args, 0, span)?;
            let b = string(args, 1, span)?;
            let case_sensitive = if args.len() > 2 {
                value_at(args, 2, span)?.truthy()
            } else {
                true
            };
            Ok(Value::Int(
                match compare_mql_strings(&a, &b, case_sensitive) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                },
            ))
        }

        // ------------------------------------------------------------------ conversion
        DoubleToString => {
            let value = number(args, 0, span)?;
            let digits = optional_integer(args, 1, 8, span)? as i32;
            Ok(Value::String(double_to_string(value, digits)))
        }
        NormalizeDouble => {
            let value = number(args, 0, span)?;
            let digits = optional_integer(args, 1, 0, span)? as i32;
            Ok(Value::Float(normalize_double(value, digits)))
        }
        IntegerToString => {
            let value = integer(args, 0, span)?;
            let length = optional_integer(args, 1, 0, span)?.max(0) as usize;
            let fill = if args.len() > 2 {
                char::from_u32(integer(args, 2, span)?.max(0) as u32).unwrap_or(' ')
            } else {
                ' '
            };
            let mut text = value.to_string();
            if length > text.len() {
                let padding = length.saturating_sub(text.len());
                let mut padded: String = std::iter::repeat_n(fill, padding.min(1000)).collect();
                padded.push_str(&text);
                text = padded;
            }
            Ok(Value::String(text))
        }
        StringToInteger => Ok(Value::Int(
            parse_i64_prefix_saturating(&string(args, 0, span)?).unwrap_or(0),
        )),
        StringToDouble => Ok(Value::Float(
            parse_number_prefix(&string(args, 0, span)?).unwrap_or(0.0),
        )),
        CharToString | ShortToString => {
            let code = integer(args, 0, span)?;
            let ch = char::from_u32((code as u32) & 0xFFFF).unwrap_or('\u{FFFD}');
            Ok(Value::String(ch.to_string()))
        }
        StringToCharArray | StringToShortArray => {
            let text = string(args, 0, span)?;
            let start = optional_integer(args, 2, 0, span)?.max(0) as usize;
            let count = optional_integer(args, 3, -1, span)?;
            let mut chars: Vec<Value> = text
                .chars()
                .skip(start)
                .map(|ch| Value::Int(i64::from(ch as u32)))
                .collect();
            if count >= 0 {
                chars.truncate(count as usize);
            }
            let total = chars.len() as i64;
            if args.len() > 1 {
                set_array_value(value_mut(args, 1, span)?, chars);
            }
            Ok(Value::Int(total))
        }
        CharArrayToString | ShortArrayToString => {
            let array = array_ref(args, 0, span)?;
            let start = optional_integer(args, 1, 0, span)?.max(0) as usize;
            let count = optional_integer(args, 2, -1, span)?;
            let iter = array.elements.iter().skip(start);
            let iter: Box<dyn Iterator<Item = &Value>> = if count >= 0 {
                Box::new(iter.take(count as usize))
            } else {
                Box::new(iter)
            };
            let text: String = iter
                .filter_map(|value| value.as_i64())
                .filter_map(|code| char::from_u32((code as u32) & 0xFFFF))
                .collect();
            Ok(Value::String(text))
        }
        ColorToString => {
            let color = integer(args, 0, span)? as u32;
            let named = args.len() > 1 && value_at(args, 1, span)?.truthy();
            Ok(Value::String(crate::colors::color_to_string(color, named)))
        }
        StringToColor => {
            let text = string(args, 0, span)?;
            if let Some(named) = crate::colors::color_from_name(&text) {
                return Ok(Value::Color(named));
            }
            let mut components = [0i64; 3];
            for (index, part) in text.split(',').take(3).enumerate() {
                let parsed = color_component(part);
                // The measured MT5 parser treats a negative first component by magnitude while
                // later negative components wrap through a byte conversion.
                let component = if parsed < 0 {
                    if index == 0 {
                        parsed.saturating_neg()
                    } else {
                        parsed & 0xFF
                    }
                } else {
                    parsed
                };
                if let Some(slot) = components.get_mut(index) {
                    *slot = component;
                }
            }
            let r = components.first().copied().unwrap_or(0) as u32;
            let g = components.get(1).copied().unwrap_or(0) as u32;
            let b = components.get(2).copied().unwrap_or(0) as u32;
            Ok(Value::Color(crate::colors::rgb(r, g, b)))
        }
        EnumToString => {
            let value = integer(args, 0, span)?;
            let mut found: Option<String> = None;
            for def in &interp.lowered.program.table.type_defs {
                if let crate::check::table::TypeKind::Enum(info) = &def.kind {
                    for member in &info.members {
                        if member.value == i128::from(value) {
                            found = Some(interp.interner_resolve(member.name).to_owned());
                            break;
                        }
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            Ok(Value::String(found.unwrap_or_else(|| value.to_string())))
        }
        TimeToString => {
            let time = integer(args, 0, span)?;
            let flags = optional_integer(args, 1, 3, span)?;
            Ok(Value::String(format_datetime(time, flags)))
        }
        StringToTime => {
            let text = string(args, 0, span)?;
            let now = interp.host_now_ms().div_euclid(1000);
            Ok(Value::Datetime(parse_datetime(&text, now)))
        }
        TimeToStruct => {
            let time = integer(args, 0, span)?;
            let fields = time_struct_values(time);
            if args.len() > 1 {
                *value_mut(args, 1, span)? = Value::Struct(0, fields);
            }
            Ok(Value::Bool(true))
        }
        StructToTime => {
            let fields = match value_at(args, 0, span)? {
                Value::Struct(_, fields) => fields.clone(),
                _ => return Err(invalid(span, "StructToTime expects MqlDateTime")),
            };
            let value =
                |index: usize| -> i64 { fields.get(index).and_then(Value::as_i64).unwrap_or(0) };
            let days = days_from_civil(value(0), value(1), value(2));
            let seconds = days * 86_400 + value(3) * 3600 + value(4) * 60 + value(5);
            Ok(Value::Datetime(seconds))
        }
        ColorToARGB => {
            let color = integer(args, 0, span)? as u32;
            let alpha = if args.len() > 1 && value_at(args, 1, span)?.truthy() {
                0xFFu32
            } else {
                (color >> 24) & 0xFF
            };
            let argb = (alpha << 24)
                | (((color >> 16) & 0xFF) << 16)
                | (((color >> 8) & 0xFF) << 8)
                | (color & 0xFF);
            Ok(Value::Uint(u64::from(argb)))
        }
        ColorToPRGB => {
            let color = integer(args, 0, span)? as u32;
            let r = color & 0xFF;
            let g = (color >> 8) & 0xFF;
            let b = (color >> 16) & 0xFF;
            for (offset, component) in [r, g, b].into_iter().enumerate() {
                if let Some(arg) = args.get_mut(offset + 1) {
                    arg.value = Value::Int(i64::from(component));
                }
            }
            Ok(Value::Int(1))
        }

        // ------------------------------------------------------------------ arrays
        ArrayResize => {
            let new_size = integer(args, 1, span)?;
            let array = array_mut(args, 0, span)?;
            if !array.dynamic || array.is_buffer {
                interp.set_last_error(4007);
                return Ok(Value::Int(-1));
            }
            if !(0..=10_000_000).contains(&new_size) {
                interp.set_last_error(4011);
                return Ok(Value::Int(-1));
            }
            let target = new_size as usize;
            if target.saturating_mul(std::mem::size_of::<Value>()) > interp.limits.max_memory_bytes
            {
                interp.set_last_error(4004);
                return Ok(Value::Int(-1));
            }
            if target > array.elements.len() {
                let fill = (*array.default_element).clone();
                array.elements.resize(target, fill);
            } else {
                array.elements.truncate(target);
            }
            Ok(Value::Int(new_size))
        }
        ArraySize => Ok(Value::Int(array_ref(args, 0, span)?.elements.len() as i64)),
        ArrayRange => {
            let array = array_ref(args, 0, span)?;
            let range = integer(args, 1, span)?.max(1) as usize;
            let mut current: &[Value] = &array.elements;
            for _ in 1..range {
                if let Some(Value::Array(inner)) = current.first() {
                    current = &inner.elements;
                } else {
                    return Ok(Value::Int(0));
                }
            }
            Ok(Value::Int(current.len() as i64))
        }
        ArrayGetAsSeries => Ok(Value::Bool(array_ref(args, 0, span)?.as_series)),
        ArraySetAsSeries => {
            let flag = value_at(args, 1, span)?.truthy();
            let array = array_mut(args, 0, span)?;
            if !array.dynamic {
                return Ok(Value::Bool(false));
            }
            array.as_series = flag;
            Ok(Value::Bool(true))
        }
        ArrayIsSeries => Ok(Value::Bool(array_ref(args, 0, span)?.as_series)),
        ArrayIsDynamic => Ok(Value::Bool(array_ref(args, 0, span)?.dynamic)),
        ArrayInitialize => {
            let value = value_at(args, 1, span)?.clone();
            let array = array_mut(args, 0, span)?;
            for element in &mut array.elements {
                *element = value.clone();
            }
            Ok(Value::Int(array.elements.len() as i64))
        }
        ArrayFill => {
            let start = integer(args, 1, span)?.max(0) as usize;
            let count = integer(args, 2, span)?.max(0) as usize;
            let value = value_at(args, 3, span)?.clone();
            let array = array_mut(args, 0, span)?;
            for index in start..start.saturating_add(count).min(array.elements.len()) {
                if let Some(slot) = array.elements.get_mut(index) {
                    *slot = value.clone();
                }
            }
            Ok(Value::Void)
        }
        ArrayCopy => {
            let source = array_ref(args, 1, span)?.elements.clone();
            let dst_start = optional_integer(args, 2, 0, span)?.max(0) as usize;
            let src_start = optional_integer(args, 3, 0, span)?.max(0) as usize;
            let requested = optional_integer(args, 4, -1, span)?;
            let available = source.len().saturating_sub(src_start);
            let wanted = if requested < 0 {
                available
            } else {
                (requested as usize).min(available)
            };
            let array = array_mut(args, 0, span)?;
            let destination_room = if array.dynamic {
                usize::MAX
            } else {
                array.elements.len().saturating_sub(dst_start)
            };
            let count = wanted.min(destination_room);
            let needed = dst_start.saturating_add(count);
            if array.dynamic && array.elements.len() < needed {
                let fill = (*array.default_element).clone();
                array.elements.resize(needed, fill);
            }
            for offset in 0..count {
                if let (Some(dst), Some(src)) = (
                    array.elements.get_mut(dst_start + offset),
                    source.get(src_start + offset),
                ) {
                    *dst = src.clone();
                }
            }
            Ok(Value::Int(count as i64))
        }
        ArraySort => {
            let array = array_mut(args, 0, span)?;
            array.elements.sort_by(compare_sort);
            Ok(Value::Bool(true))
        }
        ArrayBsearch => {
            let array = array_ref(args, 0, span)?;
            let needle = value_at(args, 1, span)?;
            let len = array.elements.len();
            if len == 0 {
                return Ok(Value::Int(-1));
            }
            let mut low: usize = 0;
            let mut high: isize = len as isize - 1;
            let mut best: Option<usize> = None;
            let mut last_mid = 0usize;
            while (low as isize) <= high {
                let mid = low + ((high as usize - low) / 2);
                last_mid = mid;
                let Some(element) = array.elements.get(mid) else {
                    break;
                };
                match compare_sort(element, needle) {
                    std::cmp::Ordering::Equal => {
                        best = Some(mid);
                        if mid == 0 {
                            high = -1;
                        } else {
                            high = mid as isize - 1;
                        }
                    }
                    std::cmp::Ordering::Less => {
                        low = mid + 1;
                    }
                    std::cmp::Ordering::Greater => {
                        high = mid as isize - 1;
                    }
                }
            }
            Ok(Value::Int(best.unwrap_or(last_mid) as i64))
        }
        ArrayMaximum | ArrayMinimum => {
            let array = array_ref(args, 0, span)?;
            let start = optional_integer(args, 1, 0, span)?.max(0) as usize;
            let count = optional_integer(args, 2, -1, span)?;
            let len = array.elements.len();
            if start >= len {
                return Ok(Value::Int(-1));
            }
            let end = if count < 0 {
                len
            } else {
                start.saturating_add(count as usize).min(len)
            };
            let want_max = matches!(id, ArrayMaximum);
            let mut best_index = start;
            let mut best_value = array
                .elements
                .get(start)
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            for index in start + 1..end {
                let value = array
                    .elements
                    .get(index)
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                if (want_max && value > best_value) || (!want_max && value < best_value) {
                    best_value = value;
                    best_index = index;
                }
            }
            Ok(Value::Int(best_index as i64))
        }
        ArrayInsert => {
            let position = integer(args, 1, span)?.max(0) as usize;
            let value = value_at(args, 2, span)?.clone();
            let array = array_mut(args, 0, span)?;
            if position > array.elements.len() {
                return Ok(Value::Bool(false));
            }
            array.elements.insert(position, value);
            Ok(Value::Bool(true))
        }
        ArrayRemove => {
            let position = integer(args, 1, span)?.max(0) as usize;
            let count = optional_integer(args, 2, 1, span)?.max(0) as usize;
            let array = array_mut(args, 0, span)?;
            let end = position.saturating_add(count).min(array.elements.len());
            if position >= array.elements.len() {
                return Ok(Value::Bool(false));
            }
            array.elements.drain(position..end);
            Ok(Value::Bool(true))
        }
        ArrayReverse => {
            let start = optional_integer(args, 1, 0, span)?.max(0) as usize;
            let requested = if args.len() > 2 {
                Some(optional_integer(args, 2, 0, span)?.max(0) as usize)
            } else {
                None
            };
            let array = array_mut(args, 0, span)?;
            let len = array.elements.len();
            if start < len {
                let count = requested.unwrap_or(len - start);
                let end = start.saturating_add(count).min(len);
                if let Some(slice) = array.elements.get_mut(start..end) {
                    slice.reverse();
                }
            }
            Ok(Value::Bool(true))
        }
        ArraySwap => {
            let a = integer(args, 1, span)?.max(0) as usize;
            let b = integer(args, 2, span)?.max(0) as usize;
            let array = array_mut(args, 0, span)?;
            if a < array.elements.len() && b < array.elements.len() {
                array.elements.swap(a, b);
                Ok(Value::Bool(true))
            } else {
                Ok(Value::Bool(false))
            }
        }
        ArrayFree => {
            let array = array_mut(args, 0, span)?;
            if array.dynamic {
                array.elements.clear();
            }
            Ok(Value::Void)
        }

        // ------------------------------------------------------------------ date and time
        TimeCurrent | TimeLocal | TimeGMT | TimeTradeServer => {
            Ok(Value::Datetime(interp.host_now_ms().div_euclid(1000)))
        }
        // ------------------------------------------------------------------ indicator host (stage 4)
        SetIndexBuffer => {
            let index = integer(args, 0, span)?;
            if !(0..=512).contains(&index) {
                interp.set_last_error(4006);
                return Ok(Value::Bool(false));
            }
            let declared = interp.indicator.metadata.buffer_count;
            if declared > 0 && index as usize >= declared {
                return Ok(Value::Bool(false));
            }
            let Some(lvalue) = args.get(1).and_then(|arg| arg.lvalue.clone()) else {
                return Ok(Value::Bool(false));
            };
            let is_dynamic = matches!(args.get(1).map(|arg| &arg.value), Some(Value::Array(array)) if array.dynamic);
            if !is_dynamic {
                return Ok(Value::Bool(false));
            }
            if let Some(Value::Array(array)) = args.get_mut(1).map(|arg| &mut arg.value) {
                array.as_series = false;
                array.is_buffer = true;
            }
            let kind = if args.len() > 2 {
                integer(args, 2, span)?
            } else {
                0
            };
            interp.indicator.ensure_buffer_slot(index as usize);
            if let Some(slot) = interp.indicator.buffers.get_mut(index as usize) {
                *slot = Some(BufferBinding {
                    kind: kind as i32,
                    lvalue,
                });
            }
            if interp.indicator.metadata.buffer_count <= index as usize {
                interp.indicator.metadata.buffer_count = index as usize + 1;
            }
            Ok(Value::Bool(true))
        }
        PlotIndexSetInteger => {
            let plot_index = integer(args, 0, span)?;
            let property = integer(args, 1, span)?;
            let (modifier, value) = if args.len() >= 4 {
                (Some(integer(args, 2, span)?), integer(args, 3, span)?)
            } else {
                (None, integer(args, 2, span)?)
            };
            if plot_index < 0 {
                return Ok(Value::Bool(false));
            }
            let Some(plot) = interp.indicator.metadata.plots.get_mut(plot_index as usize) else {
                return Ok(Value::Bool(false));
            };
            match property {
                0 => plot.arrow = value as i32,
                1 => plot.arrow_shift = value as i32,
                2 => plot.draw_begin = value as i32,
                3 => plot.draw_type = value as i32,
                5 => plot.show_data = value != 0,
                7 => plot.shift = value as i32,
                8 => plot.style = value as i32,
                9 => plot.width = value as i32,
                10 => plot.color_indexes = value.max(0) as usize,
                11 => {
                    let color_index = modifier.unwrap_or(0).max(0) as usize;
                    if plot.colors.len() <= color_index {
                        plot.colors.resize(color_index + 1, 0);
                    }
                    if let Some(slot) = plot.colors.get_mut(color_index) {
                        *slot = value as u32;
                    }
                }
                _ => return Ok(Value::Bool(false)),
            }
            Ok(Value::Bool(true))
        }
        PlotIndexSetDouble => {
            let plot_index = integer(args, 0, span)?;
            let property = integer(args, 1, span)?;
            let value = number(args, 2, span)?;
            if plot_index < 0 {
                return Ok(Value::Bool(false));
            }
            let Some(plot) = interp.indicator.metadata.plots.get_mut(plot_index as usize) else {
                return Ok(Value::Bool(false));
            };
            match property {
                4 => plot.empty_value = value,
                _ => return Ok(Value::Bool(false)),
            }
            Ok(Value::Bool(true))
        }
        PlotIndexSetString => {
            let plot_index = integer(args, 0, span)?;
            let property = integer(args, 1, span)?;
            let value = string(args, 2, span)?;
            if plot_index < 0 {
                return Ok(Value::Bool(false));
            }
            let Some(plot) = interp.indicator.metadata.plots.get_mut(plot_index as usize) else {
                return Ok(Value::Bool(false));
            };
            match property {
                6 => plot.labels = value.split(';').map(str::to_owned).collect(),
                _ => return Ok(Value::Bool(false)),
            }
            Ok(Value::Bool(true))
        }
        PlotIndexGetInteger => {
            let plot_index = integer(args, 0, span)?;
            let property = integer(args, 1, span)?;
            let modifier = if args.len() > 2 {
                Some(integer(args, 2, span)?)
            } else {
                None
            };
            if plot_index < 0 {
                return Ok(Value::Int(-1));
            }
            let Some(plot) = interp.indicator.metadata.plots.get(plot_index as usize) else {
                return Ok(Value::Int(-1));
            };
            let value = match property {
                0 => i64::from(plot.arrow),
                1 => i64::from(plot.arrow_shift),
                2 => i64::from(plot.draw_begin),
                3 => i64::from(plot.draw_type),
                5 => i64::from(plot.show_data),
                7 => i64::from(plot.shift),
                8 => i64::from(plot.style),
                9 => i64::from(plot.width),
                10 => plot.color_indexes as i64,
                11 => plot
                    .colors
                    .get(modifier.unwrap_or(0).max(0) as usize)
                    .copied()
                    .map_or(-1, i64::from),
                _ => -1,
            };
            Ok(Value::Int(value))
        }
        IndicatorSetInteger => {
            let property = integer(args, 0, span)?;
            let (modifier, value) = if args.len() >= 3 {
                (Some(integer(args, 1, span)?), integer(args, 2, span)?)
            } else {
                (None, integer(args, 1, span)?)
            };
            let metadata = &mut interp.indicator.metadata;
            match property {
                0 => metadata.digits = Some(value as i32),
                2 => metadata.minimum = Some(value as f64),
                3 => metadata.maximum = Some(value as f64),
                4 => {
                    let count = value.max(0) as usize;
                    metadata
                        .levels
                        .resize_with(count, || crate::indicator::IndicatorLevel {
                            value: 0.0,
                            color: metadata.level_color,
                            style: metadata.level_style,
                            width: metadata.level_width,
                        });
                    metadata.levels.truncate(count);
                }
                5 => {
                    if let Some(level) = ensure_level(metadata, modifier.unwrap_or(0)) {
                        level.color = value as u32;
                    }
                }
                6 => {
                    if let Some(level) = ensure_level(metadata, modifier.unwrap_or(0)) {
                        level.style = value as i32;
                    }
                }
                7 => {
                    if let Some(level) = ensure_level(metadata, modifier.unwrap_or(0)) {
                        level.width = value as i32;
                    }
                }
                8 => {
                    if let Some(level) = ensure_level(metadata, modifier.unwrap_or(0)) {
                        level.value = value as f64;
                    }
                }
                10 => metadata.height = Some(value as i32),
                _ => return Ok(Value::Bool(false)),
            }
            Ok(Value::Bool(true))
        }
        IndicatorSetDouble => {
            let property = integer(args, 0, span)?;
            let (modifier, value) = if args.len() >= 3 {
                (Some(integer(args, 1, span)?), number(args, 2, span)?)
            } else {
                (None, number(args, 1, span)?)
            };
            let metadata = &mut interp.indicator.metadata;
            match property {
                2 => metadata.minimum = Some(value),
                3 => metadata.maximum = Some(value),
                8 => {
                    if let Some(level) = ensure_level(metadata, modifier.unwrap_or(0)) {
                        level.value = value;
                    }
                }
                _ => return Ok(Value::Bool(false)),
            }
            Ok(Value::Bool(true))
        }
        IndicatorSetString => {
            let property = integer(args, 0, span)?;
            let value = string(args, 1, span)?;
            match property {
                1 => interp.indicator.metadata.short_name = value,
                _ => return Ok(Value::Bool(false)),
            }
            Ok(Value::Bool(true))
        }
        IndicatorParameters => Ok(Value::Int(interp.lowered.indicator.inputs.len() as i64)),
        IndicatorRelease => {
            let handle = integer(args, 0, span)?;
            let removed = interp.indicator.handles.remove(&handle).is_some();
            Ok(Value::Bool(removed))
        }
        CopyBuffer => {
            let handle = integer(args, 0, span)?;
            let buffer_number = integer(args, 1, span)?;
            let start = value_at(args, 2, span)?.clone();
            let count = integer(args, 3, span)?;
            let Some(handle_data) = interp.indicator.handles.get(&handle) else {
                interp.set_last_error(4024);
                return Ok(Value::Int(-1));
            };
            if buffer_number < 0 {
                return Ok(Value::Int(-1));
            }
            let Some(buffer) = handle_data.buffers.get(buffer_number as usize) else {
                return Ok(Value::Int(-1));
            };
            let bars = interp
                .host_ref()
                .bars(&handle_data.symbol, handle_data.period)
                .map(|bars| bars.to_vec());
            let values = select_handle_values(buffer, bars.as_deref(), &start, count);
            let copied = values.len() as i64;
            let elements: Vec<Value> = values.into_iter().map(Value::Float).collect();
            if args.len() > 4 {
                set_series_array(value_mut(args, 4, span)?, elements, Value::Float(0.0));
            }
            Ok(Value::Int(copied))
        }
        BarsCalculated => {
            let handle = integer(args, 0, span)?;
            let count = interp
                .indicator
                .handles
                .get(&handle)
                .and_then(|handle| handle.buffers.first())
                .map_or(0, |buffer| buffer.len() as i64);
            Ok(Value::Int(count))
        }
        Bars | IBars => {
            let (symbol, period) = if args.len() >= 2 {
                (string(args, 0, span)?, integer(args, 1, span)? as i32)
            } else {
                (
                    interp.host_ref().symbol().to_owned(),
                    interp.host_ref().period(),
                )
            };
            let count = interp
                .host_ref()
                .bars(&symbol, period)
                .map_or(0, |bars| bars.len() as i64);
            Ok(Value::Int(count))
        }
        SeriesInfoInteger => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let property = integer(args, 2, span)?;
            let bars = interp
                .host_ref()
                .bars(&symbol, period)
                .map(|bars| bars.to_vec());
            let value = match (property, bars.as_deref()) {
                (0, Some(bars)) => bars.len() as i64,
                (4, Some(_)) => 1,
                (1 | 2, Some(bars)) => bars.first().map_or(0, |bar| bar.time),
                (5, Some(bars)) => bars.last().map_or(0, |bar| bar.time),
                _ => 0,
            };
            Ok(Value::Int(value))
        }
        CopyRates | CopyTime | CopyOpen | CopyHigh | CopyLow | CopyClose | CopyTickVolume
        | CopyRealVolume | CopySpread => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let start_value = value_at(args, 2, span)?;
            let count = integer(args, 3, span)?;
            let Some(bars) = interp
                .host_ref()
                .bars(&symbol, period)
                .map(|bars| bars.to_vec())
            else {
                return Ok(Value::Int(-1));
            };
            let selected = select_bars(&bars, start_value, count);
            let copied = selected.len() as i64;
            let elements: Vec<Value> = selected
                .iter()
                .map(|bar| match id {
                    CopyRates => Value::Struct(
                        0,
                        vec![
                            Value::Datetime(bar.time),
                            Value::Float(bar.open),
                            Value::Float(bar.high),
                            Value::Float(bar.low),
                            Value::Float(bar.close),
                            Value::Int(bar.tick_volume),
                            Value::Int(bar.real_volume),
                            Value::Int(i64::from(bar.spread)),
                        ],
                    ),
                    CopyTime => Value::Datetime(bar.time),
                    CopyOpen => Value::Float(bar.open),
                    CopyHigh => Value::Float(bar.high),
                    CopyLow => Value::Float(bar.low),
                    CopyClose => Value::Float(bar.close),
                    CopyTickVolume | CopyRealVolume => Value::Int(bar.tick_volume),
                    CopySpread => Value::Int(i64::from(bar.spread)),
                    _ => Value::Float(0.0),
                })
                .collect();
            let default = match id {
                CopyTime => Value::Datetime(0),
                CopyOpen | CopyHigh | CopyLow | CopyClose => Value::Float(0.0),
                CopyTickVolume | CopyRealVolume | CopySpread => Value::Int(0),
                CopyRates => Value::Struct(0, vec![Value::Int(0); 8]),
                _ => Value::Float(0.0),
            };
            if args.len() > 4 {
                set_series_array(value_mut(args, 4, span)?, elements, default);
            }
            Ok(Value::Int(copied))
        }
        ITime | IOpen | IHigh | ILow | IClose | ITickVolume | IRealVolume | IVolume | ISpread => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let shift = integer(args, 2, span)?;
            let Some(bars) = interp.host_ref().bars(&symbol, period) else {
                return Ok(Value::Int(0));
            };
            if shift < 0 || shift as usize >= bars.len() {
                return Ok(Value::Int(0));
            }
            let Some(bar) = bars.get(bars.len() - 1 - shift as usize) else {
                return Ok(Value::Int(0));
            };
            let value = match id {
                ITime => Value::Datetime(bar.time),
                IOpen => Value::Float(bar.open),
                IHigh => Value::Float(bar.high),
                ILow => Value::Float(bar.low),
                IClose => Value::Float(bar.close),
                ITickVolume | IRealVolume | IVolume => Value::Int(bar.tick_volume),
                ISpread => Value::Int(i64::from(bar.spread)),
                _ => Value::Float(0.0),
            };
            Ok(value)
        }
        IBarShift => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let target = integer(args, 2, span)?;
            let exact = args.len() > 3 && value_at(args, 3, span)?.truthy();
            let Some(bars) = interp
                .host_ref()
                .bars(&symbol, period)
                .map(|bars| bars.to_vec())
            else {
                return Ok(Value::Int(-1));
            };
            let mut found: Option<usize> = None;
            for (index, bar) in bars.iter().enumerate() {
                if bar.time <= target {
                    found = Some(index);
                } else {
                    break;
                }
            }
            let Some(index) = found else {
                return Ok(Value::Int(-1));
            };
            if exact && bars.get(index).map(|bar| bar.time) != Some(target) {
                return Ok(Value::Int(-1));
            }
            Ok(Value::Int((bars.len() - 1 - index) as i64))
        }
        IHighest | ILowest => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let mode = integer(args, 2, span)?;
            let count = optional_integer(args, 3, -1, span)?;
            let start = optional_integer(args, 4, 0, span)?;
            let Some(bars) = interp
                .host_ref()
                .bars(&symbol, period)
                .map(|bars| bars.to_vec())
            else {
                return Ok(Value::Int(-1));
            };
            if bars.is_empty() || start < 0 || start as usize >= bars.len() {
                return Ok(Value::Int(-1));
            }
            let start_index = bars.len() - 1 - start as usize;
            let available = start_index + 1;
            let count = if count < 0 {
                available
            } else {
                (count as usize).min(available)
            };
            if count == 0 {
                return Ok(Value::Int(-1));
            }
            let want_max = matches!(id, IHighest);
            let mut best_index = start_index;
            let mut best_value = f64::NAN;
            for offset in 0..count {
                let Some(index) = start_index.checked_sub(offset) else {
                    break;
                };
                let Some(bar) = bars.get(index) else {
                    continue;
                };
                let value = match mode {
                    0 => bar.open,
                    1 => bar.low,
                    2 => bar.high,
                    3 => bar.close,
                    4 => bar.tick_volume as f64,
                    6 => f64::from(bar.spread),
                    7 => bar.real_volume as f64,
                    _ => bar.close,
                };
                if best_value.is_nan()
                    || (want_max && value > best_value)
                    || (!want_max && value < best_value)
                {
                    best_value = value;
                    best_index = index;
                }
            }
            Ok(Value::Int((bars.len() - 1 - best_index) as i64))
        }
        Symbol => Ok(Value::String(interp.host_ref().symbol().to_owned())),
        Period => Ok(Value::Int(i64::from(interp.host_ref().period()))),
        Digits => Ok(Value::Int(i64::from(interp.host_ref().digits()))),
        Point => Ok(Value::Float(interp.host_ref().point())),
        SymbolInfoDouble => {
            let symbol = string(args, 0, span)?;
            let property = integer(args, 1, span)?.max(0) as i32;
            let value = interp
                .host_ref()
                .symbol_info_double(&symbol, property)
                .unwrap_or_else(|| {
                    if symbol == interp.host_ref().symbol() {
                        match property {
                            16 => interp.host_ref().point(),
                            _ => 0.0,
                        }
                    } else {
                        0.0
                    }
                });
            Ok(Value::Float(value))
        }
        SymbolInfoInteger => {
            let symbol = string(args, 0, span)?;
            let property = integer(args, 1, span)?.max(0) as i32;
            let value = interp
                .host_ref()
                .symbol_info_integer(&symbol, property)
                .unwrap_or_else(|| {
                    if symbol == interp.host_ref().symbol() {
                        match property {
                            17 => i64::from(interp.host_ref().digits()),
                            15 => interp
                                .host_ref()
                                .bars(interp.host_ref().symbol(), interp.host_ref().period())
                                .and_then(|bars| bars.last())
                                .map_or(0, |bar| bar.time),
                            18 => interp
                                .host_ref()
                                .bars(interp.host_ref().symbol(), interp.host_ref().period())
                                .and_then(|bars| bars.last())
                                .map_or(0, |bar| i64::from(bar.spread)),
                            0 | 76 | 88 => 1,
                            _ => 0,
                        }
                    } else {
                        0
                    }
                });
            Ok(Value::Int(value))
        }
        SymbolInfoString => {
            let symbol = string(args, 0, span)?;
            let property = integer(args, 1, span)?.max(0) as i32;
            let value = interp
                .host_ref()
                .symbol_info_string(&symbol, property)
                .unwrap_or_default();
            Ok(Value::String(value))
        }
        SymbolInfoTick => {
            let symbol = string(args, 0, span)?;
            let last = interp
                .host_ref()
                .bars(&symbol, interp.host_ref().period())
                .and_then(|bars| bars.last())
                .copied();
            let fields = if let Some(bar) = last {
                vec![
                    Value::Datetime(bar.time),
                    Value::Float(bar.close),
                    Value::Float(bar.close),
                    Value::Float(bar.close),
                    Value::Uint(bar.tick_volume.max(0) as u64),
                    Value::Int(bar.time * 1000),
                    Value::Uint(0),
                    Value::Float(bar.real_volume as f64),
                ]
            } else {
                vec![Value::Int(0); 8]
            };
            if args.len() > 1 {
                *value_mut(args, 1, span)? = Value::Struct(0, fields);
            }
            Ok(Value::Bool(last.is_some()))
        }
        IMA => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let ma_period = optional_integer(args, 2, 14, span)?.max(1) as usize;
            let shift = optional_integer(args, 3, 0, span)?;
            let method = optional_integer(args, 4, 0, span)? as i32;
            let price = optional_integer(args, 5, 1, span)? as i32;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let prices = applied_prices(&bars, price);
            let mut values = moving_average_values(&prices, ma_period, method);
            apply_shift(&mut values, shift);
            Ok(make_indicator_handle(interp, symbol, period, vec![values]))
        }
        IRSI => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let ma_period = optional_integer(args, 2, 14, span)?.max(1) as usize;
            let price = optional_integer(args, 3, 1, span)? as i32;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let prices = applied_prices(&bars, price);
            Ok(make_indicator_handle(
                interp,
                symbol,
                period,
                vec![rsi_values(&prices, ma_period)],
            ))
        }
        IATR => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let ma_period = optional_integer(args, 2, 14, span)?.max(1) as usize;
            let method = optional_integer(args, 3, 0, span)? as i32;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            Ok(make_indicator_handle(
                interp,
                symbol,
                period,
                vec![atr_values(&bars, ma_period, method)],
            ))
        }
        IMACD => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let fast = optional_integer(args, 2, 12, span)?.max(1) as usize;
            let slow = optional_integer(args, 3, 26, span)?.max(1) as usize;
            let signal = optional_integer(args, 4, 9, span)?.max(1) as usize;
            let price = optional_integer(args, 5, 1, span)? as i32;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let prices = applied_prices(&bars, price);
            let fast_line = ema_values(&prices, fast);
            let slow_line = ema_values(&prices, slow);
            let main_line: Vec<f64> = fast_line
                .iter()
                .zip(slow_line.iter())
                .map(|(a, b)| a - b)
                .collect();
            let signal_line = ema_values(&main_line, signal);
            Ok(make_indicator_handle(
                interp,
                symbol,
                period,
                vec![main_line, signal_line],
            ))
        }
        IBANDS => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let ma_period = optional_integer(args, 2, 20, span)?.max(1) as usize;
            let shift = optional_integer(args, 3, 0, span)?;
            let deviation = if args.len() > 4 {
                number(args, 4, span)?
            } else {
                2.0
            };
            let price = optional_integer(args, 5, 1, span)? as i32;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let prices = applied_prices(&bars, price);
            let mut middle = moving_average_values(&prices, ma_period, 0);
            let mut upper = middle.clone();
            let mut lower = middle.clone();
            for index in 0..prices.len() {
                let start = index.saturating_sub(ma_period.saturating_sub(1));
                let count = (index - start + 1) as f64;
                let mean = middle.get(index).copied().unwrap_or(0.0);
                let mut variance = 0.0;
                for j in start..=index {
                    if let Some(value) = prices.get(j) {
                        let diff = value - mean;
                        variance += diff * diff;
                    }
                }
                let std = (variance / count).sqrt();
                if let Some(slot) = upper.get_mut(index) {
                    *slot = mean + deviation * std;
                }
                if let Some(slot) = lower.get_mut(index) {
                    *slot = mean - deviation * std;
                }
            }
            apply_shift(&mut middle, shift);
            apply_shift(&mut upper, shift);
            apply_shift(&mut lower, shift);
            Ok(make_indicator_handle(
                interp,
                symbol,
                period,
                vec![middle, upper, lower],
            ))
        }
        ISTOCHASTIC => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let k_period = optional_integer(args, 2, 5, span)?.max(1) as usize;
            let d_period = optional_integer(args, 3, 3, span)?.max(1) as usize;
            let slowing = optional_integer(args, 4, 3, span)?.max(1) as usize;
            let method = optional_integer(args, 5, 0, span)? as i32;
            let price_field = optional_integer(args, 6, 0, span)?;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let (numerator, denominator) = stochastic_parts(&bars, k_period, price_field);
            let smooth_num = moving_average_values(&numerator, slowing, method);
            let smooth_den = moving_average_values(&denominator, slowing, method);
            let mut main = vec![0.0; bars.len()];
            for index in 0..bars.len() {
                let den = smooth_den.get(index).copied().unwrap_or(0.0);
                if den > 0.0
                    && let Some(slot) = main.get_mut(index)
                {
                    *slot = smooth_num.get(index).copied().unwrap_or(0.0) / den * 100.0;
                }
            }
            let signal = moving_average_values(&main, d_period, method);
            Ok(make_indicator_handle(
                interp,
                symbol,
                period,
                vec![main, signal],
            ))
        }
        IADX => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let adx_period = optional_integer(args, 2, 14, span)?.max(1) as usize;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let (main, plus, minus) = adx_values(&bars, adx_period);
            Ok(make_indicator_handle(
                interp,
                symbol,
                period,
                vec![main, plus, minus],
            ))
        }
        ICCI => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let ma_period = optional_integer(args, 2, 14, span)?.max(1) as usize;
            let price = optional_integer(args, 3, 1, span)? as i32;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let prices = applied_prices(&bars, price);
            let sma = moving_average_values(&prices, ma_period, 0);
            let mut out = vec![0.0; prices.len()];
            for index in 0..prices.len() {
                let start = index.saturating_sub(ma_period.saturating_sub(1));
                let mean = sma.get(index).copied().unwrap_or(0.0);
                let mut dev = 0.0;
                let mut count = 0usize;
                for j in start..=index {
                    if let Some(value) = prices.get(j) {
                        dev += (value - mean).abs();
                        count += 1;
                    }
                }
                if count > 0
                    && dev != 0.0
                    && let Some(slot) = out.get_mut(index)
                {
                    *slot = (prices.get(index).copied().unwrap_or(0.0) - mean)
                        / (0.015 * dev / count as f64);
                }
            }
            Ok(make_indicator_handle(interp, symbol, period, vec![out]))
        }
        ISTDDEV => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let ma_period = optional_integer(args, 2, 20, span)?.max(1) as usize;
            let shift = optional_integer(args, 3, 0, span)?;
            let method = optional_integer(args, 4, 0, span)? as i32;
            let price = optional_integer(args, 5, 1, span)? as i32;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let prices = applied_prices(&bars, price);
            let ma = moving_average_values(&prices, ma_period, method);
            let mut out = vec![0.0; prices.len()];
            for index in 0..prices.len() {
                let start = index.saturating_sub(ma_period.saturating_sub(1));
                let mean = ma.get(index).copied().unwrap_or(0.0);
                let mut variance = 0.0;
                let mut count = 0usize;
                for j in start..=index {
                    if let Some(value) = prices.get(j) {
                        let diff = value - mean;
                        variance += diff * diff;
                        count += 1;
                    }
                }
                if count > 0
                    && let Some(slot) = out.get_mut(index)
                {
                    *slot = (variance / count as f64).sqrt();
                }
            }
            apply_shift(&mut out, shift);
            Ok(make_indicator_handle(interp, symbol, period, vec![out]))
        }
        IMOMENTUM => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let ma_period = optional_integer(args, 2, 14, span)?.max(1) as usize;
            let price = optional_integer(args, 3, 1, span)? as i32;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let prices = applied_prices(&bars, price);
            let mut out = vec![0.0; prices.len()];
            for index in ma_period..prices.len() {
                let current = prices.get(index).copied().unwrap_or(0.0);
                let past = prices.get(index - ma_period).copied().unwrap_or(0.0);
                if past != 0.0
                    && let Some(slot) = out.get_mut(index)
                {
                    *slot = current / past * 100.0;
                }
            }
            Ok(make_indicator_handle(interp, symbol, period, vec![out]))
        }
        IOBV => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let volume_mode = optional_integer(args, 2, 0, span)?;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let mut out = vec![0.0; bars.len()];
            let mut total = 0.0;
            for index in 0..bars.len() {
                let Some(bar) = bars.get(index) else { continue };
                let volume = if volume_mode == 1 {
                    bar.real_volume as f64
                } else {
                    bar.tick_volume as f64
                };
                if index > 0 {
                    let prev = bars.get(index - 1).map_or(bar.close, |bar| bar.close);
                    if bar.close > prev {
                        total += volume;
                    } else if bar.close < prev {
                        total -= volume;
                    }
                }
                if let Some(slot) = out.get_mut(index) {
                    *slot = total;
                }
            }
            Ok(make_indicator_handle(interp, symbol, period, vec![out]))
        }
        IVOLUMES => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let volume_mode = optional_integer(args, 2, 0, span)?;
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            let values = bars
                .iter()
                .map(|bar| {
                    if volume_mode == 1 {
                        bar.real_volume as f64
                    } else {
                        bar.tick_volume as f64
                    }
                })
                .collect();
            Ok(make_indicator_handle(interp, symbol, period, vec![values]))
        }
        ISAR => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let step = if args.len() > 2 {
                number(args, 2, span)?
            } else {
                0.02
            };
            let maximum = if args.len() > 3 {
                number(args, 3, span)?
            } else {
                0.2
            };
            let Some(bars) = bars_for(interp, &symbol, period) else {
                return Ok(Value::Int(-1));
            };
            Ok(make_indicator_handle(
                interp,
                symbol,
                period,
                vec![sar_values(&bars, step, maximum)],
            ))
        }
        ICUSTOM => {
            let symbol = string(args, 0, span)?;
            let period = integer(args, 1, span)? as i32;
            let name = string(args, 2, span)?;
            let Some(source) = interp
                .host_ref()
                .custom_indicator_source(&name)
                .map(str::to_owned)
            else {
                interp.set_last_error(4802);
                return Ok(Value::Int(-1));
            };
            let parsed = parse(&source, &ParseOptions::default());
            if !parsed.is_ok() {
                interp.set_last_error(4802);
                return Ok(Value::Int(-1));
            }
            let checked = parsed.check();
            if !checked.is_ok() {
                interp.set_last_error(4802);
                return Ok(Value::Int(-1));
            }
            let lowered = crate::lower::lower(checked.program);
            let host = interp.host_ref();
            let limits = interp.limits.clone();
            let scoped = ScopedHost {
                inner: host,
                symbol: symbol.clone(),
                period,
            };
            let mut nested = Interpreter::new(lowered, &scoped, limits);
            let inputs = nested.lowered.indicator.inputs.clone();
            for (index, input_name) in inputs.iter().enumerate() {
                if let Some(arg) = args.get(index + 3) {
                    let _ = nested.set_global_by_name(input_name, arg.value.clone());
                }
            }
            if !matches!(nested.run_on_init(), Ok(0)) {
                interp.set_last_error(4802);
                return Ok(Value::Int(-1));
            }
            let result = match nested.run_on_calculate(0) {
                Ok(result) => result,
                Err(_) => {
                    interp.set_last_error(4802);
                    return Ok(Value::Int(-1));
                }
            };
            let mut buffers: Vec<Vec<f64>> = Vec::new();
            for buffer in result.buffers {
                if buffer.index >= buffers.len() {
                    buffers.resize(buffer.index + 1, Vec::new());
                }
                if let Some(slot) = buffers.get_mut(buffer.index) {
                    *slot = buffer.values;
                }
            }
            if buffers.is_empty() {
                buffers.push(Vec::new());
            }
            Ok(make_indicator_handle(interp, symbol, period, buffers))
        }
        EventSetTimer => {
            interp.indicator.timer_ms = Some(integer(args, 0, span)?.max(1).saturating_mul(1000));
            interp.indicator.timer_millisecond = false;
            Ok(Value::Bool(true))
        }
        EventSetMillisecondTimer => {
            interp.indicator.timer_ms = Some(integer(args, 0, span)?.max(1));
            interp.indicator.timer_millisecond = true;
            Ok(Value::Bool(true))
        }
        EventKillTimer => {
            interp.indicator.timer_ms = None;
            Ok(Value::Bool(true))
        }
        EventChartCustom => {
            let id = integer(args, 0, span)?.clamp(0, 65_535);
            let lparam = optional_integer(args, 1, 0, span)?;
            let dparam = if args.len() > 2 {
                number(args, 2, span)?
            } else {
                0.0
            };
            let sparam = if args.len() > 3 {
                string(args, 3, span)?
            } else {
                String::new()
            };
            interp
                .indicator
                .custom_events
                .push((1000 + id, lparam, dparam, sparam));
            Ok(Value::Bool(true))
        }

        // ------------------------------------------------------------------ chart objects (stage 5)
        ObjectCreate => {
            let (chart_id, name, mut idx) = parse_chart_and_name(interp, args, span)?;
            let object_type = integer(args, idx, span)? as i32;
            if !object_type_supported(object_type) {
                push_chart_warning(
                    interp,
                    span,
                    format!(
                        "object type {} ({}) is not mapped to a DegenView drawing; stored as a neutral chart object",
                        object_type_name(object_type),
                        object_type
                    ),
                );
            }
            idx += 1;
            let window = optional_integer(args, idx, 0, span)? as i32;
            idx += 1;
            let mut points = Vec::new();
            while idx + 1 < args.len() {
                let time = integer(args, idx, span)?;
                let price = number(args, idx + 1, span)?;
                points.push((time, price));
                idx += 2;
            }
            if name.is_empty() || name.chars().count() > 63 {
                return Ok(Value::Bool(false));
            }
            if find_object_index(interp, chart_id, &name).is_some() {
                return Ok(Value::Bool(false));
            }
            interp.chart.objects.push(ChartObject {
                name: name.clone(),
                chart_id,
                window,
                object_type,
                points,
                integer_props: std::collections::BTreeMap::new(),
                double_props: std::collections::BTreeMap::new(),
                string_props: std::collections::BTreeMap::new(),
            });
            interp.push_output(RuntimeOutput::ChartObjectChanged(name));
            Ok(Value::Bool(true))
        }
        ObjectDelete => {
            let (chart_id, name, _) = parse_chart_and_name(interp, args, span)?;
            if let Some(index) = find_object_index(interp, chart_id, &name) {
                interp.chart.objects.remove(index);
                interp.push_output(RuntimeOutput::ChartObjectDeleted(name));
                Ok(Value::Bool(true))
            } else {
                Ok(Value::Bool(false))
            }
        }
        ObjectFind => {
            let (chart_id, name, _) = parse_chart_and_name(interp, args, span)?;
            Ok(Value::Int(
                find_object_index(interp, chart_id, &name)
                    .and_then(|index| interp.chart.objects.get(index))
                    .map_or(-1, |object| i64::from(object.window)),
            ))
        }
        ObjectName => {
            let (chart_id, position) = if args.len() >= 2
                && !matches!(args.first().map(|a| &a.value), Some(Value::String(_)))
            {
                (
                    normalize_chart_id(interp, integer(args, 0, span)?),
                    integer(args, 1, span)?,
                )
            } else {
                (interp.host_ref().chart_id(), integer(args, 0, span)?)
            };
            if position < 0 {
                return Ok(Value::String(String::new()));
            }
            let mut current = 0i64;
            for object in &interp.chart.objects {
                if object.chart_id == chart_id || chart_id == -1 {
                    if current == position {
                        return Ok(Value::String(object.name.clone()));
                    }
                    current += 1;
                }
            }
            Ok(Value::String(String::new()))
        }
        ObjectsTotal => {
            let (chart_id, type_filter) = parse_chart_filter(interp, args, span)?;
            let count = interp
                .chart
                .objects
                .iter()
                .filter(|object| {
                    (chart_id == -1 || object.chart_id == chart_id)
                        && (type_filter == -1 || object.object_type == type_filter)
                })
                .count() as i64;
            Ok(Value::Int(count))
        }
        ObjectsDeleteAll => {
            let mut chart_id = interp.host_ref().chart_id();
            let mut prefix: Option<String> = None;
            let mut type_filter: Option<i32> = None;
            let mut idx = 0usize;
            if let Some(first) = args.first() {
                match &first.value {
                    Value::String(text) => {
                        prefix = Some(text.clone());
                        idx = 1;
                    }
                    Value::Int(_) | Value::Uint(_) => {
                        chart_id = normalize_chart_id(interp, integer(args, 0, span)?);
                        idx = 1;
                    }
                    _ => {}
                }
            }
            if let Some(arg) = args.get(idx)
                && let Value::String(text) = &arg.value
            {
                prefix = Some(text.clone());
                idx += 1;
            }
            if let Some(arg) = args.get(idx)
                && matches!(arg.value, Value::Int(_) | Value::Uint(_))
            {
                type_filter = Some(integer(args, idx, span)? as i32);
            }
            let mut removed_names = Vec::new();
            let mut keep = Vec::new();
            for object in interp.chart.objects.drain(..) {
                let chart_match = chart_id == -1 || object.chart_id == chart_id;
                let prefix_match = prefix
                    .as_deref()
                    .is_none_or(|value| object.name.starts_with(value));
                let type_match = type_filter.is_none_or(|value| object.object_type == value);
                if chart_match && prefix_match && type_match {
                    removed_names.push(object.name);
                } else {
                    keep.push(object);
                }
            }
            interp.chart.objects = keep;
            let count = removed_names.len() as i64;
            for name in removed_names {
                interp.push_output(RuntimeOutput::ChartObjectDeleted(name));
            }
            Ok(Value::Int(count))
        }
        ObjectMove => {
            let (chart_id, name, idx) = parse_chart_and_name(interp, args, span)?;
            let point_index = integer(args, idx, span)?;
            let time = integer(args, idx + 1, span)?;
            let price = number(args, idx + 2, span)?;
            if !(0..=1024).contains(&point_index) {
                return Ok(Value::Bool(false));
            }
            let Some(index) = find_object_index(interp, chart_id, &name) else {
                return Ok(Value::Bool(false));
            };
            let Some(object) = interp.chart.objects.get_mut(index) else {
                return Ok(Value::Bool(false));
            };
            let slot = point_index as usize;
            while object.points.len() <= slot {
                object.points.push((0, 0.0));
            }
            if let Some(point) = object.points.get_mut(slot) {
                *point = (time, price);
            }
            interp.push_output(RuntimeOutput::ChartObjectChanged(name));
            Ok(Value::Bool(true))
        }
        ObjectSetInteger => Ok(Value::Bool(set_object_property(
            interp,
            args,
            span,
            PropertyKind::Integer,
        )?)),
        ObjectSetDouble => Ok(Value::Bool(set_object_property(
            interp,
            args,
            span,
            PropertyKind::Double,
        )?)),
        ObjectSetString => Ok(Value::Bool(set_object_property(
            interp,
            args,
            span,
            PropertyKind::String,
        )?)),
        ObjectGetInteger => get_object_property(interp, args, span, PropertyKind::Integer),
        ObjectGetDouble => get_object_property(interp, args, span, PropertyKind::Double),
        ObjectGetString => get_object_property(interp, args, span, PropertyKind::String),
        ObjectGetTimeByValue => {
            let (chart_id, name, idx) = parse_chart_and_name(interp, args, span)?;
            let value = number(args, idx, span)?;
            let Some(object) = find_object_index(interp, chart_id, &name)
                .and_then(|index| interp.chart.objects.get(index))
            else {
                return Ok(Value::Datetime(0));
            };
            let time = object_time_for_value(object, value);
            Ok(Value::Datetime(time))
        }
        ObjectGetValueByTime => {
            let (chart_id, name, idx) = parse_chart_and_name(interp, args, span)?;
            let time = integer(args, idx, span)?;
            let Some(object) = find_object_index(interp, chart_id, &name)
                .and_then(|index| interp.chart.objects.get(index))
            else {
                return Ok(Value::Float(0.0));
            };
            Ok(Value::Float(object_value_for_time(object, time)))
        }
        ChartID => Ok(Value::Int(interp.host_ref().chart_id())),
        ChartRedraw => {
            interp.chart.redraws = interp.chart.redraws.saturating_add(1);
            interp.push_output(RuntimeOutput::ChartRedraw);
            Ok(Value::Void)
        }
        ChartWindowFind => Ok(Value::Int(0)),
        ChartSetInteger => {
            let (chart_id, property) = chart_property_head(interp, args, span)?;
            let (modifier, value_index) = if args.len() >= 4 {
                (integer(args, 2, span)? as i32, 3)
            } else {
                (0, 2)
            };
            let value = integer(args, value_index, span)?;
            interp
                .chart
                .chart_integers
                .insert((chart_id, property, modifier), value);
            Ok(Value::Bool(true))
        }
        ChartSetDouble => {
            let (chart_id, property) = chart_property_head(interp, args, span)?;
            let (modifier, value_index) = if args.len() >= 4 {
                (integer(args, 2, span)? as i32, 3)
            } else {
                (0, 2)
            };
            let value = number(args, value_index, span)?;
            interp
                .chart
                .chart_doubles
                .insert((chart_id, property, modifier), value);
            Ok(Value::Bool(true))
        }
        ChartSetString => {
            let (chart_id, property) = chart_property_head(interp, args, span)?;
            let (modifier, value_index) = if args.len() >= 4 {
                (integer(args, 2, span)? as i32, 3)
            } else {
                (0, 2)
            };
            let value = string(args, value_index, span)?;
            interp
                .chart
                .chart_strings
                .insert((chart_id, property, modifier), value);
            Ok(Value::Bool(true))
        }
        ChartGetInteger => {
            let (chart_id, property) = chart_property_head(interp, args, span)?;
            let modifier = optional_integer(args, 2, 0, span)? as i32;
            let value = interp
                .chart
                .chart_integers
                .get(&(chart_id, property, modifier))
                .copied()
                .unwrap_or(if property == 46 { 1 } else { 0 });
            Ok(Value::Int(value))
        }
        ChartGetDouble => {
            let (chart_id, property) = chart_property_head(interp, args, span)?;
            let modifier = optional_integer(args, 2, 0, span)? as i32;
            let value = interp
                .chart
                .chart_doubles
                .get(&(chart_id, property, modifier))
                .copied()
                .unwrap_or(0.0);
            Ok(Value::Float(value))
        }
        ChartGetString => {
            let (chart_id, property) = chart_property_head(interp, args, span)?;
            let modifier = optional_integer(args, 2, 0, span)? as i32;
            let value = interp
                .chart
                .chart_strings
                .get(&(chart_id, property, modifier))
                .cloned()
                .unwrap_or_default();
            Ok(Value::String(value))
        }

        // ------------------------------------------------------------------ common
        Print => {
            let mut line = String::new();
            for arg in args.iter() {
                line.push_str(&interp.value_to_string(&arg.value)?);
            }
            interp.push_output(RuntimeOutput::Print(line));
            Ok(Value::Void)
        }
        PrintFormat => {
            let format = string(args, 0, span)?;
            let values: Vec<Value> = args.iter().skip(1).map(|arg| arg.value.clone()).collect();
            let line = format_mql(&format, &values, span)?;
            interp.push_output(RuntimeOutput::Print(line));
            Ok(Value::Void)
        }
        Comment => {
            let mut line = String::new();
            for arg in args.iter() {
                line.push_str(&interp.value_to_string(&arg.value)?);
            }
            interp.push_output(RuntimeOutput::Comment(line));
            Ok(Value::Void)
        }
        Alert => {
            let mut line = String::new();
            for arg in args.iter() {
                line.push_str(&interp.value_to_string(&arg.value)?);
            }
            interp.push_output(RuntimeOutput::Alert(line));
            Ok(Value::Void)
        }
        GetLastError => Ok(Value::Int(i64::from(interp.last_error))),
        ResetLastError => {
            interp.last_error = 0;
            Ok(Value::Void)
        }
        SetUserError => {
            let code = integer(args, 0, span)?;
            if (1..=65_535).contains(&code) {
                interp.last_error = code as i32;
                Ok(Value::Bool(true))
            } else {
                Ok(Value::Bool(false))
            }
        }
        GetTickCount => Ok(Value::Int(interp.host_tick_ms() & 0xFFFF_FFFF)),
        GetTickCount64 => Ok(Value::Int(interp.host_tick_ms())),
        GetMicrosecondCount => Ok(Value::Uint(interp.host_microseconds())),
        IsStopped => Ok(Value::Bool(interp.host_stopped())),
        UninitializeReason => Ok(Value::Int(0)),
        TerminalInfoInteger | MQLInfoInteger => Ok(Value::Int(0)),
        TerminalInfoDouble => Ok(Value::Float(0.0)),
        TerminalInfoString | MQLInfoString => Ok(Value::String(String::new())),
    }
}

fn separator_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other
            .as_i64()
            .and_then(|code| char::from_u32((code as u32) & 0xFFFF))
            .map_or_else(String::new, |ch| ch.to_string()),
    }
}

fn compare_sort(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x.cmp(y),
        _ => {
            let x = a.as_f64().unwrap_or(0.0);
            let y = b.as_f64().unwrap_or(0.0);
            x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal)
        }
    }
}

fn time_struct_values(seconds: i64) -> Vec<Value> {
    let days = seconds.div_euclid(86_400);
    let day_seconds = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let base_days = days_from_civil(year, 1, 1);
    let day_of_year = days - base_days + 1;
    let day_of_week = (days + 4).rem_euclid(7);
    vec![
        Value::Int(year),
        Value::Int(month),
        Value::Int(day),
        Value::Int(day_seconds / 3600),
        Value::Int((day_seconds % 3600) / 60),
        Value::Int(day_seconds % 60),
        Value::Int(day_of_week),
        Value::Int(day_of_year),
    ]
}

pub(crate) fn format_datetime(seconds: i64, flags: i64) -> String {
    if flags == 0 {
        return seconds.to_string();
    }
    let days = seconds.div_euclid(86_400);
    let day_seconds = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = day_seconds / 3600;
    let minute = (day_seconds % 3600) / 60;
    let second = day_seconds % 60;
    let date = format!("{year:04}.{month:02}.{day:02}");
    let time = if flags & 4 != 0 {
        format!("{hour:02}:{minute:02}:{second:02}")
    } else {
        format!("{hour:02}:{minute:02}")
    };
    let show_date = flags & 1 != 0;
    let show_time = flags & 6 != 0;
    match (show_date, show_time) {
        (true, true) => format!("{date} {time}"),
        (true, false) => date,
        (false, true) => time,
        (false, false) => seconds.to_string(),
    }
}

fn parse_number_groups(text: &str) -> Vec<i64> {
    let mut groups = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if !current.is_empty() {
            if let Ok(value) = current.parse::<i64>() {
                groups.push(value);
            }
            current.clear();
        }
    }
    if !current.is_empty()
        && let Ok(value) = current.parse::<i64>()
    {
        groups.push(value);
    }
    groups
}

fn parse_date_token(token: &str, fallback: (i64, i64, i64)) -> (i64, i64, i64) {
    if token.chars().all(|ch| ch.is_ascii_digit())
        && token.len() == 8
        && let (Some(y), Some(m), Some(d)) = (
            token.get(0..4).and_then(|part| part.parse::<i64>().ok()),
            token.get(4..6).and_then(|part| part.parse::<i64>().ok()),
            token.get(6..8).and_then(|part| part.parse::<i64>().ok()),
        )
    {
        return (y, m, d);
    }
    let numbers = parse_number_groups(token);
    match numbers.as_slice() {
        [a, b, c, ..] => {
            if *a > 31 && *c >= 100 {
                (*a, *b, *c)
            } else if *c >= 100 && *a <= 31 && *b <= 31 {
                (*c, *b, *a)
            } else {
                (*a, *b, *c)
            }
        }
        [a, b] => {
            if *a >= 100 {
                (*a, *b, 1)
            } else {
                (fallback.0, *a, *b)
            }
        }
        [a] => (*a, fallback.1, fallback.2),
        _ => fallback,
    }
}

fn parse_time_token(token: &str) -> (i64, i64, i64) {
    if !token.contains(':') && token.chars().all(|ch| ch.is_ascii_digit()) {
        return match token.len() {
            1 | 2 => (token.parse::<i64>().unwrap_or(0), 0, 0),
            3 => (
                token
                    .get(0..1)
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(0),
                token
                    .get(1..3)
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(0),
                0,
            ),
            4 => (
                token
                    .get(0..2)
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(0),
                token
                    .get(2..4)
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(0),
                0,
            ),
            6 => (
                token
                    .get(0..2)
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(0),
                token
                    .get(2..4)
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(0),
                token
                    .get(4..6)
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(0),
            ),
            _ => (0, 0, 0),
        };
    }
    let groups = parse_number_groups(token);
    (
        groups.first().copied().unwrap_or(0),
        groups.get(1).copied().unwrap_or(0),
        groups.get(2).copied().unwrap_or(0),
    )
}

/// Parses the common MQL string forms (`YYYY.MM.DD`, `YYYY/MM/DD`, `YYYY-MM-DD`, compact
/// `YYYYMMDD`, optional ` HH[:MM[:SS]]`) into a UTC epoch. The date defaults to `YYMMDD` from
/// the host clock for time-only input, and non-empty unparseable input falls back to today's
/// midnight, as measured. Empty input is 0.
pub(crate) fn parse_datetime(text: &str, now_secs: i64) -> i64 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let (current_year, current_month, current_day) = civil_from_days(now_secs.div_euclid(86_400));
    let fallback = (current_year, current_month, current_day);
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let mut date_token: Option<&str> = None;
    let mut time_token: Option<&str> = None;
    if parts.len() == 1 {
        let token = parts.first().copied().unwrap_or("");
        if token.contains(':') {
            time_token = Some(token);
        } else if token.chars().all(|ch| ch.is_ascii_digit()) {
            match token.len() {
                8 => date_token = Some(token),
                14 => {
                    if let (Some(date), Some(time)) = (token.get(0..8), token.get(8..14)) {
                        date_token = Some(date);
                        time_token = Some(time);
                    }
                }
                4 | 6 => time_token = Some(token),
                _ => date_token = Some(token),
            }
        } else if token.chars().any(|ch| ch.is_ascii_digit()) {
            date_token = Some(token);
        }
    } else {
        for part in &parts {
            if part.contains(':') {
                if time_token.is_none() {
                    time_token = Some(part);
                }
            } else if part.chars().all(|ch| ch.is_ascii_digit()) {
                let compact_date = part.len() == 8 || part.len() == 14;
                if compact_date && date_token.is_none() {
                    date_token = Some(part);
                } else if time_token.is_none() {
                    time_token = Some(part);
                } else if date_token.is_none() {
                    date_token = Some(part);
                }
            } else if part.chars().any(|ch| ch.is_ascii_digit()) && date_token.is_none() {
                date_token = Some(part);
            }
        }
    }
    let (year, month, day) = match date_token {
        Some(token) => parse_date_token(token, fallback),
        None => fallback,
    };
    let month_zero = month - 1;
    let year_extra = month_zero.div_euclid(12);
    let normalized_month = month_zero.rem_euclid(12) + 1;
    let normalized_year = year + year_extra;
    let days = days_from_civil(normalized_year, normalized_month, 1) + (day - 1);
    let (hour, minute, second) = time_token.map(parse_time_token).unwrap_or((0, 0, 0));
    days * 86_400 + hour * 3600 + minute * 60 + second
}

/// Compares strings with the ordering measured from MT5: case-sensitive order ranks lowercase
/// characters before uppercase ones, case-insensitive order lowercases both sides first.
fn compare_mql_strings(a: &str, b: &str, case_sensitive: bool) -> std::cmp::Ordering {
    let lower_a = a.to_lowercase();
    let lower_b = b.to_lowercase();
    let primary = lower_a.cmp(&lower_b);
    if !case_sensitive || primary != std::cmp::Ordering::Equal {
        return primary;
    }
    // Case-insensitively equal: MT5 ranks lowercase before uppercase at the first case
    // difference (measured: "Abc" > "abc", "AB" > "ab", "aB" < "Ab").
    let mut left = a.chars();
    let mut right = b.chars();
    loop {
        match (left.next(), right.next()) {
            (Some(x), Some(y)) => {
                if x != y {
                    let rank = |ch: char| -> (u32, u32) {
                        let high = u32::from(ch.is_uppercase());
                        (high, u32::from(ch))
                    };
                    let ordering = rank(x).cmp(&rank(y));
                    if ordering != std::cmp::Ordering::Equal {
                        return ordering;
                    }
                }
            }
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
        }
    }
}

fn pad_formatted(prefix: &str, body: &str, width: usize, left: bool, zero: bool) -> String {
    let len = prefix.chars().count() + body.chars().count();
    if len >= width {
        return format!("{prefix}{body}");
    }
    let pad = width - len;
    if left {
        format!("{prefix}{body}{}", " ".repeat(pad))
    } else if zero {
        format!("{prefix}{}{body}", "0".repeat(pad))
    } else {
        format!("{}{prefix}{body}", " ".repeat(pad))
    }
}

fn special_float_text(negative: bool, nan: bool, uppercase: bool) -> String {
    let word = if nan {
        if uppercase { "NAN" } else { "nan" }
    } else if uppercase {
        "INF"
    } else {
        "inf"
    };
    if negative {
        format!("-{word}")
    } else {
        word.to_owned()
    }
}

fn format_general_float(value: f64, precision: usize, uppercase: bool) -> String {
    if value.is_nan() || value.is_infinite() {
        return special_float_text(value.is_sign_negative(), value.is_nan(), uppercase);
    }
    let negative = value.is_sign_negative();
    let magnitude = value.abs();
    let precision = if precision == 0 { 1 } else { precision };
    if magnitude == 0.0 {
        return if negative { "-0" } else { "0" }.to_owned();
    }
    let scientific = format!("{:.*e}", precision.saturating_sub(1), magnitude);
    let Some((mantissa, exponent_text)) = scientific.split_once('e') else {
        return scientific;
    };
    let digits: String = mantissa.chars().filter(|ch| *ch != '.').collect();
    let exponent = exponent_text.parse::<i32>().unwrap_or(0);
    let body = if exponent < -4 || exponent >= precision as i32 {
        let trimmed = digits.trim_end_matches('0');
        let mut chars = trimmed.chars();
        let first = chars.next().unwrap_or('0');
        let rest: String = chars.collect();
        let mantissa_out = if rest.is_empty() {
            first.to_string()
        } else {
            format!("{first}.{rest}")
        };
        let suffix = format_exponent_pair(exponent);
        if uppercase {
            format!("{mantissa_out}E{suffix}")
        } else {
            format!("{mantissa_out}e{suffix}")
        }
    } else {
        let decimal_position = exponent + 1;
        let raw = if decimal_position <= 0 {
            format!(
                "0.{}{}",
                "0".repeat(decimal_position.unsigned_abs() as usize),
                digits
            )
        } else if decimal_position as usize >= digits.chars().count() {
            let zeros = decimal_position as usize - digits.chars().count();
            format!("{digits}{}", "0".repeat(zeros))
        } else {
            let split = decimal_position as usize;
            let left: String = digits.chars().take(split).collect();
            let right: String = digits.chars().skip(split).collect();
            format!("{left}.{right}")
        };
        if let Some((whole, fraction)) = raw.split_once('.') {
            let fraction = fraction.trim_end_matches('0');
            if fraction.is_empty() {
                whole.to_owned()
            } else {
                format!("{whole}.{fraction}")
            }
        } else {
            raw
        }
    };
    if negative { format!("-{body}") } else { body }
}

fn format_exponent_pair(exponent: i32) -> String {
    let sign = if exponent < 0 { '-' } else { '+' };
    let digits = exponent.unsigned_abs().to_string();
    if digits.len() < 2 {
        format!("{sign}0{digits}")
    } else {
        format!("{sign}{digits}")
    }
}

pub(crate) fn format_mql(format: &str, args: &[Value], span: Span) -> Result<String, Diagnostic> {
    let mut out = String::new();
    let chars: Vec<char> = format.chars().collect();
    let mut index = 0usize;
    let mut arg_index = 0usize;
    while let Some(ch) = chars.get(index).copied() {
        index += 1;
        if ch != '%' {
            out.push(ch);
            continue;
        }
        let Some(spec_start) = chars.get(index).copied() else {
            break;
        };
        if spec_start == '%' {
            out.push('%');
            index += 1;
            continue;
        }
        let mut left = false;
        let mut zero = false;
        let mut plus = false;
        let mut space = false;
        let mut alternate = false;
        loop {
            match chars.get(index).copied() {
                Some('-') => {
                    left = true;
                    index += 1;
                }
                Some('0') => {
                    zero = true;
                    index += 1;
                }
                Some('+') => {
                    plus = true;
                    index += 1;
                }
                Some(' ') => {
                    space = true;
                    index += 1;
                }
                Some('#') => {
                    alternate = true;
                    index += 1;
                }
                _ => break,
            }
        }
        let mut width = String::new();
        while chars.get(index).is_some_and(char::is_ascii_digit) {
            if let Some(ch) = chars.get(index).copied() {
                width.push(ch);
            }
            index += 1;
        }
        let mut precision: Option<usize> = None;
        if chars.get(index) == Some(&'.') {
            index += 1;
            let mut digits = String::new();
            while chars.get(index).is_some_and(char::is_ascii_digit) {
                if let Some(ch) = chars.get(index).copied() {
                    digits.push(ch);
                }
                index += 1;
            }
            precision = Some(digits.parse::<usize>().unwrap_or(0));
        }
        let Some(kind) = chars.get(index).copied() else {
            break;
        };
        index += 1;
        let value = args.get(arg_index);
        let width_value = width.parse::<usize>().unwrap_or(0);
        let mut used_arg = true;
        let rendered = match kind {
            'd' | 'i' => {
                let number = value.and_then(Value::as_i64).unwrap_or(0);
                let negative = number < 0;
                let magnitude = number.unsigned_abs().to_string();
                let digits = match precision {
                    Some(p) if magnitude.len() < p => {
                        format!("{}{magnitude}", "0".repeat(p - magnitude.len()))
                    }
                    _ => magnitude,
                };
                let sign = if negative {
                    "-"
                } else if plus {
                    "+"
                } else if space {
                    " "
                } else {
                    ""
                };
                pad_formatted(sign, &digits, width_value, left, zero && !left)
            }
            'u' | 'x' | 'X' | 'o' => {
                let number = value.and_then(Value::as_i64).unwrap_or(0) as u32;
                let raw = match kind {
                    'u' => number.to_string(),
                    'o' => format!("{number:o}"),
                    'x' => format!("{number:x}"),
                    'X' => format!("{number:X}"),
                    _ => String::new(),
                };
                let digits = match precision {
                    Some(p) if raw.len() < p => format!("{}{raw}", "0".repeat(p - raw.len())),
                    _ => raw,
                };
                let prefix = if alternate {
                    match kind {
                        'x' if number != 0 => "0x",
                        'X' if number != 0 => "0X",
                        'o' if !digits.starts_with('0') => "0",
                        _ => "",
                    }
                } else {
                    ""
                };
                pad_formatted(prefix, &digits, width_value, left, zero && !left)
            }
            'c' => {
                let code = value.and_then(Value::as_i64).unwrap_or(0);
                let text = char::from_u32((code as u32) & 0xFFFF)
                    .map_or_else(String::new, |ch| ch.to_string());
                pad_formatted("", &text, width_value, left, false)
            }
            's' => {
                let mut text = value
                    .map(|value| match value {
                        Value::String(text) => text.clone(),
                        other => other.to_string_for_format(),
                    })
                    .unwrap_or_default();
                if let Some(p) = precision {
                    text = text.chars().take(p).collect();
                }
                pad_formatted("", &text, width_value, left, false)
            }
            'f' | 'F' | 'e' | 'E' | 'g' | 'G' => {
                let number = value.and_then(Value::as_f64).unwrap_or(0.0);
                let uppercase = matches!(kind, 'F' | 'E' | 'G');
                let negative = number.is_sign_negative() && !number.is_nan();
                let magnitude = number.abs();
                let body = if number.is_nan() || number.is_infinite() {
                    special_float_text(negative, number.is_nan(), uppercase)
                } else {
                    match kind {
                        'f' | 'F' => {
                            let p = precision.unwrap_or(6);
                            let mut text = format!("{magnitude:.p$}");
                            if alternate && p == 0 {
                                text.push('.');
                            }
                            text
                        }
                        'e' | 'E' => {
                            let p = precision.unwrap_or(6);
                            let raw = format!("{magnitude:.p$e}");
                            let patched = patch_exponent(&raw);
                            if uppercase {
                                patched.replace('e', "E")
                            } else {
                                patched
                            }
                        }
                        _ => format_general_float(magnitude, precision.unwrap_or(6), uppercase),
                    }
                };
                let sign = if number.is_nan() || number.is_infinite() {
                    ""
                } else if negative {
                    "-"
                } else if plus {
                    "+"
                } else if space {
                    " "
                } else {
                    ""
                };
                pad_formatted(sign, &body, width_value, left, zero && !left)
            }
            other => {
                out.push('%');
                out.push(other);
                used_arg = false;
                String::new()
            }
        };
        if used_arg {
            arg_index += 1;
        }
        out.push_str(&rendered);
        let _ = span;
    }
    Ok(out)
}

impl Value {
    fn to_string_for_format(&self) -> String {
        match self {
            Self::String(text) => text.clone(),
            Self::Bool(flag) => flag.to_string(),
            Self::Int(value) => value.to_string(),
            Self::Uint(value) => value.to_string(),
            Self::Float(value) => format_double_default(*value),
            Self::Color(value) => crate::colors::color_to_string(*value, true),
            Self::Datetime(value) => value.to_string(),
            Self::Null | Self::Void => String::new(),
            other => other.type_name().to_owned(),
        }
    }
}

pub(crate) fn string_method_ref_args(method: StringMethodId) -> &'static [usize] {
    match method {
        StringMethodId::Split => &[1],
        _ => &[],
    }
}

pub(crate) fn string_method_mutates_receiver(method: StringMethodId) -> bool {
    matches!(
        method,
        StringMethodId::Replace
            | StringMethodId::TrimLeft
            | StringMethodId::TrimRight
            | StringMethodId::Init
            | StringMethodId::Fill
    )
}

pub(crate) fn string_method(
    interp: &mut Interpreter<'_>,
    method: StringMethodId,
    text: &mut String,
    args: &mut [CallArg],
    _span: Span,
) -> Result<Value, Diagnostic> {
    use StringMethodId::*;
    let _ = interp;
    let int_at = |args: &[CallArg], index: usize, default: i64| -> i64 {
        args.get(index)
            .and_then(|arg| arg.value.as_i64())
            .unwrap_or(default)
    };
    Ok(match method {
        Length => Value::Uint(text.chars().count() as u64),
        Substr => {
            let start = int_at(args, 0, 0);
            let length = int_at(args, 1, -1);
            let chars: Vec<char> = text.chars().collect();
            if start < 0 || start as usize >= chars.len() {
                Value::String(String::new())
            } else {
                let start_index = start as usize;
                let end = if length < 0 {
                    chars.len()
                } else {
                    start_index.saturating_add(length as usize).min(chars.len())
                };
                Value::String(chars.get(start_index..end).unwrap_or(&[]).iter().collect())
            }
        }
        Find => {
            let needle = args
                .first()
                .map(|arg| match &arg.value {
                    Value::String(text) => text.clone(),
                    other => other.as_text().unwrap_or("").to_owned(),
                })
                .unwrap_or_default();
            let start = int_at(args, 1, 0).max(0) as usize;
            let chars: Vec<char> = text.chars().collect();
            let needle_chars: Vec<char> = needle.chars().collect();
            let found = if needle_chars.is_empty() {
                Some(start.min(chars.len()))
            } else if start < chars.len() && needle_chars.len() <= chars.len() {
                (start..=chars.len().saturating_sub(needle_chars.len())).find(|index| {
                    chars
                        .get(*index..index.saturating_add(needle_chars.len()))
                        .is_some_and(|slice| slice == needle_chars.as_slice())
                })
            } else {
                None
            };
            Value::Int(found.map_or(-1, |index| index as i64))
        }
        Replace => {
            let find = args
                .first()
                .map(|arg| match &arg.value {
                    Value::String(text) => text.clone(),
                    other => other.as_text().unwrap_or("").to_owned(),
                })
                .unwrap_or_default();
            let replacement = args
                .get(1)
                .map(|arg| match &arg.value {
                    Value::String(text) => text.clone(),
                    other => other.as_text().unwrap_or("").to_owned(),
                })
                .unwrap_or_default();
            if find.is_empty() {
                Value::Int(0)
            } else {
                let count = text.matches(&find).count() as i64;
                *text = text.replace(&find, &replacement);
                Value::Int(count)
            }
        }
        Split => {
            let separator_value = args.first().map(|arg| &arg.value);
            let separator = separator_value.map(separator_text).unwrap_or_default();
            let parts: Vec<Value> = if separator.is_empty() {
                text.chars()
                    .map(|ch| Value::String(ch.to_string()))
                    .collect()
            } else {
                text.split(&separator)
                    .map(|part| Value::String(part.to_owned()))
                    .collect()
            };
            let count = parts.len() as i64;
            if let Some(target) = args.get_mut(1) {
                set_array_value(&mut target.value, parts);
            }
            Value::Int(count)
        }
        TrimLeft => {
            let trimmed = text.trim_start();
            let removed = text.chars().count().saturating_sub(trimmed.chars().count()) as u64;
            *text = trimmed.to_owned();
            Value::Uint(removed)
        }
        TrimRight => {
            let trimmed = text.trim_end();
            let removed = text.chars().count().saturating_sub(trimmed.chars().count()) as u64;
            *text = trimmed.to_owned();
            Value::Uint(removed)
        }
        Init => {
            let count = int_at(args, 0, 0).max(0) as usize;
            let code = int_at(args, 1, 0).max(0) as u32;
            let ch = char::from_u32(code).unwrap_or('\u{FFFD}');
            *text = std::iter::repeat_n(ch, count.min(10_000_000)).collect();
            Value::Bool(true)
        }
        Fill => {
            let code = int_at(args, 0, 0).max(0) as u32;
            let ch = char::from_u32(code).unwrap_or('\u{FFFD}');
            let count = text.chars().count();
            *text = std::iter::repeat_n(ch, count.min(10_000_000)).collect();
            Value::Bool(true)
        }
        Reserve => {
            let _size = int_at(args, 0, 0);
            Value::Bool(true)
        }
        Compare => {
            let other = args
                .first()
                .map(|arg| match &arg.value {
                    Value::String(text) => text.clone(),
                    value => value.as_text().unwrap_or("").to_owned(),
                })
                .unwrap_or_default();
            let case_sensitive = args.get(1).map(|arg| arg.value.truthy()).unwrap_or(true);
            Value::Int(match compare_mql_strings(text, &other, case_sensitive) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            })
        }
    })
}

fn ensure_level(
    metadata: &mut crate::indicator::IndicatorMetadata,
    index: i64,
) -> Option<&mut crate::indicator::IndicatorLevel> {
    if index < 0 {
        return None;
    }
    let index = index as usize;
    while metadata.levels.len() <= index {
        metadata.levels.push(crate::indicator::IndicatorLevel {
            value: 0.0,
            color: metadata.level_color,
            style: metadata.level_style,
            width: metadata.level_width,
        });
    }
    metadata.levels.get_mut(index)
}

fn select_bars(bars: &[Bar], start_value: &Value, count: i64) -> Vec<Bar> {
    if bars.is_empty() || count <= 0 {
        return Vec::new();
    }
    let count = count as usize;
    match start_value {
        Value::Datetime(time) => {
            let start = bars
                .iter()
                .position(|bar| bar.time >= *time)
                .unwrap_or(bars.len());
            bars.iter().skip(start).take(count).copied().collect()
        }
        other => {
            let start = other.as_i64().unwrap_or(0);
            if start < 0 || start as usize >= bars.len() {
                return Vec::new();
            }
            let end = bars.len() - start as usize;
            let begin = end.saturating_sub(count);
            bars.iter().skip(begin).take(end - begin).copied().collect()
        }
    }
}

fn bars_for(interp: &Interpreter<'_>, symbol: &str, period: i32) -> Option<Vec<Bar>> {
    interp
        .host_ref()
        .bars(symbol, period)
        .map(|bars| bars.to_vec())
}

fn make_indicator_handle(
    interp: &mut Interpreter<'_>,
    symbol: String,
    period: i32,
    buffers: Vec<Vec<f64>>,
) -> Value {
    let id = interp.indicator.next_handle;
    interp.indicator.next_handle = id.saturating_add(1);
    interp.indicator.handles.insert(
        id,
        IndicatorHandle {
            id,
            symbol,
            period,
            buffers,
        },
    );
    Value::Int(id)
}

fn applied_prices(bars: &[Bar], applied_price: i32) -> Vec<f64> {
    bars.iter()
        .map(|bar| match applied_price {
            2 => bar.open,
            3 => bar.high,
            4 => bar.low,
            5 => (bar.high + bar.low) / 2.0,
            6 => (bar.high + bar.low + bar.close) / 3.0,
            7 => (bar.high + bar.low + 2.0 * bar.close) / 4.0,
            _ => bar.close,
        })
        .collect()
}

fn apply_shift(values: &mut [f64], shift: i64) {
    if shift == 0 || values.is_empty() {
        return;
    }
    let len = values.len();
    if shift > 0 {
        let shift = shift as usize;
        if shift >= len {
            for value in values.iter_mut() {
                *value = 0.0;
            }
            return;
        }
        for index in (shift..len).rev() {
            if let (Some(src), Some(dst)) =
                (values.get(index - shift).copied(), values.get_mut(index))
            {
                *dst = src;
            }
        }
        for value in values.iter_mut().take(shift) {
            *value = 0.0;
        }
    } else {
        let shift = (-shift) as usize;
        if shift >= len {
            for value in values.iter_mut() {
                *value = 0.0;
            }
            return;
        }
        for index in 0..(len - shift) {
            if let (Some(src), Some(dst)) =
                (values.get(index + shift).copied(), values.get_mut(index))
            {
                *dst = src;
            }
        }
        for value in values.iter_mut().skip(len - shift) {
            *value = 0.0;
        }
    }
}

fn sma_values(values: &[f64], period: usize) -> Vec<f64> {
    let mut out = vec![0.0; values.len()];
    if period == 0 {
        return out;
    }
    let mut sum = 0.0;
    for (index, value) in values.iter().enumerate() {
        sum += *value;
        if index >= period
            && let Some(old) = values.get(index - period)
        {
            sum -= *old;
        }
        if index + 1 >= period
            && let Some(slot) = out.get_mut(index)
        {
            *slot = sum / period as f64;
        }
    }
    out
}

fn ema_values(values: &[f64], period: usize) -> Vec<f64> {
    let mut out = vec![0.0; values.len()];
    if period == 0 || values.is_empty() {
        return out;
    }
    let k = 2.0 / (period as f64 + 1.0);
    let mut prev = values.first().copied().unwrap_or(0.0);
    for (index, value) in values.iter().enumerate() {
        prev = if index == 0 {
            *value
        } else {
            *value * k + prev * (1.0 - k)
        };
        if let Some(slot) = out.get_mut(index) {
            *slot = prev;
        }
    }
    out
}

fn smma_values(values: &[f64], period: usize) -> Vec<f64> {
    let mut out = vec![0.0; values.len()];
    if period == 0 || values.is_empty() {
        return out;
    }
    let mut sum = 0.0;
    let mut prev = 0.0;
    for (index, value) in values.iter().enumerate() {
        if index < period {
            sum += *value;
            if index + 1 == period {
                prev = sum / period as f64;
                if let Some(slot) = out.get_mut(index) {
                    *slot = prev;
                }
            }
            continue;
        }
        prev = prev + (*value - prev) / period as f64;
        if let Some(slot) = out.get_mut(index) {
            *slot = prev;
        }
    }
    out
}

fn lwma_values(values: &[f64], period: usize) -> Vec<f64> {
    let mut out = vec![0.0; values.len()];
    if period == 0 {
        return out;
    }
    let weight_sum = (period * (period + 1) / 2) as f64;
    for index in 0..values.len() {
        if index + 1 < period {
            continue;
        }
        let start = index + 1 - period;
        let mut total = 0.0;
        for offset in 0..period {
            if let Some(value) = values.get(start + offset) {
                total += *value * (offset + 1) as f64;
            }
        }
        if let Some(slot) = out.get_mut(index) {
            *slot = total / weight_sum;
        }
    }
    out
}

fn moving_average_values(values: &[f64], period: usize, method: i32) -> Vec<f64> {
    match method {
        1 => ema_values(values, period),
        2 => smma_values(values, period),
        3 => lwma_values(values, period),
        _ => sma_values(values, period),
    }
}

fn rsi_values(values: &[f64], period: usize) -> Vec<f64> {
    let mut out = vec![0.0; values.len()];
    if period == 0 || values.len() <= period {
        return out;
    }
    let mut gain = 0.0;
    let mut loss = 0.0;
    for index in 1..=period {
        let Some(change) = values
            .get(index)
            .zip(values.get(index - 1))
            .map(|(a, b)| a - b)
        else {
            continue;
        };
        if change > 0.0 {
            gain += change;
        } else {
            loss -= change;
        }
    }
    let mut avg_gain = gain / period as f64;
    let mut avg_loss = loss / period as f64;
    let compute = |gain: f64, loss: f64| -> f64 {
        if loss == 0.0 {
            100.0
        } else if gain == 0.0 {
            0.0
        } else {
            100.0 - 100.0 / (1.0 + gain / loss)
        }
    };
    if let Some(slot) = out.get_mut(period) {
        *slot = compute(avg_gain, avg_loss);
    }
    for index in (period + 1)..values.len() {
        let Some(change) = values
            .get(index)
            .zip(values.get(index - 1))
            .map(|(a, b)| a - b)
        else {
            continue;
        };
        let gain = if change > 0.0 { change } else { 0.0 };
        let loss = if change < 0.0 { -change } else { 0.0 };
        avg_gain = (avg_gain * (period - 1) as f64 + gain) / period as f64;
        avg_loss = (avg_loss * (period - 1) as f64 + loss) / period as f64;
        if let Some(slot) = out.get_mut(index) {
            *slot = compute(avg_gain, avg_loss);
        }
    }
    out
}

fn true_ranges(bars: &[Bar]) -> Vec<f64> {
    let mut out = vec![0.0; bars.len()];
    for (index, bar) in bars.iter().enumerate() {
        let range = bar.high - bar.low;
        let prev_close = if index > 0 {
            bars.get(index - 1).map_or(bar.close, |prev| prev.close)
        } else {
            bar.close
        };
        let tr = range
            .max((bar.high - prev_close).abs())
            .max((bar.low - prev_close).abs());
        if let Some(slot) = out.get_mut(index) {
            *slot = tr;
        }
    }
    out
}

fn atr_values(bars: &[Bar], period: usize, method: i32) -> Vec<f64> {
    let tr = true_ranges(bars);
    moving_average_values(&tr, period, method)
}

fn stochastic_parts(bars: &[Bar], period: usize, price_field: i64) -> (Vec<f64>, Vec<f64>) {
    let mut numerator = vec![0.0; bars.len()];
    let mut denominator = vec![0.0; bars.len()];
    if period == 0 {
        return (numerator, denominator);
    }
    for index in 0..bars.len() {
        if index + 1 < period {
            continue;
        }
        let start = index + 1 - period;
        let mut highest = f64::NEG_INFINITY;
        let mut lowest = f64::INFINITY;
        for j in start..=index {
            if let Some(bar) = bars.get(j) {
                let (high, low) = if price_field == 1 {
                    (bar.close, bar.close)
                } else {
                    (bar.high, bar.low)
                };
                highest = highest.max(high);
                lowest = lowest.min(low);
            }
        }
        let close = bars.get(index).map_or(0.0, |bar| bar.close);
        if highest > lowest {
            if let Some(slot) = numerator.get_mut(index) {
                *slot = close - lowest;
            }
            if let Some(slot) = denominator.get_mut(index) {
                *slot = highest - lowest;
            }
        }
    }
    (numerator, denominator)
}

fn adx_values(bars: &[Bar], period: usize) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let mut plus_ratio = vec![0.0; bars.len()];
    let mut minus_ratio = vec![0.0; bars.len()];
    for index in 1..bars.len() {
        if let (Some(bar), Some(prev)) = (bars.get(index), bars.get(index - 1)) {
            let tr = (bar.high - bar.low)
                .max((bar.high - prev.close).abs())
                .max((bar.low - prev.close).abs());
            if tr > 0.0 {
                let up = bar.high - prev.high;
                let down = prev.low - bar.low;
                let plus = if up > down && up > 0.0 { up } else { 0.0 };
                let minus = if down > up && down > 0.0 { down } else { 0.0 };
                if let Some(slot) = plus_ratio.get_mut(index) {
                    *slot = 100.0 * plus / tr;
                }
                if let Some(slot) = minus_ratio.get_mut(index) {
                    *slot = 100.0 * minus / tr;
                }
            }
        }
    }
    let plus_di = ema_values(&plus_ratio, period);
    let minus_di = ema_values(&minus_ratio, period);
    let mut dx = vec![0.0; bars.len()];
    for index in 0..bars.len() {
        let p = plus_di.get(index).copied().unwrap_or(0.0);
        let m = minus_di.get(index).copied().unwrap_or(0.0);
        if p + m > 0.0
            && let Some(slot) = dx.get_mut(index)
        {
            *slot = 100.0 * (p - m).abs() / (p + m);
        }
    }
    let adx = ema_values(&dx, period);
    (adx, plus_di, minus_di)
}

fn sar_values(bars: &[Bar], step: f64, maximum: f64) -> Vec<f64> {
    let mut out = vec![0.0; bars.len()];
    let Some(first) = bars.first().copied() else {
        return out;
    };
    let step = if step > 0.0 { step } else { 0.02 };
    let maximum = if maximum > step { maximum } else { 0.2 };
    let mut bullish = bars
        .get(1)
        .is_some_and(|second| second.close >= first.close);
    let mut af = step;
    let mut ep = if bullish { first.high } else { first.low };
    let mut sar = if bullish { first.low } else { first.high };
    if let Some(slot) = out.first_mut() {
        *slot = sar;
    }
    for index in 1..bars.len() {
        let Some(bar) = bars.get(index) else {
            continue;
        };
        sar += af * (ep - sar);
        if bullish {
            if bar.low < sar {
                bullish = false;
                sar = ep;
                ep = bar.low;
                af = step;
            } else if bar.high > ep {
                ep = bar.high;
                af = (af + step).min(maximum);
            }
        } else if bar.high > sar {
            bullish = true;
            sar = ep;
            ep = bar.high;
            af = step;
        } else if bar.low < ep {
            ep = bar.low;
            af = (af + step).min(maximum);
        }
        if let Some(slot) = out.get_mut(index) {
            *slot = sar;
        }
    }
    out
}

fn select_values(values: &[f64], start_value: &Value, count: i64) -> Vec<f64> {
    if values.is_empty() || count <= 0 {
        return Vec::new();
    }
    let count = count as usize;
    match start_value {
        Value::Datetime(_) => {
            let start = values.len().saturating_sub(count);
            values.iter().skip(start).copied().collect()
        }
        other => {
            let start = other.as_i64().unwrap_or(0);
            if start < 0 || start as usize >= values.len() {
                return Vec::new();
            }
            let end = values.len() - start as usize;
            let begin = end.saturating_sub(count);
            values
                .iter()
                .skip(begin)
                .take(end - begin)
                .copied()
                .collect()
        }
    }
}

fn select_handle_values(
    values: &[f64],
    bars: Option<&[Bar]>,
    start_value: &Value,
    count: i64,
) -> Vec<f64> {
    if let Value::Datetime(start_time) = start_value {
        let Some(bars) = bars else {
            return Vec::new();
        };
        if bars.len() != values.len() || count <= 0 {
            return Vec::new();
        }
        let Some(index) = bars.iter().position(|bar| bar.time >= *start_time) else {
            return Vec::new();
        };
        return values
            .iter()
            .skip(index)
            .take(count as usize)
            .copied()
            .collect();
    }
    select_values(values, start_value, count)
}

struct ScopedHost<'a> {
    inner: &'a dyn Host,
    symbol: String,
    period: i32,
}

impl Host for ScopedHost<'_> {
    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }
    fn tick_ms(&self) -> i64 {
        self.inner.tick_ms()
    }
    fn microsecond_count(&self) -> u64 {
        self.inner.microsecond_count()
    }
    fn is_stopped(&self) -> bool {
        self.inner.is_stopped()
    }
    fn chart_id(&self) -> i64 {
        self.inner.chart_id()
    }
    fn symbol(&self) -> &str {
        &self.symbol
    }
    fn period(&self) -> i32 {
        self.period
    }
    fn digits(&self) -> i32 {
        self.inner.digits()
    }
    fn point(&self) -> f64 {
        self.inner.point()
    }
    fn bars(&self, symbol: &str, period: i32) -> Option<&[Bar]> {
        self.inner.bars(symbol, period)
    }
    fn symbol_info_double(&self, symbol: &str, property: i32) -> Option<f64> {
        self.inner.symbol_info_double(symbol, property)
    }
    fn symbol_info_integer(&self, symbol: &str, property: i32) -> Option<i64> {
        self.inner.symbol_info_integer(symbol, property)
    }
    fn symbol_info_string(&self, symbol: &str, property: i32) -> Option<String> {
        self.inner.symbol_info_string(symbol, property)
    }
    fn custom_indicator_source(&self, name: &str) -> Option<&str> {
        self.inner.custom_indicator_source(name)
    }
}

#[derive(Clone, Copy)]
enum PropertyKind {
    Integer,
    Double,
    String,
}

fn normalize_chart_id(interp: &Interpreter<'_>, chart_id: i64) -> i64 {
    if chart_id == 0 {
        interp.host_ref().chart_id()
    } else {
        chart_id
    }
}

fn parse_chart_and_name(
    interp: &Interpreter<'_>,
    args: &[CallArg],
    span: Span,
) -> Result<(i64, String, usize), Diagnostic> {
    if matches!(args.first().map(|arg| &arg.value), Some(Value::String(_))) {
        Ok((
            normalize_chart_id(interp, interp.host_ref().chart_id()),
            string(args, 0, span)?,
            1,
        ))
    } else {
        let chart_id = normalize_chart_id(interp, integer(args, 0, span)?);
        let name = string(args, 1, span)?;
        Ok((chart_id, name, 2))
    }
}

fn find_object_index(interp: &Interpreter<'_>, chart_id: i64, name: &str) -> Option<usize> {
    interp
        .chart
        .objects
        .iter()
        .position(|object| object.chart_id == chart_id && object.name == name)
}

fn parse_chart_filter(
    interp: &Interpreter<'_>,
    args: &[CallArg],
    span: Span,
) -> Result<(i64, i32), Diagnostic> {
    if args.is_empty() {
        return Ok((interp.host_ref().chart_id(), -1));
    }
    if args.len() >= 2 {
        let chart_id = normalize_chart_id(interp, integer(args, 0, span)?);
        let type_filter = integer(args, 1, span)? as i32;
        return Ok((chart_id, type_filter));
    }
    let first = integer(args, 0, span)?;
    if first < 0 {
        Ok((interp.host_ref().chart_id(), first as i32))
    } else {
        Ok((normalize_chart_id(interp, first), -1))
    }
}

fn set_object_property(
    interp: &mut Interpreter<'_>,
    args: &[CallArg],
    span: Span,
    kind: PropertyKind,
) -> Result<bool, Diagnostic> {
    let (chart_id, name, idx) = parse_chart_and_name(interp, args, span)?;
    let property = integer(args, idx, span)? as i32;
    if !object_property_supported(property) {
        push_chart_warning(
            interp,
            span,
            format!(
                "object property {} ({}) is not mapped; stored in the neutral property map",
                object_property_name(property),
                property
            ),
        );
    }
    let remaining = args.len().saturating_sub(idx + 1);
    let (modifier, value_index) = if remaining >= 2 {
        (integer(args, idx + 1, span)? as i32, idx + 2)
    } else {
        (0, idx + 1)
    };
    let Some(object_index) = find_object_index(interp, chart_id, &name) else {
        return Ok(false);
    };
    let Some(object) = interp.chart.objects.get_mut(object_index) else {
        return Ok(false);
    };
    match kind {
        PropertyKind::Integer => {
            object.set_integer(property, modifier, integer(args, value_index, span)?)
        }
        PropertyKind::Double => {
            object.set_double(property, modifier, number(args, value_index, span)?)
        }
        PropertyKind::String => {
            object.set_string(property, modifier, string(args, value_index, span)?)
        }
    }
    interp.push_output(RuntimeOutput::ChartObjectChanged(name));
    Ok(true)
}

fn get_object_property(
    interp: &mut Interpreter<'_>,
    args: &[CallArg],
    span: Span,
    kind: PropertyKind,
) -> Result<Value, Diagnostic> {
    let (chart_id, name, idx) = parse_chart_and_name(interp, args, span)?;
    let property = integer(args, idx, span)? as i32;
    if !object_property_supported(property) {
        push_chart_warning(
            interp,
            span,
            format!(
                "object property {} ({}) is not mapped; returning the neutral fallback value",
                object_property_name(property),
                property
            ),
        );
    }
    let modifier = if args.len() > idx + 1 {
        integer(args, idx + 1, span)? as i32
    } else {
        0
    };
    let object = find_object_index(interp, chart_id, &name)
        .and_then(|index| interp.chart.objects.get(index));
    Ok(match kind {
        PropertyKind::Integer => Value::Int(
            object
                .and_then(|object| object.integer_property(property, modifier))
                .unwrap_or(0),
        ),
        PropertyKind::Double => Value::Float(
            object
                .and_then(|object| object.double_property(property, modifier))
                .unwrap_or(0.0),
        ),
        PropertyKind::String => Value::String(
            object
                .and_then(|object| object.string_property(property, modifier))
                .unwrap_or("")
                .to_owned(),
        ),
    })
}

fn object_time_for_value(object: &ChartObject, value: f64) -> i64 {
    let Some(first) = object.points.first().copied() else {
        return 0;
    };
    let Some(second) = object.points.get(1).copied() else {
        return first.0;
    };
    if (second.1 - first.1).abs() < f64::EPSILON {
        return first.0;
    }
    let ratio = (value - first.1) / (second.1 - first.1);
    first.0 + (ratio * (second.0 - first.0) as f64) as i64
}

fn object_value_for_time(object: &ChartObject, time: i64) -> f64 {
    let Some(first) = object.points.first().copied() else {
        return 0.0;
    };
    let Some(second) = object.points.get(1).copied() else {
        return first.1;
    };
    if second.0 == first.0 {
        return first.1;
    }
    let ratio = (time - first.0) as f64 / (second.0 - first.0) as f64;
    first.1 + ratio * (second.1 - first.1)
}

fn chart_property_head(
    interp: &Interpreter<'_>,
    args: &[CallArg],
    span: Span,
) -> Result<(i64, i32), Diagnostic> {
    let chart_id = normalize_chart_id(interp, integer(args, 0, span)?);
    let property = integer(args, 1, span)? as i32;
    Ok((chart_id, property))
}

fn push_chart_warning(interp: &mut Interpreter<'_>, span: Span, message: String) {
    let diagnostic = Diagnostic::warning(Code::UnsupportedFeature, span, message);
    interp.push_output(RuntimeOutput::Warning(diagnostic));
}
