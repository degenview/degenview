pub mod catalog;
pub mod profile;

use crate::i18n::{tr, tr_c};
use crate::model::chart::kind::Rgba;
use degenview_market_core::Kline;
use profile::ProfileSettings;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const RSI_PERIOD: usize = 14;
pub const BOLLINGER_PERIOD: usize = 20;
pub const BOLLINGER_MULTIPLIER: f64 = 2.0;
pub const SUPERTREND_PERIOD: usize = 10;
pub const SUPERTREND_MULTIPLIER: f64 = 3.0;
pub const EMA_DEFAULT_PERIOD: usize = 20;
pub const EMA_PERIODS: [usize; 5] = [9, 20, 50, 100, 200];
/// How opaque (out of 255) the volume is where it follows the bars' colours.
pub const VOLUME_FOLLOW_ALPHA: u8 = 89;

/// Which built-in indicators a chart draws.
///
/// RSI is not one of them any more: it is the bundled Pine indicator `rsi`, in a pane of its own
/// like MACD. `show_rsi` and `hide_rsi` are what a layout saved before that holds. They are still
/// written (a build older than the pane decodes a row only when `show_rsi` is there) but nothing
/// sets them: [`IndicatorConfig::take_legacy_rsi`] hands them over when a chart opens.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct IndicatorConfig {
    pub show_volume: bool,
    /// Legacy, see the type's docs.
    pub show_rsi: bool,
    pub show_ema: bool,
    pub ema_period: usize,
    pub show_bollinger: bool,
    pub show_trend_flips: bool,
    #[serde(default)]
    pub hide_volume: bool,
    /// Legacy, see the type's docs.
    #[serde(default)]
    pub hide_rsi: bool,
    #[serde(default)]
    pub hide_ema: bool,
    #[serde(default)]
    pub hide_bollinger: bool,
    #[serde(default)]
    pub hide_trend_flips: bool,
    /// The colour of a rising bar's volume. `None` follows the chart's bullish colour, so
    /// recolouring the bars recolours the volume until one is picked here.
    #[serde(default)]
    pub volume_up: Option<Rgba>,
    /// The colour of a falling bar's volume; see `volume_up`.
    #[serde(default)]
    pub volume_down: Option<Rgba>,
    /// Whether a bar's volume is coloured by its close against the previous close, as
    /// TradingView's "Color based on previous close", instead of against its own open.
    #[serde(default)]
    pub volume_by_previous_close: bool,
    /// The visible range volume profile.
    #[serde(default)]
    pub show_visible_profile: bool,
    #[serde(default)]
    pub hide_visible_profile: bool,
    #[serde(default = "ProfileSettings::visible")]
    pub visible_profile: ProfileSettings,
    /// The session volume profile.
    #[serde(default)]
    pub show_session_profile: bool,
    #[serde(default)]
    pub hide_session_profile: bool,
    #[serde(default = "ProfileSettings::session")]
    pub session_profile: ProfileSettings,
}

impl Default for IndicatorConfig {
    fn default() -> Self {
        Self {
            show_volume: false,
            show_rsi: false,
            show_ema: false,
            ema_period: EMA_DEFAULT_PERIOD,
            show_bollinger: false,
            show_trend_flips: false,
            hide_volume: false,
            hide_rsi: false,
            hide_ema: false,
            hide_bollinger: false,
            hide_trend_flips: false,
            volume_up: None,
            volume_down: None,
            volume_by_previous_close: false,
            show_visible_profile: false,
            hide_visible_profile: false,
            visible_profile: ProfileSettings::visible(),
            show_session_profile: false,
            hide_session_profile: false,
            session_profile: ProfileSettings::session(),
        }
    }
}

impl IndicatorConfig {
    /// Takes the RSI an older layout kept here: `Some(hidden)` when the layout had one (whether its
    /// eye was off), and clears it so it is handed over once.
    pub fn take_legacy_rsi(&mut self) -> Option<bool> {
        let hidden = self.hide_rsi;
        self.hide_rsi = false;
        std::mem::take(&mut self.show_rsi).then_some(hidden)
    }

