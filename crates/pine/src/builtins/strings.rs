//! `str.*` except `str.tostring` (which is `number_format`), ported from `Builtins/PineStrings.swift`.
//! A "character" is a Unicode scalar here; Swift counted grapheme clusters, which only differs for
//! combining marks and emoji sequences.

use std::borrow::Cow;

use super::decimal_pattern::{DecimalPattern, Gathered};
use super::number_format::{self, Refused};
use super::regex_lite::Regex;
use crate::runtime::string_limit::{self, Text, TooLong};
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

/// TradingView's words for a number slot whose value is not one.
const NOT_A_NUMBER: &str = "Cannot format given Object as a Number";

const PREDICATES: [&str; 3] = ["str.contains", "str.startswith", "str.endswith"];

/// Every `str.*` function this module computes.
pub const SUPPORTED: [&str; 17] = [
    "str.replace",
    "str.pos",
    "str.length",
    "str.upper",
    "str.lower",
    "str.trim",
    "str.contains",
    "str.startswith",
    "str.endswith",
    "str.replace_all",
    "str.substring",
    "str.match",
    "str.repeat",
    "str.tonumber",
    "str.format",
    "str.tostring",
    "str.split",
];

pub fn call(
    name: &str,
    values: &[RuntimeValue],
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let text = |index: usize| values.get(index).and_then(RuntimeValue::text_value);
    let Some(subject) = text(0) else {
        // `na` (or a non-string) in, `na` out — except the predicates, which are false.
        return Ok(if PREDICATES.contains(&name) {
            RuntimeValue::Bool(false)
        } else {
            RuntimeValue::Na
        });
    };
    let value = match name {
        "str.length" => RuntimeValue::Int(subject.chars().count() as i64),
        "str.upper" => RuntimeValue::String(subject.to_uppercase()),
        "str.lower" => RuntimeValue::String(subject.to_lowercase()),
        "str.trim" => RuntimeValue::String(subject.trim().to_owned()),
        "str.contains" => RuntimeValue::Bool(
            text(1).is_some_and(|needle| needle.is_empty() || subject.contains(needle)),
        ),
        "str.startswith" => {
            RuntimeValue::Bool(text(1).is_some_and(|prefix| subject.starts_with(prefix)))
        }
        "str.endswith" => {
            RuntimeValue::Bool(text(1).is_some_and(|suffix| subject.ends_with(suffix)))
        }
        // str.replace(source, target, replacement, occurrence): only the occurrence-th match (from 0).
        "str.replace" => match (text(1), text(2)) {
            (Some(target), Some(replacement)) if !target.is_empty() => {
                let occurrence = values
                    .get(3)
                    .and_then(RuntimeValue::int_value)
                    .map_or(0, |n| n.max(0) as usize);
                match subject.match_indices(target).nth(occurrence) {
                    Some((at, _)) => RuntimeValue::String(format!(
                        "{}{}{}",
                        &subject[..at],
                        replacement,
                        &subject[at + target.len()..]
                    )),
                    None => RuntimeValue::String(subject.to_owned()),
                }
            }
            _ => RuntimeValue::String(subject.to_owned()),
        },
        // str.pos(source, str): the character index of the first match, `na` when there is none.
        "str.pos" => text(1)
            .and_then(|needle| subject.find(needle))
            .map_or(RuntimeValue::Na, |byte| {
                RuntimeValue::Int(subject[..byte].chars().count() as i64)
            }),
        "str.replace_all" => match (text(1), text(2)) {
            (Some(target), Some(replacement)) if !target.is_empty() => RuntimeValue::String(
                replace_all(subject, target, replacement).map_err(|too_long| too_long.at(range))?,
            ),
            _ => RuntimeValue::String(subject.to_owned()),
        },
        "str.substring" => substring(subject, values, range)?,
        "str.match" => RuntimeValue::String(first_match(text(1), subject)),
        "str.repeat" => {
            // str.repeat(source, repeat, separator = ""): `na` for a negative count, "" for zero.
            let Some(count) = values
                .get(1)
                .and_then(RuntimeValue::int_value)
                .filter(|c| *c >= 0)
            else {
                return Ok(RuntimeValue::Na);
            };
            let separator = text(2).unwrap_or("");
            RuntimeValue::String(
                repeat(subject, count, separator).map_err(|too_long| too_long.at(range))?,
            )
        }
        "str.tonumber" => subject
            .trim()
            .parse::<f64>()
            .ok()
            .map_or(RuntimeValue::Na, RuntimeValue::Float),
        _ => {
            return Err(Diagnostic::error(
                "PINE4007",
                DiagnosticCategory::Runtime,
                format!("Unknown or unsupported function '{name}'."),
                range,
            ));
        }
    };
    string_limit::checked(value).map_err(|too_long| too_long.at(range))
}

