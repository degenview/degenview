//! The statement's rows that no chart takes, and why: an option held long, a currency, a future, or
//! a row that came without the fields a line needs. Folded away under the two tables, so a statement
//! that is all shares shows nothing at all here.

use crate::i18n::{tr, tr_n};
use crate::model::statement::reason_sentence;
use crate::ui::kit::{self, disclosure, size};
use crate::ui::theme;
use degenview_broker_core::{ParsedPositions, SkipReason};
use eframe::egui::{self, Color32, Ui};

/// How many rows the unfolded list writes before it counts the rest: a statement of hundreds of
/// options would otherwise run far below the page.
const LISTED_SKIPS: usize = 12;

/// The folded row, and what it writes when it is open.
pub(super) fn section(ui: &mut Ui, report: &ParsedPositions, open: &mut bool) {
    let rows = report.skipped.len() + report.unreadable;
    let response = disclosure::row(
        ui,
        egui::Id::unique("ibkr-not-charted"),
        *open,
        tr!("Not charted"),
        &tr_n!(rows, "{count} row", "{count} rows"),
        &[],
        true,
    );
    if response.clicked() {
        *open = !*open;
    }
    if *open {
        list(ui, report);
    }
}

/// What the row folds: what the list is, a line per row and its reason, and the rows that could not
/// be read at all.
fn list(ui: &mut Ui, report: &ParsedPositions) {
    ui.spacing_mut().item_spacing.y = 0.0;
    caption(
        ui,
        reason_sentence(SkipReason::NotAChartable),
        theme::text_secondary(),
    );
    for row in report.skipped.iter().take(LISTED_SKIPS) {
        caption(
            ui,
            &tr!(
                "{symbol}: {reason}",
                symbol = row.symbol,
                reason = reason_sentence(row.reason)
            ),
            theme::text_secondary(),
        );
    }
    if report.skipped.len() > LISTED_SKIPS {
        let more = report.skipped.len() - LISTED_SKIPS;
        caption(
            ui,
            &tr_n!(more, "{count} more row", "{count} more rows"),
            theme::text_tertiary(),
        );
    }
    if report.unreadable > 0 {
        caption(
            ui,
            &tr_n!(
                report.unreadable,
                "{count} row could not be read",
                "{count} rows could not be read"
            ),
            kit::ORANGE,
        );
    }
}

/// One line of the unfolded list, under the row's title.
fn caption(ui: &mut Ui, text: &str, colour: Color32) {
    ui.add_space(5.0);
    ui.horizontal_top(|ui| {
        ui.add_space(disclosure::BODY_INDENT);
        ui.add(egui::Label::new(kit::text(text, size::CAPTION + 0.5, kit::REGULAR, colour)).wrap());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Clicker;
    use degenview_broker_core::{AssetCategory, Skipped};
    use eframe::egui::vec2;

    fn skipped(symbol: &str, reason: SkipReason) -> Skipped {
        Skipped {
            symbol: symbol.to_owned(),
            category: AssetCategory::Other("OPT".to_owned()),
            reason,
        }
    }

    /// The rows are folded away until the row is clicked, and the click is remembered: a page that
    /// scrolls must not fold them back under the person reading them.
    #[test]
    fn the_rows_with_no_chart_are_folded_until_they_are_clicked() {
        let mut screen = Clicker::new(vec2(900.0, 600.0));
        let report = ParsedPositions {
            skipped: vec![skipped("AAPL  260116C00200000", SkipReason::NotAChartable)],
            ..ParsedPositions::default()
        };
        let mut open = false;
        {
            let mut body = |ui: &mut Ui| section(ui, &report, &mut open);
            screen.frame(Vec::new(), &mut body);
            assert!(
                !screen.words().iter().any(|text| text.contains("AAPL")),
                "the rows start folded: {:?}",
                screen.words()
            );
            assert!(
                screen
                    .words()
                    .iter()
                    .any(|text| *text == tr!("Not charted"))
            );
            screen.click_text(tr!("Not charted"), &mut body);
        }
        assert!(open, "a click unfolds the rows");
        assert!(
            screen.words().iter().any(|text| text.contains("AAPL")),
            "{:?}",
            screen.words()
        );
    }

    /// The folded row says how many rows there are, and the rows that could not be read are counted
    /// in the same number: they are the same problem, and the body names them apart.
    #[test]
    fn the_folded_row_counts_the_rows_that_could_not_be_read_too() {
        let mut screen = Clicker::new(vec2(900.0, 600.0));
        let report = ParsedPositions {
            skipped: vec![skipped("EUR.USD", SkipReason::NotAChartable)],
            unreadable: 2,
            ..ParsedPositions::default()
        };
        let mut open = true;
        screen.frame(Vec::new(), &mut |ui| section(ui, &report, &mut open));
        let words = screen.words();
        assert!(words.contains(&"3 rows"), "{words:?}");
        assert!(
            words.iter().any(|text| text.contains('2')),
            "the rows that could not be read: {words:?}"
        );
    }
}