    /// The flags shown in the settings sheet mean "applied". Rendering additionally
    /// respects the header eye controls, while the chips remain available to restore them.
    pub fn drawn(self) -> Self {
        Self {
            show_volume: self.show_volume && !self.hide_volume,
            show_ema: self.show_ema && !self.hide_ema,
            show_bollinger: self.show_bollinger && !self.hide_bollinger,
            show_trend_flips: self.show_trend_flips && !self.hide_trend_flips,
            show_visible_profile: self.show_visible_profile && !self.hide_visible_profile,
            show_session_profile: self.show_session_profile && !self.hide_session_profile,
            ..self
        }
    }
}

/// One indicator on a chart: a built-in, or a script instance by its id on the chart.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum IndicatorKey {
    BuiltIn(BuiltIn),
    Script(u64),
}

/// One of the chart's built-in indicators. The single list the chart UI and the MCP server
/// both draw from: each can be applied once per chart, and only EMA takes a parameter.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum BuiltIn {
    Volume,
    Ema,
    Bollinger,
    TrendFlips,
    /// Volume by price over the bars in view.
    VisibleProfile,
    /// Volume by price over each trading day.
    SessionProfile,
}

impl BuiltIn {
    pub const ALL: [Self; 6] = [
        Self::Volume,
        Self::Ema,
        Self::Bollinger,
        Self::TrendFlips,
        Self::VisibleProfile,
        Self::SessionProfile,
    ];

