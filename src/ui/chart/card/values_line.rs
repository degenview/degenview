//! The chart values line: one row under the header naming the bar under the crosshair, or else
//! the last one, as TradingView's status line does. Measured on its charts: 24px rows of 13px
//! text, 4px in from the plot's edge, over a half-transparent patch of the chart's background.
//! TradingView writes the values in the bar's colour. Here they are gray: which way the bar went is
//! said once, by the change in the header.

use super::crosshair::CrosshairBars;
use super::*;

pub(super) const LINE_HEIGHT: f32 = 24.0;
const TEXT_SIZE: f32 = 13.0;
/// How far the row starts from the plot's left edge: where the header's text does.
const LEFT: f32 = 8.0;
const ITEM_GAP: f32 = 8.0;
const PATCH_PAD: f32 = 4.0;
/// How strong the values are written. Their names are in the scale's own, quieter colour.
const VALUE_OPACITY: f32 = 0.8;

/// How many leading items of these widths fit in `max_width`. The line never wraps.
pub(super) fn fitting(widths: &[f32], gap: f32, max_width: f32) -> usize {
    widths
        .iter()
        .scan(-gap, |end, width| {
            *end += gap + width;
            Some(*end)
        })
        .take_while(|end| *end <= max_width)
        .count()
}

impl ChartCard {
    /// Paints the line for the bar given (its index among `info`'s, and the bar) at the top of
    /// `area`, the plot under the header. Returns where it ends, or `area`'s top when there is no
    /// room for it.
    pub(super) fn paint_values_line(
        &self,
        painter: &egui::Painter,
        area: Rect,
        style: &CanvasStyle,
        info: &CrosshairBars,
        (index, candle): (usize, &Kline),
        show_volume: bool,
    ) -> f32 {
        if area.height() < LINE_HEIGHT {
            return area.top();
        }
        let behind = bar_colors::under_readouts(style);
        let color = theme::dimmed_on(theme::text_on(behind), behind, VALUE_OPACITY);
        let font = FontId::proportional(TEXT_SIZE);
        let galleys: Vec<_> = self
            .line_items(info, index, candle, show_volume)
            .into_iter()
            .map(|(label, value)| {
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    &format!("{label} "),
                    0.0,
                    egui::TextFormat::simple(font.clone(), style.text_color),
                );
                job.append(&value, 0.0, egui::TextFormat::simple(font.clone(), color));
                painter.layout_job(job)
            })
            .collect();
        let widths: Vec<f32> = galleys.iter().map(|galley| galley.size().x).collect();
        let count = fitting(&widths, ITEM_GAP, area.width() - 2.0 * LEFT);
        if count == 0 {
            return area.top();
        }
        let width = widths[..count].iter().sum::<f32>() + ITEM_GAP * count.saturating_sub(1) as f32;
        let row = Rect::from_min_size(
            Pos2::new(area.left() + LEFT, area.top()),
            Vec2::new(width, LINE_HEIGHT),
        );
        painter.rect_filled(
            row.expand2(Vec2::new(PATCH_PAD, 0.0)),
            4.0,
            style.fill.foot().gamma_multiply(0.5),
        );
        let mut x = row.left();
        for (galley, width) in galleys.into_iter().zip(widths).take(count) {
            let y = row.center().y - galley.size().y / 2.0;
            painter.galley(Pos2::new(x, y), galley, color);
            x += width + ITEM_GAP;
        }
        row.bottom()
    }
}

#[cfg(test)]
mod tests {
    use super::fitting;

    #[test]
    fn the_line_keeps_the_leading_items_that_fit() {
        let widths = [40.0, 40.0, 40.0];
        assert_eq!(fitting(&widths, 8.0, 136.0), 3);
        assert_eq!(fitting(&widths, 8.0, 135.0), 2);
        assert_eq!(fitting(&widths, 8.0, 40.0), 1);
        assert_eq!(fitting(&widths, 8.0, 39.0), 0);
        assert_eq!(fitting(&[], 8.0, 100.0), 0);
    }
}
