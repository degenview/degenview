//! The Broker page's tables as views over the statement report. Positions is the first: its rows,
//! columns and formatting are the same as the typed table it replaces, but the values come from the
//! report's `Open Positions` section instead of a parsed position type.
//!
//! The typed table stays as the fallback for a statement stored before the report was kept.

use super::table_cache::{TableCache, ViewTable};
use crate::clock::now_ms;
use crate::host::ibkr::IbkrSnapshot;
use crate::i18n::tr;
use crate::model::broker_views::ViewId;
use crate::model::statement::view::{
    COST_BASIS_PRICE, CURRENCY, CellSpec, ColumnRef, MARK_PRICE, QUANTITY, RowFilter, SYMBOL, Sort,
    StatementView, TRADE_PRICE, ValueExpr, ViewColumn,
};
use crate::ui::kit::table;
use crate::ui::kit::time_text::compact_text;
use crate::ui::theme;
use degenview_broker_core::{ParsedPositions, Report, Section};
use eframe::egui::Ui;

/// Draws one of the page's views, with its title and the spacing before it. Returns whether it drew
/// anything: an option or bond table with no rows leaves the page as it was.
pub(super) fn draw(
    ui: &mut Ui,
    id: ViewId,
    snapshot: &IbkrSnapshot,
    typed: &ParsedPositions,
    first: bool,
    cache: &mut TableCache,
) -> bool {
    match id {
        ViewId::Positions => {
            space(ui, first);
            crate::ui::settings::card::section_title(
                ui,
                view_title(snapshot, ViewId::Positions, tr!("Current positions")),
                None,
            );
            if let Some(raw) = &snapshot.report {
                let view = positions_view();
                let table = cache.view(ui, snapshot, ViewId::Positions, |ui| {
                    positions_table(ui, &view, raw)
                });
                draw_positions(ui, &view, raw, table, typed);
            } else if typed.positions.is_empty() {
                super::positions::empty(ui, typed);
            } else {
                super::positions::table(ui, &typed.positions);
            }
            true
        }
        ViewId::SoldOptions => {
            if !super::sold_options::any_open(typed) {
                return false;
            }
            space(ui, first);
            crate::ui::settings::card::section_title(
                ui,
                view_title(snapshot, ViewId::SoldOptions, tr!("Options sold")),
                Some(tr!(
                    "The contracts the account is still short, soonest expiry first; distance is \
                     from the statement's mark."
                )),
            );
            super::sold_options::table(ui, typed, now_ms());
            true
        }
        ViewId::Trades => {
            space(ui, first);
            crate::ui::settings::card::section_title(
                ui,
                view_title(snapshot, ViewId::Trades, tr!("Past trades")),
                Some(tr!("The fills the statement carries, newest first.")),
            );
            if let Some(raw) = &snapshot.report {
                let view = trades_view();
                let table = cache.view(ui, snapshot, ViewId::Trades, |ui| {
                    trades_table(ui, &view, raw)
                });
                draw_trades(ui, &view, raw, table, typed);
            } else if typed.trades.is_empty() {
                super::trades::empty(ui, typed);
            } else {
                super::trades::table(ui, &typed.trades);
            }
            true
        }
        ViewId::OptionFills => {
            let view = option_fills_view();
            match &snapshot.report {
                Some(raw) => {
                    let table = cache.view(ui, snapshot, ViewId::OptionFills, |ui| {
                        option_fills_table(ui, &view, raw)
                    });
                    if table.rows.is_empty() {
                        return false;
                    }
                    space(ui, first);
                    crate::ui::settings::card::section_title(
                        ui,
                        view_title(snapshot, ViewId::OptionFills, tr!("Option fills")),
                        Some(tr!(
                            "The contracts the statement bought and sold, newest first."
                        )),
                    );
                    draw_option_fills(ui, &view, raw, table);
                }
                None => {
                    if typed.option_fills.is_empty() {
                        return false;
                    }
                    space(ui, first);
                    crate::ui::settings::card::section_title(
                        ui,
                        view_title(snapshot, ViewId::OptionFills, tr!("Option fills")),
                        Some(tr!(
                            "The contracts the statement bought and sold, newest first."
                        )),
                    );
                    super::option_fills::table(ui, &typed.option_fills);
                }
            }
            true
        }
        ViewId::BondFills => {
            let view = bonds_view();
            match &snapshot.report {
                Some(raw) => {
                    let table = cache.view(ui, snapshot, ViewId::BondFills, |ui| {
                        bonds_table(ui, &view, raw)
                    });
                    if table.rows.is_empty() {
                        return false;
                    }
                    space(ui, first);
                    crate::ui::settings::card::section_title(
                        ui,
                        view_title(snapshot, ViewId::BondFills, tr!("Bond fills")),
                        Some(tr!(
                            "The bonds the statement bought and sold, newest first, each priced as \
                             a percentage of its face value."
                        )),
                    );
                    draw_bonds(ui, &view, raw, table);
                }
                None => {
                    if typed.bond_fills.is_empty() {
                        return false;
                    }
                    space(ui, first);
                    crate::ui::settings::card::section_title(
                        ui,
                        view_title(snapshot, ViewId::BondFills, tr!("Bond fills")),
                        Some(tr!(
                            "The bonds the statement bought and sold, newest first, each priced as \
                             a percentage of its face value."
                        )),
                    );
                    super::bonds::table(ui, &typed.bond_fills);
                }
            }
            true
        }
    }
}

