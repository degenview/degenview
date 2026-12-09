use crate::model::{
    ChartCanvas, ChartStyle, DateFormat, MomentFormat, PriceFormat, SmallPrices, TimeFormat,
};
use serde::{Deserialize, Serialize};

/// Per-chart colors, price-axis precision, chart type and canvas. The default colours are
/// TradingView's candles (`#089981`, `#F23645`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ChartAppearance {
    pub bullish: [u8; 3],
    pub bearish: [u8; 3],
    /// None chooses precision from the price magnitude; Some(0..=12) fixes the axis precision.
    pub axis_decimals: Option<u8>,
    /// How a price under 0.001 reads: its zeros counted (`0.0₅278`) or written out.
    pub axis_small_prices: SmallPrices,
    /// How a date is written on the crosshair and the time tags. The marks along the axis stay
    /// short.
    pub date_format: DateFormat,
    /// Whether the short weekday goes before that date; old rows keep it, as TradingView does.
    pub date_weekday: bool,
    /// How the time of day is written on the crosshair, the time tags and the time axis.
    pub time_format: TimeFormat,
    /// How the bars are drawn, and each chart type's own settings; old rows read as candles.
    pub style: ChartStyle,
    /// The chart's background, grid, crosshair, watermark, scales, buttons and margins; old rows
    /// read as the default canvas.
    pub canvas: ChartCanvas,
}

impl Default for ChartAppearance {
    fn default() -> Self {
        Self {
            bullish: [8, 153, 129],
            bearish: [242, 54, 69],
            axis_decimals: None,
            axis_small_prices: SmallPrices::default(),
            date_format: DateFormat::default(),
            date_weekday: true,
            time_format: TimeFormat::default(),
            style: ChartStyle::default(),
            canvas: ChartCanvas::default(),
        }
    }
}

impl ChartAppearance {
    /// How this chart prints a price on its axis, crosshair, readouts and drawings.
    pub fn price_format(&self) -> PriceFormat {
        PriceFormat {
            decimals: self.axis_decimals,
            small: self.axis_small_prices,
            // The market's, not the chart's: the card sets it where it knows the market.
            in_units: false,
        }
    }

    /// How this chart writes a date and a time on its crosshair, time tags and time axis.
    pub fn moment_format(&self) -> MomentFormat {
        MomentFormat {
            date: self.date_format,
            weekday: self.date_weekday,
            time: self.time_format,
        }
    }
}
