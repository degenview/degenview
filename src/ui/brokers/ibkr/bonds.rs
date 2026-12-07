//! The statement's bond fills: the bonds the account bought and sold, newest first, with the side,
//! the face value and the price. They are listed in a table of their own rather than among the fills
//! of the shares: a bond is quoted as a percentage of its face value, which is no share's price, so
//! the two are not one column of figures.
//!
//! The face value is the quantity the statement writes — `10,000` for ten thousand of face — and the
//! price is what a bond is quoted at: `98.5156%`, which is what a buyer pays for every hundred of
//! face value.

use super::positions::shares;
use super::trades::{newest_first, side_label, side_tint};
use crate::format::group_thousands;
use crate::i18n::tr;
use crate::ui::kit::table::{self, col};
use crate::ui::kit::time_text::compact_text;
use crate::ui::theme;
use degenview_broker_core::Trade;
use eframe::egui::Ui;

/// The section's table at the page's own row height, since it is one of the page's tables. Every
/// bond fill is in it, newest first, and the page scrolls rather than the table.
pub(super) fn table(ui: &mut Ui, fills: &[Trade]) {
    let shown = newest_first(fills);
    let whens: Vec<String> = shown.iter().map(|fill| compact_text(fill.at_ms)).collect();
    let when = table::texts_width(ui, 92.0, whens.iter().map(String::as_str));
    let bonds = table::texts_width(ui, 96.0, shown.iter().map(|fill| fill.symbol.as_str()));
    let sides = [tr!("Buy"), tr!("Sell")];
    let side = table::tags_width(ui, 56.0, sides);
    let columns = [
        col(tr!("When"), when, 0.6, false),
        col(tr!("Bond"), bonds, 1.0, false),
        // A tag keeps its own width: it is one word, not a column of figures to line up.
        col(tr!("Side"), side, 0.0, false),
        col(tr!("Face value"), 110.0, 0.7, true),
        col(tr!("Price"), 100.0, 0.7, true),
    ];
    table::show_rows(
        ui,
        "ibkr-bond-fills",
        &columns,
        shown.len(),
        false,
        |ui, row, column| {
            let fill = shown[row];
            let primary = theme::text_primary();
            match column {
                0 => table::figure(ui, &whens[row], theme::text_secondary()),
                1 => table::text_cell(ui, &fill.symbol, primary),
                2 => table::tag(ui, side_label(fill.side), side_tint(fill.side)),
                // Face value is counted as shares are: `10,000`, never `10000.0000`.
                3 => table::figure(ui, &shares(fill.quantity), primary),
                _ => table::figure(ui, &percent(fill.price), primary),
            }
        },
    );
}

/// A bond's price as the statement quotes it — a percentage of its face value — to four decimals,
/// the trailing zeros dropped: `98.5156%`, `101.25%`, `100%`.
pub(super) fn percent(price: f64) -> String {
    let text = format!("{price:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{}%", group_thousands(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;
    use degenview_broker_core::{AssetCategory, TradeSide};
    use eframe::egui::vec2;

    /// One bond filled: `face` of face value, at `price` per hundred of it, `at_ms` after the epoch.
    fn fill(symbol: &str, side: TradeSide, face: f64, price: f64, at_ms: i64) -> Trade {
        Trade {
            account: "U1234567".to_owned(),
            conid: None,
            symbol: symbol.to_owned(),
            category: AssetCategory::Other("BOND".to_owned()),
            currency: "USD".to_owned(),
            side,
            quantity: face,
            price,
            at_ms,
        }
    }

    /// A bond is quoted per hundred of face value, so a row's price is a percentage: the four
    /// decimals the statement writes, and no trailing zeros.
    #[test]
    fn a_price_is_read_as_a_percentage_of_face_value() {
        assert_eq!(percent(98.5156), "98.5156%");
        assert_eq!(percent(101.25), "101.25%");
        assert_eq!(percent(99.5), "99.5%");
        assert_eq!(percent(100.0), "100%");
    }

    /// One frame of the table over the page's own rect, the way the page draws it.
    fn draw(screen: &mut Screen, fills: &[Trade]) -> eframe::egui::FullOutput {
        let size = screen.size;
        screen.run(Vec::new(), |ui| {
            let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                eframe::egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        crate::ui::brokers::centred(ui, |ui| table(ui, fills))
                    });
            });
        })
    }

    /// A statement's bond fills as it writes them: grouped by bond, not by time.
    fn fills() -> [Trade; 2] {
        [
            fill(
                "US912828XG87",
                TradeSide::Buy,
                10_000.0,
                98.5156,
                1_770_126_000_000,
            ),
            fill(
                "US38141GXK75",
                TradeSide::Sell,
                5_000.0,
                101.25,
                1_770_212_400_000,
            ),
        ]
    }

    /// The table lists the newest bond first, whatever order the statement wrote them in, and names
    /// each row's face value and price.
    #[test]
    fn every_bond_fill_is_drawn_newest_first() {
        let mut screen = Screen::new(vec2(1200.0, 400.0));
        let fills = fills();
        let words = Screen::words(&draw(&mut screen, &fills));
        let at = |word: &str| {
            words
                .iter()
                .position(|text| text == word)
                .unwrap_or_else(|| panic!("{word} is not in the table: {words:?}"))
        };
        assert!(at("US38141GXK75") < at("US912828XG87"), "{words:?}");
        for expected in [
            "Bond",
            "Side",
            "Face value",
            "Price",
            "Buy",
            "Sell",
            "10,000",
            "5,000",
            "98.5156%",
            "101.25%",
        ] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
    }

    /// The table as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// broker_bond_fills_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib broker_bond_fills_gallery -- --ignored"]
    fn broker_bond_fills_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
        let fills = fills();
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(1200.0, 400.0));
            apply(&screen.ctx, app_theme);
            let output = draw(&mut screen, &fills);
            if gallery_dir().is_some() {
                screen.save(&format!("broker-bond-fills-{name}"), output);
            }
        }
    }
}
