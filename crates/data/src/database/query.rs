//! The user's query, looked through as far as it takes to know that it is one `SELECT` and where
//! its placeholders are. The database is what refuses to write: this is not the only guard.

use super::DatabaseError;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Placeholder {
    SinceSecs,
    SinceMillis,
    SinceIso,
    UntilSecs,
    UntilMillis,
    UntilIso,
}

const PLACEHOLDERS: [(&str, Placeholder); 6] = [
    ("{since}", Placeholder::SinceSecs),
    ("{since_ms}", Placeholder::SinceMillis),
    ("{since_iso}", Placeholder::SinceIso),
    ("{until}", Placeholder::UntilSecs),
    ("{until_ms}", Placeholder::UntilMillis),
    ("{until_iso}", Placeholder::UntilIso),
];

impl Placeholder {
    fn value(self, since_ms: i64, until_ms: i64) -> Value {
        let iso = |ms: i64| {
            jiff::Timestamp::from_millisecond(ms)
                .map(|at| at.to_string())
                .unwrap_or_default()
        };
        match self {
            Self::SinceSecs => since_ms.div_euclid(1_000).into(),
            Self::SinceMillis => since_ms.into(),
            Self::SinceIso => iso(since_ms).into(),
            Self::UntilSecs => until_ms.div_euclid(1_000).into(),
            Self::UntilMillis => until_ms.into(),
            Self::UntilIso => iso(until_ms).into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Part {
    Text(String),
    Value(Placeholder),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Query {
    parts: Vec<Part>,
}

/// Where the quoted run or comment that starts at `rest` ends, in bytes; `None` when none starts
/// there. One that is never closed runs to the end, and the database says what is wrong with it.
fn skipped(rest: &str, before: &str) -> Option<(usize, bool)> {
    let closed_by = |open: usize, close: &str| {
        rest[open..]
            .find(close)
            .map_or(rest.len(), |at| open + at + close.len())
    };
    if rest.starts_with("--") {
        return Some((closed_by(2, "\n"), false));
    }
    if rest.starts_with("/*") {
        return Some((closed_by(2, "*/"), false));
    }
    let first = rest.chars().next()?;
    match first {
        '\'' => {
            // `E'it\'s'`: a backslash escapes only in such a string.
            let mut earlier = before.chars().rev();
            let escapes =
                matches!(earlier.next(), Some('e' | 'E')) && !earlier.next().is_some_and(is_word);
            let mut characters = rest.char_indices().skip(1).peekable();
            while let Some((at, character)) = characters.next() {
                if character == '\\' && escapes {
                    characters.next();
                } else if character == '\'' {
                    // Two quotes are one quote inside the string.
                    if characters.peek().is_some_and(|(_, next)| *next == '\'') {
                        characters.next();
                    } else {
                        return Some((at + 1, true));
                    }
                }
            }
            Some((rest.len(), true))
        }
        '"' | '`' => Some((closed_by(1, if first == '"' { "\"" } else { "`" }), false)),
        '[' => Some((closed_by(1, "]"), false)),
        '$' => {
            // `$$text$$` and `$tag$text$tag$`, which `$1` is not.
            let tag_end = rest[1..].find('$')? + 1;
            let tag = &rest[1..tag_end];
            let named =
                tag.chars().all(is_word) && !tag.starts_with(|first: char| first.is_ascii_digit());
            named.then(|| (closed_by(tag_end + 1, &rest[..=tag_end]), true))
        }
        _ => None,
    }
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

impl Query {
    pub fn parse(text: &str) -> Result<Self, DatabaseError> {
        let mut parts = Vec::new();
        let mut plain = String::new();
        let mut first_word = String::new();
        // Whether a `;` has ended the statement.
        let mut ended = false;
        let mut at = 0;
        while at < text.len() {
            let rest = &text[at..];
            if let Some((length, string)) = skipped(rest, &text[..at]) {
                let run = &rest[..length];
                let comment = run.starts_with("--") || run.starts_with("/*");
                if ended && !comment {
                    return Err(DatabaseError::SeveralStatements);
                }
                if string
                    && let Some((name, _)) =
                        PLACEHOLDERS.iter().find(|(name, _)| run.contains(name))
                {
                    return Err(DatabaseError::QuotedPlaceholder((*name).to_owned()));
                }
                if !ended {
                    plain.push_str(run);
                }
                at += length;
                continue;
            }
            let character = rest.chars().next().unwrap_or_default();
            if ended && !character.is_whitespace() {
                return Err(DatabaseError::SeveralStatements);
            }
            if first_word.is_empty() && !character.is_whitespace() && character != '(' {
                first_word = rest
                    .chars()
                    .take_while(|character| is_word(*character))
                    .collect();
                if first_word.is_empty() {
                    return Err(DatabaseError::NotASelect);
                }
            }
            if character == ';' {
                ended = true;
            } else if let Some((name, placeholder)) =
                PLACEHOLDERS.iter().find(|(name, _)| rest.starts_with(name))
            {
                parts.push(Part::Text(std::mem::take(&mut plain)));
                parts.push(Part::Value(*placeholder));
                at += name.len();
                continue;
            } else if !ended {
                plain.push(character);
            }
            at += character.len_utf8();
        }
        if !first_word.eq_ignore_ascii_case("select") && !first_word.eq_ignore_ascii_case("with") {
            return Err(DatabaseError::NotASelect);
        }
        parts.push(Part::Text(plain));
        Ok(Self { parts })
    }

    /// Whether it asks only for what is newer than what is held.
    pub fn asks_since(&self) -> bool {
        self.parts.iter().any(|part| {
            matches!(
                part,
                Part::Value(
                    Placeholder::SinceSecs | Placeholder::SinceMillis | Placeholder::SinceIso
                )
            )
        })
    }

    /// The same rows, ordered by the database by `column`, for reading them a part at a time:
    /// where one part ends says where the next starts only when no later row is older.
    pub fn oldest_first(&self, column: &str) -> Self {
        // On lines of their own: the query may end in a comment.
        let mut parts = vec![Part::Text("SELECT * FROM (\n".to_owned())];
        parts.extend(self.parts.iter().cloned());
        parts.push(Part::Text(format!(
            "\n) AS degenview_rows ORDER BY \"{}\"",
            column.replace('"', "\"\"")
        )));
        Self { parts }
    }

    /// The statement with a `?N` for each placeholder, and their values in order.
    pub fn bound(&self, since_ms: i64, until_ms: i64) -> (String, Vec<Value>) {
        let mut text = String::new();
        let mut values = Vec::new();
        for part in &self.parts {
            match part {
                Part::Text(plain) => text.push_str(plain),
                Part::Value(placeholder) => {
                    values.push(placeholder.value(since_ms, until_ms));
                    text.push_str(&format!("?{}", values.len()));
                }
            }
        }
        (text, values)
    }

    /// The statement with each placeholder written in, for a protocol that takes no values. Only
    /// numbers and times this crate formats are written.
    pub fn written(&self, since_ms: i64, until_ms: i64) -> String {
        self.parts
            .iter()
            .map(|part| match part {
                Part::Text(plain) => plain.clone(),
                Part::Value(placeholder) => match placeholder.value(since_ms, until_ms) {
                    Value::String(text) => format!("'{text}'"),
                    number => number.to_string(),
                },
            })
            .collect()
    }
}