/// Draws the page's visible views in their saved order, and says so when none is shown.
pub(super) fn page(
    ui: &mut Ui,
    snapshot: &IbkrSnapshot,
    typed: &ParsedPositions,
    cache: &mut TableCache,
) {
    let mut first = true;
    for view in snapshot.views.visible() {
        if draw(ui, view.id, snapshot, typed, first, cache) {
            first = false;
        }
    }
    if first {
        ui.add_space(20.0);
        ui.label(crate::ui::kit::text(
            tr!("No tables are shown. Choose Views to show one."),
            crate::ui::kit::size::BODY,
            crate::ui::kit::REGULAR,
            theme::text_secondary(),
        ));
    }
}

fn view_title<'a>(snapshot: &'a IbkrSnapshot, id: ViewId, default: &'a str) -> &'a str {
    snapshot
        .views
        .views
        .iter()
        .find(|view| view.id == id)
        .and_then(|view| view.title.as_deref())
        .unwrap_or(default)
}

fn space(ui: &mut Ui, first: bool) {
    if !first {
        ui.add_space(20.0);
    }
}

/// The Positions table from the report's `Open Positions` section. The typed statement supplies
/// the empty state, so a query that carried no section still says which one it lacked.
#[cfg(test)]
pub(super) fn positions(ui: &mut Ui, report: &Report, typed: &ParsedPositions) -> bool {
    let view = positions_view();
    let table = positions_table(ui, &view, report);
    draw_positions(ui, &view, report, &table, typed);
    true
}

fn positions_table(ui: &Ui, view: &StatementView, report: &Report) -> ViewTable {
    let Some(section) = report.section(&view.section) else {
        return ViewTable::default();
    };
    let rows = view.rows(section);
    if rows.is_empty() {
        return ViewTable {
            rows,
            widths: Vec::new(),
        };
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
    let widths = view
        .columns
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let min = minimum.get(index).copied().unwrap_or(80.0);
            table::texts_width_large(
                ui,
                min,
                cells.iter().filter_map(|row| row[index].as_deref()),
            )
        })
        .collect();
    ViewTable { rows, widths }
}

fn draw_positions(
    ui: &mut Ui,
    view: &StatementView,
    report: &Report,
    table: &ViewTable,
    typed: &ParsedPositions,
) {
    let Some(section) = report.section(&view.section) else {
        super::positions::empty(ui, typed);
        return;
    };
    if table.rows.is_empty() {
        super::positions::empty(ui, typed);
        return;
    }
    let grow = [0.4, 1.2, 0.6, 0.8, 0.9];
    let right = [false, false, true, true, true];
    let columns: Vec<table::Col> = view
        .columns
        .iter()
        .zip(&table.widths)
        .enumerate()
        .map(|(index, (column, width))| {
            table::owned_col(
                column.title.clone(),
                *width,
                grow.get(index).copied().unwrap_or(1.0),
                right.get(index).copied().unwrap_or(false),
            )
        })
        .collect();
    table::show_rows(
        ui,
        "ibkr-positions-view",
        &columns,
        table.rows.len(),
        true,
        |ui, row, column| {
            let source = table.rows[row];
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
                CellSpec::Size(_)
                | CellSpec::Moment
                | CellSpec::Side
                | CellSpec::Contract
                | CellSpec::Percent(_) => dash_large(ui),
            }
        },
    );
}

