//! The Broker page's tables as views over the statement report. Positions is the first: its rows,
//! columns and formatting are the same as the typed table it replaces, but the values come from the
//! report's `Open Positions` section instead of a parsed position type.
//!
//! The typed table stays as the fallback for a statement stored before the report was kept.

use crate::i18n::tr;
use crate::model::statement_view::{
    COST_BASIS_PRICE, CURRENCY, CellSpec, ColumnRef, MARK_PRICE, QUANTITY, RowFilter, SYMBOL,
    StatementView, ValueExpr, ViewColumn,
};
use crate::ui::kit::table;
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
                    None => dash(ui),
                },
                CellSpec::Price { .. } => match spec.number(section, source) {
                    Some(value) => table::figure_large(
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

fn cell_text(spec: &CellSpec, section: &Section, row: usize) -> Option<String> {
    match spec {
        CellSpec::Text(_) => Some(spec.text(section, row).unwrap_or("").to_owned()),
        CellSpec::Count(_) => spec.number(section, row).map(super::positions::shares),
        CellSpec::Price { .. } => spec
            .number(section, row)
            .map(|value| super::positions::price(value, spec.currency(section, row))),
        CellSpec::Money { .. } => spec
            .number(section, row)
            .map(|value| super::positions::money(value, spec.currency(section, row))),
    }
}

fn dash(ui: &mut Ui) {
    table::figure_large(ui, "—", theme::text_tertiary());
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
