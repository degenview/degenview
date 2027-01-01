//! The Top Performers card: the holdings ranked by how their markets moved over the card's
//! range, best first, each as a bar growing from a shared zero line (gains right, losses left).
//! The bars and the row count are pure and tested; hovering a row shows where its market
//! started and where it stands.

use super::{Instead, chip, loaded, tone_color, tooltip};
use crate::i18n::tr;
use crate::model::portfolio::card::{CardData, Performer, PortfolioCard};
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::model::portfolio::{PortfolioAsset, PortfolioHolding};
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::portfolio::table::paint_asset_icon;
use crate::ui::portfolio::text_stack::TextStack;
use crate::ui::theme;
use eframe::egui::{Align, Color32, Painter, Pos2, Rect, Stroke, Ui, Vec2};

const ROW_HEIGHT: f32 = 38.0;
const FOOTER_HEIGHT: f32 = 22.0;
const ICON_SIZE: f32 = 24.0;
/// Right column: the change and, under it, what it was worth.
const RIGHT_COLUMN: f32 = 76.0;
const TICKER_COLUMN: f32 = 84.0;
const MIN_BAR_ZONE: f32 = 56.0;

/// One bar: where it starts and how long it is, both as fractions of the bar zone's width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bar {
    pub start: f32,
    pub length: f32,
}

/// Bars for `changes`, scaled to the largest move on each side so the zero line sits where the
/// two reaches meet. A move that rounds to nothing keeps a sliver so its row still reads.
pub(super) fn bars(changes: &[f64]) -> (f32, Vec<Bar>) {
    let gain_reach = changes.iter().copied().fold(0.0_f64, f64::max);
    let loss_reach = changes
        .iter()
        .map(|change| (-change).max(0.0))
        .fold(0.0, f64::max);
    let span = (gain_reach + loss_reach).max(1e-9);
    let zero = (loss_reach / span) as f32;
    let bars = changes
        .iter()
        .map(|change| {
            let length = ((change.abs() / span) as f32).max(0.008);
            Bar {
                start: if *change >= 0.0 { zero } else { zero - length },
                length,
            }
        })
        .collect();
    (zero, bars)
}

/// How many rows fit `height`, leaving a footer when some are cut or some are unpriced.
pub(super) fn visible_rows(height: f32, total: usize, has_note: bool) -> usize {
    let all = (height / ROW_HEIGHT).floor().max(0.0) as usize;
    if total <= all && !has_note {
        return total;
    }
    let with_footer = ((height - FOOTER_HEIGHT) / ROW_HEIGHT).floor().max(0.0) as usize;
    total.min(with_footer)
}

/// "Best BTC +12.4%" beside the range switch.
pub(super) fn paint_summary(ui: &Ui, row: Rect, card: &PortfolioCard, data: &CardData) {
    let Some(best) = data.performance.ranked.first().filter(|_| !data.loading) else {
        let galley = kit::galley(
            ui,
            &tr!("Over {period}", period = card.range.period_name()),
            12.0,
            kit::MEDIUM,
            theme::text_secondary(),
            row.width(),
        );
        ui.painter().galley(
            Pos2::new(row.left(), row.center().y - galley.size().y / 2.0),
            galley,
            Color32::PLACEHOLDER,
        );
        return;
    };
    let color = tone_color(Some(if best.change >= 0.0 {
        crate::model::portfolio::format::Tone::Gain
    } else {
        crate::model::portfolio::format::Tone::Loss
    }));
    let label = kit::galley(
        ui,
        &tr!("Best · {ticker}", ticker = best.ticker),
        12.0,
        kit::SEMIBOLD,
        theme::text_primary(),
        (row.width() * 0.5).max(40.0),
    );
    ui.painter().galley(
        Pos2::new(row.left(), row.center().y - label.size().y / 2.0),
        label.clone(),
        Color32::PLACEHOLDER,
    );
    let remaining = row.width() - label.size().x - 10.0;
    if remaining > 56.0 {
        chip(
            ui,
            Pos2::new(row.left() + label.size().x + 10.0, row.center().y),
            &data.formatter.signed_percent(best.change, 2),
            color,
            remaining,
        );
    }
}