/// The Past trades table from the report's `Trades` section: the shares' fills, newest first.
#[cfg(test)]
pub(super) fn trades(ui: &mut Ui, report: &Report, typed: &ParsedPositions) -> bool {
    let view = trades_view();
    let table = trades_table(ui, &view, report);
    draw_trades(ui, &view, report, &table, typed);
    true
}

fn trades_table(ui: &Ui, view: &StatementView, report: &Report) -> ViewTable {
    let Some(section) = report.section(&view.section) else {
        return ViewTable::default();
    };
    let rows = view.rows(section);
    if rows.is_empty() {
        return ViewTable {
            rows,
            widths: Vec::new(),
        };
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
    ViewTable {
        rows,
        widths: vec![when, ticker, side, 90.0, 110.0],
    }
}

fn draw_trades(
    ui: &mut Ui,
    view: &StatementView,
    report: &Report,
    table: &ViewTable,
    typed: &ParsedPositions,
) {
    let Some(section) = report.section(&view.section) else {
        super::trades::empty(ui, typed);
        return;
    };
    if table.rows.is_empty() {
        super::trades::empty(ui, typed);
        return;
    }
    let width = |index: usize, default: f32| table.widths.get(index).copied().unwrap_or(default);
    let columns = [
        table::col(tr!("When"), width(0, 92.0), 0.6, false),
        table::col(tr!("Ticker"), width(1, 72.0), 0.5, false),
        table::col(tr!("Side"), width(2, 56.0), 0.0, false),
        table::col(tr!("Shares"), width(3, 90.0), 0.6, true),
        table::col(tr!("Price"), width(4, 110.0), 0.8, true),
    ];
    table::show_rows(
        ui,
        "ibkr-trades-view",
        &columns,
        table.rows.len(),
        false,
        |ui, row, column| {
            let source = table.rows[row];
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
                CellSpec::Contract | CellSpec::Percent(_) => dash(ui),
            }
        },
    );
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

/// The option fills table from the report's Trades section. The section is drawn only when the
/// statement carried a contract fill.
fn option_fills_table(ui: &Ui, view: &StatementView, report: &Report) -> ViewTable {
    let Some(section) = report.section(&view.section) else {
        return ViewTable::default();
    };
    let rows = view.rows(section);
    if rows.is_empty() {
        return ViewTable {
            rows,
            widths: Vec::new(),
        };
    }
    let whens: Vec<String> = rows
        .iter()
        .filter_map(|row| view.columns[0].spec.moment(section, *row).map(compact_text))
        .collect();
    let contracts: Vec<String> = rows
        .iter()
        .map(|row| {
            super::option_fills::contract_from_symbol(
                view.columns[1].spec.contract(section, *row).unwrap_or(""),
            )
        })
        .collect();
    let when = table::texts_width(ui, 92.0, whens.iter().map(String::as_str));
    let contract = table::texts_width(ui, 170.0, contracts.iter().map(String::as_str));
    let side = table::tags_width(ui, 56.0, [tr!("Buy"), tr!("Sell")]);
    ViewTable {
        rows,
        widths: vec![when, contract, side, 100.0, 110.0],
    }
}

fn draw_option_fills(ui: &mut Ui, view: &StatementView, report: &Report, table: &ViewTable) {
    let Some(section) = report.section(&view.section) else {
        return;
    };
    if table.rows.is_empty() {
        return;
    }
    let width = |index: usize, default: f32| table.widths.get(index).copied().unwrap_or(default);
    let columns = [
        table::col(tr!("When"), width(0, 92.0), 0.6, false),
        table::col(tr!("Contract"), width(1, 170.0), 1.2, false),
        table::col(tr!("Side"), width(2, 56.0), 0.0, false),
        table::col(tr!("Contracts"), width(3, 100.0), 0.6, true),
        table::col(tr!("Premium"), width(4, 110.0), 0.8, true),
    ];
    table::show_rows(
        ui,
        "ibkr-option-fills-view",
        &columns,
        table.rows.len(),
        false,
        |ui, row, column| {
            let source = table.rows[row];
            let spec = &view.columns[column].spec;
            match spec {
                CellSpec::Moment => match spec.moment(section, source) {
                    Some(moment) => {
                        table::figure(ui, &compact_text(moment), theme::text_secondary())
                    }
                    None => dash(ui),
                },
                CellSpec::Contract => table::text_cell(
                    ui,
                    &super::option_fills::contract_from_symbol(
                        spec.contract(section, source).unwrap_or(""),
                    ),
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
                CellSpec::Size(_) => match spec.number(section, source) {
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
                CellSpec::Text(_) => table::text_cell(
                    ui,
                    spec.text(section, source).unwrap_or(""),
                    theme::text_primary(),
                ),
                CellSpec::Count(_) | CellSpec::Money { .. } | CellSpec::Percent(_) => dash(ui),
            }
        },
    );
}

/// The bond fills table from the report's Trades section.
fn bonds_table(ui: &Ui, view: &StatementView, report: &Report) -> ViewTable {
    let Some(section) = report.section(&view.section) else {
        return ViewTable::default();
    };
    let rows = view.rows(section);
    if rows.is_empty() {
        return ViewTable {
            rows,
            widths: Vec::new(),
        };
    }
    let whens: Vec<String> = rows
        .iter()
        .filter_map(|row| view.columns[0].spec.moment(section, *row).map(compact_text))
        .collect();
    let bonds: Vec<&str> = rows
        .iter()
        .map(|row| view.columns[1].spec.text(section, *row).unwrap_or(""))
        .collect();
    let when = table::texts_width(ui, 92.0, whens.iter().map(String::as_str));
    let bond = table::texts_width(ui, 96.0, bonds);
    let side = table::tags_width(ui, 56.0, [tr!("Buy"), tr!("Sell")]);
    ViewTable {
        rows,
        widths: vec![when, bond, side, 110.0, 100.0],
    }
}

fn draw_bonds(ui: &mut Ui, view: &StatementView, report: &Report, table: &ViewTable) {
    let Some(section) = report.section(&view.section) else {
        return;
    };
    if table.rows.is_empty() {
        return;
    }
    let width = |index: usize, default: f32| table.widths.get(index).copied().unwrap_or(default);
    let columns = [
        table::col(tr!("When"), width(0, 92.0), 0.6, false),
        table::col(tr!("Bond"), width(1, 96.0), 1.0, false),
        table::col(tr!("Side"), width(2, 56.0), 0.0, false),
        table::col(tr!("Face value"), width(3, 110.0), 0.7, true),
        table::col(tr!("Price"), width(4, 100.0), 0.7, true),
    ];
    table::show_rows(
        ui,
        "ibkr-bond-fills-view",
        &columns,
        table.rows.len(),
        false,
        |ui, row, column| {
            let source = table.rows[row];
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
                CellSpec::Size(_) => match spec.number(section, source) {
                    Some(value) => {
                        table::figure(ui, &super::positions::shares(value), theme::text_primary())
                    }
                    None => dash(ui),
                },
                CellSpec::Percent(_) => match spec.number(section, source) {
                    Some(value) => {
                        table::figure(ui, &super::bonds::percent(value), theme::text_primary())
                    }
                    None => dash(ui),
                },
                CellSpec::Count(_) | CellSpec::Money { .. } | CellSpec::Price { .. } => dash(ui),
                CellSpec::Contract => dash(ui),
            }
        },
    );
}

fn option_fills_view() -> StatementView {
    StatementView {
        section: "Trades".to_owned(),
        filter: RowFilter::OptionFills,
        sort: Sort::NewestFirst,
        columns: vec![
            ViewColumn {
                title: tr!("When").to_owned(),
                spec: CellSpec::Moment,
            },
            ViewColumn {
                title: tr!("Contract").to_owned(),
                spec: CellSpec::Contract,
            },
            ViewColumn {
                title: tr!("Side").to_owned(),
                spec: CellSpec::Side,
            },
            ViewColumn {
                title: tr!("Contracts").to_owned(),
                spec: CellSpec::Size(QUANTITY),
            },
            ViewColumn {
                title: tr!("Premium").to_owned(),
                spec: CellSpec::Price {
                    value: TRADE_PRICE,
                    currency: CURRENCY,
                },
            },
        ],
    }
}

fn bonds_view() -> StatementView {
    StatementView {
        section: "Trades".to_owned(),
        filter: RowFilter::BondFills,
        sort: Sort::NewestFirst,
        columns: vec![
            ViewColumn {
                title: tr!("When").to_owned(),
                spec: CellSpec::Moment,
            },
            ViewColumn {
                title: tr!("Bond").to_owned(),
                spec: CellSpec::Text(SYMBOL),
            },
            ViewColumn {
                title: tr!("Side").to_owned(),
                spec: CellSpec::Side,
            },
            ViewColumn {
                title: tr!("Face value").to_owned(),
                spec: CellSpec::Size(QUANTITY),
            },
            ViewColumn {
                title: tr!("Price").to_owned(),
                spec: CellSpec::Percent(TRADE_PRICE),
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
        CellSpec::Contract => Some(super::option_fills::contract_from_symbol(
            spec.contract(section, row).unwrap_or(""),
        )),
        CellSpec::Percent(_) => spec.number(section, row).map(super::bonds::percent),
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
    use crate::model::broker_views::BrokerViews;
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

    fn draw_positions(screen: &mut Screen, report: &Report) -> eframe::egui::FullOutput {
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
        let words = Screen::words(&draw_positions(&mut screen, &report(&positions)));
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

    fn option_report() -> Report {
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
                "OPT",
                "SOFI  260115C00015000",
                "2",
                "4.2",
                "BUY",
                "20260203;140000",
                "",
                "USD",
                "EXECUTION",
            ]),
            row([
                "OPT",
                "SOFI  260115C00015000",
                "-2",
                "6.4",
                "SELL",
                "20260205;140000",
                "",
                "USD",
                "EXECUTION",
            ]),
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
        ];
        Report {
            sections: vec![Section {
                name: "Trades".to_owned(),
                columns: columns.iter().map(|column| (*column).to_owned()).collect(),
                rows,
            }],
        }
    }

    fn bond_report() -> Report {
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
                "BOND",
                "US912828XG87",
                "10000",
                "98.5156",
                "BUY",
                "20260205;101500",
                "",
                "USD",
                "EXECUTION",
            ]),
            row([
                "BOND",
                "US38141GXK75",
                "-5000",
                "101.25",
                "SELL",
                "20260204;153000",
                "",
                "USD",
                "EXECUTION",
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

    fn draw_option_fills(screen: &mut Screen, report: &Report) -> eframe::egui::FullOutput {
        let snapshot = IbkrSnapshot {
            report: Some(std::sync::Arc::new(report.clone())),
            ..IbkrSnapshot::default()
        };
        let size = screen.size;
        let mut cache = TableCache::default();
        screen.run(Vec::new(), |ui| {
            let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                eframe::egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        crate::ui::brokers::centred(ui, |ui| {
                            draw(
                                ui,
                                ViewId::OptionFills,
                                &snapshot,
                                &ParsedPositions::default(),
                                true,
                                &mut cache,
                            );
                        });
                    });
            });
        })
    }

    fn draw_bonds(screen: &mut Screen, report: &Report) -> eframe::egui::FullOutput {
        let snapshot = IbkrSnapshot {
            report: Some(std::sync::Arc::new(report.clone())),
            ..IbkrSnapshot::default()
        };
        let size = screen.size;
        let mut cache = TableCache::default();
        screen.run(Vec::new(), |ui| {
            let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                eframe::egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        crate::ui::brokers::centred(ui, |ui| {
                            draw(
                                ui,
                                ViewId::BondFills,
                                &snapshot,
                                &ParsedPositions::default(),
                                true,
                                &mut cache,
                            );
                        });
                    });
            });
        })
    }

    #[test]
    fn the_option_fills_view_reads_contracts_and_premiums() {
        let mut screen = Screen::new(vec2(1200.0, 500.0));
        let words = Screen::words(&draw_option_fills(&mut screen, &option_report()));
        for expected in [
            "Option fills",
            "When",
            "Contract",
            "Side",
            "Contracts",
            "Premium",
            "SOFI 15 Call · Jan 15, 2026",
            "Buy",
            "Sell",
            "2",
            "$4.20",
            "$6.40",
        ] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the table: {words:?}"
            );
        }
    }

    #[test]
    fn the_bond_fills_view_reads_face_values_and_percent_prices() {
        let mut screen = Screen::new(vec2(1200.0, 500.0));
        let words = Screen::words(&draw_bonds(&mut screen, &bond_report()));
        for expected in [
            "Bond fills",
            "Bond",
            "Face value",
            "Price",
            "US912828XG87",
            "US38141GXK75",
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

    /// A hidden table is not drawn, and a moved one is drawn in its new place.
    #[test]
    fn the_page_shows_only_the_visible_views_in_their_order() {
        let positions = [held("AAPL", "Apple Inc", 10.0, 171.25, 190.5)];
        let mut views = BrokerViews::default();
        views
            .views
            .iter_mut()
            .find(|view| view.id == ViewId::Positions)
            .expect("positions")
            .shown = false;
        views.move_up(2);
        let snapshot = IbkrSnapshot {
            report: Some(std::sync::Arc::new(report(&positions))),
            views: std::sync::Arc::new(views),
            ..IbkrSnapshot::default()
        };
        let mut screen = Screen::new(vec2(1200.0, 500.0));
        let output = screen.run(Vec::new(), |ui| {
            page(
                ui,
                &snapshot,
                &ParsedPositions::default(),
                &mut TableCache::default(),
            );
        });
        let words = Screen::words(&output);
        assert!(
            !words.iter().any(|word| word == "Current positions"),
            "{words:?}"
        );
        assert!(words.iter().any(|word| word == "Past trades"), "{words:?}");
    }

    /// A renamed table reads its new name on the page, not just in the Views sheet.
    #[test]
    fn a_renamed_view_uses_its_name_on_the_page() {
        let positions = [held("AAPL", "Apple Inc", 10.0, 171.25, 190.5)];
        let mut views = BrokerViews::default();
        views.views[0].title = Some("My positions".to_owned());
        let snapshot = IbkrSnapshot {
            report: Some(std::sync::Arc::new(report(&positions))),
            views: std::sync::Arc::new(views),
            ..IbkrSnapshot::default()
        };
        let mut screen = Screen::new(vec2(1200.0, 500.0));
        let output = screen.run(Vec::new(), |ui| {
            page(
                ui,
                &snapshot,
                &ParsedPositions::default(),
                &mut TableCache::default(),
            );
        });
        let words = Screen::words(&output);
        assert!(words.iter().any(|word| word == "My positions"), "{words:?}");
        assert!(
            !words.iter().any(|word| word == "Current positions"),
            "{words:?}"
        );
    }

    /// Every table hidden says how to bring one back.
    #[test]
    fn the_page_says_when_no_table_is_shown() {
        let mut views = BrokerViews::default();
        for view in &mut views.views {
            view.shown = false;
        }
        let snapshot = IbkrSnapshot {
            views: std::sync::Arc::new(views),
            ..IbkrSnapshot::default()
        };
        let mut screen = Screen::new(vec2(900.0, 300.0));
        let output = screen.run(Vec::new(), |ui| {
            page(
                ui,
                &snapshot,
                &ParsedPositions::default(),
                &mut TableCache::default(),
            );
        });
        let words = Screen::words(&output);
        assert!(
            words
                .iter()
                .any(|word| word == "No tables are shown. Choose Views to show one."),
            "{words:?}"
        );
    }

    /// The option and bond fill views in both themes: `DEGENVIEW_GALLERY_DIR=<dir> cargo test
    /// --lib ibkr_option_bond_views_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib ibkr_option_bond_views_gallery -- --ignored"]
    fn ibkr_option_bond_views_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(1200.0, 360.0));
            apply(&screen.ctx, app_theme);
            let output = draw_option_fills(&mut screen, &option_report());
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-option-fills-view-{name}"), output);
            }
            let output = draw_bonds(&mut screen, &bond_report());
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-bond-fills-view-{name}"), output);
            }
        }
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
            let output = draw_positions(&mut screen, &report);
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-positions-view-{name}"), output);
            }
        }
    }
}
