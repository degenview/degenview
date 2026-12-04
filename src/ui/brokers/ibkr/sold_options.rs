//! The options the account is still short: one row per trade, soonest expiry first, with the
//! contract, that day, how many contracts, the premium a share, where the trade breaks even, what it
//! collected and how far the shares the account holds stand from the strike at the statement's mark.
//!
//! The chart draws the same trades as bands on the underlying; this is the list of what is still
//! open, for the account whose statement it is. A trade the statement has closed is not here — the
//! positions list holds only what is still short, and [`SoldOption::is_closed`] names the rest — so
//! the rows are the risk the account carries now.

use super::option_fills::contract_parts;
use super::positions::{price, shares};
use crate::format;
use crate::i18n::{tr, tr_n};
use crate::ui::kit::table::{self, col};
use crate::ui::theme;
use degenview_broker_core::{ParsedPositions, SoldOption, market_key};
use eframe::egui::Ui;
use std::collections::HashMap;

/// The milliseconds in a day, for the countdown and the expiry's own day.
const DAY_MS: i64 = 86_400_000;

/// Whether the statement holds an option the account is still short: what the page asks before it
/// draws the section at all, since a statement of shares alone has none.
pub(super) fn any_open(report: &ParsedPositions) -> bool {
    report.options.iter().any(|option| !option.is_closed())
}

/// The section's table at the page's own row height, since it is one of the page's tables. Every
/// open short is in it, soonest expiry first, and the page scrolls rather than the table.
pub(super) fn table(ui: &mut Ui, report: &ParsedPositions, now_ms: i64) {
    let open = open(report);
    let marks = marks(report);
    let contracts: Vec<String> = open.iter().map(|option| contract_text(option)).collect();
    let days: Vec<String> = open
        .iter()
        .map(|option| expiry_text(option, now_ms))
        .collect();
    let contract = table::texts_width(ui, 170.0, contracts.iter().map(String::as_str));
    let expiry = table::texts_width(ui, 88.0, days.iter().map(String::as_str));
    let columns = [
        col(tr!("Contract"), contract, 1.2, false),
        col(tr!("Expiry"), expiry, 0.5, false),
        col(tr!("Contracts"), 90.0, 0.6, true),
        col(tr!("Premium"), 100.0, 0.8, true),
        col(tr!("Break-even"), 110.0, 0.8, true),
        col(tr!("Collected"), 120.0, 0.9, true),
        col(tr!("Distance"), 100.0, 0.8, true),
    ];
    table::show_rows(
        ui,
        "ibkr-sold-options",
        &columns,
        open.len(),
        false,
        |ui, row, column| {
            let option = open[row];
            let primary = theme::text_primary();
            match column {
                0 => table::text_cell(ui, &contracts[row], primary),
                1 => table::figure(ui, &days[row], theme::text_secondary()),
                2 => table::figure(ui, &shares(option.contracts), primary),
                3 => table::figure(ui, &price(option.premium, &option.currency), primary),
                4 => table::figure(ui, &price(option.breakeven(), &option.currency), primary),
                5 => table::figure(
                    ui,
                    &format::amount(option.premium_collected(), &option.currency),
                    primary,
                ),
                _ => match marks.get(&option.market()) {
                    Some(mark) => table::figure(
                        ui,
                        &signed_price(mark - option.strike, &option.currency),
                        primary,
                    ),
                    None => table::figure(ui, "—", theme::text_tertiary()),
                },
            }
        },
    );
}

/// The open shorts, soonest expiry first: the one the shares have the least time to reach, or to
/// stay away from, is the one whose risk is closest. A day the statement leaves out sorts first
/// rather than nowhere.
fn open(report: &ParsedPositions) -> Vec<&SoldOption> {
    let mut open: Vec<&SoldOption> = report
        .options
        .iter()
        .filter(|option| !option.is_closed())
        .collect();
    open.sort_by_key(|option| option.expiry_ms);
    open
}

/// The statement's mark for each market it holds, by [`market_key`]: what the shares stood at on
/// the report date, which is the only price the page has for them.
fn marks(report: &ParsedPositions) -> HashMap<String, f64> {
    report
        .positions
        .iter()
        .filter_map(|position| {
            position
                .mark_price
                .map(|mark| (market_key(&position.symbol), mark))
        })
        .collect()
}

