//! The up and down colours of what a frame draws, for everything painted beside its bars: volume,
//! the last-price tag, trend flips and the crosshair's readouts.
//!
//! They belong to the chart type of the frame being painted, which the caller says: the card keeps
//! none from an earlier frame, since a snapshot may be of a chart that was never on screen.

use super::*;
use crate::model::app_theme::MIN_TEXT_CONTRAST;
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

/// Whether `color` stands out enough from `behind` to be seen at all.
pub(super) fn is_seen(color: Color32, behind: Color32) -> bool {
    let rgba = |color: Color32| {
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        Rgba::new(r, g, b, a)
    };
    contrast_ratio(rgba(color), rgba(behind)) >= MIN_TEXT_CONTRAST
}

/// What a readout at the top of the plot is written on (the values line, the legend's rows): the
/// top of the backdrop under their half-clear patch of its foot.
pub(super) fn under_readouts(style: &CanvasStyle) -> Color32 {
    theme::chart_surface()
        .blend(style.fill.head())
        .blend(style.fill.foot().gamma_multiply(0.5))
}

impl ChartCard {
    /// The colours of a frame that draws this chart as `chart_type`, for what is drawn in them
    /// alone (a line, a text, a volume bar) on `behind`. A body in the background's own colour is
    /// still seen as a candle by its border or wick, so then it is that colour, and where neither
    /// stands out `text`.
    pub(super) fn bar_colors(
        &self,
        chart_type: ChartType,
        behind: Color32,
        text: Color32,
    ) -> BarColors {
        let mut style = self.appearance.style;
        style.chart_type = chart_type;
        let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        let (bullish, bearish) = theme::candle_colors(&self.appearance);
        let (up, down) = style.up_down((opaque(bullish), opaque(bearish)));
        let candle = style.candle_settings();
        // A hollow candle keeps its outline with borders switched off.
        let hollow = chart_type == ChartType::HollowCandles;
        let outline = |rising: bool| {
            candle.map_or([None, None], |candle| {
                let (border, wick) = if rising {
                    (candle.up_border, candle.up_wick)
                } else {
                    (candle.down_border, candle.down_wick)
                };
                [
                    border.filter(|_| candle.border || hollow),
                    wick.filter(|_| candle.wick),
                ]
            })
        };
        let seen = |body, rising| {
            std::iter::once(body)
                .chain(outline(rising).into_iter().flatten())
                .map(series::color)
                .chain([text])
                .find(|color| is_seen(*color, behind))
                .unwrap_or_else(|| theme::text_on(behind))
        };
        BarColors {
            up: seen(up, true),
            down: seen(down, false),
            by_previous_close: style.colors_by_previous_close(),
        }
    }
}
