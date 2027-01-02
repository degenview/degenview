use crate::model::indicators::IndicatorConfig;
use crate::model::pine::instance::PineInstance;
use degenview_chart_core::grid::ColumnSizes;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Timeframe};
use serde::{Deserialize, Serialize};

/// `true` when `value` is `true`: used to serialize `price_autoscale` only when turned off.
fn is_true(value: &bool) -> bool {
    *value
}

/// The default for `price_autoscale`: autoscale is on.
fn default_true() -> bool {
    true
}

/// The per-chart configuration that participates in a layout fingerprint.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ChartConfig {
    pub id: u64,
    pub symbol: String,
    pub source: DataSource,
    /// The chart's own timeframe while the layout's are unlinked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeframe: Option<Timeframe>,
    #[serde(default)]
    pub scale_mode: crate::model::chart::price_scale::PriceScaleMode,
    /// Whether the price scale grows downward: a change is a change to the layout.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scale_inverted: bool,
    /// Whether the price axis automatically fits the data to the screen (TradingView's "Auto").
    /// Defaults to `true`; written only when turned off, so an old row without the key opens
    /// autoscale on. A change is a change to the layout.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub price_autoscale: bool,
    /// The hours the chart shows: a change is a change to the layout.
    #[serde(default, skip_serializing_if = "SessionMode::is_regular")]
    pub session: SessionMode,
    #[serde(default)]
    pub appearance: crate::model::ChartAppearance,
    /// Set for a portfolio card; its kind, scope and range are part of the layout.
    #[serde(default)]
    pub card: Option<crate::model::portfolio::card::PortfolioCard>,
    /// The compared markets and how they look: a change is a change to the layout.
    #[serde(
        default,
        skip_serializing_if = "crate::model::overlay::OverlayList::is_empty"
    )]
    pub overlays: crate::model::overlay::OverlayList,
    /// The indicators and scripts on the chart. Every fingerprint a tab takes has them; `None`
    /// only in a base the session stored with a build that did not compare them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studies: Option<ChartStudies>,
}

/// The built-in indicators and Pine scripts on a chart, as a layout's fingerprint compares them.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ChartStudies {
    /// The built-in indicators and which of them are hidden.
    pub indicators: IndicatorConfig,
    /// The scripts in their draw order, without their pane layouts
    /// ([`PineInstance::without_pane_layout`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<PineInstance>,
}

/// The text and name of a saved or bundled script are the library's or the app's, not the layout's:
/// a chart takes them when the script is saved and when it is loaded, and neither is a change to
/// the layout.
impl PartialEq for ChartStudies {
    fn eq(&self, other: &Self) -> bool {
        let same = |a: &PineInstance, b: &PineInstance| {
            // Only a script put on the chart without being saved owns its text.
            if a.script_id.is_none() {
                return a == b;
            }
            let mut a = a.clone();
            a.source = b.source.clone();
            a.name.clone_from(&b.name);
            a == *b
        };
        self.indicators == other.indicators
            && self.scripts.len() == other.scripts.len()
            && self
                .scripts
                .iter()
                .zip(&other.scripts)
                .all(|(a, b)| same(a, b))
    }
}

impl ChartStudies {
    pub fn new(indicators: IndicatorConfig, scripts: &[PineInstance]) -> Self {
        Self {
            indicators,
            scripts: scripts
                .iter()
                .map(PineInstance::without_pane_layout)
                .collect(),
        }
    }
}

