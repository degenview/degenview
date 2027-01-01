//! The Top Holdings panel and its rows.

use super::{
    OverviewAction, OverviewInput, PANEL_CONTENT_HEIGHT, TOP_COUNT, TOP_ROW_GAP, TOP_ROW_HEIGHT,
    top_holdings,
};
use crate::i18n::tr;
use crate::model::portfolio::PortfolioHolding;
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::ui::accessibility;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, MEDIUM, REGULAR};
use crate::ui::portfolio::blocks::{caption_color, line, panel};
use crate::ui::portfolio::empty;
use crate::ui::portfolio::table;
use crate::ui::portfolio::text_stack::{TextStack, paint_asset_names};
use crate::ui::theme;
use eframe::egui::{self, Align, CursorIcon, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2};

pub(super) fn top_holdings_panel(
    ui: &mut Ui,
    input: &OverviewInput,
    actions: &mut Vec<OverviewAction>,
) {
    let f = input.formatter;
    let show_all = input.holdings.len() > TOP_COUNT;
    panel(
        ui,
        PANEL_CONTENT_HEIGHT,
        Icon::Layers,
        tr!("Top Holdings"),
        |header, ui| {
            if show_all {
                let link = header
                    .add(
                        egui::Label::new(kit::text(
                            tr!("View All"),
                            kit::size::SUBHEADLINE,
                            MEDIUM,
                            theme::SYSTEM_ACCENT,
                        ))
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                if link.clicked() {
                    actions.push(OverviewAction::ShowHoldings);
                }
            }
            if input.holdings.is_empty() {
                empty::compact(
                    ui,
                    ui.max_rect(),
                    empty::Scene::Holdings,
                    tr!("No Open Positions"),
                    tr!("Assets you hold appear here."),
                );
                return;
            }
            let width = ui.available_width();
            let top = ui.max_rect().top();
            let left = ui.max_rect().left();
            for (index, holding) in top_holdings(input.holdings).into_iter().enumerate() {
                let row = Rect::from_min_size(
                    pos2(left, top + index as f32 * (TOP_ROW_HEIGHT + TOP_ROW_GAP)),
                    vec2(width, TOP_ROW_HEIGHT),
                );
                top_holding_row(ui, row, holding, input, f, actions);
            }
        },
    );
}

fn top_holding_row(
    ui: &mut Ui,
    row: Rect,
    holding: &PortfolioHolding,
    input: &OverviewInput,
    f: PortfolioValueFormatter,
    actions: &mut Vec<OverviewAction>,
) {
    let response = ui
        .interact(
            row,
            egui::Id::unique(("portfolio-top-holding", &holding.asset.key)),
            Sense::click(),
        )
        .on_hover_text(tr!("Shows this asset's transactions"))
        .on_hover_cursor(CursorIcon::PointingHand);
    if response.hovered() {
        ui.painter().rect_filled(row, 8.0, theme::ink(18));
    }
    let secondary = caption_color();
    let icon = Rect::from_center_size(
        pos2(row.left() + 8.0 + 13.0, row.center().y),
        Vec2::splat(26.0),
    );
    ui.scope_builder(UiBuilder::new().max_rect(icon), |ui| {
        table::asset_icon(ui, &holding.asset, 26.0);
    });

    // Right column: the value over an allocation bar and its percentage.
    let right = row.right() - 8.0;
    let value = line(
        ui,
        &holding.current_value.map_or("—".to_owned(), |v| f.money(v)),
        kit::size::SUBHEADLINE,
        REGULAR,
        theme::text_primary(),
    );
    let percent = line(
        ui,
        &f.percent(holding.allocation, 1),
        kit::size::CAPTION,
        REGULAR,
        secondary,
    );
    let value_width = value.size().x;
    let percent_height = percent.size().y;
    let figures = TextStack::new(3.0, [value, percent]);
    let bar_middle = row.center().y + figures.height() / 2.0 - percent_height / 2.0;
    figures.paint(ui.painter(), pos2(right, row.center().y), Align::Max);
    // The bar grows with the row, so a wide page does not leave it a stub far from its name.
    let bar_width = (row.width() * 0.22).clamp(64.0, 240.0);
    let bar = Rect::from_center_size(
        pos2(right - 44.0 - 6.0 - bar_width / 2.0, bar_middle),
        vec2(bar_width, 4.0),
    );
    ui.painter().rect_filled(bar, 2.0, theme::ink(28));
    let filled = Rect::from_min_size(
        bar.min,
        vec2(bar_width * holding.allocation.clamp(0.0, 1.0) as f32, 4.0),
    );
    ui.painter().rect_filled(filled, 2.0, theme::SYSTEM_ACCENT);

    let text_left = icon.right() + 10.0;
    let text_width = (bar.left() - 12.0 - text_left)
        .min(right - value_width - 12.0 - text_left)
        .max(30.0);
    paint_asset_names(
        ui,
        pos2(text_left, row.center().y),
        text_width,
        kit::size::SUBHEADLINE,
        &holding.asset.display_ticker(),
        &(input.subtitle)(&holding.asset),
    );

    if response.clicked() {
        actions.push(OverviewAction::Select(holding.asset.key.clone()));
    }
    let spoken = tr!(
        "{ticker}: {value} ({share} of portfolio)",
        ticker = holding.asset.display_ticker(),
        value = holding.current_value.map_or("—".to_owned(), |v| f.money(v)),
        share = f.percent(holding.allocation, 1),
    );
    accessibility::label_as(response, egui::Role::Button, spoken);
}