    /// The stable identifier (`volume`, `ema`, `bollinger`, `trend_flips`, `visible_profile`,
    /// `session_profile`).
    pub fn id(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Ema => "ema",
            Self::Bollinger => "bollinger",
            Self::TrendFlips => "trend_flips",
            Self::VisibleProfile => "visible_profile",
            Self::SessionProfile => "session_profile",
        }
    }

    /// The name in English, in every language: MCP clients are told it. A screen shows
    /// [`Self::display_title`].
    pub fn menu_title(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Ema => "EMA",
            Self::Bollinger => "Bollinger Bands",
            Self::TrendFlips => "Trend Flips",
            Self::VisibleProfile => "Visible Range Volume Profile",
            Self::SessionProfile => "Session Volume Profile",
        }
    }

    /// [`Self::menu_title`] in the language in use, for a screen.
    pub fn display_title(self) -> &'static str {
        match self {
            Self::Volume => tr!("Volume"),
            Self::Ema => "EMA",
            Self::Bollinger => tr!("Bollinger Bands"),
            Self::TrendFlips => tr!("Trend Flips"),
            Self::VisibleProfile => tr!("Visible Range Volume Profile"),
            Self::SessionProfile => tr!("Session Volume Profile"),
        }
    }

    /// Whether it draws on the price pane (`true`) or under the candles in a band of the price
    /// plot (`false`). None of them has a pane of its own: that is what a Pine indicator is for.
    pub fn is_overlay(self) -> bool {
        match self {
            Self::Volume => false,
            Self::Ema
            | Self::Bollinger
            | Self::TrendFlips
            | Self::VisibleProfile
            | Self::SessionProfile => true,
        }
    }

    /// Volume and the volume profiles have nothing to draw on a line chart (prediction markets,
    /// CoinMarketCap), which carries no volume.
    pub fn supports_line_charts(self) -> bool {
        !matches!(
            self,
            Self::Volume | Self::VisibleProfile | Self::SessionProfile
        )
    }

    pub fn chip_title(self, config: &IndicatorConfig) -> String {
        match self {
            Self::Volume => tr_c!("indicator chip", "Vol").into(),
            Self::Ema => format!("EMA {}", config.ema_period),
            Self::Bollinger => "BB".into(),
            Self::TrendFlips => tr!("Trend Flips").into(),
            Self::VisibleProfile => "VRVP".into(),
            Self::SessionProfile => "SVP".into(),
        }
    }

    /// What a legend row calls the indicator.
    pub fn legend_title(self) -> &'static str {
        match self {
            Self::Volume => tr_c!("indicator chip", "Vol"),
            Self::Ema => "EMA",
            Self::Bollinger => tr!("Bollinger Bands"),
            Self::TrendFlips => tr!("Trend Flips"),
            Self::VisibleProfile => "VRVP",
            Self::SessionProfile => "SVP",
        }
    }

    /// What it is computed with, as a legend row writes it after the name.
    pub fn legend_inputs(self, config: &IndicatorConfig) -> String {
        match self {
            Self::Volume => String::new(),
            Self::Ema => format!("{} close", config.ema_period),
            Self::Bollinger => format!("{BOLLINGER_PERIOD} {BOLLINGER_MULTIPLIER}"),
            Self::TrendFlips => format!("{SUPERTREND_PERIOD} {SUPERTREND_MULTIPLIER}"),
            Self::VisibleProfile => profile_inputs(config.visible_profile),
            Self::SessionProfile => profile_inputs(config.session_profile),
        }
    }

    pub fn applied(self, config: &IndicatorConfig) -> bool {
        match self {
            Self::Volume => config.show_volume,
            Self::Ema => config.show_ema,
            Self::Bollinger => config.show_bollinger,
            Self::TrendFlips => config.show_trend_flips,
            Self::VisibleProfile => config.show_visible_profile,
            Self::SessionProfile => config.show_session_profile,
        }
    }

    pub fn hidden(self, config: &IndicatorConfig) -> bool {
        match self {
            Self::Volume => config.hide_volume,
            Self::Ema => config.hide_ema,
            Self::Bollinger => config.hide_bollinger,
            Self::TrendFlips => config.hide_trend_flips,
            Self::VisibleProfile => config.hide_visible_profile,
            Self::SessionProfile => config.hide_session_profile,
        }
    }

    pub fn set_applied(self, config: &mut IndicatorConfig, applied: bool) {
        match self {
            Self::Volume => config.show_volume = applied,
            Self::Ema => config.show_ema = applied,
            Self::Bollinger => config.show_bollinger = applied,
            Self::TrendFlips => config.show_trend_flips = applied,
            Self::VisibleProfile => config.show_visible_profile = applied,
            Self::SessionProfile => config.show_session_profile = applied,
        }
        if applied {
            self.set_hidden(config, false);
        }
    }

    fn set_hidden(self, config: &mut IndicatorConfig, hidden: bool) {
        match self {
            Self::Volume => config.hide_volume = hidden,
            Self::Ema => config.hide_ema = hidden,
            Self::Bollinger => config.hide_bollinger = hidden,
            Self::TrendFlips => config.hide_trend_flips = hidden,
            Self::VisibleProfile => config.hide_visible_profile = hidden,
            Self::SessionProfile => config.hide_session_profile = hidden,
        }
    }

    pub fn toggle_visible(self, config: &mut IndicatorConfig) {
        self.set_hidden(config, !self.hidden(config));
    }
}

/// A profile's legend inputs: its rows and value area.
fn profile_inputs(settings: ProfileSettings) -> String {
    format!("{} {}", settings.rows, settings.value_area)
}

#[derive(Clone, Debug, Default)]
pub struct BollingerSeries {
    pub upper: Vec<Option<f64>>,
    pub middle: Vec<Option<f64>>,
    pub lower: Vec<Option<f64>>,
}

/// Indicator readings aligned 1:1 with the visible candles. Empty means off.
#[derive(Clone, Debug, Default)]
pub struct IndicatorSeries {
    pub ema: Vec<Option<f64>>,
    pub bollinger: Option<BollingerSeries>,
    /// `Some(true)` bullish flip, `Some(false)` bearish.
    pub trend_flips: Vec<Option<bool>>,
}

