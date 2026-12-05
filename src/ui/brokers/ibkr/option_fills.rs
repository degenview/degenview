//! The statement's option fills: the contracts the account bought and sold, newest first, with the
//! strike and the day the contract expires read out of its symbol, the side, how many contracts and
//! the premium a share. They are listed beside the fills of the shares rather than among them: a
//! premium is not a share's price, so the two are not one column of figures.
//!
//! Every fill is in the table, including the ones no band is drawn from — a buy of a contract the
//! statement never sells, or a buy that closed a short the positions section still lists. Those are
//! the fills the caption under the page counts, so the rows and the count agree.

use super::positions::{price, shares};
use super::trades::{newest_first, side_label, side_tint};
use crate::format::group_thousands;
use crate::i18n::{datetime, tr};
use crate::ui::kit::table::{self, col};
use crate::ui::kit::time_text::compact_text;
use crate::ui::theme;
use degenview_broker_core::option::parse_occ;
use degenview_broker_core::{OptionRight, Trade};
use degenview_market_core::calendar::civil_from_days;
use eframe::egui::Ui;

/// The section's table at the page's own row height, since it is one of the page's tables. Every
/// contract fill is in it, newest first, and the page scrolls rather than the table.
pub(super) fn table(ui: &mut Ui, fills: &[Trade]) {
    let shown = newest_first(fills);
    let whens: Vec<String> = shown.iter().map(|fill| compact_text(fill.at_ms)).collect();
    let contracts: Vec<String> = shown.iter().map(|fill| contract_text(fill)).collect();
    let when = table::texts_width(ui, 92.0, whens.iter().map(String::as_str));
    let contract = table::texts_width(ui, 170.0, contracts.iter().map(String::as_str));
    let sides = [tr!("Buy"), tr!("Sell")];
    let side = table::tags_width(ui, 56.0, sides);
    let columns = [
        col(tr!("When"), when, 0.6, false),
        col(tr!("Contract"), contract, 1.2, false),
        // A tag keeps its own width: it is one word, not a column of figures to line up.
        col(tr!("Side"), side, 0.0, false),
        col(tr!("Contracts"), 100.0, 0.6, true),
        col(tr!("Premium"), 110.0, 0.8, true),
    ];
    table::show_rows(
        ui,
        "ibkr-option-fills",
        &columns,
        shown.len(),
        false,
        |ui, row, column| {
            let fill = shown[row];
            let primary = theme::text_primary();
            match column {
                0 => table::figure(ui, &whens[row], theme::text_secondary()),
                1 => table::text_cell(ui, &contracts[row], primary),
                2 => table::tag(ui, side_label(fill.side), side_tint(fill.side)),
                // Contracts are counted as shares are: `2`, `2.5`, never `2.0000`.
                3 => table::figure(ui, &shares(fill.quantity), primary),
                _ => table::figure(ui, &price(fill.price, &fill.currency), primary),
            }
        },
    );
}

/// A contract as its row says it: the underlying's ticker, the strike, whether it is a call or a put
/// and the day it expires — `SOFI 15 Call · Jan 15, 2027`, which is how the band on the chart names
/// the trade. A symbol the reader can place on no strike and no expiry is written as the statement
/// wrote it, since there is nothing else to say about it.
fn contract_text(fill: &Trade) -> String {
    contract_from_symbol(&fill.symbol)
}

/// A contract named from the symbol a fill row carries, for a view that has no parsed `Trade`.
pub(super) fn contract_from_symbol(symbol: &str) -> String {
    let Some(contract) = parse_occ(symbol) else {
        return symbol.trim().to_owned();
    };
    contract_parts(
        &contract.underlying,
        contract.right,
        contract.strike,
        contract.expiry_day,
    )
}

/// A contract's own words, for a row that has its parts and not the symbol: the underlying's
/// ticker, the strike, the right and the day it expires — `SOFI 15 Call · Jan 15, 2027`. The option
/// fills and the options the account is short are written the same way.
pub(super) fn contract_parts(
    underlying: &str,
    right: OptionRight,
    strike: f64,
    expiry_day: i64,
) -> String {
    let strike = strike_text(strike);
    let (year, month, day) = civil_from_days(expiry_day);
    let expiry = datetime::date(year, month, day);
    match right {
        OptionRight::Call => tr!(
            "{underlying} {strike} Call · {expiry}",
            underlying = underlying,
            strike = strike,
            expiry = expiry
        ),
        OptionRight::Put => tr!(
            "{underlying} {strike} Put · {expiry}",
            underlying = underlying,
            strike = strike,
            expiry = expiry
        ),
    }
}