/// `subject` with every `target` replaced, measured before it is built.
fn replace_all(subject: &str, target: &str, replacement: &str) -> Result<String, TooLong> {
    // The matches cannot be more than fit, which settles nearly every call without counting them.
    let most = (subject.len() / target.len()).saturating_mul(replacement.len());
    if subject.len().saturating_add(most) > string_limit::MAX_LENGTH {
        let matches = subject.matches(target).count();
        let kept = subject.chars().count() - matches * target.chars().count();
        let added = matches.saturating_mul(replacement.chars().count());
        string_limit::length(kept.saturating_add(added))?;
    }
    Ok(subject.replace(target, replacement))
}

/// `count` copies of `subject` with `separator` between them, measured before it is built.
fn repeat(subject: &str, count: i64, separator: &str) -> Result<String, TooLong> {
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    let length = count
        .saturating_mul(subject.chars().count())
        .saturating_add(
            count
                .saturating_sub(1)
                .saturating_mul(separator.chars().count()),
        );
    string_limit::length(length)?;
    // Nothing to write, however high the count.
    if length == 0 {
        return Ok(String::new());
    }
    let mut text = subject.to_owned();
    text.push_str(&format!("{separator}{subject}").repeat(count - 1));
    Ok(text)
}

fn substring(
    subject: &str,
    values: &[RuntimeValue],
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    let characters: Vec<char> = subject.chars().collect();
    let out_of_range = |which: &str| {
        Diagnostic::error(
            "PINE4016",
            DiagnosticCategory::Runtime,
            format!("str.substring {which} index is out of range."),
            range,
        )
    };
    let begin = values
        .get(1)
        .and_then(RuntimeValue::int_value)
        .filter(|begin| *begin >= 0 && *begin as usize <= characters.len())
        .ok_or_else(|| out_of_range("begin"))? as usize;
    let end = if values.len() > 2 {
        values[2].int_value().unwrap_or(characters.len() as i64)
    } else {
        characters.len() as i64
    };
    if end < begin as i64 || end as usize > characters.len() {
        return Err(out_of_range("end"));
    }
    Ok(RuntimeValue::String(
        characters[begin..end as usize].iter().collect(),
    ))
}

/// An argument of `str.format()` or `log.*()`. An array comes with its items, so that only a slot
/// that names it writes them, as far as the text may go.
pub enum Filling<'a> {
    Value(&'a RuntimeValue),
    Array(&'a [RuntimeValue]),
}

/// A part of a filled template.
enum Piece<'a> {
    Text(Cow<'a, str>),
    Items(&'a [RuntimeValue]),
}

/// What one slot writes, or why TradingView stops the script instead.
fn fill_slot<'a>(values: &[Filling<'a>], slot: &Slot) -> Result<Piece<'a>, String> {
    let value = match values.get(slot.index) {
        // A slot with no argument is written as its number alone.
        None => return Ok(Piece::Text(format!("{{{}}}", slot.index).into())),
        Some(Filling::Array(items)) if !matches!(slot.kind, SlotKind::Number(_)) => {
            return Ok(Piece::Items(items));
        }
        Some(Filling::Array(_)) => return Err(NOT_A_NUMBER.to_owned()),
        Some(Filling::Value(value)) => *value,
    };
    let text = match &slot.kind {
        SlotKind::Plain => Ok(number_format::message(value)),
        SlotKind::Number(pattern) => match value {
            RuntimeValue::Int(_) | RuntimeValue::Float(_) | RuntimeValue::Na => {
                Ok(number_format::message_number(value, pattern))
            }
            _ => Err(NOT_A_NUMBER.to_owned()),
        },
        // Not modelled: the value is written as it is.
        SlotKind::Other => Ok(number_format::text(value, 0.0)),
    };
    text.map(|text| Piece::Text(text.into()))
}

enum SlotKind<'a> {
    Plain,
    /// With the pattern of its style, read with the template: TradingView refuses a wrong one
    /// whatever the slot's value is.
    Number(DecimalPattern<'a>),
    /// `date`, `time` and `choice`.
    Other,
}

