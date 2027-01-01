//! One row of the holdings table, and its columns.

use super::{HoldingRow, HoldingsAction};
use crate::i18n::tr;
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::ui::accessibility;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD};
use crate::ui::portfolio::grid::{self, Col, MENU_RESERVE, RowContext};
use crate::ui::portfolio::table;
use crate::ui::portfolio::text_stack::TextStack;
use crate::ui::theme;
use eframe::egui::{self, Align, Color32, Rect, Vec2, pos2, vec2};
use std::collections::HashMap;

pub(super) const ROW_HEIGHT: f32 = 52.0;

/// The columns, in `HoldingsColumn::ALL` order. Widths follow the Swift table's ideal widths.
pub(super) const COLUMNS: [Col; 8] = [
    Col::new(120.0, 170.0, false),
    Col::new(80.0, 100.0, true),
    Col::new(72.0, 84.0, true),
    Col::new(64.0, 90.0, true),
    Col::new(80.0, 100.0, true),
    Col::new(84.0, 110.0, true),
    Col::new(84.0, 120.0, true),
    // Row actions sit at the end of the last column, as in the Transactions table.
    Col::new(118.0, 150.0, true).trailing(MENU_RESERVE),
];

/// What every row shares: the largest allocation, which a full bar stands for, and the colour
/// the band and the donut give each asset.
pub(super) struct RowStyle {
    pub max_allocation: f64,
    pub colors: HashMap<String, Color32>,
}

pub(super) fn holding_row(
    ui: &mut egui::Ui,
    item: &HoldingRow,
    row: &RowContext,
    f: PortfolioValueFormatter,
    style: &RowStyle,
    actions: &mut Vec<HoldingsAction>,
) {
    let holding = &item.holding;
    let cells = row.cells;
    let primary = theme::text_primary();
    let secondary = theme::text_secondary();
    let figure = |index: usize, text: &str, color: Color32| {
        grid::figure(ui, cells[index], &COLUMNS[index], text, color)
    };
    let strong = |index: usize, text: &str, color: Color32| {
        let (size, column) = (kit::size::BODY, &COLUMNS[index]);
        grid::cell_text(ui, cells[index], column, text, size, MEDIUM, color);
    };
    let value = holding.current_value.map_or_else(dash, |v| f.money(v));

    paint_asset(ui, cells[0], item);
    let price = holding.current_price.map_or_else(dash, |v| f.price(v));
    figure(1, &price, primary);
    match holding.day_change_percent() {
        Some(day) => paint_day_change(ui, cells[2], day, f),
        None => figure(2, &dash(), secondary),
    }
    let quantity = f.quantity(holding.quantity, Default::default());
    figure(3, &quantity, primary);
    figure(4, &f.price(holding.average_cost), secondary);
    strong(5, &value, primary);
    paint_allocation(ui, cells[6], item, f, style);
    match holding.total_pnl() {
        Some(pnl) => paint_pnl(ui, cells[7], pnl, holding.pnl_percent(), f),
        None => strong(7, &dash(), secondary),
    }

    let ticker = item.ticker();
    grid::row_menu_button(
        ui,
        cells[7],
        egui::Id::unique(("portfolio-holding-menu", item.key())),
        &tr!("Actions for {ticker}", ticker = ticker),
        |ui| row_menu(ui, item.key(), actions),
    );
    if row.response.double_clicked() {
        actions.push(HoldingsAction::Open(item.key().to_owned()));
    }
    egui::Popup::context_menu(row.response)
        .frame(kit::menu_frame())
        .show(|ui| row_menu(ui, item.key(), actions));
    let spoken = tr!(
        "{ticker}, {name}, {value}",
        ticker = ticker,
        name = item.subtitle,
        value = value,
    );
    accessibility::label_as(row.response.clone(), egui::Role::Button, spoken);
}

/// What stands for a figure that is not known.
fn dash() -> String {
    "\u{2014}".to_owned()
}

/// The icon, and the ticker over the name.
fn paint_asset(ui: &egui::Ui, cell: Rect, item: &HoldingRow) {
    let icon = Rect::from_center_size(
        pos2(cell.left() + grid::CELL_PAD + 15.0, cell.center().y),
        Vec2::splat(30.0),
    );
    table::paint_asset_icon(ui, icon, &item.holding.asset);
    let left = icon.right() + 12.0;
    let width = (cell.right() - left - 6.0).max(20.0);
    let ticker = kit::galley(
        ui,
        &item.ticker(),
        kit::size::BODY,
        SEMIBOLD,
        theme::text_primary(),
        width,
    );
    let name = kit::galley(
        ui,
        &item.subtitle,
        kit::size::CAPTION,
        REGULAR,
        theme::text_secondary(),
        width,
    );
    TextStack::new(1.0, [ticker, name]).paint(
        ui.painter(),
        pos2(left, cell.center().y),
        Align::Min,
    );
}