/// A strike as a contract writes it: `450`, `202.5`, `0.5` — never `450.00`, which reads like a
/// price — and grouped where it runs to thousands.
fn strike_text(strike: f64) -> String {
    let text = format!("{strike:.3}");
    group_thousands(text.trim_end_matches('0').trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;
    use degenview_broker_core::{AssetCategory, TradeSide};
    use eframe::egui::vec2;

    /// One contract filled, `at_ms` after the epoch.
    fn fill(symbol: &str, side: TradeSide, quantity: f64, at_ms: i64) -> Trade {
        Trade {
            account: "U1234567".to_owned(),
            conid: None,
            symbol: symbol.to_owned(),
            category: AssetCategory::Other("OPT".to_owned()),
            currency: "USD".to_owned(),
            side,
            quantity,
            price: 6.5,
            at_ms,
        }
    }

    /// The contract is written out of its symbol: the ticker, the strike, the right and the day it
    /// expires.
    #[test]
    fn a_row_names_the_contract_the_way_the_chart_does() {
        assert_eq!(
            contract_text(&fill("SOFI  270115C00015000", TradeSide::Sell, 3.0, 0)),
            "SOFI 15 Call · Jan 15, 2027"
        );
        assert_eq!(
            contract_text(&fill("BRK B 261218P00400000", TradeSide::Buy, 1.0, 0)),
            "BRK B 400 Put · Dec 18, 2026"
        );
        // A strike that runs to thousands keeps its grouping and drops its zeros.
        assert_eq!(
            contract_text(&fill("SPX   261218C05020500", TradeSide::Buy, 1.0, 0)),
            "SPX 5,020.5 Call · Dec 18, 2026"
        );
    }

    /// A symbol the reader can place on no strike and no expiry has nothing else to say: the row
    /// repeats what the statement wrote, trimmed of the padding IBKR pads with.
    #[test]
    fn a_symbol_with_no_strike_is_written_as_the_statement_wrote_it() {
        assert_eq!(
            contract_text(&fill("SOMETHING  ELSE", TradeSide::Buy, 1.0, 0)),
            "SOMETHING  ELSE"
        );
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

    /// The table lists the newest contract first, whatever order the statement wrote them in, and
    /// every fill is in it: the page scrolls rather than the table.
    #[test]
    fn every_contract_fill_is_drawn_newest_first() {
        let mut screen = Screen::new(vec2(1200.0, 400.0));
        let fills = [
            // As the statement writes them: grouped by contract, not by time.
            fill(
                "NU    270115C00015000",
                TradeSide::Sell,
                5.0,
                1_770_126_000_000,
            ),
            fill(
                "SOFI  270115C00015000",
                TradeSide::Buy,
                3.0,
                1_770_212_400_000,
            ),
        ];
        let words = Screen::words(&draw(&mut screen, &fills));
        let at = |word: &str| {
            words
                .iter()
                .position(|text| text == word)
                .unwrap_or_else(|| panic!("{word} is not in the table: {words:?}"))
        };
        assert!(
            at("SOFI 15 Call · Jan 15, 2027") < at("NU 15 Call · Jan 15, 2027"),
            "{words:?}"
        );
        for expected in [
            "Contract",
            "Contracts",
            "Premium",
            "Buy",
            "Sell",
            "3",
            "5",
            "$6.50",
        ] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
    }

    /// The table as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// broker_option_fills_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib broker_option_fills_gallery -- --ignored"]
    fn broker_option_fills_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
        let symbols = [
            "SOFI  270115C00015000",
            "SOFI  270115P00012000",
            "NU    261218C00018000",
            "GRAB  261218C00005000",
            "TSLA  270219C00450000",
        ];
        let fills: Vec<Trade> = (0..12)
            .map(|at| {
                fill(
                    symbols[at % symbols.len()],
                    if at % 2 == 0 {
                        TradeSide::Sell
                    } else {
                        TradeSide::Buy
                    },
                    1.0 + (at % 4) as f64,
                    1_770_126_000_000 + at as i64 * 86_400_000,
                )
            })
            .collect();
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(1200.0, 560.0));
            apply(&screen.ctx, app_theme);
            let output = draw(&mut screen, &fills);
            if gallery_dir().is_some() {
                screen.save(&format!("broker-option-fills-{name}"), output);
            }
        }
    }
}
