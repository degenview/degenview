//! One row of the holdings table, and its columns.

use super::{HoldingRow, HoldingsAction};
use crate::i18n::tr;
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::ui::accessibility;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD};
use crate::ui::portfolio::grid::{self, Col, MENU_RESERVE, RowContext};
use crate::ui::portfolio::table;
use crate::ui::theme;
use eframe::egui::{self, Color32, Rect, Vec2, pos2, vec2};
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

    // Asset: icon, ticker over name.
    let asset = cells[0];
    let icon = Rect::from_center_size(
        pos2(asset.left() + grid::CELL_PAD + 15.0, asset.center().y),
        Vec2::splat(30.0),
    );
    table::paint_asset_icon(ui, icon, &holding.asset);
    let text_left = icon.right() + 12.0;
    let text_width = (asset.right() - text_left - 6.0).max(20.0);
    let ticker = kit::galley(
        ui,
        &item.ticker(),
        kit::size::BODY,
        SEMIBOLD,
        primary,
        text_width,
    );
    let name = kit::galley(
        ui,
        &item.subtitle,
        kit::size::CAPTION,
        REGULAR,
        secondary,
        text_width,
    );
    let top = asset.center().y - (ticker.size().y + 1.0 + name.size().y) / 2.0;
    let name_y = top + ticker.size().y + 1.0;
    ui.painter()
        .galley(pos2(text_left, top), ticker, Color32::PLACEHOLDER);
    ui.painter()
        .galley(pos2(text_left, name_y), name, Color32::PLACEHOLDER);

    let dash = || "\u{2014}".to_owned();
    let figure = |index: usize, text: &str, color: Color32| {
        grid::figure(ui, cells[index], &COLUMNS[index], text, color)
    };
    figure(
        1,
        &holding.current_price.map_or_else(dash, |v| f.price(v)),
        primary,
    );

    // 24h: the move as a tinted pill.
    let day = holding.day_change_percent();
    match day {
        Some(day) => {
            let colour = table::tone_option(f.tone(Some(day))).unwrap_or(secondary);
            let span = grid::text_span(cells[2], &COLUMNS[2]);
            let galley = kit::galley(
                ui,
                &f.signed_percent(day, 2),
                kit::size::CAPTION,
                MEDIUM,
                colour,
                span.width(),
            );
            let pill = Rect::from_min_max(
                pos2(
                    span.right() - galley.size().x - 14.0,
                    cells[2].center().y - 11.0,
                ),
                pos2(span.right(), cells[2].center().y + 11.0),
            );
            ui.painter()
                .rect_filled(pill, 11.0, colour.gamma_multiply(0.14));
            ui.painter().galley(
                pill.center() - galley.size() / 2.0,
                galley,
                Color32::PLACEHOLDER,
            );
        }
        None => figure(2, &dash(), secondary),
    }
    figure(
        3,
        &f.quantity(holding.quantity, Default::default()),
        primary,
    );
    figure(4, &f.price(holding.average_cost), secondary);
    grid::cell_text(
        ui,
        cells[5],
        &COLUMNS[5],
        &holding.current_value.map_or_else(dash, |v| f.money(v)),
        kit::size::BODY,
        MEDIUM,
        primary,
    );

    // Allocation: the share, and a bar of it against the largest position.
    let span = grid::text_span(cells[6], &COLUMNS[6]);
    let share = kit::galley(
        ui,
        &f.percent(holding.allocation, 1),
        kit::size::BODY,
        REGULAR,
        secondary,
        span.width(),
    );
    let stack = share.size().y + 6.0 + 4.0;
    let share_top = cells[6].center().y - stack / 2.0;
    let track = Rect::from_min_size(
        pos2(span.left(), share_top + share.size().y + 6.0),
        vec2(span.width(), 4.0),
    );
    ui.painter().galley(
        pos2(span.right() - share.size().x, share_top),
        share,
        Color32::PLACEHOLDER,
    );
    ui.painter().rect_filled(track, 2.0, theme::ink(10));
    if style.max_allocation > 0.0 && holding.allocation > 0.0 {
        let fill = (holding.allocation / style.max_allocation).clamp(0.0, 1.0) as f32;
        let colour = style
            .colors
            .get(item.key())
            .copied()
            .unwrap_or_else(theme::text_tertiary);
        ui.painter().rect_filled(
            Rect::from_min_size(
                track.min,
                vec2((track.width() * fill).max(3.0), track.height()),
            ),
            2.0,
            colour,
        );
    }

    // P&L: the amount over the percentage it is of the cost.
    let pnl = holding.total_pnl();
    let colour = table::tone_option(f.tone(pnl));
    match pnl {
        Some(pnl) => {
            let span = grid::text_span(cells[7], &COLUMNS[7]);
            let amount = kit::galley(
                ui,
                &f.signed_money(pnl),
                kit::size::BODY,
                MEDIUM,
                colour.unwrap_or(primary),
                span.width(),
            );
            let percent = holding.pnl_percent().map(|percent| {
                kit::galley(
                    ui,
                    &f.signed_percent(percent, 2),
                    kit::size::CAPTION,
                    REGULAR,
                    colour.unwrap_or(secondary),
                    span.width(),
                )
            });
            let stack = amount.size().y + percent.as_ref().map_or(0.0, |p| 2.0 + p.size().y);
            let mut y = cells[7].center().y - stack / 2.0;
            let amount_height = amount.size().y;
            ui.painter().galley(
                pos2(span.right() - amount.size().x, y),
                amount,
                Color32::PLACEHOLDER,
            );
            y += amount_height + 2.0;
            if let Some(percent) = percent {
                ui.painter().galley(
                    pos2(span.right() - percent.size().x, y),
                    percent,
                    Color32::PLACEHOLDER,
                );
            }
        }
        None => {
            grid::cell_text(
                ui,
                cells[7],
                &COLUMNS[7],
                &dash(),
                kit::size::BODY,
                MEDIUM,
                secondary,
            );
        }
    }

    let ticker_text = item.ticker();
    grid::row_menu_button(
        ui,
        cells[7],
        egui::Id::unique(("portfolio-holding-menu", item.key())),
        &tr!("Actions for {ticker}", ticker = ticker_text),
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
        ticker = ticker_text,
        name = item.subtitle,
        value = holding.current_value.map_or_else(dash, |v| f.money(v)),
    );
    accessibility::label_as(row.response.clone(), egui::Role::Button, spoken);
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