pub(super) fn paint(
    ui: &Ui,
    area: Rect,
    card: &PortfolioCard,
    data: &CardData,
    pointer: Option<Pos2>,
) -> Result<(), Instead> {
    let performance = &data.performance;
    let ranked = &performance.ranked;
    if data.loading || (data.loading_performance && ranked.is_empty()) {
        paint_skeleton(ui, area);
        loaded(data)?;
        return Err(Instead::Loading(tr!("Reading price history…")));
    }
    if data.holdings.is_empty() {
        return Err(Instead::Nothing {
            icon: Icon::BarChart,
            title: tr!("No Holdings"),
            detail: tr!("Add transactions to see how your assets perform."),
        });
    }
    if ranked.is_empty() {
        return Err(Instead::Nothing {
            icon: Icon::BarChart,
            title: tr!("No Price History"),
            detail: tr!("None of the holdings has price history for this range."),
        });
    }

    let painter = ui.painter_at(area);
    let rows = visible_rows(area.height(), ranked.len(), performance.unpriced > 0).max(1);
    let shown = &ranked[..rows.min(ranked.len())];
    let changes: Vec<f64> = shown.iter().map(|performer| performer.change).collect();
    let (zero, bars) = bars(&changes);
    let columns = Columns::new(area);
    if let Some(zone) = columns.bars {
        // The zero line, behind the rows.
        let x = zone.left() + zone.width() * zero;
        painter.line_segment(
            [
                Pos2::new(x, area.top() + 4.0),
                Pos2::new(x, area.top() + rows as f32 * ROW_HEIGHT - 4.0),
            ],
            Stroke::new(1.0, theme::separator()),
        );
    }
    let hovered = pointer
        .filter(|pointer| area.contains(*pointer))
        .map(|pointer| (pointer, ((pointer.y - area.top()) / ROW_HEIGHT) as usize));
    for (index, (performer, bar)) in shown.iter().zip(bars).enumerate() {
        let row = PerformerRow {
            performer,
            holding: data
                .holdings
                .iter()
                .find(|holding| holding.asset.key == performer.asset_key),
            formatter: data.formatter,
            active: hovered.is_some_and(|(_, row)| row == index),
        };
        let top = area.top() + index as f32 * ROW_HEIGHT;
        row.paint(ui, &painter, &columns, top, bar);
    }
    paint_footer(
        ui,
        &painter,
        area,
        ranked.len() - shown.len(),
        performance.unpriced,
    );
    if let Some((pointer, index)) = hovered
        && let Some(performer) = shown.get(index)
    {
        let anchor = Pos2::new(pointer.x, area.top() + index as f32 * ROW_HEIGHT);
        paint_tooltip(ui, area, anchor, performer, card, data.formatter);
    }
    Ok(())
}

/// Where the parts of every row go across the card.
struct Columns {
    area: Rect,
    /// The left edge of the ticker, after the icon.
    text: f32,
    ticker_width: f32,
    /// The bars' zone, where there is room for one.
    bars: Option<Rect>,
    /// The right edge of the figures.
    right: f32,
    /// Wide enough for the asset's name under its ticker.
    wide: bool,
}

impl Columns {
    fn new(area: Rect) -> Self {
        let wide = area.width() >= 330.0;
        let ticker_width = if wide { TICKER_COLUMN } else { 58.0 };
        let text = area.left() + 12.0 + ICON_SIZE + 8.0;
        let right = area.right() - 12.0;
        let bar_left = text + ticker_width;
        let bar_right = right - RIGHT_COLUMN - 10.0;
        let zone = Rect::from_min_max(
            Pos2::new(bar_left, area.top()),
            Pos2::new(bar_right.max(bar_left), area.bottom()),
        );
        Self {
            area,
            text,
            ticker_width,
            bars: (zone.width() >= MIN_BAR_ZONE).then_some(zone),
            right,
            wide,
        }
    }
}