impl IndicatorSeries {
    /// The readings of the bars `[start, end)`, from a series over all of them.
    pub fn window(&self, start: usize, end: usize) -> Self {
        let cut = |values: &[Option<f64>]| -> Vec<Option<f64>> {
            values.get(start..end).unwrap_or_default().to_vec()
        };
        Self {
            ema: cut(&self.ema),
            bollinger: self.bollinger.as_ref().map(|bands| BollingerSeries {
                upper: cut(&bands.upper),
                middle: cut(&bands.middle),
                lower: cut(&bands.lower),
            }),
            trend_flips: self
                .trend_flips
                .get(start..end)
                .unwrap_or_default()
                .to_vec(),
        }
    }

    /// Every enabled indicator over the whole `candles` buffer, so period indicators are warm
    /// wherever the chart is scrolled; the painters take their [`window`](Self::window).
    pub fn compute(candles: &[Kline], config: &IndicatorConfig) -> IndicatorSeries {
        let mut series = IndicatorSeries::default();
        if candles.is_empty() {
            return series;
        }
        if config.show_ema {
            series.ema = ema(candles, config.ema_period);
        }
        if config.show_bollinger {
            let (upper, middle, lower) = bollinger(candles, BOLLINGER_PERIOD, BOLLINGER_MULTIPLIER);
            series.bollinger = Some(BollingerSeries {
                upper,
                middle,
                lower,
            });
        }
        if config.show_trend_flips {
            series.trend_flips =
                supertrend_flips(candles, SUPERTREND_PERIOD, SUPERTREND_MULTIPLIER);
        }
        series
    }
}

/// Exponential moving average of closes, seeded with the simple average of the
/// first `period` closes.
pub fn ema(candles: &[Kline], period: usize) -> Vec<Option<f64>> {
    let mut values = vec![None; candles.len()];
    if period == 0 || candles.len() < period {
        return values;
    }
    let mut seed = 0.0;
    for candle in &candles[..period] {
        seed += candle.close;
    }
    seed /= period as f64;
    values[period - 1] = Some(seed);

    let alpha = 2.0 / (period as f64 + 1.0);
    let mut previous = seed;
    for i in period..candles.len() {
        previous = candles[i].close * alpha + previous * (1.0 - alpha);
        values[i] = Some(previous);
    }
    values
}

/// Relative Strength Index with Wilder's smoothing (α = 1/period), as the RSI pane draws it.
pub fn rsi(candles: &[Kline], period: usize) -> Vec<Option<f64>> {
    let mut values = vec![None; candles.len()];
    if period == 0 || candles.len() <= period {
        return values;
    }
    let mut average_gain = 0.0;
    let mut average_loss = 0.0;
    for i in 1..=period {
        let change = candles[i].close - candles[i - 1].close;
        if change >= 0.0 {
            average_gain += change;
        } else {
            average_loss -= change;
        }
    }
    average_gain /= period as f64;
    average_loss /= period as f64;
    values[period] = Some(rsi_from(average_gain, average_loss));

    if candles.len() <= period + 1 {
        return values;
    }
    let weight = (period - 1) as f64;
    for i in (period + 1)..candles.len() {
        let change = candles[i].close - candles[i - 1].close;
        average_gain = (average_gain * weight + change.max(0.0)) / period as f64;
        average_loss = (average_loss * weight + (-change).max(0.0)) / period as f64;
        values[i] = Some(rsi_from(average_gain, average_loss));
    }
    values
}

/// The reading for average `gain` and `loss`. No losses is 100, flat market included: that is the
/// definition of Pine's `ta.rsi` (TradingView's), which draws the RSI pane, and the readings are
/// kept equal to the pane.
fn rsi_from(gain: f64, loss: f64) -> f64 {
    if loss > 0.0 {
        100.0 - 100.0 / (1.0 + gain / loss)
    } else {
        100.0
    }
}

/// A series of optional readings, aligned with the candles.
type OptionSeries = Vec<Option<f64>>;

