//! Delimited text, split into rows as it arrives. Quotes may hold delimiters and line breaks, `""`
//! inside quotes is a quote, and CR, LF and CRLF end a row. Rows with nothing on them are skipped.

use thiserror::Error;

/// The most bytes one row may take, and the most fields it may have: input that goes past either
/// is not the table it claims to be (an unclosed quote swallows the rest of a file).
const MAX_ROW_BYTES: usize = 1 << 20;
const MAX_FIELDS: usize = 1_024;

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum CsvError {
    #[error("a row is longer than {MAX_ROW_BYTES} bytes: is a quote left open?")]
    RowTooLong,
    #[error("a row has more than {MAX_FIELDS} fields")]
    TooManyFields,
}

/// A tokenizer that keeps its place between chunks.
#[derive(Debug)]
pub struct Rows {
    delimiter: u8,
    fields: Vec<String>,
    field: Vec<u8>,
    row_bytes: usize,
    quoted: bool,
    /// A quote inside quotes, which the next byte says the meaning of.
    quote_seen: bool,
    /// A CR ended the row, so an LF right after it ends nothing.
    after_cr: bool,
}

impl Rows {
    pub fn new(delimiter: u8) -> Self {
        Self {
            delimiter,
            fields: Vec::new(),
            field: Vec::new(),
            row_bytes: 0,
            quoted: false,
            quote_seen: false,
            after_cr: false,
        }
    }

    fn end_field(&mut self) -> Result<(), CsvError> {
        if self.fields.len() >= MAX_FIELDS {
            return Err(CsvError::TooManyFields);
        }
        let bytes = std::mem::take(&mut self.field);
        // Text that is not UTF-8 keeps its readable characters; a number cannot hide among the rest.
        self.fields.push(
            String::from_utf8(bytes)
                .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
        );
        Ok(())
    }

    fn end_row(&mut self, row: &mut impl FnMut(Vec<String>)) -> Result<(), CsvError> {
        self.end_field()?;
        let fields = std::mem::take(&mut self.fields);
        self.row_bytes = 0;
        if !(fields.len() == 1 && fields[0].is_empty()) {
            row(fields);
        }
        Ok(())
    }

    /// Takes the next bytes and calls `row` with each row they complete.
    pub fn push(&mut self, bytes: &[u8], mut row: impl FnMut(Vec<String>)) -> Result<(), CsvError> {
        for &byte in bytes {
            let after_cr = std::mem::take(&mut self.after_cr);
            if std::mem::take(&mut self.quote_seen) {
                if byte == b'"' {
                    self.field.push(b'"');
                    continue;
                }
                self.quoted = false;
            }
            self.row_bytes += 1;
            if self.row_bytes > MAX_ROW_BYTES {
                return Err(CsvError::RowTooLong);
            }
            match byte {
                b'"' if self.quoted => self.quote_seen = true,
                b'"' => self.quoted = true,
                _ if self.quoted => self.field.push(byte),
                b'\n' if after_cr => self.row_bytes = 0,
                b'\r' => {
                    self.end_row(&mut row)?;
                    self.after_cr = true;
                }
                b'\n' => self.end_row(&mut row)?,
                _ if byte == self.delimiter => self.end_field()?,
                _ => self.field.push(byte),
            }
        }
        Ok(())
    }

    /// The last row, when the text did not end with a line break.
    pub fn finish(&mut self, mut row: impl FnMut(Vec<String>)) -> Result<(), CsvError> {
        self.quote_seen = false;
        self.quoted = false;
        if !self.field.is_empty() || !self.fields.is_empty() {
            self.end_row(&mut row)?;
        }
        Ok(())
    }
}

/// The rows of a whole text, as far as they can be read.
pub fn parse(text: &str, delimiter: u8) -> Result<Vec<Vec<String>>, CsvError> {
    let mut rows = Rows::new(delimiter);
    let mut out = Vec::new();
    rows.push(text.as_bytes(), |row| out.push(row))?;
    rows.finish(|row| out.push(row))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Vec<String>> {
        parse(text, b',').unwrap()
    }

    #[test]
    fn quotes_hold_delimiters_line_breaks_and_quotes() {
        assert_eq!(
            rows("a,\"b,\nc\",\"say \"\"hi\"\"\",\"\"\r\nd,,e\r\n\r\n\nf"),
            [
                vec!["a", "b,\nc", "say \"hi\"", ""],
                vec!["d", "", "e"],
                vec!["f"],
            ]
        );
        assert_eq!(rows("a\rb"), [["a"], ["b"]]);
        assert_eq!(parse("a;b\tc", b';').unwrap(), [vec!["a", "b\tc"]]);
    }

    #[test]
    fn where_the_chunks_are_cut_changes_nothing() {
        let text = "t,v\r\n\"1\",\"a \"\"b\"\"\"\r\n2,é\r\n";
        let whole = rows(text);
        for size in 1..text.len() {
            let mut tokenizer = Rows::new(b',');
            let mut out = Vec::new();
            for chunk in text.as_bytes().chunks(size) {
                tokenizer.push(chunk, |row| out.push(row)).unwrap();
            }
            tokenizer.finish(|row| out.push(row)).unwrap();
            assert_eq!(out, whole, "chunks of {size}");
        }
    }

    #[test]
    fn a_quote_left_open_is_an_error_and_not_a_memory_hog() {
        let text = format!("a,\"{}", "x".repeat(MAX_ROW_BYTES + 1));
        assert_eq!(parse(&text, b','), Err(CsvError::RowTooLong));
        let wide = ",".repeat(MAX_FIELDS + 1);
        assert_eq!(parse(&wide, b','), Err(CsvError::TooManyFields));
    }
}