/// The contract as the row says it, the way the option fills table and the chart's band do: the
/// underlying's ticker, the strike, whether it is a call or a put and the day it expires.
fn contract_text(option: &SoldOption) -> String {
    contract_parts(
        &option.underlying,
        option.right,
        option.strike,
        expiry_day(option),
    )
}

/// The day the contract expires, counted from 1 January 1970: the expiry is the session's open on
/// that day, so its UTC date is the day itself.
fn expiry_day(option: &SoldOption) -> i64 {
    option.expiry_ms.div_euclid(DAY_MS)
}

/// How long the trade has left, for the column beside its contract: the days from `now_ms` to the
/// expiry, `Today` on its own day, and `Expired` for a statement read after it. A statement that
/// carries no expiry has no countdown to give.
fn expiry_text(option: &SoldOption, now_ms: i64) -> String {
    if option.expiry_ms <= 0 {
        return "—".to_owned();
    }
    let expiry_day = expiry_day(option);
    let now_day = now_ms.div_euclid(DAY_MS);
    if expiry_day < now_day {
        return tr!("Expired").to_owned();
    }
    let days = expiry_day - now_day;
    if days == 0 {
        tr!("Today").to_owned()
    } else {
        tr_n!(days, "in {count} day", "in {count} days")
    }
}

