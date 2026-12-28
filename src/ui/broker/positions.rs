//! The open positions of a live venue, in the venue's own figures. Read only: nothing here closes or
//! changes a position.

use eframe::egui;

use crate::i18n::{tr, tr_c};
use crate::trading::model::{PositionRow, StatTone};
use crate::ui::icons::Icon;
use crate::ui::kit::table::{self as grid, col};
use crate::ui::paper::tables::empty;
use crate::ui::trade::tables::figure;
use crate::ui::{kit, theme};

fn dashed(value: Option<&String>) -> String {
    value.cloned().unwrap_or_else(|| "—".to_owned())
}

fn side_word(long: bool) -> &'static str {
    if long {
        tr_c!("position side", "LONG")
    } else {
        tr_c!("position side", "SHORT")
    }
}

/// "5× · Isolated", or as much of it as the venue said.
fn leverage_text(row: &PositionRow) -> String {
    let leverage = row
        .leverage
        .map(|leverage| format!("{}×", leverage.normalize()));
    let mode = row.isolated.map(|isolated| {
        if isolated {
            tr_c!("margin mode", "Isolated")
        } else {
            tr_c!("margin mode", "Cross")
        }
    });
    match (leverage, mode) {
        (Some(leverage), Some(mode)) => format!("{leverage} · {mode}"),
        (Some(leverage), None) => leverage,
        (None, Some(mode)) => mode.to_owned(),
        (None, None) => "—".to_owned(),
    }
}

pub(super) fn table(ui: &mut egui::Ui, rows: Option<&[PositionRow]>) {
    let Some(rows) = rows else {
        empty(
            ui,
            Icon::ChartUptrend,
            tr!("Positions not read yet"),
            tr!("They show up once the broker answers."),
        );
        return;
    };
    if rows.is_empty() {
        empty(
            ui,
            Icon::ChartUptrend,
            tr!("No open positions"),
            tr!("Positions opened at the broker show up here."),
        );
        return;
    }
    let side = grid::tags_width(ui, 64.0, [side_word(true), side_word(false)]);
    let cols = [
        col(tr!("Market"), 130.0, 1.2, false),
        col(tr!("Side"), side, 0.0, false),
        col(tr!("Size"), 90.0, 0.8, true),
        col(tr!("Entry"), 100.0, 1.0, true),
        col(tr!("Mark"), 100.0, 1.0, true),
        col(tr!("Liquidation"), 100.0, 1.0, true),
        col(tr!("Leverage"), 110.0, 0.8, true),
        col(tr!("Margin"), 110.0, 1.0, true),
        col(tr!("Unrealized"), 120.0, 1.0, true),
    ];
    grid::show(
        ui,
        "broker-positions",
        &cols,
        rows.len(),
        |ui, index, column| {
            let row = &rows[index];
            let weak = theme::text_secondary();
            let primary = theme::text_primary();
            match column {
                0 => {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if let Some(source) = row.source {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(20.0), egui::Sense::hover());
                        kit::chart_icon(ui, rect, &row.market, source, false);
                    }
                    ui.add(
                        egui::Label::new(kit::text(&row.market, 12.5, kit::SEMIBOLD, primary))
                            .truncate(),
                    );
                }
                1 => grid::tag(
                    ui,
                    side_word(row.long),
                    if row.long { theme::up() } else { theme::down() },
                ),
                2 => grid::figure(ui, &figure(row.size), primary),
                3 => grid::figure(ui, &row.entry, primary),
                4 => grid::figure(ui, &dashed(row.mark.as_ref()), weak),
                5 => grid::figure(
                    ui,
                    &dashed(row.liquidation.as_ref()),
                    if row.liquidation.is_some() {
                        kit::ORANGE
                    } else {
                        weak
                    },
                ),
                6 => grid::figure(ui, &leverage_text(row), weak),
                7 => grid::figure(ui, &dashed(row.margin.as_ref()), weak),
                _ => match &row.pnl {
                    Some((text, tone)) => grid::figure_bold(
                        ui,
                        text,
                        match tone {
                            StatTone::Profit => theme::up(),
                            StatTone::Loss => theme::down(),
                            _ => weak,
                        },
                    ),
                    None => grid::figure(ui, "—", weak),
                },
            }
        },
    );
}
