//! The company's filings, newest first, each opening on sec.gov.

use crate::i18n::tr;
use crate::ui::fundamentals::{date, dates_width, link};
use crate::ui::kit::table::{self, CELL_PAD, col};
use crate::ui::kit::{self, size};
use crate::ui::theme;
use degenview_fundamentals::CompanyFilings;
use eframe::egui::Ui;

/// Between the two links of a row.
const LINK_GAP: f32 = 12.0;

/// The filings, newest first, each opening on sec.gov.
pub(super) fn show(ui: &mut Ui, company: &CompanyFilings) {
    let (document, exhibits) = (tr!("Document"), tr!("Exhibits"));
    // The links are as long as their words in the language in use.
    let width = |words: &str| {
        let colour = theme::text_secondary();
        kit::galley(
            ui,
            words,
            size::CALLOUT,
            kit::REGULAR,
            colour,
            f32::INFINITY,
        )
        .size()
        .x
    };
    let links = width(document) + LINK_GAP + width(exhibits) + 3.0 * CELL_PAD;
    let dated = dates_width(ui);
    let columns = [
        col(tr!("Filed"), dated, 0.0, false),
        col(tr!("Form"), 70.0, 0.0, false),
        col(tr!("Period ending"), dated, 0.0, false),
        col(tr!("Description"), 120.0, 1.0, false),
        col("", links, 0.0, false),
    ];
    table::fill(
        ui,
        "financials-filings",
        &columns,
        company.filings.len(),
        |ui, row, column| {
            let filing = &company.filings[row];
            let primary = theme::text_primary();
            let secondary = theme::text_secondary();
            match column {
                0 => table::text_cell(ui, &date(filing.filed), primary),
                1 => table::text_cell(ui, &filing.form, primary),
                2 => {
                    let period = filing.period.map_or_else(|| "—".to_owned(), date);
                    table::text_cell(ui, &period, secondary);
                }
                3 => {
                    let words = description(&filing.description, &filing.form).unwrap_or("—");
                    table::text_cell(ui, words, secondary);
                }
                _ => {
                    link(ui, document, &filing.document_url(company.cik));
                    ui.add_space(LINK_GAP - ui.spacing().item_spacing.x);
                    link(ui, exhibits, &filing.index_url(company.cik));
                }
            }
        },
    );
}

/// A filing's description, when it says more than the Form column: for most reports the SEC's
/// primary document description is the form's own name ("10-Q", "FORM 8-K").
pub(super) fn description<'a>(description: &'a str, form: &str) -> Option<&'a str> {
    let words = description.trim();
    let named = words
        .split_at_checked(5)
        .filter(|(head, _)| head.eq_ignore_ascii_case("form "))
        .map_or(words, |(_, rest)| rest.trim_start());
    (!words.is_empty() && !named.eq_ignore_ascii_case(form)).then_some(words)
}
