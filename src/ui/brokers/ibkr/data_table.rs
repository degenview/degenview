//! One section the typed page does not read, as a plain table: the report's own column names and
//! the cells exactly as the delivery wrote them.
//!
//! No number, date, currency or tag is guessed here. That is the point of the first generic table:
//! it proves a section the app has no types for can be read without a new Rust table. A later view
//! adds types, filters and formulas on top of the same report.

use super::table_cache::TableCache;
use crate::host::ibkr::IbkrSnapshot;
use crate::i18n::tr;
use crate::model::statement::columns::SectionColumns;
use crate::ui::kit::table;
use crate::ui::theme;
use degenview_broker_core::{Cell, Section};
use eframe::egui::Ui;

/// The section's table: the columns the user chose, in their order and with their names, or every
/// column the delivery carried when no choice has been made. A column the query no longer carries
/// is named under the table rather than left blank. The measurements are cached until the statement
/// or the choices change.
pub(super) fn table(
    ui: &mut Ui,
    section: &Section,
    choices: Option<&SectionColumns>,
    cache: &mut TableCache,
    snapshot: &IbkrSnapshot,
) {
    if section.columns.is_empty() {
        return;
    }
    let table = cache.raw(ui, snapshot, section, choices);
    if !table.effective.missing.is_empty() {
        ui.add_space(6.0);
        ui.label(crate::ui::kit::text(
            tr!(
                "Not in this statement: {columns}",
                columns = table.effective.missing.join(" · ")
            ),
            crate::ui::kit::size::CAPTION + 0.5,
            crate::ui::kit::REGULAR,
            theme::text_tertiary(),
        ));
        ui.add_space(6.0);
    }
    if table.effective.columns.is_empty() {
        ui.label(crate::ui::kit::text(
            tr!("No columns are shown."),
            crate::ui::kit::size::CAPTION + 0.5,
            crate::ui::kit::REGULAR,
            theme::text_tertiary(),
        ));
        return;
    }
    let columns: Vec<table::Col> = table
        .effective
        .columns
        .iter()
        .zip(&table.widths)
        .map(|(column, min)| table::owned_col(column.title.clone(), *min, 1.0, false))
        .collect();
    table::show_rows(
        ui,
        section.name.as_str(),
        &columns,
        section.rows.len(),
        false,
        |ui, row, column| {
            let source = table.effective.columns[column].source;
            let text = section
                .rows
                .get(row)
                .and_then(|row| row.get(source))
                .map_or("", Cell::text);
            if text.is_empty() {
                table::text_cell(ui, "—", theme::text_tertiary());
            } else {
                table::text_cell(ui, text, theme::text_primary());
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;
    use degenview_broker_core::Cell;
    use eframe::egui::vec2;

    fn section() -> Section {
        Section {
            name: "Cash Transactions".to_owned(),
            columns: vec![
                "ReportDate".to_owned(),
                "Type".to_owned(),
                "Amount".to_owned(),
            ],
            rows: vec![
                vec![
                    Cell::Text("2026-12-02".to_owned()),
                    Cell::Text("Dividends".to_owned()),
                    Cell::Text("12.34".to_owned()),
                ],
                vec![
                    Cell::Text("2026-12-03".to_owned()),
                    Cell::Text("Fees".to_owned()),
                    Cell::Empty,
                ],
            ],
        }
    }

    #[test]
    fn the_table_writes_the_reports_own_columns_and_cells() {
        let mut screen = Screen::new(vec2(900.0, 400.0));
        let output = screen.run(Vec::new(), |ui| {
            table(
                ui,
                &section(),
                None,
                &mut TableCache::default(),
                &IbkrSnapshot::default(),
            );
        });
        let words = Screen::words(&output);
        for expected in [
            "ReportDate",
            "Type",
            "Amount",
            "2026-12-02",
            "Dividends",
            "12.34",
            "Fees",
            "—",
        ] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
    }

    /// A section with no columns has nothing to head or fill: it draws no table at all.
    #[test]
    fn a_section_with_no_columns_draws_nothing() {
        let mut screen = Screen::new(vec2(900.0, 300.0));
        let output = screen.run(Vec::new(), |ui| {
            table(
                ui,
                &Section {
                    name: "Empty".to_owned(),
                    columns: Vec::new(),
                    rows: vec![Vec::new()],
                },
                None,
                &mut TableCache::default(),
                &IbkrSnapshot::default(),
            );
        });
        assert!(Screen::words(&output).is_empty());
    }

    /// The chosen order, names and hidden columns are what the table draws; a new column the query
    /// gained is appended shown.
    #[test]
    fn the_table_follows_the_chosen_columns() {
        use crate::model::statement::columns::{ColumnChoice, SectionColumns};

        let choices = SectionColumns {
            columns: vec![
                ColumnChoice {
                    key: "amount".to_owned(),
                    name: "Amount".to_owned(),
                    title: Some("Fee".to_owned()),
                    shown: true,
                },
                ColumnChoice {
                    key: "type".to_owned(),
                    name: "Type".to_owned(),
                    title: None,
                    shown: false,
                },
            ],
        };
        let mut screen = Screen::new(vec2(900.0, 400.0));
        let output = screen.run(Vec::new(), |ui| {
            table(
                ui,
                &section(),
                Some(&choices),
                &mut TableCache::default(),
                &IbkrSnapshot::default(),
            );
        });
        let words = Screen::words(&output);
        for expected in ["Fee", "12.34", "ReportDate", "2026-12-02"] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
        for hidden in ["Type", "Dividends"] {
            assert!(
                !words.iter().any(|word| word == hidden),
                "{hidden} was drawn: {words:?}"
            );
        }
    }

    /// A chosen column the statement no longer carries is named, and a table with every column
    /// hidden says so instead of drawing an empty box.
    #[test]
    fn a_missing_and_a_fully_hidden_table_say_so() {
        use crate::model::statement::columns::{ColumnChoice, SectionColumns};

        let choices = SectionColumns {
            columns: vec![
                ColumnChoice {
                    key: "taxamount".to_owned(),
                    name: "TaxAmount".to_owned(),
                    title: Some("Old fee".to_owned()),
                    shown: true,
                },
                ColumnChoice {
                    key: "reportdate".to_owned(),
                    name: "ReportDate".to_owned(),
                    title: None,
                    shown: false,
                },
                ColumnChoice {
                    key: "type".to_owned(),
                    name: "Type".to_owned(),
                    title: None,
                    shown: false,
                },
                ColumnChoice {
                    key: "amount".to_owned(),
                    name: "Amount".to_owned(),
                    title: None,
                    shown: false,
                },
            ],
        };
        let mut screen = Screen::new(vec2(900.0, 300.0));
        let output = screen.run(Vec::new(), |ui| {
            table(
                ui,
                &section(),
                Some(&choices),
                &mut TableCache::default(),
                &IbkrSnapshot::default(),
            );
        });
        let words = Screen::words(&output);
        assert!(
            words
                .iter()
                .any(|word| word == "Not in this statement: Old fee"),
            "{words:?}"
        );
        assert!(
            words.iter().any(|word| word == "No columns are shown."),
            "{words:?}"
        );
    }
}
