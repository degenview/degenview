//! A broker's statement as its delivery wrote it: every section, every column and every row,
//! including the sections and columns this app has no typed table for.
//!
//! The typed [`crate::statement`] is a projection of this report: the positions, fills and value
//! the page and charts read today are derived from it. A view reads the report directly, so a
//! column a query adds is visible without a new type or a new reader.
//!
//! Pure: a cell is the statement's own text (or empty), never a number or a date guessed here.
//! Reading a value out of it is the view's job, and the words a person sees are the app's.

use serde::{Deserialize, Serialize};

/// One statement: its sections in the order the delivery first named them.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Report {
    pub sections: Vec<Section>,
}

/// One section of a statement: the column names its header carried and the rows under them.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Section {
    /// The name the delivery wrote (`Open Positions`, `Cash Transactions`, …), or the name the
    /// columns give a one-table delivery.
    pub name: String,
    /// The columns in the header's order, as the delivery spelled them.
    pub columns: Vec<String>,
    /// The data rows, each as long as `columns`; a cell the row did not carry is [`Cell::Empty`].
    pub rows: Vec<Vec<Cell>>,
}

/// One cell of a statement: the text it carried, or nothing. The reader does not decide here
/// whether a text is a number, a date or a symbol.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Cell {
    Empty,
    Text(String),
}

impl Cell {
    /// The cell as text; an empty cell is the empty string.
    pub fn text(&self) -> &str {
        match self {
            Self::Empty => "",
            Self::Text(text) => text,
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }
}

impl Report {
    /// The section named `name`, compared without case, which is how IBKR's deliveries spell a
    /// section from one query to the next.
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections
            .iter()
            .find(|section| section.name.eq_ignore_ascii_case(name))
    }
}

impl Section {
    /// Where `name`'s column is, compared without case.
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|column| column.eq_ignore_ascii_case(name))
    }

    /// The text of `name`'s cell in `row`, or `""` when the column or row is not there.
    pub fn text(&self, row: usize, name: &str) -> &str {
        self.column(name)
            .and_then(|column| self.rows.get(row)?.get(column))
            .map_or("", Cell::text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section() -> Section {
        Section {
            name: "Cash Transactions".to_owned(),
            columns: vec!["ReportDate".to_owned(), "Amount".to_owned()],
            rows: vec![
                vec![Cell::Text("2026-12-02".to_owned()), Cell::Empty],
                vec![
                    Cell::Text("2026-12-03".to_owned()),
                    Cell::Text("-1.5".to_owned()),
                ],
            ],
        }
    }

    #[test]
    fn a_section_finds_its_columns_without_case_and_reads_a_cell_by_its_name() {
        let section = section();
        assert_eq!(section.column("reportdate"), Some(0));
        assert_eq!(section.column("Amount"), Some(1));
        assert_eq!(section.column("Type"), None);
        assert_eq!(section.text(0, "Amount"), "");
        assert_eq!(section.text(1, "amount"), "-1.5");
        assert_eq!(section.text(2, "Amount"), "");
        assert_eq!(section.text(1, "Type"), "");
    }

    #[test]
    fn a_report_finds_a_section_without_case() {
        let report = Report {
            sections: vec![section()],
        };
        assert!(report.section("cash transactions").is_some());
        assert!(report.section("Trades").is_none());
    }

    #[test]
    fn an_empty_cell_is_the_empty_text_and_says_it_is_empty() {
        assert_eq!(Cell::Empty.text(), "");
        assert!(Cell::Empty.is_empty());
        assert_eq!(Cell::Text("0".to_owned()).text(), "0");
        assert!(!Cell::Text("0".to_owned()).is_empty());
    }
}
