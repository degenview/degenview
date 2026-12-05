//! The Broker page's tables as views over the statement report. Positions is the first: its rows,
//! columns and formatting are the same as the typed table it replaces, but the values come from the
//! report's `Open Positions` section instead of a parsed position type.
//!
//! The typed table stays as the fallback for a statement stored before the report was kept.

use crate::i18n::tr;
use crate::model::statement_view::{
    COST_BASIS_PRICE, CURRENCY, CellSpec, ColumnRef, MARK_PRICE, QUANTITY, RowFilter, SYMBOL, Sort,
    StatementView, TRADE_PRICE, ValueExpr, ViewColumn,
};
use crate::ui::kit::table;
use crate::ui::kit::time_text::compact_text;
use crate::ui::theme;
use degenview_broker_core::{ParsedPositions, Report, Section};
use eframe::egui::Ui;

/// The Positions table from the report's `Open Positions` section. The typed statement supplies
/// the empty state, so a query that carried no section still says which one it lacked.
pub(super) fn positions(ui: &mut Ui, report: &Report, typed: &ParsedPositions) -> bool {
    let view = positions_view();
    let Some(section) = report.section(&view.section) else {
        super::positions::empty(ui, typed);
        return false;
    };
    let rows = view.rows(section);
    if rows.is_empty() {
        super::positions::empty(ui, typed);
        return true;
    }
    let cells: Vec<Vec<Option<String>>> = rows
        .iter()
        .map(|row| {
            view.columns
                .iter()
                .map(|column| cell_text(&column.spec, section, *row))
                .collect()
        })
        .collect();
    let minimum = [76.0, 170.0, 100.0, 120.0, 130.0];
    let grow = [0.4, 1.2, 0.6, 0.8, 0.9];
    let right = [false, false, true, true, true];
    let columns: Vec<table::Col> = view
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let min = minimum.get(index).copied().unwrap_or(80.0);
            let width = table::texts_width_large(
                ui,
                min,
                cells.iter().filter_map(|row| row[index].as_deref()),
            );
            table::owned_col(
                column.title.clone(),
                width,
                grow.get(index).copied().unwrap_or(1.0),
                right.get(index).copied().unwrap_or(false),
            )
        })
        .collect();
    table::show_rows(
        ui,
        "ibkr-positions-view",
        &columns,
        rows.len(),
        true,
        |ui, row, column| {
            let source = rows[row];
            let spec = &view.columns[column].spec;
            match spec {
                CellSpec::Text(_) => {
                    let text = spec.text(section, source).unwrap_or("");
                    let color = if column == 1 {
                        theme::text_secondary()
                    } else {
                        theme::text_primary()
                    };
                    table::text_cell_large(ui, text, color);
                }
                CellSpec::Count(_) => match spec.number(section, source) {
                    Some(value) => table::figure_large(
                        ui,
                        &super::positions::shares(value),
                        theme::text_primary(),
                    ),
                    None => dash_large(ui),
                },
                CellSpec::Price { .. } => match spec.number(section, source) {
                    Some(value) => table::figure_large(
                        ui,
                        &super::positions::price(value, spec.currency(section, source)),
                        theme::text_primary(),
                    ),
                    None => dash_large(ui),
                },
                CellSpec::Money { .. } => match spec.number(section, source) {
                    Some(value) => {
                        super::positions::money_cell(ui, value, spec.currency(section, source))
                    }
                    None => dash_large(ui),
                },
                CellSpec::Size(_) | CellSpec::Moment | CellSpec::Side => dash_large(ui),
            }
        },
    );
    true
}

/// The Past trades table from the report's `Trades` section: the shares' fills, newest first.
pub(super) fn trades(ui: &mut Ui, report: &Report, typed: &ParsedPositions) -> bool {
    let view = trades_view();
    let Some(section) = report.section(&view.section) else {
        super::trades::empty(ui, typed);
        return false;
    };
    let rows = view.rows(section);
    if rows.is_empty() {
        super::trades::empty(ui, typed);
        return true;
    }
    let whens: Vec<String> = rows
        .iter()
        .filter_map(|row| view.columns[0].spec.moment(section, *row).map(compact_text))
        .collect();
    let when = table::texts_width(ui, 92.0, whens.iter().map(String::as_str));
    let tickers: Vec<&str> = rows
        .iter()
        .map(|row| view.columns[1].spec.text(section, *row).unwrap_or(""))
        .collect();
    let ticker = table::texts_width(ui, 72.0, tickers);
    let side = table::tags_width(ui, 56.0, [tr!("Buy"), tr!("Sell")]);
    let columns = [
        table::col(tr!("When"), when, 0.6, false),
        table::col(tr!("Ticker"), ticker, 0.5, false),
        table::col(tr!("Side"), side, 0.0, false),
        table::col(tr!("Shares"), 90.0, 0.6, true),
        table::col(tr!("Price"), 110.0, 0.8, true),
    ];
    table::show_rows(
        ui,
        "ibkr-trades-view",
        &columns,
        rows.len(),
        false,
        |ui, row, column| {
            let source = rows[row];
            let spec = &view.columns[column].spec;
            match spec {
                CellSpec::Moment => match spec.moment(section, source) {
                    Some(moment) => {
                        table::figure(ui, &compact_text(moment), theme::text_secondary())
                    }
                    None => dash(ui),
                },
                CellSpec::Text(_) => table::text_cell(
                    ui,
                    spec.text(section, source).unwrap_or(""),
                    theme::text_primary(),
                ),
                CellSpec::Side => match spec.side(section, source) {
                    Some(side) => table::tag(
                        ui,
                        super::trades::side_label(side),
                        super::trades::side_tint(side),
                    ),
                    None => dash(ui),
                },
                CellSpec::Count(_) | CellSpec::Size(_) => match spec.number(section, source) {
                    Some(value) => {
                        table::figure(ui, &super::positions::shares(value), theme::text_primary())
                    }
                    None => dash(ui),
                },
                CellSpec::Price { .. } => match spec.number(section, source) {
                    Some(value) => table::figure(
                        ui,
                        &super::positions::price(value, spec.currency(section, source)),
                        theme::text_primary(),
                    ),
                    None => dash(ui),
                },
                CellSpec::Money { .. } => match spec.number(section, source) {
                    Some(value) => {
                        super::positions::money_cell(ui, value, spec.currency(section, source))
                    }
                    None => dash(ui),
                },
            }
        },
    );
    true
}

