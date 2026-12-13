//! The screen as a CSV file: the symbol and one column per shown plot.

use crate::model::portfolio::csv::escape;

/// `header` and `rows`, comma separated, one line each.
pub fn export(header: &[String], rows: &[Vec<String>]) -> String {
    let mut text = String::new();
    let mut line = |cells: &[String]| {
        let cells: Vec<String> = cells.iter().map(|cell| escape(cell)).collect();
        text.push_str(&cells.join(","));
        text.push('\n');
    };
    line(header);
    for row in rows {
        line(row);
    }
    text
}