/// The part of a workspace a saved layout owns, reduced to what decides
/// "has this changed?". Zoom, pane heights and folding, focus, and watchlist edits are excluded;
/// drawings are compared apart, chart by chart.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct LayoutSnapshot {
    pub timeframe: Timeframe,
    pub configs: Vec<ChartConfig>,
    pub columns: Vec<Vec<u64>>,
    /// The widths and heights the user dragged; empty for an even grid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<ColumnSizes>,
    /// Linking is part of the layout: changing it is a change to be saved.
    #[serde(default)]
    pub sync: crate::model::ChartSyncSettings,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_snapshot_round_trips() {
        let snapshot = LayoutSnapshot {
            timeframe: Timeframe::HOUR_1,
            configs: vec![
                ChartConfig {
                    session: Default::default(),
                    id: 1,
                    symbol: "BTCUSDT".into(),
                    source: DataSource::Binance,
                    timeframe: None,
                    scale_mode: Default::default(),
                    scale_inverted: false,
                    price_autoscale: true,
                    appearance: crate::model::ChartAppearance::default(),
                    card: None,
                    overlays: Default::default(),
                    studies: None,
                },
                ChartConfig {
                    session: Default::default(),
                    id: 2,
                    symbol: "ETHUSDT".into(),
                    source: DataSource::Binance,
                    timeframe: None,
                    scale_mode: crate::model::chart::price_scale::PriceScaleMode::Logarithmic,
                    scale_inverted: false,
                    price_autoscale: true,
                    appearance: crate::model::ChartAppearance::default(),
                    card: None,
                    overlays: Default::default(),
                    studies: None,
                },
            ],
            columns: vec![vec![1], vec![2]],
            sizes: Vec::new(),
            sync: crate::model::ChartSyncSettings {
                timeframe: true,
                relinked: false,
                horizontal_position: true,
                horizontal_zoom: true,
                symbol: false,
            },
        };
        let encoded = serde_json::to_string(&snapshot).expect("serialize");
        let decoded: LayoutSnapshot = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, snapshot);
    }

    #[test]
    fn a_chart_type_change_is_a_layout_change_and_a_restyle_is_too() {
        let base = LayoutSnapshot {
            timeframe: Timeframe::HOUR_1,
            configs: vec![ChartConfig {
                session: Default::default(),
                id: 1,
                symbol: "BTCUSDT".into(),
                source: DataSource::Binance,
                timeframe: None,
                scale_mode: Default::default(),
                scale_inverted: false,
                price_autoscale: true,
                appearance: crate::model::ChartAppearance::default(),
                card: None,
                overlays: Default::default(),
                studies: None,
            }],
            columns: vec![vec![1]],
            sizes: Vec::new(),
            sync: Default::default(),
        };
        let mut other = base.clone();
        assert_eq!(base, other);
        let mut linked = base.clone();
        linked.sync.horizontal_zoom = false;
        assert_ne!(base, linked, "unlinking charts is a change to the layout");
        other.configs[0].appearance.style.chart_type = crate::model::ChartType::HeikinAshi;
        assert_ne!(
            base, other,
            "the chart type is part of the layout's fingerprint"
        );
        let encoded = serde_json::to_string(&other).unwrap();
        assert_eq!(
            serde_json::from_str::<LayoutSnapshot>(&encoded).unwrap(),
            other
        );
    }

    #[test]
    fn price_autoscale_is_part_of_the_layout_fingerprint_and_round_trips() {
        let base = LayoutSnapshot {
            timeframe: Timeframe::HOUR_1,
            configs: vec![ChartConfig {
                session: Default::default(),
                id: 1,
                symbol: "BTCUSDT".into(),
                source: DataSource::Binance,
                timeframe: None,
                scale_mode: Default::default(),
                scale_inverted: false,
                price_autoscale: true,
                appearance: crate::model::ChartAppearance::default(),
                card: None,
                overlays: Default::default(),
                studies: None,
            }],
            columns: vec![vec![1]],
            sizes: Vec::new(),
            sync: Default::default(),
        };
        let mut other = base.clone();
        assert_eq!(base, other);
        other.configs[0].price_autoscale = false;
        assert_ne!(
            base, other,
            "turning autoscale off is a change to the layout"
        );
        let encoded = serde_json::to_string(&other).unwrap();
        assert!(
            encoded.contains("price_autoscale"),
            "autoscale off writes the key"
        );
        let decoded: LayoutSnapshot = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, other);
    }
}