/// Bollinger bands: an SMA with `multiplier` population standard deviations either
/// side. Population rather than sample deviation (divide by N). The variance is a
/// two-pass sum of squared deviations, which stays accurate at BTC's magnitude
/// where `E[x²] − E[x]²` cancels to noise.
pub fn bollinger(
    candles: &[Kline],
    period: usize,
    multiplier: f64,
) -> (OptionSeries, OptionSeries, OptionSeries) {
    let blank = vec![None; candles.len()];
    let mut upper = blank.clone();
    let mut middle = blank.clone();
    let mut lower = blank;
    if period < 2 || candles.len() < period {
        return (upper, middle, lower);
    }
    let window = period as f64;
    for i in (period - 1)..candles.len() {
        let start = i + 1 - period;
        let mut sum = 0.0;
        for candle in &candles[start..=i] {
            sum += candle.close;
        }
        let mean = sum / window;
        let mut squared_deviation = 0.0;
        for candle in &candles[start..=i] {
            let d = candle.close - mean;
            squared_deviation += d * d;
        }
        let deviation = (squared_deviation / window).sqrt() * multiplier;
        middle[i] = Some(mean);
        upper[i] = Some(mean + deviation);
        lower[i] = Some(mean - deviation);
    }
    (upper, middle, lower)
}

/// Supertrend regime changes using a Wilder-smoothed ATR. The final candle's signal
/// is suppressed (its values can still change).
pub fn supertrend_flips(candles: &[Kline], period: usize, multiplier: f64) -> Vec<Option<bool>> {
    let mut flips = vec![None; candles.len()];
    if period == 0 || multiplier <= 0.0 || candles.len() < period {
        return flips;
    }
    let mut true_ranges = vec![0.0; candles.len()];
    for i in 0..candles.len() {
        let candle = &candles[i];
        let high_low = candle.high - candle.low;
        true_ranges[i] = if i == 0 {
            high_low
        } else {
            let previous_close = candles[i - 1].close;
            high_low
                .max((candle.high - previous_close).abs())
                .max((candle.low - previous_close).abs())
        };
    }

    let seed_index = period - 1;
    let mut atr = true_ranges[0..=seed_index].iter().sum::<f64>() / period as f64;
    let seed_midpoint = (candles[seed_index].high + candles[seed_index].low) / 2.0;
    let mut upper_band = seed_midpoint + multiplier * atr;
    let mut lower_band = seed_midpoint - multiplier * atr;
    let mut is_bullish = false;
    let mut was_upper_band = true;

    if candles.len() <= period {
        return flips;
    }
    for i in period..candles.len() {
        atr = (atr * (period - 1) as f64 + true_ranges[i]) / period as f64;
        let candle = &candles[i];
        let midpoint = (candle.high + candle.low) / 2.0;
        let basic_upper = midpoint + multiplier * atr;
        let basic_lower = midpoint - multiplier * atr;
        let previous_close = candles[i - 1].close;
        if basic_upper < upper_band || previous_close > upper_band {
            upper_band = basic_upper;
        }
        if basic_lower > lower_band || previous_close < lower_band {
            lower_band = basic_lower;
        }
        let previous_direction = is_bullish;
        is_bullish = if was_upper_band {
            candle.close > upper_band
        } else {
            candle.close >= lower_band
        };
        was_upper_band = !is_bullish;
        if is_bullish != previous_direction {
            flips[i] = Some(is_bullish);
        }
    }
    let last = flips.len() - 1;
    flips[last] = None;
    flips
}

/// A chart's built-in series, kept from one frame to the next: computing them walks every bar,
/// several times over, and most frames draw bars that have not changed.
#[derive(Debug, Default)]
pub struct IndicatorCache {
    /// What `series` was computed from.
    bars: Vec<Kline>,
    config: IndicatorConfig,
    series: Option<Arc<IndicatorSeries>>,
}

