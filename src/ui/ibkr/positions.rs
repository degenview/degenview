//! The statement's positions, and the rows that are not shares. A table of the shares the account
//! holds, with what each cost and what it is worth against that cost; the rest is a list at the side
//! saying why a row is not in it.

use crate::format;
use crate::i18n::{tr, tr_n};
use crate::model::statement::reason_sentence;
use crate::ui::kit::table::{self, col};
use crate::ui::kit::{self, size};
use crate::ui::theme;
use degenview_broker_core::{ParsedPositions, Position};
use eframe::egui::{ScrollArea, Ui};

/// How many rows of the "not charted" list are shown: a statement of hundreds of options would
/// otherwise push the table off the window.
const LISTED_SKIPS: usize = 12;

/// The page's only table, so it takes the roomier table: taller rows and larger cells
/// (`table::LARGE_ROW_HEIGHT`), where a handful of positions is read at a glance.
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
    let count = positions.len();
    table::fill_large(ui, "ibkr-positions", &columns, count, |ui, row, column| {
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
    });
}

/// The rows the statement has that no chart can take, and why. Drawn at the side of the table, so
/// a statement that is all shares shows nothing at all here.
pub(super) fn not_charted(ui: &mut Ui, report: &ParsedPositions) {
    ui.label(kit::text(
        tr!("Not charted"),
        size::HEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
    ));
    ui.add_space(8.0);
    ScrollArea::vertical()
        .id_salt("ibkr-not-charted")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for row in report.skipped.iter().take(LISTED_SKIPS) {
                ui.label(kit::text(
                    tr!(
                        "{symbol}: {reason}",
                        symbol = row.symbol,
                        reason = reason_sentence(row.reason)
                    ),
                    size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
                ui.add_space(6.0);
            }
            if report.skipped.len() > LISTED_SKIPS {
                let more = report.skipped.len() - LISTED_SKIPS;
                ui.label(kit::text(
                    tr_n!(more, "{count} more row", "{count} more rows"),
                    size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_tertiary(),
                ));
                ui.add_space(6.0);
            }
            if report.unreadable > 0 {
                ui.label(kit::text(
                    tr_n!(
                        report.unreadable,
                        "{count} row could not be read",
                        "{count} rows could not be read"
                    ),
                    size::CAPTION + 0.5,
                    kit::REGULAR,
                    kit::ORANGE,
                ));
            }
        });
}

/// Shares as the statement holds them: `120`, `-40.5`, never `120.0000`.
fn shares(quantity: f64) -> String {
    let text = format!("{quantity:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format::group_thousands(text)
}

/// `$1,204.60`, a sum of money in the position's own currency: cents, never the long tail a float
/// carries (`$4.306069999` is `$4.31`).
fn money(value: f64, currency: &str) -> String {
    format::amount(value, currency)
}

/// A row's gain or loss: the sum at the cent, in the colour of the sign it shows. A sum that rounds
/// to nothing is neither a gain nor a loss, so it keeps the row's own colour rather than a red
/// `$0.00`.
fn money_cell(ui: &mut Ui, value: f64, currency: &str) {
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
fn price(value: f64, currency: &str) -> String {
    if value == 0.0 || value.abs() >= 1.0 {
        format::amount(value, currency)
    } else {
        format::headline(value, currency, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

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

    fn held(symbol: &str, description: &str, quantity: f64, cost: f64, mark: f64) -> Position {
        Position {
            account: "U17754834".to_owned(),
            conid: None,
            symbol: symbol.to_owned(),
            description: description.to_owned(),
            category: degenview_broker_core::AssetCategory::Stock,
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
    ) -> egui::FullOutput {
        let size = screen.size;
        screen.run(Vec::new(), |ui| {
            let page = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            ui.scope_builder(egui::UiBuilder::new().max_rect(page), |ui| {
                egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        super::super::centred(ui, |ui| table(ui, positions))
                    });
            });
        })
    }

    /// The table says what the statement holds, a sum of money at the cent: a position whose mark
    /// matches its cost to the tenth of a cent is neither a gain nor a loss.
    #[test]
    fn the_table_draws_each_holding_with_its_sum_to_the_cent() {
        use crate::ui::render_tests::Screen;
        let mut screen = Screen::new(egui::vec2(1200.0, 500.0));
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

    /// The page's table as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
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

            // The fields above the table, and the mask of a token the Keychain holds.
            let mut screen = Screen::new(vec2(700.0, 260.0));
            apply(&screen.ctx, app_theme);
            let size = screen.size;
            let mut value = String::new();
            let output = screen.run(Vec::new(), |ui| {
                let page = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                ui.scope_builder(egui::UiBuilder::new().max_rect(page), |ui| {
                    egui::Frame::new()
                        .fill(theme::background())
                        .inner_margin(8)
                        .show(ui, |ui| {
                            super::super::centred(ui, |ui| {
                                kit::card_frame(false).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    kit::stored_secret_field(
                                        ui,
                                        "gallery-token",
                                        tr!("Flex token"),
                                        Some("The token is stored in this Mac's Keychain."),
                                        tr!("Paste the token"),
                                        &mut value,
                                        true,
                                    );
                                });
                            });
                        });
                });
            });
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-token-{name}"), output);
            }
        }
    }
}
