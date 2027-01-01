//! The allocation donut and its legend.

use super::arc;
use crate::i18n::tr;
use crate::model::portfolio::PortfolioHolding;
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::ui::accessibility;
use crate::ui::kit;
use crate::ui::portfolio::empty;
use crate::ui::theme;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use std::f32::consts::{PI, TAU};

const DONUT_SIZE: f32 = 190.0;
const DONUT_GAP: f32 = 20.0;
const LEGEND_MAX_WIDTH: f32 = 240.0;
/// Legend rows: 5 pt of padding around an 11 pt line, 2 pt apart.
const LEGEND_ROW: f32 = 24.0;
const LEGEND_GAP: f32 = 2.0;

const PALETTE: [Color32; 8] = [
    Color32::from_rgb(10, 132, 255),
    Color32::from_rgb(255, 159, 10),
    Color32::from_rgb(48, 209, 88),
    Color32::from_rgb(191, 90, 242),
    Color32::from_rgb(255, 55, 95),
    Color32::from_rgb(100, 210, 255),
    Color32::from_rgb(255, 214, 10),
    Color32::from_rgb(94, 92, 230),
];
const OTHER_COLOR: Color32 = Color32::from_gray(130);

#[derive(Clone, Debug, PartialEq)]
pub struct Slice {
    pub id: String,
    pub label: String,
    /// Fraction of the portfolio, 0…=1.
    pub share: f64,
    pub value: Option<f64>,
    pub color: Color32,
}

/// The biggest positions get their own slice; the long tail is folded into "Other" so a
/// hundred-asset portfolio still reads, and colours never repeat.
pub fn slices(holdings: &[PortfolioHolding]) -> Vec<Slice> {
    let mut sorted: Vec<&PortfolioHolding> =
        holdings.iter().filter(|h| h.allocation > 0.0).collect();
    sorted.sort_by(|a, b| {
        b.allocation
            .total_cmp(&a.allocation)
            .then_with(|| a.asset.key.cmp(&b.asset.key))
    });
    let mut result: Vec<Slice> = sorted
        .iter()
        .take(PALETTE.len())
        .enumerate()
        .map(|(index, holding)| Slice {
            id: holding.asset.key.clone(),
            label: holding.asset.display_ticker(),
            share: holding.allocation,
            value: holding.current_value,
            color: PALETTE[index],
        })
        .collect();
    let rest = &sorted[sorted.len().min(PALETTE.len())..];
    if !rest.is_empty() {
        result.push(Slice {
            id: "other".to_owned(),
            label: tr!("Other ({count})", count = rest.len()),
            share: rest.iter().map(|h| h.allocation).sum(),
            value: Some(rest.iter().filter_map(|h| h.current_value).sum()),
            color: OTHER_COLOR,
        });
    }
    result
}

/// Which slice a pointer at `offset` from the donut's centre is over: on the ring, within
/// `half_width` of `radius`. Slices run clockwise from twelve o'clock.
pub fn slice_at(slices: &[Slice], offset: Vec2, radius: f32, half_width: f32) -> Option<usize> {
    if (offset.length() - radius).abs() > half_width {
        return None;
    }
    // atan2 puts zero at three o'clock, increasing clockwise on screen (y grows down).
    let mut angle = offset.y.atan2(offset.x) + PI / 2.0;
    if angle < 0.0 {
        angle += TAU;
    }
    let mut start = 0.0_f32;
    for (index, slice) in slices.iter().enumerate() {
        let end = start + slice.share as f32 * TAU;
        if angle >= start && angle < end {
            return Some(index);
        }
        start = end;
    }
    None
}

