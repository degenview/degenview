use degenview_chart_core::grid::ColumnSizes;
use degenview_market_core::{DataSource, Timeframe};
use serde::{Deserialize, Serialize};

/// The per-chart configuration that participates in a layout fingerprint.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ChartConfig {
    pub id: u64,
    pub symbol: String,
    pub source: DataSource,
    /// The chart's own timeframe while the layout's are unlinked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeframe: Option<Timeframe>,
    #[serde(default)]
    pub scale_mode: crate::model::chart::price_scale::PriceScaleMode,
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
}

/// The part of a workspace a saved layout owns, reduced to what decides
/// "has this changed?". Zoom, focus, and watchlist edits are excluded.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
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
                    id: 1,
                    symbol: "BTCUSDT".into(),
                    source: DataSource::Binance,
                    timeframe: None,
                    scale_mode: Default::default(),
                    appearance: crate::model::ChartAppearance::default(),
                    card: None,
                    overlays: Default::default(),
                },
                ChartConfig {
                    id: 2,
                    symbol: "ETHUSDT".into(),
                    source: DataSource::Binance,
                    timeframe: None,
                    scale_mode: crate::model::chart::price_scale::PriceScaleMode::Logarithmic,
                    appearance: crate::model::ChartAppearance::default(),
                    card: None,
                    overlays: Default::default(),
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
                id: 1,
                symbol: "BTCUSDT".into(),
                source: DataSource::Binance,
                timeframe: None,
                scale_mode: Default::default(),
                appearance: crate::model::ChartAppearance::default(),
                card: None,
                overlays: Default::default(),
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
}