/// The five columns the Positions table has always had. The titles are the app's; the values are
/// read from the report by the names IBKR writes.
fn positions_view() -> StatementView {
    StatementView {
        section: "Open Positions".to_owned(),
        filter: RowFilter::SharesHeld,
        sort: Sort::None,
        columns: vec![
            ViewColumn {
                title: tr!("Ticker").to_owned(),
                spec: CellSpec::Text(SYMBOL),
            },
            ViewColumn {
                title: tr!("Name").to_owned(),
                spec: CellSpec::Text(ColumnRef::one("Description")),
            },
            ViewColumn {
                title: tr!("Shares").to_owned(),
                spec: CellSpec::Count(QUANTITY),
            },
            ViewColumn {
                title: tr!("Cost basis").to_owned(),
                spec: CellSpec::Price {
                    value: COST_BASIS_PRICE,
                    currency: CURRENCY,
                },
            },
            ViewColumn {
                title: tr!("Unrealized").to_owned(),
                spec: CellSpec::Money {
                    value: ValueExpr::Mul(
                        Box::new(ValueExpr::Sub(
                            Box::new(ValueExpr::Column(MARK_PRICE)),
                            Box::new(ValueExpr::Column(COST_BASIS_PRICE)),
                        )),
                        Box::new(ValueExpr::Column(QUANTITY)),
                    ),
                    currency: CURRENCY,
                },
            },
        ],
    }
}

/// The five columns the Past trades table has always had, newest first.
fn trades_view() -> StatementView {
    StatementView {
        section: "Trades".to_owned(),
        filter: RowFilter::StockFills,
        sort: Sort::NewestFirst,
        columns: vec![
            ViewColumn {
                title: tr!("When").to_owned(),
                spec: CellSpec::Moment,
            },
            ViewColumn {
                title: tr!("Ticker").to_owned(),
                spec: CellSpec::Text(SYMBOL),
            },
            ViewColumn {
                title: tr!("Side").to_owned(),
                spec: CellSpec::Side,
            },
            ViewColumn {
                title: tr!("Shares").to_owned(),
                spec: CellSpec::Size(QUANTITY),
            },
            ViewColumn {
                title: tr!("Price").to_owned(),
                spec: CellSpec::Price {
                    value: TRADE_PRICE,
                    currency: CURRENCY,
                },
            },
        ],
    }
}

fn cell_text(spec: &CellSpec, section: &Section, row: usize) -> Option<String> {
    match spec {
        CellSpec::Text(_) => Some(spec.text(section, row).unwrap_or("").to_owned()),
        CellSpec::Count(_) | CellSpec::Size(_) => {
            spec.number(section, row).map(super::positions::shares)
        }
        CellSpec::Price { .. } => spec
            .number(section, row)
            .map(|value| super::positions::price(value, spec.currency(section, row))),
        CellSpec::Money { .. } => spec
            .number(section, row)
            .map(|value| super::positions::money(value, spec.currency(section, row))),
        CellSpec::Moment => spec.moment(section, row).map(compact_text),
        CellSpec::Side => spec
            .side(section, row)
            .map(|side| super::trades::side_label(side).to_owned()),
    }
}

fn dash_large(ui: &mut Ui) {
    table::figure_large(ui, "—", theme::text_tertiary());
}

