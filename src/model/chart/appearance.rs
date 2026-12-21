use crate::model::{ChartCanvas, ChartStyle, PriceFormat, SmallPrices};
use serde::{Deserialize, Serialize};

/// The candle colours a chart had before themes gave them: TradingView's (`#089981`, `#F23645`).
/// An older build writes them on every chart, and reads them for a chart that names none.
pub const FACTORY_BULLISH: [u8; 3] = [8, 153, 129];
pub const FACTORY_BEARISH: [u8; 3] = [242, 54, 69];

/// Per-chart colors, price-axis precision, chart type and canvas.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct ChartAppearance {
    /// The rising colour picked for this chart; `None` takes the app theme's.
    pub bullish: Option<[u8; 3]>,
    /// The falling colour picked for this chart; `None` takes the app theme's.
    pub bearish: Option<[u8; 3]>,
    /// None chooses precision from the price magnitude; Some(0..=12) fixes the axis precision.
    pub axis_decimals: Option<u8>,
    /// How a price under 0.001 reads: its zeros counted (`0.0₅278`) or written out.
    pub axis_small_prices: SmallPrices,
    /// How the bars are drawn, and each chart type's own settings; old rows read as candles.
    pub style: ChartStyle,
    /// The chart's background, grid, crosshair, watermark, scales, buttons and margins; old rows
    /// read as the default canvas.
    pub canvas: ChartCanvas,
}

/// [`ChartAppearance`] as it is saved.
///
/// Every build before themes wrote both candle colours, so the factory colour alone says nothing:
/// it reads as "the theme's". `keepFactory` marks the one case where it was asked for (a preset
/// that fixes the colours).
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Stored {
    #[serde(skip_serializing_if = "Option::is_none")]
    bullish: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bearish: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    keep_factory: bool,
    axis_decimals: Option<u8>,
    axis_small_prices: SmallPrices,
    style: ChartStyle,
    canvas: ChartCanvas,
}

impl From<Stored> for ChartAppearance {
    fn from(stored: Stored) -> Self {
        let picked = |color: Option<[u8; 3]>, factory| {
            color.filter(|color| stored.keep_factory || *color != factory)
        };
        Self {
            bullish: picked(stored.bullish, FACTORY_BULLISH),
            bearish: picked(stored.bearish, FACTORY_BEARISH),
            axis_decimals: stored.axis_decimals,
            axis_small_prices: stored.axis_small_prices,
            style: stored.style,
            canvas: stored.canvas,
        }
    }
}

impl From<ChartAppearance> for Stored {
    fn from(appearance: ChartAppearance) -> Self {
        Self {
            bullish: appearance.bullish,
            bearish: appearance.bearish,
            keep_factory: appearance.bullish == Some(FACTORY_BULLISH)
                || appearance.bearish == Some(FACTORY_BEARISH),
            axis_decimals: appearance.axis_decimals,
            axis_small_prices: appearance.axis_small_prices,
            style: appearance.style,
            canvas: appearance.canvas,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(json: &str) -> ChartAppearance {
        serde_json::from_str(json).expect("an appearance")
    }

    #[test]
    fn factory_candles_from_an_older_build_take_the_themes() {
        let old = read(r#"{"bullish":[8,153,129],"bearish":[1,2,3]}"#);
        assert_eq!((old.bullish, old.bearish), (None, Some([1, 2, 3])));
    }

    #[test]
    fn picked_candles_survive_saving_even_at_the_factory_colour() {
        for appearance in [
            ChartAppearance::default(),
            ChartAppearance {
                bullish: Some(FACTORY_BULLISH),
                bearish: Some(FACTORY_BEARISH),
                ..ChartAppearance::default()
            },
            ChartAppearance {
                bullish: Some([1, 2, 3]),
                ..ChartAppearance::default()
            },
        ] {
            let text = serde_json::to_string(&appearance).expect("saved");
            assert_eq!(read(&text), appearance, "{text}");
        }
    }

    #[test]
    fn a_chart_that_picks_no_candles_names_none() {
        let text = serde_json::to_value(ChartAppearance::default()).expect("saved");
        assert!(text.get("bullish").is_none() && text.get("bearish").is_none());
    }
}
