//! The up and down colours of what a frame draws, for everything painted beside its bars: volume,
//! the last-price tag, trend flips and the crosshair's readouts.
//!
//! They belong to the chart type of the frame being painted, which the caller says: the card keeps
//! none from an earlier frame, since a snapshot may be of a chart that was never on screen.

use super::*;

/// The colours one chart type gives its bars: the type's own where it has them, else the saved
/// bullish/bearish palette, so recolouring the bars recolours what is drawn beside them.
#[derive(Clone, Copy, Debug)]
pub(super) struct BarColors {
    pub up: Color32,
    pub down: Color32,
    by_previous_close: bool,
}

impl BarColors {
    pub fn side(self, rising: bool) -> Color32 {
        if rising { self.up } else { self.down }
    }

    /// The colour of a line chart's stroke from `previous` to `value`.
    pub fn segment(self, previous: f64, value: f64) -> Color32 {
        self.side(value >= previous)
    }

    /// The colour of `bar` by the reference the type colours from (the previous close, or the
    /// open), the same call the candle itself is painted by.
    pub fn of(self, bar: &Kline, previous_close: Option<f64>) -> Color32 {
        self.side(chart::look::is_rising(
            bar,
            previous_close,
            self.by_previous_close,
        ))
    }
}

impl ChartCard {
    /// The colours of a frame that draws this chart as `chart_type`.
    pub(super) fn bar_colors(&self, chart_type: ChartType) -> BarColors {
        let mut style = self.appearance.style;
        style.chart_type = chart_type;
        let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        let (bullish, bearish) = theme::candle_colors(&self.appearance);
        let (up, down) = style.up_down((opaque(bullish), opaque(bearish)));
        BarColors {
            up: series::color(up),
            down: series::color(down),
            by_previous_close: style.colors_by_previous_close(),
        }
    }
}
