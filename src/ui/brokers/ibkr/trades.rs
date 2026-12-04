//! The statement's past trades: the shares the account bought and sold, newest first, with the side,
//! the shares and the price. Under the table a line counts what the charts draw, since a fill is an
//! arrow on its stock's chart and the fills that are not shares are counted rather than dropped in
//! silence. The fills of the contracts are the table beside this one (`option_fills`).

use super::positions::{note, price, shares};
use crate::i18n::{tr, tr_n};
use crate::ui::kit::table::{self, col};
use crate::ui::kit::{self, size, time_text::compact_text};
use crate::ui::theme;
use degenview_broker_core::{ParsedPositions, Trade, TradeSide};
use eframe::egui::{Color32, Ui};

/// The section's table: the page's own row height, since it is one of two tables on the page. Every
/// fill is in it, newest first, and the page scrolls rather than the table.
pub(super) fn table(ui: &mut Ui, trades: &[Trade]) {
    let shown = newest_first(trades);
    let whens: Vec<String> = shown
        .iter()
        .map(|trade| compact_text(trade.at_ms))
        .collect();
    let when = table::texts_width(ui, 92.0, whens.iter().map(String::as_str));
    let ticker = table::texts_width(ui, 72.0, shown.iter().map(|trade| trade.symbol.as_str()));
    let sides = [tr!("Buy"), tr!("Sell")];
    let side = table::tags_width(ui, 56.0, sides);
    let columns = [
        col(tr!("When"), when, 0.6, false),
        col(tr!("Ticker"), ticker, 0.5, false),
        // A tag keeps its own width: it is one word, not a column of figures to line up.
        col(tr!("Side"), side, 0.0, false),
        col(tr!("Shares"), 90.0, 0.6, true),
        col(tr!("Price"), 110.0, 0.8, true),
    ];
    table::show_rows(
        ui,
        "ibkr-trades",
        &columns,
        shown.len(),
        false,
        |ui, row, column| {
            let trade = shown[row];
            let primary = theme::text_primary();
            match column {
                0 => table::figure(ui, &whens[row], theme::text_secondary()),
                1 => table::text_cell(ui, &trade.symbol, primary),
                2 => table::tag(ui, side_label(trade.side), side_tint(trade.side)),
                3 => table::figure(ui, &shares(trade.quantity), primary),
                _ => table::figure(ui, &price(trade.price, &trade.currency), primary),
            }
        },
    );
}

/// The fills to draw, every one of them, newest first. The statement writes its Trades section
/// grouped by ticker, so the order it wrote them in is no timeline: the page orders them itself.
/// Both tables of fills order their rows with this, so the shares and the contracts read alike.
pub(super) fn newest_first(trades: &[Trade]) -> Vec<&Trade> {
    let mut shown: Vec<&Trade> = trades.iter().collect();
    shown.sort_by_key(|trade| std::cmp::Reverse(trade.at_ms));
    shown
}

/// The side a fill was on, in the language in use.
pub(super) fn side_label(side: TradeSide) -> &'static str {
    match side {
        TradeSide::Buy => tr!("Buy"),
        TradeSide::Sell => tr!("Sell"),
    }
}

/// A buy in the colour of a gain and a sell in the colour of a loss, as the Paper tables tag a side.
pub(super) fn side_tint(side: TradeSide) -> Color32 {
    match side {
        TradeSide::Buy => theme::UP,
        TradeSide::Sell => theme::DOWN,
    }
}

/// What the section says instead of a table: a statement that carried its Trades section and made
/// no trade in it says so, and one that carried none says which section to ask for.
pub(super) fn empty(ui: &mut Ui, report: &ParsedPositions) {
    if report.has_trades_section() {
        note(
            ui,
            tr!("The statement holds no trades"),
            tr!(
                "Its Trades section has no rows: the account made no trade in the statement's \
                 period."
            ),
        );
    } else {
        note(
            ui,
            tr!("The statement carries no Trades section"),
            tr!("Ask for a Trades section in the query on IBKR's site, then refresh."),
        );
    }
}

/// The lines under the table: how many fills a chart draws, how many are not shares, and how many
/// sold options the statement holds. A statement with none of them says nothing.
pub(super) fn notes(ui: &mut Ui, report: &ParsedPositions) {
    for line in note_lines(report) {
        ui.add_space(4.0);
        ui.label(kit::text(
            line,
            size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_secondary(),
        ));
    }
}

