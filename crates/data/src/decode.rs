//! Bytes of a format, as records. Delimited text and newline-delimited JSON are read a chunk at a
//! time; a JSON document is read once all of it is there. A Parquet file is not read here but
//! whole, by `columnar` (feature `parquet`).

use crate::csv::{CsvError, Rows};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};
use std::collections::HashMap;
use thiserror::Error;

/// The largest JSON document and the longest line of newline-delimited JSON that are taken.
pub const MAX_DOCUMENT_BYTES: usize = 256 << 20;
const MAX_LINE_BYTES: usize = 1 << 20;
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// What the bytes are.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Format {
    /// Delimited text. Without a header the columns are called `1`, `2` and so on.
    Csv { delimiter: char, header: bool },
    /// A JSON document. `rows` is a JSON Pointer to the array of rows, or to an object of parallel
    /// arrays (`{"t": [...], "c": [...]}`); empty for the document itself.
    Json {
        #[serde(default)]
        rows: String,
    },
    /// One JSON value on each line.
    Ndjson,
    /// A Parquet file.
    Parquet,
}

/// Why nothing more can be read.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum DecodeError {
    #[error(transparent)]
    Csv(#[from] CsvError),
    #[error("the delimiter must be one ASCII character")]
    Delimiter,
    #[error("the document is larger than {} MB", MAX_DOCUMENT_BYTES >> 20)]
    TooLarge,
    #[error("a line is longer than {} kB", MAX_LINE_BYTES >> 10)]
    LineTooLong,
    #[error("not valid JSON: {0}")]
    Json(String),
    #[error("there is no list of rows at {0:?}")]
    NoRows(String),
    #[error("not a readable Parquet file: {0}")]
    Parquet(String),
    #[error("a Parquet file is read whole, from a file")]
    NotAStream,
}

/// One part of a record.
#[derive(Clone, Copy, Debug)]
pub enum Cell<'a> {
    Text(&'a str),
    Number(&'a Number),
}

/// One row of the data, whatever it was written as.
#[derive(Clone, Copy, Debug)]
pub enum Record<'a> {
    /// A row of delimited text.
    Row {
        columns: &'a Columns,
        cells: &'a [String],
    },
    /// An object, or an array whose parts are called `0`, `1` and so on.
    Json(&'a Value),
    /// The `index`th entry of each array of an object; a part that is no array is the same in all.
    Parallel {
        arrays: &'a serde_json::Map<String, Value>,
        index: usize,
    },
    /// A line that could not be read.
    Broken,
}

/// The names of a table's columns.
#[derive(Debug, Default)]
pub struct Columns {
    names: Vec<String>,
    at: HashMap<String, usize>,
}

impl Columns {
    /// Names for rows a host holds itself; see [`Record::Row`].
    pub fn new(names: Vec<String>) -> Self {
        let names: Vec<String> = names.iter().map(|name| name.trim().to_owned()).collect();
        let mut at = HashMap::new();
        for (index, name) in names.iter().enumerate() {
            at.entry(name.clone()).or_insert(index);
        }
        Self { names, at }
    }

    fn numbered(count: usize) -> Self {
        Self::new((1..=count).map(|number| number.to_string()).collect())
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }
}

fn cell(value: &Value) -> Option<Cell<'_>> {
    match value {
        Value::String(text) => Some(Cell::Text(text)),
        Value::Number(number) => Some(Cell::Number(number)),
        Value::Bool(flag) => Some(Cell::Text(if *flag { "true" } else { "false" })),
        _ => None,
    }
}

impl<'a> Record<'a> {
    /// What the record holds under `name`: a column's name, a key, an index, or a JSON Pointer
    /// (`/data/price`) into a JSON record.
    pub fn get(&self, name: &str) -> Option<Cell<'a>> {
        match *self {
            Self::Row { columns, cells } => {
                let index = *columns.at.get(name)?;
                cells.get(index).map(|text| Cell::Text(text))
            }
            Self::Json(value) => {
                let found = match value {
                    _ if name.starts_with('/') => value.pointer(name),
                    Value::Array(items) => items.get(name.parse::<usize>().ok()?),
                    _ => value.get(name),
                };
                found.and_then(cell)
            }
            Self::Parallel { arrays, index } => match arrays.get(name)? {
                Value::Array(items) => items.get(index).and_then(cell),
                constant => cell(constant),
            },
            Self::Broken => None,
        }
    }
}