impl IndicatorCache {
    /// [`IndicatorSeries::compute`] of `candles` under `config`, computed again only when either
    /// differs from last time. The bars are compared one by one, which costs far less than the
    /// indicators and cannot miss a change anywhere in them.
    pub fn series(&mut self, candles: &[Kline], config: &IndicatorConfig) -> Arc<IndicatorSeries> {
        // Nothing to compute, so nothing worth keeping a copy of the bars for.
        if !(config.show_ema || config.show_bollinger || config.show_trend_flips) {
            *self = Self::default();
            return Arc::default();
        }
        if let Some(series) = &self.series
            && self.config == *config
            && self.bars == candles
        {
            return Arc::clone(series);
        }
        self.bars.clear();
        self.bars.extend_from_slice(candles);
        self.config = *config;
        let series = Arc::new(IndicatorSeries::compute(candles, config));
        self.series = Some(Arc::clone(&series));
        series
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn volume_colours_follow_the_candles_until_set_and_a_saved_config_without_them_opens() {
        let config = IndicatorConfig::default();
        assert_eq!((config.volume_up, config.volume_down), (None, None));
        assert!(!config.volume_by_previous_close);
        let mut row = serde_json::to_value(config).unwrap();
        let object = row.as_object_mut().unwrap();
        for key in [
            "volume_up",
            "volume_down",
            "volume_by_previous_close",
            "show_visible_profile",
            "hide_visible_profile",
            "visible_profile",
            "show_session_profile",
            "hide_session_profile",
            "session_profile",
        ] {
            object.remove(key);
        }
        let restored: IndicatorConfig = serde_json::from_value(row).unwrap();
        assert_eq!(restored, config);
        let chosen = IndicatorConfig {
            volume_up: Some([1, 2, 3, 255]),
            volume_by_previous_close: true,
            ..IndicatorConfig::default()
        };
        let back: IndicatorConfig =
            serde_json::from_value(serde_json::to_value(chosen).unwrap()).unwrap();
        assert_eq!(back, chosen);
    }

    #[test]
    fn built_in_ids_are_stable_and_describe_placement() {
        let ids: Vec<_> = BuiltIn::ALL.iter().map(|kind| kind.id()).collect();
        assert_eq!(
            ids,
            [
                "volume",
                "ema",
                "bollinger",
                "trend_flips",
                "visible_profile",
                "session_profile"
            ]
        );
        assert!(BuiltIn::Ema.is_overlay() && BuiltIn::Bollinger.is_overlay());
        assert!(!BuiltIn::Volume.is_overlay());
        assert!(!BuiltIn::Volume.supports_line_charts());
    }

    use super::*;

    fn candle(close: f64, high: f64, low: f64) -> Kline {
        Kline {
            open_time: 0,
            close_time: 0,
            open: close,
            high,
            low,
            close,
            volume: 0.0,
        }
    }

    #[test]
    fn ema_seeds_with_simple_average() {
        let candles: Vec<Kline> = (1..=5)
            .map(|i| candle(i as f64, i as f64, i as f64))
            .collect();
        let values = ema(&candles, 3);
        assert_eq!(values[0], None);
        assert_eq!(values[1], None);
        assert_eq!(values[2], Some(2.0)); // seed = (1+2+3)/3
        assert!(values[4].is_some());
    }

    #[test]
    fn the_old_rsi_flag_is_handed_over_once() {
        let mut config = IndicatorConfig {
            show_rsi: true,
            hide_rsi: true,
            show_ema: true,
            ..IndicatorConfig::default()
        };
        assert_eq!(config.take_legacy_rsi(), Some(true));
        assert_eq!(config.take_legacy_rsi(), None);
        assert!(config.show_ema, "the others are left alone");
        assert!(!config.show_rsi && !config.hide_rsi);
        assert_eq!(IndicatorConfig::default().take_legacy_rsi(), None);
    }

    #[test]
    fn rsi_pins_to_100_on_all_gains() {
        let candles: Vec<Kline> = (0..20)
            .map(|i| candle(i as f64 + 10.0, i as f64 + 10.0, i as f64 + 10.0))
            .collect();
        let values = rsi(&candles, 14);
        assert_eq!(values[14], Some(100.0));
    }

    #[test]
    fn rsi_of_a_market_that_does_not_move_is_100_like_the_pane() {
        let candles: Vec<Kline> = (0..20).map(|_| candle(50.0, 50.0, 50.0)).collect();
        let values = rsi(&candles, 14);
        assert_eq!(values[13], None);
        assert_eq!(values[14], Some(100.0));
        assert_eq!(values[19], Some(100.0));
    }

    #[test]
    fn bollinger_upper_above_middle_above_lower() {
        let candles: Vec<Kline> = (0..30)
            .map(|i| {
                let v = (i % 10) as f64;
                candle(v, v + 0.5, v - 0.5)
            })
            .collect();
        let (upper, middle, lower) = bollinger(&candles, 20, 2.0);
        let i = 29;
        let (u, m, l) = (upper[i].unwrap(), middle[i].unwrap(), lower[i].unwrap());
        assert!(u >= m && m >= l);
    }

    /// Prints what the indicators cost per frame (they are recomputed over every candle each frame).
    /// Run with `cargo test --release --lib indicator_frame_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn indicator_frame_cost_report() {
        let config = IndicatorConfig {
            show_volume: true,
            show_ema: true,
            show_bollinger: true,
            show_trend_flips: true,
            ..IndicatorConfig::default()
        };
        for count in [500, 10_000, 100_000] {
            let candles: Vec<Kline> = (0..count)
                .map(|index| {
                    let close = 100.0 + (index as f64 * 0.01).sin() * 20.0;
                    Kline {
                        open_time: index as i64 * 3_600_000,
                        close_time: (index as i64 + 1) * 3_600_000 - 1,
                        open: close,
                        high: close + 1.0,
                        low: close - 1.0,
                        close,
                        volume: 1.0,
                    }
                })
                .collect();
            let started = std::time::Instant::now();
            let runs = 20;
            for _ in 0..runs {
                let series = IndicatorSeries::compute(&candles, &config);
                std::hint::black_box(series.window(count - 120, count));
            }
            println!(
                "{count:>7} candles: {:?} per frame",
                started.elapsed() / runs
            );
        }
    }