/// `{index}`, `{index,type}` or `{index,type,style}`.
struct Slot<'a> {
    index: usize,
    kind: SlotKind<'a>,
}

impl<'a> Slot<'a> {
    /// From the three parts between the braces.
    fn read([index, kind, style]: [&'a str; 3]) -> Result<Self, String> {
        // Java reads the index as a 32-bit int.
        let number: i32 = index
            .parse()
            .map_err(|_| format!("can't parse argument number: {index}"))?;
        let number =
            usize::try_from(number).map_err(|_| format!("negative argument number: {number}"))?;
        let named = |name: &str| kind.trim().eq_ignore_ascii_case(name);
        let kind = if named("") {
            SlotKind::Plain
        } else if named("number") {
            SlotKind::Number(number_format::message_pattern(style)?)
        } else if ["date", "time", "choice"].into_iter().any(named) {
            SlotKind::Other
        } else {
            return Err(format!("unknown format type: {kind}"));
        };
        Ok(Self {
            index: number,
            kind,
        })
    }
}

/// A template as TradingView reads it, which is Java's `MessageFormat`: the text before each slot
/// with the slot, then the text after the last. A `'` starts or ends a stretch where braces are
/// plain text and is not written itself; `''` writes one.
struct Template<'a> {
    slots: Vec<(Cow<'a, str>, Slot<'a>)>,
    tail: Cow<'a, str>,
}

impl<'a> Template<'a> {
    /// The one reading of a template, for writing it and for checking it.
    fn read(template: &'a str) -> Result<Self, String> {
        let mut slots = Vec::new();
        let mut text = Gathered::new(template);
        // Where the index, type and style of the slot being read start and end, and which of them
        // is being read: `None` outside a slot.
        let mut parts = [(0, 0); 3];
        let mut part = None;
        let mut quoted = false;
        let mut depth = 0;
        let mut characters = template.char_indices().peekable();
        while let Some((at, c)) = characters.next() {
            let Some(current) = part else {
                match c {
                    '\'' => match characters.next_if(|(_, next)| *next == '\'') {
                        Some((second, quote)) => text.push(second, quote),
                        None => quoted = !quoted,
                    },
                    '{' if !quoted => {
                        part = Some(0);
                        parts = [(0, 0); 3];
                    }
                    _ => text.push(at, c),
                }
                continue;
            };
            // Inside a slot the quotes stay: the style is a pattern, which reads them itself.
            if quoted {
                quoted = c != '\'';
            } else {
                match c {
                    ',' if current < 2 => {
                        part = Some(current + 1);
                        continue;
                    }
                    '}' if depth == 0 => {
                        let slot = Slot::read(parts.map(|(start, end)| &template[start..end]))?;
                        slots.push((text.take(), slot));
                        part = None;
                        continue;
                    }
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    // Spaces before the type are dropped; the index and style keep theirs.
                    ' ' if current == 1 && parts[1].0 == parts[1].1 => continue,
                    '\'' => quoted = true,
                    _ => {}
                }
            }
            let (start, end) = &mut parts[current];
            if start == end {
                *start = at;
            }
            *end = at + c.len_utf8();
        }
        if part.is_some() {
            return Err("Unmatched braces in the pattern.".to_owned());
        }
        Ok(Self {
            slots,
            tail: text.take(),
        })
    }
}

/// `str.format(formatString, arg0, …)`: `na` where the format string is.
pub fn formatted(values: &[Filling]) -> Result<RuntimeValue, Refused> {
    let text = match values.split_first() {
        Some((Filling::Value(RuntimeValue::String(template)), rest)) => {
            format_template(template, rest)?
        }
        Some((Filling::Array(_), rest)) => {
            format_template(&format_template("{0}", &values[..1])?, rest)?
        }
        _ => return Ok(RuntimeValue::Na),
    };
    Ok(RuntimeValue::String(text))
}

/// `str.format("{0} of {1,number,#.##}", a, b)`: `{n}` inserts the n-th argument and
/// `{n,number,style}` formats it with a style (`integer`, `percent`, `currency`) or a number
/// pattern. `Err` is why TradingView stops the script.
fn format_template(template: &str, values: &[Filling]) -> Result<String, Refused> {
    let mut text = Text::default();
    fill::<Refused>(template, values, |piece| {
        match piece {
            Piece::Text(part) => text.push(&part)?,
            Piece::Items(items) => {
                number_format::write_message_items(items, |part| text.push(part))?;
            }
        }
        Ok(())
    })?;
    Ok(text.finish())
}