enum State {
    Csv {
        rows: Rows,
        header: bool,
        columns: Option<Columns>,
    },
    Ndjson {
        line: Vec<u8>,
    },
    Json {
        document: Vec<u8>,
        rows: String,
    },
    /// Takes no bytes.
    Columnar,
}

/// Reads one file or answer. Call [`Self::push`] with its bytes and [`Self::finish`] at the end.
pub struct Decoder {
    state: State,
    started: bool,
}

impl Decoder {
    pub fn new(format: &Format) -> Result<Self, DecodeError> {
        let state = match format {
            Format::Csv { delimiter, header } => {
                let delimiter = u8::try_from(*delimiter)
                    .ok()
                    .filter(|byte| byte.is_ascii() && !b"\"\r\n".contains(byte))
                    .ok_or(DecodeError::Delimiter)?;
                State::Csv {
                    rows: Rows::new(delimiter),
                    header: *header,
                    columns: None,
                }
            }
            Format::Ndjson => State::Ndjson { line: Vec::new() },
            Format::Parquet => State::Columnar,
            Format::Json { rows } => State::Json {
                document: Vec::new(),
                rows: rows.clone(),
            },
        };
        Ok(Self {
            state,
            started: false,
        })
    }

    /// Takes the next bytes and calls `each` with the records they complete.
    pub fn push(
        &mut self,
        mut bytes: &[u8],
        mut each: impl FnMut(Record<'_>),
    ) -> Result<(), DecodeError> {
        if !self.started && !bytes.is_empty() {
            self.started = true;
            // A byte order mark cut in two by the first chunk is not looked for: no reader cuts
            // a file in chunks of under three bytes.
            bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
        }
        match &mut self.state {
            State::Csv {
                rows,
                header,
                columns,
            } => rows
                .push(bytes, |cells| table_row(*header, columns, cells, &mut each))
                .map_err(DecodeError::from),
            State::Ndjson { line } => {
                for part in bytes.split_inclusive(|byte| *byte == b'\n') {
                    if line.len() + part.len() > MAX_LINE_BYTES {
                        return Err(DecodeError::LineTooLong);
                    }
                    line.extend_from_slice(part);
                    if line.ends_with(b"\n") {
                        json_line(line, &mut each);
                        line.clear();
                    }
                }
                Ok(())
            }
            State::Json { document, .. } => {
                if document.len() + bytes.len() > MAX_DOCUMENT_BYTES {
                    return Err(DecodeError::TooLarge);
                }
                document.extend_from_slice(bytes);
                Ok(())
            }
            State::Columnar => Err(DecodeError::NotAStream),
        }
    }

    /// The records that only the end of the data completes.
    pub fn finish(&mut self, mut each: impl FnMut(Record<'_>)) -> Result<(), DecodeError> {
        match &mut self.state {
            State::Csv {
                rows,
                header,
                columns,
            } => rows
                .finish(|cells| table_row(*header, columns, cells, &mut each))
                .map_err(DecodeError::from),
            State::Ndjson { line } => {
                json_line(line, &mut each);
                line.clear();
                Ok(())
            }
            State::Json { document, rows } => {
                let value: Value = serde_json::from_slice(document)
                    .map_err(|error| DecodeError::Json(error.to_string()))?;
                json_rows(&value, rows, &mut each)
            }
            State::Columnar => Ok(()),
        }
    }
}

fn table_row(
    header: bool,
    columns: &mut Option<Columns>,
    cells: Vec<String>,
    each: &mut impl FnMut(Record<'_>),
) {
    if columns.is_none() {
        if header {
            *columns = Some(Columns::new(cells));
            return;
        }
        *columns = Some(Columns::numbered(cells.len()));
    }
    if let Some(columns) = columns {
        each(Record::Row {
            columns,
            cells: &cells,
        });
    }
}

fn json_line(line: &[u8], each: &mut impl FnMut(Record<'_>)) {
    if line.iter().all(u8::is_ascii_whitespace) {
        return;
    }
    match serde_json::from_slice::<Value>(line) {
        Ok(value) => each(Record::Json(&value)),
        Err(_) => each(Record::Broken),
    }
}

fn json_rows(
    document: &Value,
    pointer: &str,
    each: &mut impl FnMut(Record<'_>),
) -> Result<(), DecodeError> {
    let nothing = || DecodeError::NoRows(pointer.to_owned());
    match document.pointer(pointer).ok_or_else(nothing)? {
        Value::Array(rows) => {
            for row in rows {
                each(Record::Json(row));
            }
            Ok(())
        }
        Value::Object(arrays) => {
            let length = arrays
                .values()
                .filter_map(|value| value.as_array().map(Vec::len))
                .max()
                .ok_or_else(nothing)?;
            for index in 0..length {
                each(Record::Parallel { arrays, index });
            }
            Ok(())
        }
        _ => Err(nothing()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The named parts of every record of `text`, read a few bytes at a time.
    fn read(format: Format, text: &str, names: &[&str]) -> Vec<Vec<String>> {
        let mut decoder = Decoder::new(&format).unwrap();
        let mut out = Vec::new();
        let mut each = |record: Record<'_>| {
            out.push(
                names
                    .iter()
                    .map(|name| match record.get(name) {
                        Some(Cell::Text(text)) => text.to_owned(),
                        Some(Cell::Number(number)) => number.to_string(),
                        None => "-".to_owned(),
                    })
                    .collect(),
            );
        };
        for chunk in text.as_bytes().chunks(7) {
            decoder.push(chunk, &mut each).unwrap();
        }
        decoder.finish(&mut each).unwrap();
        out
    }

    #[test]
    fn a_table_is_read_by_its_header_or_by_number() {
        let comma = |header| Format::Csv {
            delimiter: ',',
            header,
        };
        assert_eq!(
            read(comma(true), "\u{feff}t , v\n1,2\n3", &["t", "v"]),
            [["1", "2"], ["3", "-"]]
        );
        assert_eq!(read(comma(false), "1,2\n", &["2", "1"]), [["2", "1"]]);
    }

    #[test]
    fn lines_of_json_and_a_broken_one_among_them() {
        let text = "{\"t\":1,\"p\":{\"x\":2.5}}\n\nnot json\n[7,8]";
        assert_eq!(
            read(Format::Ndjson, text, &["t", "/p/x", "1"]),
            [["1", "2.5", "-"], ["-", "-", "-"], ["-", "-", "8"]]
        );
    }

    #[test]
    fn a_document_holds_rows_or_parallel_arrays() {
        let at = |rows: &str| Format::Json {
            rows: rows.to_owned(),
        };
        let nested = r#"{"data":{"items":[{"t":1,"v":"a"},{"t":2,"v":null}]}}"#;
        assert_eq!(
            read(at("/data/items"), nested, &["t", "v"]),
            [["1", "a"], ["2", "-"]]
        );
        let parallel = r#"{"s":"ok","t":[1,2],"c":[10,11]}"#;
        assert_eq!(
            read(at(""), parallel, &["t", "c", "s"]),
            [["1", "10", "ok"], ["2", "11", "ok"]]
        );
        let mut decoder = Decoder::new(&at("/nothing")).unwrap();
        decoder.push(b"{}", |_| {}).unwrap();
        assert_eq!(
            decoder.finish(|_| {}),
            Err(DecodeError::NoRows("/nothing".to_owned()))
        );
    }

    #[test]
    fn a_big_whole_number_keeps_every_digit() {
        let text = "[{\"t\":1709596800000000123}]";
        let format = Format::Json {
            rows: String::new(),
        };
        assert_eq!(read(format, text, &["t"]), [["1709596800000000123"]]);
    }
}