    #[test]
    fn the_cache_computes_again_only_for_other_bars_or_settings() {
        let mut candles: Vec<Kline> = (0..50)
            .map(|index| Kline {
                open_time: index * 60_000,
                close_time: (index + 1) * 60_000 - 1,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0 + index as f64,
                volume: 1.0,
            })
            .collect();
        let mut config = IndicatorConfig {
            show_ema: true,
            ema_period: 9,
            ..IndicatorConfig::default()
        };
        let mut cache = IndicatorCache::default();
        let first = cache.series(&candles, &config);
        assert!(
            Arc::ptr_eq(&first, &cache.series(&candles, &config)),
            "an unchanged frame computes nothing"
        );

        // The forming candle moves in place: same count, same times.
        candles.last_mut().expect("bars").close += 5.0;
        let ticked = cache.series(&candles, &config);
        assert!(!Arc::ptr_eq(&first, &ticked));
        assert_ne!(ticked.ema.last(), first.ema.last());

        // A bar further back is corrected, then the newest ones are cut, as by a replay.
        candles[3].close += 1.0;
        let corrected = cache.series(&candles, &config);
        assert!(!Arc::ptr_eq(&ticked, &corrected));
        assert_eq!(cache.series(&candles[..40], &config).ema.len(), 40);

        config.ema_period = 20;
        let slower = cache.series(&candles, &config);
        assert_ne!(slower.ema.last(), corrected.ema.last());

        // With nothing drawn nothing is kept.
        config.show_ema = false;
        assert!(cache.series(&candles, &config).ema.is_empty());
        assert!(cache.bars.is_empty());
    }
}