/// How far the shares stood from the strike at the statement's mark, with the sign of the side they
/// stood on: `+$2.30` above it, `-$1.10` below, `$0.00` at it.
fn signed_price(value: f64, currency: &str) -> String {
    let text = price(value, currency);
    if value > 0.0 {
        format!("+{text}")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;
    use degenview_broker_core::{AssetCategory, OptionRight, ParsedPositions, Position};
    use degenview_market_core::calendar::days_from_civil;
    use degenview_market_core::market::session;
    use eframe::egui::vec2;

    /// The session's open on 15 January 2027, the day these tests count from.
    fn expiry() -> i64 {
        session::at_local(days_from_civil(2027, 1, 15), session::OPEN_MS)
    }

    /// A sold option of `underlying`, struck at `strike`, expiring `expiry_ms` after the epoch, the
    /// account still short of it.
    fn sold(underlying: &str, strike: f64, contracts: f64, expiry_ms: i64) -> SoldOption {
        SoldOption {
            underlying: underlying.to_owned(),
            symbol: format!("{underlying:<6}270115C{:08.0}", strike * 1000.0),
            conid: None,
            right: OptionRight::Call,
            strike,
            expiry_ms,
            contracts,
            premium: 6.5,
            currency: "USD".to_owned(),
            sold_at_ms: None,
            closed_at_ms: None,
            bought_back: None,
        }
    }

    /// A holding of `symbol` at `mark`, which is what the distance column reads.
    fn holding(symbol: &str, mark: f64) -> Position {
        Position {
            account: "U1234567".to_owned(),
            conid: None,
            symbol: symbol.to_owned(),
            description: format!("{symbol} Inc"),
            category: AssetCategory::Stock,
            listing_exchange: "NASDAQ".to_owned(),
            currency: "USD".to_owned(),
            quantity: 100.0,
            cost_basis_price: mark,
            cost_basis_money: Some(mark * 100.0),
            mark_price: Some(mark),
            position_value: Some(mark * 100.0),
            report_date: None,
        }
    }

    /// One frame of the table over the page's own rect, the way the page draws it.
    fn draw(
        screen: &mut Screen,
        report: &ParsedPositions,
        now_ms: i64,
    ) -> eframe::egui::FullOutput {
        let size = screen.size;
        screen.run(Vec::new(), |ui| {
            let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                eframe::egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        crate::ui::brokers::centred(ui, |ui| table(ui, report, now_ms))
                    });
            });
        })
    }

    /// The open shorts are listed soonest expiry first, a closed trade is left out, and every
    /// figure is the statement's: the collected premium over the shares the contracts stand for.
    #[test]
    fn the_order_and_the_figures_are_what_is_still_short() {
        let mut report = ParsedPositions {
            options: vec![
                sold("SOFI", 15.0, 3.0, expiry()),
                sold("NU", 18.0, 2.0, expiry() - 10 * DAY_MS),
                sold("TSLA", 450.0, 1.0, expiry() - 20 * DAY_MS),
            ],
            ..ParsedPositions::default()
        };
        // Bought back: not a risk the account carries now.
        report.options[2].closed_at_ms = Some(expiry() - 21 * DAY_MS);
        report.options[2].bought_back = Some(2.0);
        let mut screen = Screen::new(vec2(1200.0, 400.0));
        let words = Screen::words(&draw(&mut screen, &report, expiry() - 30 * DAY_MS));
        let at = |word: &str| {
            words
                .iter()
                .position(|text| text == word)
                .unwrap_or_else(|| panic!("{word} is not in the table: {words:?}"))
        };
        assert!(at("NU 18 Call · Jan 5, 2027") < at("SOFI 15 Call · Jan 15, 2027"));
        assert!(!words.iter().any(|word| word.contains("TSLA")), "{words:?}");
        for expected in [
            "Contract",
            "Expiry",
            "Contracts",
            "Premium",
            "Break-even",
            "Collected",
            "Distance",
            "3",
            "2",
            "$6.50",
            "$21.50",
            "$1,950.00",
            "$1,300.00",
        ] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
    }

    /// The distance is measured from the statement's mark of the shares, and the countdown is the
    /// days between now and the expiry: above the strike reads `+`, below it `-`, and a market the
    /// statement holds no shares of has no distance to give.
    #[test]
    fn the_distance_is_the_statement_mark_from_the_strike() {
        let report = ParsedPositions {
            positions: vec![holding("SOFI", 18.0), holding("NU", 16.0)],
            options: vec![
                sold("SOFI", 15.0, 1.0, 1_770_212_400_000),
                sold("NU", 18.0, 1.0, 1_770_212_400_000),
                sold("GRAB", 5.0, 1.0, 1_770_212_400_000),
            ],
            ..ParsedPositions::default()
        };
        let mut screen = Screen::new(vec2(1200.0, 400.0));
        // Two days before the expiry, which the three contracts share.
        let words = Screen::words(&draw(&mut screen, &report, 1_770_212_400_000 - 2 * DAY_MS));
        for expected in ["+$3.00", "-$2.00", "in 2 days"] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
        // Three rows, one of which has no mark: exactly two distances and a dash.
        assert_eq!(words.iter().filter(|word| word.as_str() == "—").count(), 1);
    }

    /// A trade expiring today, one already past its day and one with no expiry at all each say so
    /// rather than count days.
    #[test]
    fn the_countdown_names_today_and_expired() {
        let now = 1_770_212_400_000_i64;
        assert_eq!(
            expiry_text(&sold("SOFI", 15.0, 1.0, now), now),
            tr!("Today")
        );
        assert_eq!(
            expiry_text(&sold("SOFI", 15.0, 1.0, now - DAY_MS), now),
            tr!("Expired")
        );
        assert_eq!(expiry_text(&sold("SOFI", 15.0, 1.0, 0), now), "—");
        assert_eq!(
            expiry_text(&sold("SOFI", 15.0, 1.0, now + DAY_MS), now),
            tr_n!(1, "in {count} day", "in {count} days")
        );
    }

    /// The table as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// broker_sold_options_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib broker_sold_options_gallery -- --ignored"]
    fn broker_sold_options_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
        let now = expiry() - 30 * DAY_MS;
        let report = ParsedPositions {
            positions: vec![
                holding("SOFI", 18.0),
                holding("NU", 16.0),
                holding("GRAB", 5.2),
            ],
            options: vec![
                sold("SOFI", 15.0, 3.0, now + 12 * DAY_MS),
                sold("NU", 18.0, 2.0, now + 30 * DAY_MS),
                sold("GRAB", 5.0, 10.0, now + 2 * DAY_MS),
            ],
            ..ParsedPositions::default()
        };
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(1200.0, 400.0));
            apply(&screen.ctx, app_theme);
            let output = draw(&mut screen, &report, now);
            if gallery_dir().is_some() {
                screen.save(&format!("broker-sold-options-{name}"), output);
            }
        }
    }
}
