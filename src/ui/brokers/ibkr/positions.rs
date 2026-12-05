//! The statement's open positions: a table of the shares the account holds, with what each cost and
//! what it is worth against that cost, or a line saying which of the reasons the section is empty.

use crate::format;
use crate::i18n::{join_list, tr, tr_n};
use crate::ui::kit::table::{self, col};
use crate::ui::kit::{self, size};
use crate::ui::theme;
use degenview_broker_core::{ParsedPositions, Position};
use eframe::egui::{self, Ui};

/// The section's table: the page's roomier one, taller rows and larger cells
/// (`table::LARGE_ROW_HEIGHT`), where a handful of positions is read at a glance. Every position is
/// in it, and the page scrolls rather than the table.
pub(super) fn table(ui: &mut Ui, positions: &[Position]) {
    let ticker =
        table::texts_width_large(ui, 76.0, positions.iter().map(|row| row.symbol.as_str()));
    let columns = [
        col(tr!("Ticker"), ticker, 0.4, false),
        col(tr!("Name"), 170.0, 1.2, false),
        col(tr!("Shares"), 100.0, 0.6, true),
        col(tr!("Cost basis"), 120.0, 0.8, true),
        col(tr!("Unrealized"), 130.0, 0.9, true),
    ];
    table::show_rows(
        ui,
        "ibkr-positions",
        &columns,
        positions.len(),
        true,
        |ui, row, column| {
            let position = &positions[row];
            let primary = theme::text_primary();
            match column {
                0 => table::text_cell_large(ui, &position.symbol, primary),
                1 => table::text_cell_large(ui, &position.description, theme::text_secondary()),
                2 => table::figure_large(ui, &shares(position.quantity), primary),
                3 => table::figure_large(
                    ui,
                    &price(position.cost_basis_price, &position.currency),
                    primary,
                ),
                _ => match position.unrealized() {
                    Some(value) => money_cell(ui, value, &position.currency),
                    None => table::figure_large(ui, "—", theme::text_tertiary()),
                },
            }
        },
    );
}

/// What the section says instead of a table: which of the reasons the statement holds no share,
/// since a query set up for another section is the usual one, and it reads the same as an account
/// that holds nothing until it is named.
pub(super) fn empty(ui: &mut Ui, report: &ParsedPositions) {
    let (title, detail) = no_rows(report);
    note(ui, &title, &detail);
}

/// The title and the detail of [`empty`], in the language in use.
fn no_rows(report: &ParsedPositions) -> (String, String) {
    if report.unreadable > 0 {
        return (
            tr!("The statement's rows could not be read").to_owned(),
            tr_n!(
                report.unreadable,
                "{count} row came without the header that names its columns, so no share could be \
                 matched to it.",
                "{count} rows came without the header that names their columns, so no share could \
                 be matched to them."
            ),
        );
    }
    if !report.skipped.is_empty() {
        return (
            tr!("No shares in the statement").to_owned(),
            tr!("The rows it carried are listed below, each with the reason it has no chart.")
                .to_owned(),
        );
    }
    if report.has_positions_section() {
        return (
            tr!("The statement holds no open positions").to_owned(),
            tr!(
                "Its Open Positions section has no rows: the account held nothing on the \
                 statement's report date."
            )
            .to_owned(),
        );
    }
    let carried: Vec<&str> = report.section_names().collect();
    (
        tr!("The statement has no Open Positions section").to_owned(),
        if carried.is_empty() {
            tr!(
                "The query carries no section this app reads. Ask for an Open Positions section, \
                 in the CSV format, on IBKR's site, then refresh."
            )
            .to_owned()
        } else {
            tr!(
                "The query carries {sections}. Ask for an Open Positions section, in the CSV \
                 format, on IBKR's site, then refresh.",
                sections = join_list(&carried)
            )
            .to_owned()
        },
    )
}