/// [`format_template`] for a `log.*()` message, which is not a string a script keeps: a long one is
/// cut (`logs::MESSAGE_LIMIT`) instead of stopping the script, so what comes after the part that is
/// shown is not kept either.
pub fn format_message(template: &str, values: &[Filling]) -> Result<String, String> {
    let mut message = String::new();
    let mut keep = |part: &str| {
        if message.len() > string_limit::MAX_LENGTH {
            return Err(TooLong);
        }
        message.push_str(part);
        Ok(())
    };
    fill::<String>(template, values, |piece| {
        // The rest of the template is still read, as it can stop the script.
        let _ = match piece {
            Piece::Text(part) => keep(&part),
            Piece::Items(items) => number_format::write_message_items(items, &mut keep),
        };
        Ok(())
    })?;
    Ok(message)
}

/// Gives `write` a filled template piece by piece.
fn fill<E: From<String>>(
    template: &str,
    values: &[Filling],
    mut write: impl FnMut(Piece) -> Result<(), E>,
) -> Result<(), E> {
    let template = Template::read(template)?;
    for (text, slot) in &template.slots {
        write(Piece::Text(Cow::Borrowed(text)))?;
        write(fill_slot(values, slot)?)?;
    }
    write(Piece::Text(template.tail))
}

/// What [`format_message`] would refuse, without writing the text. Only a slot that names a type
/// can be refused for its value, so a plain one costs nothing more.
pub fn check_template(template: &str, values: &[Filling]) -> Result<(), String> {
    for (_, slot) in Template::read(template)?.slots {
        if !matches!(slot.kind, SlotKind::Plain) {
            fill_slot(values, &slot)?;
        }
    }
    Ok(())
}

/// The diagnostic of a template [`format_template`] refused.
pub fn format_error(message: String, range: SourceRange) -> Diagnostic {
    Diagnostic::error("PINE4042", DiagnosticCategory::Runtime, message, range)
}

/// `str.match(source, regex)`: the first substring the regular expression matches, or an empty
/// string when nothing matches or the expression is invalid.
fn first_match(pattern: Option<&str>, subject: &str) -> String {
    pattern
        .and_then(Regex::new)
        .and_then(|expression| expression.first_match(subject).map(str::to_owned))
        .unwrap_or_default()
}