/// One ranked holding: its icon and name, its bar, and what it changed by.
struct PerformerRow<'a> {
    performer: &'a Performer,
    holding: Option<&'a PortfolioHolding>,
    formatter: PortfolioValueFormatter,
    /// Under the pointer.
    active: bool,
}

impl PerformerRow<'_> {
    fn paint(&self, ui: &Ui, painter: &Painter, columns: &Columns, top: f32, bar: Bar) {
        let row = Rect::from_min_size(
            Pos2::new(columns.area.left() + 4.0, top),
            Vec2::new(columns.area.width() - 8.0, ROW_HEIGHT),
        );
        let middle = row.center().y;
        if self.active {
            painter.rect_filled(row.shrink2(Vec2::new(0.0, 2.0)), 8.0, theme::ink(10));
        }
        if let Some(holding) = self.holding {
            let centre = Pos2::new(columns.area.left() + 12.0 + ICON_SIZE / 2.0, middle);
            paint_asset_icon(
                ui,
                Rect::from_center_size(centre, Vec2::splat(ICON_SIZE)),
                &holding.asset,
            );
        }
        self.name(ui, columns)
            .paint(painter, Pos2::new(columns.text, middle), Align::Min);
        let color = tone_color(self.formatter.tone(Some(self.performer.change)));
        if let Some(zone) = columns.bars {
            let track = Rect::from_min_size(
                Pos2::new(zone.left(), middle - 4.0),
                Vec2::new(zone.width(), 8.0),
            );
            painter.rect_filled(track, 4.0, theme::ink(9));
            let fill = Rect::from_min_size(
                Pos2::new(zone.left() + zone.width() * bar.start, track.top()),
                Vec2::new((zone.width() * bar.length).max(2.0), 8.0),
            );
            painter.rect_filled(
                fill,
                4.0,
                color.gamma_multiply(if self.active { 1.0 } else { 0.85 }),
            );
        }
        self.figures(ui, color)
            .paint(painter, Pos2::new(columns.right, middle), Align::Max);
    }

    /// The ticker, over the asset's name when that says more and there is room.
    fn name(&self, ui: &Ui, columns: &Columns) -> TextStack {
        let ticker = &self.performer.ticker;
        let name = self
            .holding
            .filter(|_| columns.wide)
            .map(|holding| asset_name(&holding.asset))
            .filter(|name| !name.eq_ignore_ascii_case(ticker));
        let line = |text: &str, size: f32, weight: f32, color: Color32| {
            kit::galley(ui, text, size, weight, color, columns.ticker_width)
        };
        let ticker = line(ticker, 12.5, kit::SEMIBOLD, theme::text_primary());
        let name = name.map(|name| line(name, 10.0, kit::REGULAR, theme::text_secondary()));
        TextStack::new(0.0, [Some(ticker), name].into_iter().flatten())
    }

    /// The change in percent, over what it was worth.
    fn figures(&self, ui: &Ui, color: Color32) -> TextStack {
        let percent = kit::galley(
            ui,
            &self.formatter.signed_percent(self.performer.change, 2),
            12.5,
            kit::SEMIBOLD,
            color,
            RIGHT_COLUMN,
        );
        let amount = self.performer.amount.map(|amount| {
            kit::galley(
                ui,
                &self.formatter.signed_money(amount),
                10.0,
                kit::REGULAR,
                theme::text_secondary(),
                RIGHT_COLUMN,
            )
        });
        TextStack::new(0.0, [Some(percent), amount].into_iter().flatten())
    }
}

fn asset_name(asset: &PortfolioAsset) -> &str {
    if asset.name.is_empty() {
        asset.embedded_name().unwrap_or(&asset.symbol)
    } else {
        &asset.name
    }
}