fn dash(ui: &mut Ui) {
    table::figure(ui, "—", theme::text_tertiary());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;
    use degenview_broker_core::{AssetCategory, Cell, Position};
    use eframe::egui::vec2;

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

    /// The same holdings as the typed table's test, delivered as the one-table Open Positions
    /// section a report carries.
    fn report(positions: &[Position]) -> Report {
        let columns = [
            "AssetClass",
            "Symbol",
            "Description",
            "Quantity",
            "CurrencyPrimary",
            "MarkPrice",
            "CostBasisPrice",
        ];
        let rows = positions
            .iter()
            .map(|position| {
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text(position.symbol.clone()),
                    Cell::Text(position.description.clone()),
                    Cell::Text(position.quantity.to_string()),
                    Cell::Text(position.currency.clone()),
                    Cell::Text(
                        position
                            .mark_price
                            .map(|mark| mark.to_string())
                            .unwrap_or_default(),
                    ),
                    Cell::Text(position.cost_basis_price.to_string()),
                ]
            })
            .collect();
        Report {
            sections: vec![Section {
                name: "Open Positions".to_owned(),
                columns: columns.iter().map(|column| (*column).to_owned()).collect(),
                rows,
            }],
        }
    }

    fn row(cells: [&str; 9]) -> Vec<Cell> {
        cells
            .iter()
            .map(|cell| {
                if cell.is_empty() {
                    Cell::Empty
                } else {
                    Cell::Text((*cell).to_owned())
                }
            })
            .collect()
    }

    fn trades_report() -> Report {
        let columns = [
            "AssetClass",
            "Symbol",
            "Quantity",
            "TradePrice",
            "Buy/Sell",
            "DateTime",
            "OpenDateTime",
            "CurrencyPrimary",
            "LevelOfDetail",
        ];
        let rows = vec![
            row([
                "STK",
                "AAPL",
                "10",
                "100",
                "BUY",
                "20260203;132255",
                "",
                "USD",
                "EXECUTION",
            ]),
            row([
                "STK",
                "AAPL",
                "-4",
                "120",
                "SELL",
                "20260508;094554",
                "",
                "USD",
                "EXECUTION",
            ]),
            row([
                "STK",
                "MSFT",
                "1",
                "400",
                "BUY",
                "20260306;153719",
                "",
                "USD",
                "EXECUTION",
            ]),
            row([
                "OPT",
                "AAPL  260116C00200000",
                "1",
                "4.2",
                "BUY",
                "20260203;140000",
                "",
                "USD",
                "EXECUTION",
            ]),
            row([
                "STK",
                "HIMS",
                "-100",
                "16.0019",
                "SELL",
                "",
                "20260210;142000",
                "USD",
                "CLOSED_LOT",
            ]),
        ];
        Report {
            sections: vec![Section {
                name: "Trades".to_owned(),
                columns: columns.iter().map(|column| (*column).to_owned()).collect(),
                rows,
            }],
        }
    }

    fn draw(screen: &mut Screen, report: &Report) -> eframe::egui::FullOutput {
        let size = screen.size;
        screen.run(Vec::new(), |ui| {
            let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                eframe::egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        crate::ui::brokers::centred(ui, |ui| {
                            positions(ui, report, &ParsedPositions::default());
                        });
                    });
            });
        })
    }

    fn draw_trades(screen: &mut Screen, report: &Report) -> eframe::egui::FullOutput {
        let size = screen.size;
        screen.run(Vec::new(), |ui| {
            let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                eframe::egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        crate::ui::brokers::centred(ui, |ui| {
                            trades(ui, report, &ParsedPositions::default());
                        });
                    });
            });
        })
    }

    /// The same figures the typed Positions table draws, read from the report instead.
    #[test]
    fn the_view_draws_the_holdings_with_the_same_figures_as_the_typed_table() {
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
        let mut screen = Screen::new(vec2(1200.0, 500.0));
        let words = Screen::words(&draw(&mut screen, &report(&positions)));
        for expected in [
            "Ticker",
            "Name",
            "Shares",
            "Cost basis",
            "Unrealized",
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

    /// The shares' fills read from the report, newest first; option fills are not in this table.
    #[test]
    fn the_trades_view_reads_the_stock_fills_newest_first() {
        let mut screen = Screen::new(vec2(1200.0, 500.0));
        let words = Screen::words(&draw_trades(&mut screen, &trades_report()));
        for expected in [
            "When", "Ticker", "Side", "Shares", "Price", "AAPL", "MSFT", "HIMS", "Sell", "Buy",
            "$120.00", "$16.00",
        ] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
        let msft = words.iter().position(|word| word == "MSFT").expect("MSFT");
        let hims = words.iter().position(|word| word == "HIMS").expect("HIMS");
        assert!(msft < hims, "newest first: {words:?}");
    }

    /// The Past trades view in both themes: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// ibkr_trades_view_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib ibkr_trades_view_gallery -- --ignored"]
    fn ibkr_trades_view_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
        let report = trades_report();
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(1200.0, 400.0));
            apply(&screen.ctx, app_theme);
            let output = draw_trades(&mut screen, &report);
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-trades-view-{name}"), output);
            }
        }
    }

    /// The view as a person sees it next to the typed one: `DEGENVIEW_GALLERY_DIR=<dir> cargo test
    /// --lib ibkr_positions_view_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib ibkr_positions_view_gallery -- --ignored"]
    fn ibkr_positions_view_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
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
        let report = report(&positions);
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(1400.0, 520.0));
            apply(&screen.ctx, app_theme);
            let output = draw(&mut screen, &report);
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-positions-view-{name}"), output);
            }
        }
    }
}