/// `str.split(source, separator)` as the pieces; an empty separator splits into characters.
pub fn split(subject: &str, separator: &str) -> Vec<String> {
    if separator.is_empty() {
        subject.chars().map(String::from).collect()
    } else {
        subject.split(separator).map(str::to_owned).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RuntimeValue::{Bool, Float, Int, Na};

    fn s(text: &str) -> RuntimeValue {
        RuntimeValue::String(text.to_owned())
    }

    fn fillings(values: &[RuntimeValue]) -> Vec<Filling<'_>> {
        values.iter().map(Filling::Value).collect()
    }

    fn format_template(template: &str, values: &[RuntimeValue]) -> Result<String, Refused> {
        super::format_template(template, &fillings(values))
    }

    fn format_message(template: &str, values: &[RuntimeValue]) -> Result<String, String> {
        super::format_message(template, &fillings(values))
    }

    fn run(name: &str, values: &[RuntimeValue]) -> RuntimeValue {
        call(name, values, SourceRange::ZERO).expect("no diagnostic")
    }

    #[test]
    fn a_missing_subject_is_na_but_the_predicates_are_false() {
        assert_eq!(run("str.upper", &[Na]), Na);
        assert_eq!(
            run("str.length", &[Int(3)]),
            Na,
            "a non-string is not a subject"
        );
        assert_eq!(run("str.contains", &[Na, s("a")]), Bool(false));
        assert_eq!(run("str.startswith", &[]), Bool(false));
        assert_eq!(run("str.endswith", &[Na, Na]), Bool(false));
    }

    #[test]
    fn case_length_and_trimming() {
        assert_eq!(run("str.length", &[s("héllo")]), Int(5));
        assert_eq!(run("str.upper", &[s("aBc")]), s("ABC"));
        assert_eq!(run("str.lower", &[s("aBc")]), s("abc"));
        assert_eq!(run("str.trim", &[s("  hi \n")]), s("hi"));
    }

    #[test]
    fn replace_changes_one_occurrence_and_pos_finds_the_first() {
        assert_eq!(
            run("str.replace", &[s("a-b-c-d"), s("-"), s("+")]),
            s("a+b-c-d")
        );
        assert_eq!(
            run("str.replace", &[s("a-b-c-d"), s("-"), s("+"), Int(2)]),
            s("a-b-c+d")
        );
        assert_eq!(
            run("str.replace", &[s("a-b"), s("-"), s("+"), Int(5)]),
            s("a-b"),
            "a missing occurrence leaves the text alone"
        );
        assert_eq!(
            run("str.replace", &[s("BTCUSDT"), s("BTC"), s("")]),
            s("USDT")
        );
        assert_eq!(run("str.pos", &[s("héllo"), s("llo")]), Int(2));
        assert_eq!(run("str.pos", &[s("hello"), s("z")]), Na);
    }

    #[test]
    fn searching() {
        assert_eq!(run("str.contains", &[s("hello"), s("ell")]), Bool(true));
        assert_eq!(
            run("str.contains", &[s("hello"), s("")]),
            Bool(true),
            "empty is always contained"
        );
        assert_eq!(run("str.contains", &[s("hello"), Na]), Bool(false));
        assert_eq!(run("str.startswith", &[s("hello"), s("he")]), Bool(true));
        assert_eq!(run("str.startswith", &[s("hello"), s("lo")]), Bool(false));
        assert_eq!(run("str.endswith", &[s("hello"), s("lo")]), Bool(true));
    }

    #[test]
    fn replacing_repeating_and_parsing() {
        assert_eq!(
            run("str.replace_all", &[s("a-b-c"), s("-"), s("+")]),
            s("a+b+c")
        );
        assert_eq!(
            run("str.replace_all", &[s("abc"), s(""), s("x")]),
            s("abc"),
            "empty target: unchanged"
        );
        assert_eq!(
            run("str.replace_all", &[s("abc"), s("b")]),
            s("abc"),
            "no replacement: unchanged"
        );
        assert_eq!(run("str.repeat", &[s("ab"), Int(3)]), s("ababab"));
        assert_eq!(run("str.repeat", &[s("ab"), Int(3), s("-")]), s("ab-ab-ab"));
        assert_eq!(run("str.repeat", &[s("ab"), Int(0)]), s(""));
        assert_eq!(run("str.repeat", &[s("ab"), Int(-1)]), Na);
        assert_eq!(run("str.tonumber", &[s(" 12.5 ")]), Float(12.5));
        assert_eq!(run("str.tonumber", &[s("abc")]), Na);
        assert_eq!(run("str.tonumber", &[s("")]), Na);
    }

    #[test]
    fn repeat_and_replace_all_stop_at_the_string_limit() {
        let length = |values: &[RuntimeValue], name: &str| {
            run(name, values)
                .text_value()
                .map(|text| text.chars().count())
        };
        let stops = |values: &[RuntimeValue], name: &str| {
            let error = call(name, values, SourceRange::ZERO).expect_err("over the limit");
            assert_eq!(error.code, "PINE4043", "{name}");
        };

        assert_eq!(length(&[s("a"), Int(40_960)], "str.repeat"), Some(40_960));
        stops(&[s("a"), Int(40_961)], "str.repeat");
        // Characters are counted, not bytes.
        assert_eq!(length(&[s("é"), Int(40_960)], "str.repeat"), Some(40_960));
        // Separators count: one fewer than the repeats.
        assert_eq!(
            length(&[s("a"), Int(20_480), s(",")], "str.repeat"),
            Some(40_959)
        );
        stops(&[s("a"), Int(20_481), s(",")], "str.repeat");
        stops(&[s(""), Int(40_962), s(",")], "str.repeat");
        // A count no memory could hold is refused, or writes nothing when there is nothing.
        stops(&[s("a"), Int(i64::MAX)], "str.repeat");
        stops(&[s("ab"), Int(i64::MAX), s("-")], "str.repeat");
        assert_eq!(run("str.repeat", &[s(""), Int(i64::MAX)]), s(""));
        assert_eq!(run("str.repeat", &[s("a"), Int(0), s(",")]), s(""));
        assert_eq!(run("str.repeat", &[s("a"), Int(1), s(",")]), s("a"));
        assert_eq!(run("str.repeat", &[s("a"), Int(-1), s(",")]), Na);

        let grown = [s(&"a".repeat(4_096)), s("a"), s("0123456789")];
        assert_eq!(length(&grown, "str.replace_all"), Some(40_960));
        let grown = [s(&"a".repeat(4_097)), s("a"), s("0123456789")];
        stops(&grown, "str.replace_all");
    }

    #[test]
    fn substring_checks_its_bounds() {
        assert_eq!(run("str.substring", &[s("hello"), Int(1), Int(3)]), s("el"));
        assert_eq!(run("str.substring", &[s("hello"), Int(2)]), s("llo"));
        assert_eq!(
            run("str.substring", &[s("日本語"), Int(1), Int(2)]),
            s("本")
        );
        assert_eq!(run("str.substring", &[s("hello"), Int(5)]), s(""));
        let error = call("str.substring", &[s("hello"), Int(6)], SourceRange::ZERO).unwrap_err();
        assert_eq!(error.code, "PINE4016");
        assert!(error.message.contains("begin"));
        let error = call(
            "str.substring",
            &[s("hello"), Int(3), Int(2)],
            SourceRange::ZERO,
        )
        .unwrap_err();
        assert!(error.message.contains("end"));
        assert!(
            call(
                "str.substring",
                &[s("hello"), Int(0), Int(9)],
                SourceRange::ZERO
            )
            .is_err()
        );
        assert!(
            call("str.substring", &[s("hello")], SourceRange::ZERO).is_err(),
            "begin is required"
        );
    }

    #[test]
    fn unknown_functions_are_a_diagnostic() {
        let error = call("str.nope", &[s("x")], SourceRange::ZERO).unwrap_err();
        assert_eq!(error.code, "PINE4007");
        assert!(error.message.contains("str.nope"));
    }

    #[test]
    fn format_fills_numbered_slots_with_optional_patterns() {
        let format = |template: &str, values: &[RuntimeValue]| {
            format_template(template, values).expect("a valid template")
        };
        let values = [Float(7.45678), Int(7), s("x")];
        assert_eq!(format("{0} and {1}", &values), "7.457 and 7");
        assert_eq!(format("{0,number,#.##}", &values), "7.46");
        assert_eq!(format("{1,number,0.00}", &values), "7.00");
        assert_eq!(format("{2}{2}", &values), "xx");
        assert_eq!(format("{9} stays", &values), "{9} stays");
        assert_eq!(format("{9,number,#.#}", &values), "{9}");
        assert_eq!(format("} {0} }", &values), "} 7.457 }");
        assert_eq!(format("no slots", &values), "no slots");
        assert_eq!(format("{0, NUMBER, #.##}", &values), " 7.46");
        assert_eq!(format("{0,number,}|{0,}", &values), "7.457|7.457");
        // As on TradingView: the words are pattern text there, not the constant.
        assert_eq!(
            format("{0,number,format.percent}", &[Float(1234.5678)]),
            "format1235.percent"
        );
        assert_eq!(format("{0,number,#}", &[RuntimeValue::Na]), "NaN");
    }

    /// Each pair was read off TradingView's `str.format(template, 1234.5, 2)` on 2026-12-02.
    #[test]
    fn quotes_work_as_on_tradingview() {
        for (template, text) in [
            ("it's {0}", "its {0}"),
            ("''{0}''", "'1,234.5'"),
            ("'{0}'", "{0}"),
            ("a '' b {0}", "a ' b 1,234.5"),
            ("{0} isn't {1}", "1,234.5 isnt {1}"),
            ("'{'{0}'}'", "{1,234.5}"),
            ("x ' y", "x  y"),
            ("{0,number,'#'#}", "#1234"),
            ("{0,number,#'%'}", "1234%"),
            ("{0,number,''#}", "'1234"),
            ("{0,number,#' items'}", "1234 items"),
            ("{0,number,#'{USD}'}", "1234{USD}"),
            ("{0,number,'$'#.##}", "$1234.5"),
            ("{1}{0}", "21,234.5"),
            ("{0,number,#.#}}", "1234.5}"),
            ("{0,number,0.##E0}", "1.23E3"),
            ("{0,number,##0.##E0}", "1.2345E3"),
        ] {
            assert_eq!(
                format_template(template, &[Float(1234.5), Int(2)]).as_deref(),
                Ok(text),
                "{template}"
            );
        }
    }

    /// The templates TradingView stops a script on, with its words (2026-12-02).
    #[test]
    fn bad_templates_stop_as_on_tradingview() {
        for (template, message) in [
            ("{ 0 }", "can't parse argument number:  0 "),
            ("{0 }", "can't parse argument number: 0 "),
            ("{{0}}", "can't parse argument number: {0}"),
            ("{a}", "can't parse argument number: a"),
            ("{}", "can't parse argument number: "),
            ("x {0", "Unmatched braces in the pattern."),
            ("{-1}", "negative argument number: -1"),
            (
                "{999999999999}",
                "can't parse argument number: 999999999999",
            ),
            // A style is read with its template, whether or not the slot has an argument.
            ("{5,number,0#}", "Malformed pattern \"0#\""),
        ] {
            assert_eq!(
                format_template(template, &[Int(1)]),
                Err(Refused::Pattern(message.to_owned())),
                "{template}"
            );
        }
    }

    #[test]
    fn a_long_log_message_is_cut_and_its_whole_template_is_read() {
        let long = [s(&"a".repeat(40_960))];
        let message = format_message(&format!("x{}", "{0}".repeat(1_000)), &long);
        let message = message.expect("a long message does not stop the script");
        assert!(message.starts_with("xaaa"));
        assert!(message.len() < 3 * 40_960, "{}", message.len());
        let template = format!("{}{{0,number}}", "{0}".repeat(3));
        assert_eq!(
            format_message(&template, &long),
            Err("Cannot format given Object as a Number".to_owned())
        );
    }

    #[test]
    fn only_as_much_of_an_array_is_written_as_the_text_may_hold() {
        let items = vec![s("abcd"); 100_000];
        let array = || [Filling::Array(&items)];
        let message = super::format_message("x{0}{0}", &array()).expect("a message is only cut");
        assert!(message.starts_with("x[abcd, abcd, "));
        assert!(message.len() < 2 * 40_960, "{}", message.len());
        assert_eq!(
            super::format_template("{0}", &array()),
            Err(Refused::TooLong(TooLong))
        );
        // One that no slot names is never written.
        assert_eq!(super::format_template("x", &array()), Ok("x".to_owned()));
        // An array is no number, also past the part of a message that is kept.
        let refused = NOT_A_NUMBER.to_owned();
        assert_eq!(
            super::format_message("{0}{0,number}", &array()),
            Err(refused.clone())
        );
        assert_eq!(check_template("{0}{0,number}", &array()), Err(refused));
    }

    /// A run that keeps no logs only checks the template, so both must read it alike.
    #[test]
    fn checking_a_template_refuses_what_writing_it_does() {
        for template in [
            "{0,number,#'{USD}'}",
            "{ {0,number}",
            "{0,number} {",
            "a } {0,integer}",
            "{0,date} {0} {9,number}",
        ] {
            let values = [s("x")];
            assert_eq!(
                check_template(template, &fillings(&values)),
                format_message(template, &values).map(|_| ()),
                "{template}"
            );
        }
    }

    #[test]
    fn format_refuses_what_tradingview_stops_on() {
        for value in [s("x"), RuntimeValue::Bool(true)] {
            let error = format_template("{0,number,#}", &[value]).unwrap_err();
            let message = "Cannot format given Object as a Number".to_owned();
            assert_eq!(error, Refused::Pattern(message));
        }
        let error = format_template("{0,integer}", &[Int(1)]).unwrap_err();
        let message = "unknown format type: integer".to_owned();
        assert_eq!(error, Refused::Pattern(message));
        let error = formatted(&fillings(&[s("{0,number}"), s("[1.0]")])).unwrap_err();
        assert_eq!(error.at(SourceRange::ZERO).code, "PINE4042");
    }

    #[test]
    fn matching_returns_the_first_hit_or_nothing() {
        assert_eq!(run("str.match", &[s("order 4521"), s(r"\d+")]), s("4521"));
        assert_eq!(run("str.match", &[s("abc"), s(r"\d+")]), s(""));
        assert_eq!(
            run("str.match", &[s("abc"), s("(")]),
            s(""),
            "an invalid expression matches nothing"
        );
        assert_eq!(run("str.match", &[s("abc"), Na]), s(""));
    }

    #[test]
    fn split_handles_empty_separators() {
        assert_eq!(split("a,b,,c", ","), ["a", "b", "", "c"]);
        assert_eq!(split("abc", ""), ["a", "b", "c"]);
        assert_eq!(split("", ","), [""]);
    }
}
