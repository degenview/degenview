//! `str.*` except `str.tostring` (which is `number_format`), ported from `Builtins/PineStrings.swift`.
//! A "character" is a Unicode scalar here; Swift counted grapheme clusters, which only differs for
//! combining marks and emoji sequences.

use super::number_format;
use super::regex_lite::Regex;
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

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
    Ok(match name {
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
            (Some(target), Some(replacement)) if !target.is_empty() => {
                RuntimeValue::String(subject.replace(target, replacement))
            }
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
            RuntimeValue::String(vec![subject; count as usize].join(separator))
        }
        "str.tonumber" => subject
            .trim()
            .parse::<f64>()
            .ok()
            .map_or(RuntimeValue::Na, RuntimeValue::Float),
        "str.format" => RuntimeValue::String(
            format_template(subject, &values[1..])
                .map_err(|message| format_error(message, range))?,
        ),
        _ => {
            return Err(Diagnostic::error(
                "PINE4007",
                DiagnosticCategory::Runtime,
                format!("Unknown or unsupported function '{name}'."),
                range,
            ));
        }
    })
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

/// The text of one slot's value (`{n}`, `{n,type}` or `{n,type,style}`), or why TradingView stops
/// the script instead.
fn fill_slot(value: &RuntimeValue, kind: &str, style: &str) -> Result<String, String> {
    match kind.to_ascii_lowercase().as_str() {
        "" => Ok(number_format::message(value)),
        "number" => match value {
            RuntimeValue::Int(_) | RuntimeValue::Float(_) | RuntimeValue::Na => {
                Ok(number_format::message_number(value, style))
            }
            _ => Err("Cannot format given Object as a Number".to_owned()),
        },
        // Not modelled: the value is written as it is.
        "date" | "time" | "choice" => Ok(number_format::format(value, None, 0.0)),
        _ => Err(format!("unknown format type: {kind}")),
    }
}

/// A stretch of a template: text as written, then the slot after it, if one has an argument.
struct Piece<'a> {
    text: &'a str,
    /// `{index}`, `{index,type}` or `{index,type,style}`.
    slot: Option<(usize, &'a str, &'a str)>,
}

/// The one reading of a template, for writing it and for checking it. `count` is the number of
/// arguments.
fn pieces(mut rest: &str, count: usize) -> impl Iterator<Item = Piece<'_>> {
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let braces = rest
            .find('{')
            .and_then(|open| Some((open, open + rest[open..].find('}')?)));
        let Some((open, close)) = braces else {
            return Some(Piece {
                text: std::mem::take(&mut rest),
                slot: None,
            });
        };
        // The style is not trimmed: a space in a pattern is written.
        let mut parts = rest[open + 1..close].splitn(3, ',');
        let index = parts
            .next()
            .and_then(|index| index.trim().parse::<usize>().ok())
            .filter(|index| *index < count);
        let piece = match index {
            Some(index) => Piece {
                text: &rest[..open],
                slot: Some((
                    index,
                    parts.next().unwrap_or_default().trim(),
                    parts.next().unwrap_or_default(),
                )),
            },
            None => Piece {
                text: &rest[..=close],
                slot: None,
            },
        };
        rest = &rest[close + 1..];
        Some(piece)
    })
}

/// `str.format("{0} of {1,number,#.##}", a, b)`: `{n}` inserts the n-th argument and
/// `{n,number,style}` formats it with a style (`integer`, `percent`, `currency`) or a number
/// pattern. Anything else in braces stays as written.
pub fn format_template(template: &str, values: &[RuntimeValue]) -> Result<String, String> {
    let mut output = String::new();
    for piece in pieces(template, values.len()) {
        output.push_str(piece.text);
        if let Some((index, kind, style)) = piece.slot {
            output.push_str(&fill_slot(&values[index], kind, style)?);
        }
    }
    Ok(output)
}

/// What [`format_template`] would refuse, without writing the text. Only a slot that names a type
/// can be refused, so a plain one costs nothing.
pub fn check_template(template: &str, values: &[RuntimeValue]) -> Result<(), String> {
    for (index, kind, style) in pieces(template, values.len()).filter_map(|piece| piece.slot) {
        if !kind.is_empty() {
            fill_slot(&values[index], kind, style)?;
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
        assert_eq!(format("{x} stays", &values), "{x} stays");
        assert_eq!(
            format("open { never closed", &values),
            "open { never closed"
        );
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
                check_template(template, &values),
                format_template(template, &values).map(|_| ()),
                "{template}"
            );
        }
    }

    #[test]
    fn format_refuses_what_tradingview_stops_on() {
        for value in [s("x"), RuntimeValue::Bool(true)] {
            let error = format_template("{0,number,#}", &[value]).unwrap_err();
            assert_eq!(error, "Cannot format given Object as a Number");
        }
        let error = format_template("{0,integer}", &[Int(1)]).unwrap_err();
        assert_eq!(error, "unknown format type: integer");
        let error = call(
            "str.format",
            &[s("{0,number}"), s("[1.0]")],
            SourceRange::ZERO,
        )
        .unwrap_err();
        assert_eq!(error.code, "PINE4042");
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
