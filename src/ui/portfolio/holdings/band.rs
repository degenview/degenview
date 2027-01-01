//! The summary band above the holdings table.

use super::HoldingsInput;
use crate::i18n::tr;
use crate::model::portfolio::PortfolioHolding;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD};
use crate::ui::portfolio::blocks::lift;
use crate::ui::portfolio::charts;
use crate::ui::portfolio::grid::{INSET, put};
use crate::ui::portfolio::table;
use crate::ui::theme;
use eframe::egui::{self, Align2, Color32, Rect, Sense, Stroke, pos2, vec2};

const BAND_HEIGHT: f32 = 108.0;

/// What the band above the table says about the rows beneath it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    pub total_value: f64,
    /// Profit across the priced holdings, `None` when nothing is priced.
    pub pnl: Option<f64>,
    /// That profit over the priced holdings' cost.
    pub pnl_percent: Option<f64>,
}

pub fn summarise(holdings: &[PortfolioHolding]) -> Summary {
    let priced: Vec<&PortfolioHolding> = holdings
        .iter()
        .filter(|holding| holding.current_value.is_some())
        .collect();
    let pnl = (!priced.is_empty()).then(|| priced.iter().filter_map(|h| h.total_pnl()).sum());
    let cost: f64 = priced
        .iter()
        .filter(|holding| holding.unrealized_pnl.is_some())
        .map(|holding| holding.cost_basis)
        .sum();
    Summary {
        total_value: priced.iter().filter_map(|h| h.current_value).sum(),
        pnl,
        pnl_percent: pnl.filter(|_| cost > 0.0).map(|pnl: f64| pnl / cost),
    }
}

/// The total value with its profit, and beside them one bar of how the money divides, in the
/// colours the Overview's donut gives the same assets.
pub(super) fn summary_band(ui: &mut egui::Ui, input: &HoldingsInput) {
    let f = input.formatter;
    let (full, _) = ui.allocate_exact_size(vec2(ui.available_width(), BAND_HEIGHT), Sense::hover());
    let rect = Rect::from_min_max(
        pos2(full.left() + INSET, full.top()),
        pos2(full.right() - INSET, full.bottom()),
    );
    lift(ui, rect, 14.0);
    let inner = rect.shrink2(vec2(20.0, 16.0));
    let secondary = theme::text_secondary();
    let summary = summarise(input.holdings);

    let caption = put(
        ui,
        inner.left_top(),
        Align2::LEFT_TOP,
        tr!("Total Value"),
        kit::size::CAPTION,
        REGULAR,
        secondary,
    );
    let value = put(
        ui,
        pos2(inner.left(), inner.top() + 14.0),
        Align2::LEFT_TOP,
        &if input.is_loading {
            "\u{2014}".to_owned()
        } else {
            f.money(summary.total_value)
        },
        26.0,
        SEMIBOLD,
        if input.is_loading {
            secondary
        } else {
            theme::text_primary()
        },
    );
    let mut left_end = caption.right().max(value.right());
    if let (false, Some(pnl)) = (input.is_loading, summary.pnl) {
        let colour = table::tone_option(f.tone(Some(pnl))).unwrap_or(secondary);
        let text = match summary.pnl_percent {
            Some(percent) => format!(
                "{} \u{00B7} {}",
                f.signed_money(pnl),
                f.signed_percent(percent, 2)
            ),
            None => f.signed_money(pnl),
        };
        let galley = kit::galley(ui, &text, kit::size::CAPTION, MEDIUM, colour, 400.0);
        let pill = Rect::from_min_size(
            pos2(inner.left(), inner.bottom() - 22.0),
            vec2(galley.size().x + 18.0, 22.0),
        );
        ui.painter()
            .rect_filled(pill, 11.0, colour.gamma_multiply(0.16));
        ui.painter().galley(
            pill.center() - galley.size() / 2.0,
            galley,
            Color32::PLACEHOLDER,
        );
        left_end = left_end.max(pill.right());
    }

    if input.is_loading {
        // Where the profit and the allocation will be, until the prices arrive.
        let pill =
            Rect::from_min_size(pos2(inner.left(), inner.bottom() - 22.0), vec2(132.0, 22.0));
        ui.painter().rect_filled(pill, 11.0, theme::ink(10));
        left_end = left_end.max(pill.right());
    }
    let slices = if input.is_loading {
        Vec::new()
    } else {
        charts::allocation::slices(input.holdings)
    };
    let divider = left_end + 28.0;
    let area = Rect::from_min_max(pos2(divider + 28.0, inner.top()), inner.right_bottom());
    if area.width() < 200.0 || (slices.is_empty() && !input.is_loading) {
        return;
    }
    ui.painter().vline(
        divider,
        inner.y_range(),
        Stroke::new(1.0, theme::separator().gamma_multiply(0.7)),
    );
    put(
        ui,
        area.left_top(),
        Align2::LEFT_TOP,
        tr!("Allocation"),
        kit::size::CAPTION,
        REGULAR,
        secondary,
    );
    if let Some(top) = slices.first() {
        put(
            ui,
            area.right_top(),
            Align2::RIGHT_TOP,
            &tr!(
                "Largest \u{00B7} {name} {share}",
                name = top.label,
                share = f.percent(top.share, 1)
            ),
            kit::size::CAPTION,
            REGULAR,
            secondary,
        );
    }

    let bar = Rect::from_min_size(
        pos2(area.left(), area.top() + 24.0),
        vec2(area.width(), 12.0),
    );
    ui.painter().rect_filled(bar, 6.0, theme::ink(10));
    let whole: f64 = slices.iter().map(|slice| slice.share).sum::<f64>().max(1.0);
    let mut start = 0.0_f64;
    for (index, slice) in slices.iter().enumerate() {
        let from = bar.left() + bar.width() * (start / whole) as f32;
        start += slice.share;
        let to = bar.left() + bar.width() * (start / whole) as f32;
        let gap = if index + 1 < slices.len() { 2.0 } else { 0.0 };
        let width = (to - from - gap).max(2.0);
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(from, bar.top()), vec2(width, bar.height())),
            (width / 2.0).min(6.0),
            slice.color,
        );
    }

    let middle = area.top() + 56.0;
    let mut x = area.left();
    for slice in &slices {
        let label = format!("{} {}", slice.label, f.percent(slice.share, 0));
        let galley = kit::galley(ui, &label, kit::size::CAPTION, REGULAR, secondary, 300.0);
        let width = 14.0 + galley.size().x;
        if x + width > area.right() {
            break;
        }
        ui.painter()
            .circle_filled(pos2(x + 3.5, middle), 3.5, slice.color);
        ui.painter().galley(
            pos2(x + 14.0, middle - galley.size().y / 2.0),
            galley,
            Color32::PLACEHOLDER,
        );
        x += width + 16.0;
    }
}