/// The donut and its legend, centred in a block `height` tall. `hovered` is the slice under the
/// pointer (donut or legend).
pub fn show_allocation(
    ui: &mut egui::Ui,
    holdings: &[PortfolioHolding],
    formatter: PortfolioValueFormatter,
    hovered: &mut Option<usize>,
    height: f32,
) {
    let slices = slices(holdings);
    let (area, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    if slices.is_empty() {
        empty::compact(
            ui,
            area,
            empty::Scene::Allocation,
            tr!("No Allocations"),
            tr!("Priced holdings appear here."),
        );
        return;
    }
    let mut next_hover = None;
    let primary = theme::text_primary();
    let secondary = theme::text_secondary();

    // The donut and its legend sit together in the middle of the panel; a legend never grows
    // wider than its longest row needs.
    let legend_width = (area.width() - DONUT_SIZE - DONUT_GAP).clamp(120.0, LEGEND_MAX_WIDTH);
    let group_left =
        area.left() + (area.width() - DONUT_SIZE - DONUT_GAP - legend_width).max(0.0) / 2.0;
    let donut = Rect::from_min_size(
        Pos2::new(group_left, area.center().y - DONUT_SIZE / 2.0),
        Vec2::splat(DONUT_SIZE),
    );
    let radius = DONUT_SIZE / 2.0 - 18.0;
    let painter = ui.painter_at(donut.expand(4.0));
    let mut start = -PI / 2.0;
    for (index, slice) in slices.iter().enumerate() {
        let end = start + slice.share as f32 * TAU;
        let dimmed = hovered.is_some() && *hovered != Some(index);
        let width = if *hovered == Some(index) { 28.0 } else { 24.0 };
        let gap = if slices.len() > 1 { 0.026 } else { 0.0 };
        let points = arc(donut.center(), radius, start, (end - gap).max(start));
        if points.len() >= 2 {
            painter.add(Shape::line(
                points,
                Stroke::new(
                    width,
                    slice.color.gamma_multiply(if dimmed { 0.3 } else { 1.0 }),
                ),
            ));
        }
        start = end;
    }
    let donut_response = ui.interact(
        donut,
        ui.scope_id().with("allocation-donut"),
        Sense::hover(),
    );
    if let Some(pointer) = donut_response.hover_pos() {
        next_hover = slice_at(&slices, pointer - donut.center(), radius, 18.0);
    }

    // Centre: the hovered slice, or the asset count.
    let centre = donut.center();
    match hovered.and_then(|index| slices.get(index)) {
        Some(slice) => {
            let label = kit::galley(ui, &slice.label, 11.0, kit::SEMIBOLD, primary, 100.0);
            let share = kit::galley(
                ui,
                &formatter.percent(slice.share, 1),
                15.0,
                kit::SEMIBOLD,
                primary,
                110.0,
            );
            let value = kit::galley(
                ui,
                &slice.value.map_or("—".to_owned(), |v| formatter.money(v)),
                10.0,
                kit::REGULAR,
                secondary,
                110.0,
            );
            let total = label.size().y + share.size().y + value.size().y + 4.0;
            let mut y = centre.y - total / 2.0;
            for galley in [&label, &share, &value] {
                painter.galley(
                    Pos2::new(centre.x - galley.size().x / 2.0, y),
                    galley.clone(),
                    Color32::PLACEHOLDER,
                );
                y += galley.size().y + 2.0;
            }
        }
        None => {
            let count = kit::galley(
                ui,
                &holdings.len().to_string(),
                22.0,
                kit::SEMIBOLD,
                primary,
                110.0,
            );
            let caption = kit::galley(
                ui,
                if holdings.len() == 1 {
                    tr!("Asset")
                } else {
                    tr!("Assets")
                },
                10.0,
                kit::REGULAR,
                secondary,
                110.0,
            );
            let total = count.size().y + 2.0 + caption.size().y;
            let top = centre.y - total / 2.0;
            painter.galley(
                Pos2::new(centre.x - count.size().x / 2.0, top),
                count.clone(),
                Color32::PLACEHOLDER,
            );
            painter.galley(
                Pos2::new(
                    centre.x - caption.size().x / 2.0,
                    top + count.size().y + 2.0,
                ),
                caption,
                Color32::PLACEHOLDER,
            );
        }
    }

    // Legend: one row per slice, centred as a block when it fits, scrolling when it does not.
    let legend = Rect::from_min_max(
        Pos2::new(donut.right() + DONUT_GAP, area.top()),
        Pos2::new(donut.right() + DONUT_GAP + legend_width, area.bottom()),
    );
    let block = slices.len() as f32 * (LEGEND_ROW + LEGEND_GAP) - LEGEND_GAP;
    let offset = ((legend.height() - block) / 2.0).max(0.0);
    let mut legend_ui = ui.new_child(egui::UiBuilder::new().max_rect(legend));
    egui::ScrollArea::vertical()
        .id_salt("allocation-legend")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .show(&mut legend_ui, |ui| {
            ui.add_space(offset);
            ui.spacing_mut().item_spacing.y = LEGEND_GAP;
            for (index, slice) in slices.iter().enumerate() {
                let (row, response) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), LEGEND_ROW),
                    Sense::hover(),
                );
                if response.hovered() {
                    next_hover = Some(index);
                }
                let active = *hovered == Some(index);
                let fade = if hovered.is_none() || active {
                    1.0
                } else {
                    0.45
                };
                if active {
                    ui.painter().rect_filled(row, 6.0, theme::ink(18));
                }
                ui.painter().circle_filled(
                    Pos2::new(row.left() + 12.0, row.center().y),
                    4.0,
                    slice.color.gamma_multiply(fade),
                );
                let share = kit::galley(
                    ui,
                    &formatter.percent(slice.share, 1),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    secondary.gamma_multiply(fade),
                    80.0,
                );
                let label = kit::galley(
                    ui,
                    &slice.label,
                    kit::size::SUBHEADLINE,
                    kit::MEDIUM,
                    primary.gamma_multiply(fade),
                    (row.width() - 24.0 - share.size().x - 16.0).max(20.0),
                );
                ui.painter().galley(
                    Pos2::new(row.left() + 24.0, row.center().y - label.size().y / 2.0),
                    label,
                    Color32::PLACEHOLDER,
                );
                ui.painter().galley(
                    Pos2::new(
                        row.right() - 8.0 - share.size().x,
                        row.center().y - share.size().y / 2.0,
                    ),
                    share,
                    Color32::PLACEHOLDER,
                );
                accessibility::label_as(
                    response,
                    egui::Role::Label,
                    tr!(
                        "{name}, {share} of portfolio",
                        name = slice.label,
                        share = formatter.percent(slice.share, 1)
                    ),
                );
            }
        });
    *hovered = next_hover;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::portfolio::{PortfolioAsset, PortfolioCurrency};
    use degenview_market_core::DataSource;
    use std::collections::HashMap;

    fn holding(ticker: &str, allocation: f64, value: Option<f64>) -> PortfolioHolding {
        PortfolioHolding {
            asset: PortfolioAsset {
                key: format!("binance:{ticker}"),
                symbol: format!("{ticker}/USDT"),
                name: ticker.to_owned(),
                source: DataSource::Binance,
                quote_currency: PortfolioCurrency::Usd,
                metadata: HashMap::new(),
            },
            quantity: 1.0,
            cost_basis: 1.0,
            average_cost: 1.0,
            realized_pnl: 0.0,
            current_price: value,
            previous_day_price: None,
            current_value: value,
            unrealized_pnl: None,
            allocation,
            is_price_stale: false,
        }
    }

    #[test]
    fn the_biggest_positions_get_slices_and_the_tail_becomes_other() {
        let many: Vec<PortfolioHolding> = (0..12)
            .map(|n| {
                holding(
                    &format!("A{n}"),
                    0.01 * (12 - n) as f64,
                    Some(100.0 - n as f64),
                )
            })
            .collect();
        let made = slices(&many);
        assert_eq!(made.len(), 9, "eight named plus Other");
        assert_eq!(made[0].label, "A0");
        assert!(
            made.windows(2)
                .take(7)
                .all(|pair| pair[0].share >= pair[1].share)
        );
        let other = made.last().unwrap();
        assert_eq!(other.label, "Other (4)");
        assert!((other.share - (0.04 + 0.03 + 0.02 + 0.01)).abs() < 1e-12);
        assert_eq!(other.color, OTHER_COLOR);
        let colours: std::collections::HashSet<_> =
            made.iter().map(|s| s.color.to_array()).collect();
        assert_eq!(colours.len(), 9, "colours never repeat");
    }

    #[test]
    fn unallocated_holdings_get_no_slice() {
        let found = slices(&[holding("A", 0.0, None), holding("B", 1.0, Some(5.0))]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "B");
        assert!(slices(&[]).is_empty());
    }

    #[test]
    fn a_pointer_on_the_ring_finds_its_slice_clockwise_from_twelve() {
        let made = vec![
            Slice {
                id: "a".into(),
                label: "A".into(),
                share: 0.5,
                value: None,
                color: PALETTE[0],
            },
            Slice {
                id: "b".into(),
                label: "B".into(),
                share: 0.25,
                value: None,
                color: PALETTE[1],
            },
            Slice {
                id: "c".into(),
                label: "C".into(),
                share: 0.25,
                value: None,
                color: PALETTE[2],
            },
        ];
        let at = |x: f32, y: f32| slice_at(&made, Vec2::new(x, y), 77.0, 18.0);
        assert_eq!(at(10.0, -77.0), Some(0), "just right of twelve o'clock");
        assert_eq!(
            at(77.0, 0.0),
            Some(0),
            "three o'clock is still the first half"
        );
        assert_eq!(
            at(0.0, 77.0),
            Some(1),
            "six o'clock starts the second slice"
        );
        assert_eq!(at(-77.0, 10.0), Some(1));
        assert_eq!(
            at(-77.0, -10.0),
            Some(2),
            "left of twelve is the last quarter"
        );
        assert_eq!(at(-10.0, -77.0), Some(2));
        assert_eq!(at(0.0, 0.0), None, "the hole");
        assert_eq!(at(150.0, 0.0), None, "outside the ring");
        assert_eq!(at(77.0 + 17.0, 0.0), Some(0));
        assert_eq!(at(77.0 + 19.0, 0.0), None);
    }
}