/// The day's move as a tinted pill.
fn paint_day_change(ui: &egui::Ui, cell: Rect, change: f64, f: PortfolioValueFormatter) {
    let color = table::tone_option(f.tone(Some(change))).unwrap_or(theme::text_secondary());
    let span = grid::text_span(cell, &COLUMNS[2]);
    let galley = kit::galley(
        ui,
        &f.signed_percent(change, 2),
        kit::size::CAPTION,
        MEDIUM,
        color,
        span.width(),
    );
    let middle = cell.center().y;
    let pill = Rect::from_min_max(
        pos2(span.right() - galley.size().x - 14.0, middle - 11.0),
        pos2(span.right(), middle + 11.0),
    );
    ui.painter()
        .rect_filled(pill, 11.0, color.gamma_multiply(0.14));
    ui.painter().galley(
        pill.center() - galley.size() / 2.0,
        galley,
        Color32::PLACEHOLDER,
    );
}

/// The share of the portfolio, and a bar of it against the largest position.
fn paint_allocation(
    ui: &egui::Ui,
    cell: Rect,
    item: &HoldingRow,
    f: PortfolioValueFormatter,
    style: &RowStyle,
) {
    let allocation = item.holding.allocation;
    let span = grid::text_span(cell, &COLUMNS[6]);
    let share = kit::galley(
        ui,
        &f.percent(allocation, 1),
        kit::size::BODY,
        REGULAR,
        theme::text_secondary(),
        span.width(),
    );
    let top = cell.center().y - (share.size().y + 6.0 + 4.0) / 2.0;
    let track = Rect::from_min_size(
        pos2(span.left(), top + share.size().y + 6.0),
        vec2(span.width(), 4.0),
    );
    ui.painter().galley(
        pos2(span.right() - share.size().x, top),
        share,
        Color32::PLACEHOLDER,
    );
    ui.painter().rect_filled(track, 2.0, theme::ink(10));
    if style.max_allocation > 0.0 && allocation > 0.0 {
        let fill = (allocation / style.max_allocation).clamp(0.0, 1.0) as f32;
        let color = style
            .colors
            .get(item.key())
            .copied()
            .unwrap_or_else(theme::text_tertiary);
        let bar = vec2((track.width() * fill).max(3.0), track.height());
        ui.painter()
            .rect_filled(Rect::from_min_size(track.min, bar), 2.0, color);
    }
}

/// The profit or loss, over the percentage it is of the cost.
fn paint_pnl(
    ui: &egui::Ui,
    cell: Rect,
    pnl: f64,
    percent: Option<f64>,
    f: PortfolioValueFormatter,
) {
    let tone = table::tone_option(f.tone(Some(pnl)));
    let span = grid::text_span(cell, &COLUMNS[7]);
    let amount = kit::galley(
        ui,
        &f.signed_money(pnl),
        kit::size::BODY,
        MEDIUM,
        tone.unwrap_or(theme::text_primary()),
        span.width(),
    );
    let percent = percent.map(|percent| {
        kit::galley(
            ui,
            &f.signed_percent(percent, 2),
            kit::size::CAPTION,
            REGULAR,
            tone.unwrap_or(theme::text_secondary()),
            span.width(),
        )
    });
    TextStack::new(2.0, [Some(amount), percent].into_iter().flatten()).paint(
        ui.painter(),
        pos2(span.right(), cell.center().y),
        Align::Max,
    );
}

fn row_menu(ui: &mut egui::Ui, key: &str, actions: &mut Vec<HoldingsAction>) {
    grid::fit_menu(ui, &[tr!("View Transactions"), tr!("Remap Asset\u{2026}")]);
    ui.spacing_mut().item_spacing.y = 0.0;
    if kit::menu_item(ui, Icon::List, tr!("View Transactions"), true, false) {
        actions.push(HoldingsAction::Open(key.to_owned()));
        ui.close();
    }
    if kit::menu_item(
        ui,
        Icon::ArrowLeftRight,
        tr!("Remap Asset\u{2026}"),
        true,
        false,
    ) {
        actions.push(HoldingsAction::Remap(key.to_owned()));
        ui.close();
    }
}