/// The captions [`notes`] writes, in the language in use.
fn note_lines(report: &ParsedPositions) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    if !report.trades.is_empty() {
        lines.push(tr_n!(
            report.trades.len(),
            "{count} fill is drawn on the chart of its stock.",
            "{count} fills are drawn on the charts of their stocks."
        ));
    }
    if !report.options.is_empty() {
        lines.push(tr_n!(
            report.options.len(),
            "{count} sold option is drawn at its strike on its stock's chart.",
            "{count} sold options are drawn at their strikes on their stocks' charts."
        ));
    }
    if report.trades_skipped > 0 {
        lines.push(tr_n!(
            report.trades_skipped,
            "{count} fill is not a share and has no chart.",
            "{count} fills are not shares and have no chart."
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_broker_core::AssetCategory;

    fn carried(sections: &[&str]) -> ParsedPositions {
        ParsedPositions {
            sections: sections.iter().map(|name| (*name).to_owned()).collect(),
            ..ParsedPositions::default()
        }
    }

    /// One fill of `symbol` at `price`, `at_ms` after the epoch.
    fn fill(symbol: &str, side: TradeSide, price: f64, at_ms: i64) -> Trade {
        Trade {
            account: "U1234567".to_owned(),
            conid: None,
            symbol: symbol.to_owned(),
            category: AssetCategory::Stock,
            currency: "USD".to_owned(),
            side,
            quantity: 10.0,
            price,
            at_ms,
        }
    }

    #[test]
    fn the_fills_drawn_and_the_fills_without_a_chart_are_counted_apart() {
        let report = ParsedPositions {
            trades: vec![
                fill("HIMS", TradeSide::Buy, 16.0, 1_770_126_000_000),
                fill("AAPL", TradeSide::Sell, 190.0, 1_770_212_400_000),
            ],
            trades_skipped: 1,
            ..carried(&["Trades"])
        };
        let lines = note_lines(&report);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with('2'), "{lines:?}");
        assert!(lines[1].starts_with('1'), "{lines:?}");
        // A statement with no fills of any kind has nothing to say about them.
        assert!(note_lines(&carried(&["Open Positions"])).is_empty());
    }

    /// The options a chart draws are counted under the table, in the language in use.
    #[test]
    fn the_options_drawn_are_counted_under_the_table() {
        let report = ParsedPositions {
            options: vec![sold("AAPL", 210.0), sold("AAPL", 220.0), sold("NU", 15.0)],
            ..carried(&[])
        };
        let lines = note_lines(&report);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with('3'), "{lines:?}");
        assert!(note_lines(&carried(&["Open Positions"])).is_empty());
    }

    fn sold(symbol: &str, strike: f64) -> degenview_broker_core::SoldOption {
        degenview_broker_core::SoldOption {
            underlying: symbol.to_owned(),
            symbol: format!("{symbol:<6}260116C{:08.0}", strike * 1000.0),
            conid: None,
            right: degenview_broker_core::OptionRight::Call,
            strike,
            expiry_ms: 1_800_029_000_000,
            contracts: 1.0,
            premium: 4.5,
            currency: "USD".to_owned(),
            sold_at_ms: None,
            closed_at_ms: None,
            bought_back: None,
        }
    }

    /// One frame of the table over the page's own rect, the way the page draws it.
    fn draw(
        screen: &mut crate::ui::render_tests::Screen,
        trades: &[Trade],
    ) -> eframe::egui::FullOutput {
        let size = screen.size;
        screen.run(Vec::new(), |ui| {
            let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                eframe::egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        crate::ui::brokers::centred(ui, |ui| table(ui, trades))
                    });
            });
        })
    }

    /// The table lists the newest fill first, whatever order the statement wrote them in: the
    /// Trades section is grouped by ticker, so its order is no timeline.
    #[test]
    fn the_table_lists_the_newest_fill_first() {
        use crate::ui::render_tests::Screen;
        let mut screen = Screen::new(eframe::egui::vec2(1200.0, 400.0));
        let trades = [
            // As the statement writes them: newest of one ticker, then an older one of another.
            fill("NEW", TradeSide::Sell, 190.0, 1_770_212_400_000),
            fill("OLD", TradeSide::Buy, 16.0, 1_770_126_000_000),
        ];
        let words = Screen::words(&draw(&mut screen, &trades));
        let at = |word: &str| {
            words
                .iter()
                .position(|text| text == word)
                .unwrap_or_else(|| panic!("{word} is not in the table: {words:?}"))
        };
        assert!(at("NEW") < at("OLD"), "{words:?}");
        for expected in ["Buy", "Sell", "10", "$190.00", "$16.00"] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
    }

    /// Every fill is drawn, newest first: the table is as tall as its rows need, so a statement of
    /// more fills than the page has room for scrolls with the page instead of losing the rest.
    #[test]
    fn every_fill_is_drawn_newest_first() {
        let fills: Vec<Trade> = (0..30)
            .map(|at| {
                fill(
                    &format!("T{at}"),
                    TradeSide::Buy,
                    10.0,
                    1_770_126_000_000 + at as i64 * 60_000,
                )
            })
            .collect();
        // The statement's own order is grouped by ticker, so it is not a timeline to keep.
        let shuffled: Vec<Trade> = fills.iter().rev().cloned().collect();
        let shown = newest_first(&shuffled);
        assert_eq!(shown.len(), shuffled.len());
        assert_eq!(shown[0].symbol, "T29");
        assert_eq!(shown[shown.len() - 1].symbol, "T0");
        assert!(
            shown.windows(2).all(|pair| pair[0].at_ms >= pair[1].at_ms),
            "not newest first: {shown:#?}"
        );
    }

    /// The table as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// broker_trades_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib broker_trades_gallery -- --ignored"]
    fn broker_trades_gallery() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::{AppTheme, apply};
        use eframe::egui::vec2;
        let trades: Vec<Trade> = (0..16)
            .map(|at| {
                fill(
                    ["HIMS", "NU", "GRAB", "SOFI", "TSLA"][at % 5],
                    if at % 2 == 0 {
                        TradeSide::Buy
                    } else {
                        TradeSide::Sell
                    },
                    9.42 + at as f64,
                    1_770_126_000_000 + at as i64 * 86_400_000,
                )
            })
            .collect();
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(1200.0, 660.0));
            apply(&screen.ctx, app_theme);
            let output = draw(&mut screen, &trades);
            if gallery_dir().is_some() {
                screen.save(&format!("broker-trades-{name}"), output);
            }
        }
    }
}
