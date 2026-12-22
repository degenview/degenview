//! The up and down colours of what a frame draws, for everything painted beside its bars: volume,
//! the last-price tag, trend flips and the crosshair's readouts.
//!
//! They belong to the chart type of the frame being painted, which the caller says: the card keeps
//! none from an earlier frame, since a snapshot may be of a chart that was never on screen.

use super::*;
use crate::model::editor_theme::{Rgba, contrast::contrast_ratio};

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

    /// Whether `bar` has the rising colour, by the reference the type colours from (the previous
    /// close, or the open): the same call the candle itself is painted by.
    pub fn is_rising(self, bar: &Kline, previous_close: Option<f64>) -> bool {
        chart::look::is_rising(bar, previous_close, self.by_previous_close)
    }
}

/// The least a colour must stand out from what is behind it to be seen, as a WCAG contrast ratio
/// (1 is the same colour).
const MIN_CONTRAST: f32 = 1.5;

pub(super) fn is_seen(color: Color32, behind: Color32) -> bool {
    let rgba = |color: Color32| {
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        Rgba::new(r, g, b, a)
    };
    contrast_ratio(rgba(color), rgba(behind)) >= MIN_CONTRAST
}

impl ChartCard {
    /// The colour of a rising or falling bar for what is drawn in it alone, a line or a text on
    /// `behind`. A body in the background's own colour is still seen as a candle by its border or
    /// wick, so then it is that colour, and where neither stands out `text`.
    pub(super) fn readable_bar_color(
        &self,
        chart_type: ChartType,
        rising: bool,
        behind: Color32,
        text: Color32,
    ) -> Color32 {
        let mut style = self.appearance.style;
        style.chart_type = chart_type;
        // A hollow candle keeps its outline with borders switched off.
        let outlined = chart_type == ChartType::HollowCandles;
        let outline = style.candle_settings().map_or([None, None], |candle| {
            let (border, wick) = if rising {
                (candle.up_border, candle.up_wick)
            } else {
                (candle.down_border, candle.down_wick)
            };
            [
                border.filter(|_| candle.border || outlined),
                wick.filter(|_| candle.wick),
            ]
        });
        std::iter::once(self.bar_colors(chart_type).side(rising))
            .chain(outline.into_iter().flatten().map(series::color))
            .chain([text])
            .find(|color| is_seen(*color, behind))
            .unwrap_or_else(|| theme::text_on(behind))
    }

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
