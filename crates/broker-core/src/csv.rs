//! CSV text, split into records of fields and written back out: what a broker's export is, and what
//! the app's own portfolio file is as well. Quotes may span lines, `""` is a literal quote and a line
//! with nothing on it is not a record, so a statement from either side reads the same way.

/// Splits CSV text into records of fields. Quotes may span lines; `""` is a literal quote;
/// blank lines are skipped. CRLF and LF both end a record.
pub fn parse_records(text: &str) -> Vec<Vec<String>> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut fields: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let finish = |records: &mut Vec<Vec<String>>, fields: &mut Vec<String>, field: &mut String| {
        fields.push(std::mem::take(field));
        let record = std::mem::take(fields);
        // A line with nothing on it is not a record.
        if !(record.len() == 1 && record[0].is_empty()) {
            records.push(record);
        }
    };
    while let Some(character) = chars.next() {
        match character {
            '"' => {
                if quoted && chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = !quoted;
                }
            }
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            '\r' if !quoted => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                finish(&mut records, &mut fields, &mut field);
            }
            '\n' if !quoted => finish(&mut records, &mut fields, &mut field),
            other => field.push(other),
        }
    }
    if !field.is_empty() || !fields.is_empty() {
        finish(&mut records, &mut fields, &mut field);
    }
    records
}

/// Quotes a field only when it has to be.
pub fn escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

/// One record as a line of CSV: each field escaped when it has to be, the fields joined by commas.
pub fn row(fields: &[String]) -> String {
    fields
        .iter()
        .map(|field| escape(field))
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_handle_quotes_and_line_breaks() {
        let records = parse_records("a,b\r\n\"x,1\",\"he said \"\"hi\"\"\"\n\n\"two\nlines\",z");
        assert_eq!(
            records,
            vec![
                vec!["a".to_owned(), "b".to_owned()],
                vec!["x,1".to_owned(), "he said \"hi\"".to_owned()],
                vec!["two\nlines".to_owned(), "z".to_owned()],
            ]
        );
        assert!(parse_records("").is_empty());
        assert!(parse_records("\n\n").is_empty());
        assert_eq!(
            parse_records("a,"),
            vec![vec!["a".to_owned(), String::new()]]
        );
        for value in ["plain", "a,b", "q\"uote", "line\nbreak", ""] {
            let again = parse_records(&format!("{},end", escape(value)));
            assert_eq!(again[0][0], value, "{value:?}");
        }
    }

    #[test]
    fn a_row_reads_back_as_the_fields_it_was_given() {
        let fields = vec!["a,b".to_owned(), "q\"uote".to_owned(), "plain".to_owned()];
        assert_eq!(row(&fields), "\"a,b\",\"q\"\"uote\",plain");
        assert_eq!(parse_records(&row(&fields))[0], fields);
    }
}