/// What was cut and what could not be ranked.
fn paint_footer(ui: &Ui, painter: &Painter, area: Rect, hidden: usize, unpriced: usize) {
    let mut parts = Vec::new();
    if hidden > 0 {
        parts.push(tr!("+{hidden} more", hidden = hidden));
    }
    if unpriced > 0 {
        parts.push(tr!("{n} unpriced", n = unpriced));
    }
    if parts.is_empty() {
        return;
    }
    let galley = kit::galley(
        ui,
        &parts.join("  ·  "),
        10.5,
        kit::REGULAR,
        theme::text_tertiary(),
        area.width() - 24.0,
    );
    painter.galley(
        Pos2::new(
            area.left() + 14.0,
            area.bottom() - FOOTER_HEIGHT / 2.0 - galley.size().y / 2.0 - 2.0,
        ),
        galley,
        Color32::PLACEHOLDER,
    );
}

/// Where the hovered row's market started and where it stands.
fn paint_tooltip(
    ui: &Ui,
    area: Rect,
    anchor: Pos2,
    performer: &Performer,
    card: &PortfolioCard,
    formatter: PortfolioValueFormatter,
) {
    let change = tr!(
        "{ticker} · {change}",
        ticker = performer.ticker,
        change = formatter.signed_percent(performer.change, 2)
    );
    let prices = format!(
        "{} → {}",
        performer.format.format(performer.start_price),
        performer.format.format(performer.price)
    );
    let period = tr!("over {period}", period = card.range.period_name());
    let color = tone_color(formatter.tone(Some(performer.change)));
    tooltip(
        ui,
        anchor,
        area,
        &[
            (change, 13.0, kit::SEMIBOLD, color),
            (prices, 11.0, kit::REGULAR, theme::text_secondary()),
            (period, 10.5, kit::REGULAR, theme::text_tertiary()),
        ],
    );
}

/// Pulsing placeholder rows while the first prices arrive.
fn paint_skeleton(ui: &Ui, area: Rect) {
    let time = ui.ctx().input(|input| input.time);
    let pulse = 0.5 + 0.5 * (time * 3.0).sin() as f32;
    ui.ctx().request_repaint();
    let rows = ((area.height() / ROW_HEIGHT).floor() as usize).clamp(1, 6);
    for index in 0..rows {
        let y = area.top() + index as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0;
        let alpha = (0.05 + 0.05 * pulse) * (1.0 - index as f32 * 0.12);
        let tint = Color32::from_white_alpha((alpha * 255.0) as u8);
        let painter = ui.painter_at(area);
        painter.circle_filled(Pos2::new(area.left() + 24.0, y), ICON_SIZE / 2.0, tint);
        painter.rect_filled(
            Rect::from_min_size(
                Pos2::new(area.left() + 48.0, y - 5.0),
                Vec2::new(60.0, 10.0),
            ),
            5.0,
            tint,
        );
        painter.rect_filled(
            Rect::from_min_size(
                Pos2::new(area.left() + 120.0, y - 4.0),
                Vec2::new(
                    (area.width() - 220.0).max(20.0) * (1.0 - index as f32 * 0.12),
                    8.0,
                ),
            ),
            4.0,
            tint,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gains_grow_right_and_losses_left_from_a_shared_zero() {
        let (zero, bars) = bars(&[0.30, 0.10, -0.10]);
        // Reaches are 0.30 and 0.10, so zero sits a quarter of the way in.
        assert!((zero - 0.25).abs() < 1e-6);
        assert!((bars[0].start - 0.25).abs() < 1e-6);
        assert!((bars[0].length - 0.75).abs() < 1e-6);
        assert!((bars[2].start - 0.0).abs() < 1e-6);
        assert!((bars[2].length - 0.25).abs() < 1e-6);
    }

    #[test]
    fn all_gains_start_at_the_left_edge() {
        let (zero, bars) = bars(&[0.2, 0.1]);
        assert_eq!(zero, 0.0);
        assert!((bars[0].length - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_flat_move_keeps_a_sliver_and_nothing_divides_by_zero() {
        let (zero, bars) = bars(&[0.0, 0.0]);
        assert_eq!(zero, 0.0);
        assert!(bars.iter().all(|bar| bar.length > 0.0 && bar.length < 0.05));
        assert!(super::bars(&[]).1.is_empty());
    }
}