/// A section with nothing to draw: its title, and the sentence that says why.
pub(super) fn note(ui: &mut Ui, title: &str, detail: &str) {
    ui.label(kit::text(
        title,
        size::BODY,
        kit::SEMIBOLD,
        theme::text_primary(),
    ));
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(kit::text(
            detail,
            size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

/// A count as the statement holds it: `120`, `-40.5`, `2.5`, never `120.0000` — shares of a stock,
/// or the contracts of an option, which are counted the same way.
pub(super) fn shares(quantity: f64) -> String {
    let text = format!("{quantity:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format::group_thousands(text)
}

/// `$1,204.60`, a sum of money in the position's own currency: cents, never the long tail a float
/// carries (`$4.306069999` is `$4.31`).
pub(super) fn money(value: f64, currency: &str) -> String {
    format::amount(value, currency)
}

/// A row's gain or loss: the sum at the cent, in the colour of the sign it shows. A sum that rounds
/// to nothing is neither a gain nor a loss, so it keeps the row's own colour rather than a red
/// `$0.00`.
pub(super) fn money_cell(ui: &mut Ui, value: f64, currency: &str) {
    let cents = (value * 100.0).round() / 100.0;
    let colour = if cents < 0.0 {
        theme::DOWN
    } else if cents > 0.0 {
        theme::UP
    } else {
        theme::text_primary()
    };
    table::figure_bold_large(ui, &money(cents, currency), colour);
}

/// `$11.26`, a share's cost in the position's own currency. A price is written the way the Portfolio
/// tab writes one: cents from one unit up, and up to eight decimals under it, so a penny stock still
/// reads `$0.00451` rather than `$0.00`.
pub(super) fn price(value: f64, currency: &str) -> String {
    if value == 0.0 || value.abs() >= 1.0 {
        format::amount(value, currency)
    } else {
        format::headline(value, currency, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_broker_core::{AssetCategory, SkipReason, Skipped};

    /// A statement that carried `sections` and nothing else.
    fn carried(sections: &[&str]) -> ParsedPositions {
        ParsedPositions {
            sections: sections.iter().map(|name| (*name).to_owned()).collect(),
            ..ParsedPositions::default()
        }
    }

    #[test]
    fn shares_keep_what_the_statement_says_and_no_trailing_zeros() {
        assert_eq!(shares(120.0), "120");
        assert_eq!(shares(-40.5), "-40.5");
        assert_eq!(shares(1_500.0), "1,500");
        assert_eq!(shares(0.25), "0.25");
    }

    #[test]
    fn money_carries_the_currency_and_its_sign() {
        assert_eq!(money(1_204.6, "USD"), "$1,204.60");
        assert_eq!(money(-38.0, "EUR"), "-€38.00");
        assert_eq!(money(12.5, "SEK"), "12.50 SEK");
    }

    /// A statement's arithmetic leaves a float's long tail on a sum of money: the column says cents.
    #[test]
    fn a_sum_of_money_is_cents_and_never_a_floats_tail() {
        assert_eq!(money(-699.060_74, "USD"), "-$699.06");
        assert_eq!(money(4.306_069_999, "EUR"), "€4.31");
    }

    #[test]
    fn a_cost_basis_is_a_price_to_the_cent_from_one_unit_up() {
        assert_eq!(price(11.260_607_4, "USD"), "$11.26");
        assert_eq!(price(0.004_512_7, "USD"), "$0.0045127");
        assert_eq!(price(0.0, "USD"), "$0.00");
        assert_eq!(price(1_234.5, "SEK"), "1,234.50 SEK");
    }

    /// A query set up for another section is named by the sections it did carry: the account is not
    /// the one that is empty, the query is.
    #[test]
    fn a_query_that_asks_for_another_section_names_what_it_did_carry() {
        let (title, detail) = no_rows(&carried(&["Trades", "Cash Report"]));
        assert_eq!(title, tr!("The statement has no Open Positions section"));
        assert!(detail.contains("Trades"), "{detail}");
        assert!(detail.contains("Cash Report"), "{detail}");
    }

    #[test]
    fn a_statement_with_nothing_in_it_says_so_rather_than_naming_a_gap() {
        let (title, detail) = no_rows(&carried(&[]));
        assert_eq!(title, tr!("The statement has no Open Positions section"));
        assert!(!detail.contains("{sections}"), "{detail}");
        assert!(!detail.contains("Trades"), "{detail}");
    }

    #[test]
    fn an_empty_positions_section_is_not_the_same_as_a_missing_one() {
        let empty = no_rows(&carried(&["Open Positions", "Trades"])).0;
        let missing = no_rows(&carried(&["Trades"])).0;
        assert_eq!(empty, tr!("The statement holds no open positions"));
        assert_ne!(empty, missing);
    }

    #[test]
    fn rows_that_are_not_shares_point_at_the_list_under_the_section() {
        let parsed = ParsedPositions {
            skipped: vec![Skipped {
                symbol: "AAPL  260116C00200000".to_owned(),
                category: AssetCategory::Other("OPT".to_owned()),
                reason: SkipReason::NotAChartable,
            }],
            ..carried(&["Open Positions"])
        };
        let (title, detail) = no_rows(&parsed);
        assert_eq!(title, tr!("No shares in the statement"));
        assert!(detail.contains("below"), "{detail}");
    }

    #[test]
    fn rows_without_a_header_are_reported_before_an_empty_statement() {
        let parsed = ParsedPositions {
            unreadable: 3,
            ..carried(&["Open Positions"])
        };
        let (title, detail) = no_rows(&parsed);
        assert_eq!(title, tr!("The statement's rows could not be read"));
        assert!(detail.contains('3'), "{detail}");
    }

    fn held(symbol: &str, description: &str, quantity: f64, cost: f64, mark: f64) -> Position {
        Position {
            account: "U17754834".to_owned(),
            conid: None,
            symbol: symbol.to_owned(),
            description: description.to_owned(),
            category: AssetCategory::Stock,
            listing_exchange: "NASDAQ".to_owned(),
            currency: "USD".to_owned(),
            quantity,
            cost_basis_price: cost,
            cost_basis_money: Some(cost * quantity),
            mark_price: Some(mark),
            position_value: Some(mark * quantity),
            report_date: None,
        }
    }

    /// One frame of the table over the page's own rect: a headless screen hands its body all the room
    /// it asks for, and the page's width is what the columns share.
    fn draw(
        screen: &mut crate::ui::render_tests::Screen,
        positions: &[Position],
    ) -> eframe::egui::FullOutput {
        let size = screen.size;
        screen.run(Vec::new(), |ui| {
            let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                eframe::egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        crate::ui::brokers::centred(ui, |ui| table(ui, positions))
                    });
            });
        })
    }

    /// The table says what the statement holds, a sum of money at the cent: a position whose mark
    /// matches its cost to the tenth of a cent is neither a gain nor a loss.
    #[test]
    fn the_table_draws_each_holding_with_its_sum_to_the_cent() {
        use crate::ui::render_tests::Screen;
        let mut screen = Screen::new(eframe::egui::vec2(1200.0, 500.0));
        let positions = [
            held(
                "BULL",
                "Webull Corp - Ordinary Shares",
                120.0,
                11.260_607_4,
                10.83,
            ),
            held(
                "NU",
                "Nu Holdings Ltd - Class A",
                300.0,
                12.003_333_3,
                13.47,
            ),
            held("PATH", "UiPath Inc - Class A", 250.0, 18.400_002, 18.4),
        ];
        let words = Screen::words(&draw(&mut screen, &positions));
        for expected in [
            "BULL",
            "Webull Corp - Ordinary Shares",
            "120",
            "$11.26",
            "-$51.67",
            "NU",
            "$440.00",
            "$0.00",
        ] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
    }

    /// The table as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// ibkr_positions_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib ibkr_positions_gallery -- --ignored"]
    fn ibkr_positions_gallery() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::{AppTheme, apply};
        use eframe::egui::vec2;
        let positions = [
            held(
                "BULL",
                "Webull Corp - Ordinary Shares",
                120.0,
                11.260_607_4,
                10.83,
            ),
            held(
                "GRAB",
                "Grab Holdings Ltd - Class A",
                500.0,
                4.798_391_2,
                5.12,
            ),
            held(
                "NU",
                "Nu Holdings Ltd - Class A",
                300.0,
                12.003_333_3,
                13.47,
            ),
            held("OKLO", "Oklo Inc - Class A", 40.0, 61.5, 52.31),
            held("PATH", "UiPath Inc - Class A", 250.0, 18.400_002, 18.4),
            held("SOFI", "SoFi Technologies Inc", 400.0, 9.106_2, 15.28),
            held("TSLA", "Tesla Inc", 15.0, 421.860_19, 431.26),
        ];
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(1400.0, 520.0));
            apply(&screen.ctx, app_theme);
            let output = draw(&mut screen, &positions);
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-positions-{name}"), output);
            }
        }
    }
}
