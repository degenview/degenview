use degenview_market_core::{DataSource, Timeframe};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// One ordered column in the chart grid. Chart membership is keyed by the
/// stable chart id, not by a symbol.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ChartColumn {
    pub id: u64,
    pub chart_ids: Vec<u64>,
}

impl ChartColumn {
    pub fn new(id: u64, chart_ids: Vec<u64>) -> Self {
        Self { id, chart_ids }
    }

    /// Resolve persisted columns against the charts that actually exist. With no
    /// columns yet, lay the charts out as a two-column row-major grid. Stale
    /// membership is repaired without dropping charts. `next_id` mints ids for
    /// any columns created here.
    pub fn resolved(
        persisted: Option<&[ChartColumn]>,
        chart_ids: &[u64],
        next_id: &mut u64,
    ) -> Vec<ChartColumn> {
        if chart_ids.is_empty() {
            return Vec::new();
        }

        let Some(persisted) = persisted.filter(|columns| !columns.is_empty()) else {
            let count = chart_ids.len().min(2);
            let mut columns = (0..count)
                .map(|_| {
                    let id = *next_id;
                    *next_id += 1;
                    ChartColumn::new(id, Vec::new())
                })
                .collect::<Vec<_>>();
            for (index, chart_id) in chart_ids.iter().enumerate() {
                columns[index % count].chart_ids.push(*chart_id);
            }
            return columns;
        };

        let valid: HashSet<u64> = chart_ids.iter().copied().collect();
        let mut seen: HashSet<u64> = HashSet::new();
        let mut columns: Vec<ChartColumn> = persisted
            .iter()
            .filter_map(|column| {
                let mut repaired = column.clone();
                repaired
                    .chart_ids
                    .retain(|id| valid.contains(id) && seen.insert(*id));
                (!repaired.chart_ids.is_empty()).then_some(repaired)
            })
            .collect();

        for chart_id in chart_ids.iter().copied().filter(|id| !seen.contains(id)) {
            if columns.len() < chart_ids.len().min(2) {
                let id = *next_id;
                *next_id += 1;
                columns.push(ChartColumn::new(id, vec![chart_id]));
            } else if let Some(shortest) = columns
                .iter()
                .map(|column| column.chart_ids.len())
                .enumerate()
                .min_by_key(|(index, len)| (*len, *index))
                .map(|(index, _)| index)
            {
                columns[shortest].chart_ids.push(chart_id);
            } else {
                let id = *next_id;
                *next_id += 1;
                columns.push(ChartColumn::new(id, vec![chart_id]));
            }
        }
        columns
    }
}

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
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct LayoutSnapshot {
    pub timeframe: Timeframe,
    pub configs: Vec<ChartConfig>,
    pub columns: Vec<Vec<u64>>,
    /// Linking is part of the layout: changing it is a change to be saved.
    #[serde(default)]
    pub sync: crate::model::ChartSyncSettings,
    /// Whether one chart's market switch follows on every other market chart.
    #[serde(default)]
    pub sync_symbol: bool,
    /// Column and row proportions, so dragging a splitter is a change to be saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub column_weights: Vec<f32>,
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub row_weights: std::collections::HashMap<u64, Vec<f32>>,
}

/// Grid sizing math, ported from the Swift `ChartLayout` constants.
pub struct ChartLayout;

impl ChartLayout {
    pub const GRID_MIN_COLUMN_WIDTH: f32 = 280.0;

    /// Equal card height for `row_count` stacked rows that together fill `available`.
    pub fn grid_card_height(available: f32, row_count: usize) -> f32 {
        (available / row_count.max(1) as f32).max(0.0)
    }

    /// A trailing column may be created only while every column remains usable.
    pub fn can_add_column(available_width: f32, current_column_count: usize) -> bool {
        let candidate = current_column_count + 1;
        if candidate == 0 {
            return false;
        }
        available_width / candidate as f32 >= Self::GRID_MIN_COLUMN_WIDTH
    }
}

/// Presets for multi-chart grid layouts in the style of TradingView.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum GridLayoutPreset {
    Single,
    TwoColumns,
    TwoRows,
    /// One chart on the left filling the height, two stacked on the right.
    ThreeLeftFocus,
    /// Two stacked on the left, one on the right filling the height.
    ThreeRightFocus,
    ThreeColumns,
    /// Two columns of two charts.
    FourGrid,
    /// Two charts on the left, three stacked on the right.
    FiveSplit,
    /// Three columns of two charts.
    SixGrid,
}

impl GridLayoutPreset {
    pub fn required_charts(&self) -> usize {
        match self {
            Self::Single => 1,
            Self::TwoColumns | Self::TwoRows => 2,
            Self::ThreeLeftFocus | Self::ThreeRightFocus | Self::ThreeColumns => 3,
            Self::FourGrid => 4,
            Self::FiveSplit => 5,
            Self::SixGrid => 6,
        }
    }

    /// Arranges `chart_ids` into the columns this preset describes, minting column ids from
    /// `next_id`. Charts beyond what the preset needs stay in the last column.
    pub fn arrange_columns(&self, chart_ids: &[u64], next_id: &mut u64) -> Vec<ChartColumn> {
        if chart_ids.is_empty() {
            return Vec::new();
        }

        let mut fresh = || {
            let id = *next_id;
            *next_id += 1;
            id
        };

        match self {
            Self::Single | Self::TwoRows => {
                vec![ChartColumn::new(fresh(), chart_ids.to_vec())]
            }
            Self::TwoColumns => {
                if chart_ids.len() == 1 {
                    vec![ChartColumn::new(fresh(), chart_ids.to_vec())]
                } else {
                    vec![
                        ChartColumn::new(fresh(), vec![chart_ids[0]]),
                        ChartColumn::new(fresh(), chart_ids[1..].to_vec()),
                    ]
                }
            }
            Self::ThreeLeftFocus => {
                if chart_ids.len() == 1 {
                    vec![ChartColumn::new(fresh(), chart_ids.to_vec())]
                } else {
                    vec![
                        ChartColumn::new(fresh(), vec![chart_ids[0]]),
                        ChartColumn::new(fresh(), chart_ids[1..].to_vec()),
                    ]
                }
            }
            Self::ThreeRightFocus => {
                if chart_ids.len() == 1 {
                    vec![ChartColumn::new(fresh(), chart_ids.to_vec())]
                } else if chart_ids.len() == 2 {
                    vec![
                        ChartColumn::new(fresh(), vec![chart_ids[0]]),
                        ChartColumn::new(fresh(), vec![chart_ids[1]]),
                    ]
                } else {
                    vec![
                        ChartColumn::new(fresh(), chart_ids[..chart_ids.len() - 1].to_vec()),
                        ChartColumn::new(fresh(), chart_ids[chart_ids.len() - 1..].to_vec()),
                    ]
                }
            }
            Self::ThreeColumns => {
                if chart_ids.len() == 1 {
                    vec![ChartColumn::new(fresh(), chart_ids.to_vec())]
                } else if chart_ids.len() == 2 {
                    vec![
                        ChartColumn::new(fresh(), vec![chart_ids[0]]),
                        ChartColumn::new(fresh(), vec![chart_ids[1]]),
                    ]
                } else {
                    vec![
                        ChartColumn::new(fresh(), vec![chart_ids[0]]),
                        ChartColumn::new(fresh(), vec![chart_ids[1]]),
                        ChartColumn::new(fresh(), chart_ids[2..].to_vec()),
                    ]
                }
            }
            Self::FourGrid => {
                if chart_ids.len() <= 2 {
                    vec![ChartColumn::new(fresh(), chart_ids.to_vec())]
                } else {
                    vec![
                        ChartColumn::new(fresh(), chart_ids[..2].to_vec()),
                        ChartColumn::new(fresh(), chart_ids[2..].to_vec()),
                    ]
                }
            }
            Self::FiveSplit => {
                if chart_ids.len() <= 2 {
                    vec![ChartColumn::new(fresh(), chart_ids.to_vec())]
                } else {
                    let split = chart_ids.len().min(2);
                    vec![
                        ChartColumn::new(fresh(), chart_ids[..split].to_vec()),
                        ChartColumn::new(fresh(), chart_ids[split..].to_vec()),
                    ]
                }
            }
            Self::SixGrid => chart_ids
                .chunks(2)
                .map(|chunk| ChartColumn::new(fresh(), chunk.to_vec()))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved_ids(persisted: Option<&[ChartColumn]>, ids: &[u64]) -> Vec<Vec<u64>> {
        let mut next_id = 1000;
        ChartColumn::resolved(persisted, ids, &mut next_id)
            .into_iter()
            .map(|column| column.chart_ids)
            .collect()
    }

    #[test]
    fn no_persisted_columns_gives_two_column_row_major_grid() {
        let ids: Vec<u64> = (1..=5).collect();
        assert_eq!(resolved_ids(None, &ids), vec![vec![1, 3, 5], vec![2, 4]]);
    }

    #[test]
    fn resolution_removes_stale_duplicate_and_empty_membership() {
        let ids: Vec<u64> = vec![1, 2, 3, 4];
        let columns = vec![
            ChartColumn::new(10, vec![1, 2, 99]),
            ChartColumn::new(11, vec![2]),
            ChartColumn::new(12, vec![3]),
        ];
        let resolved = resolved_ids(Some(&columns), &ids);
        let flat: HashSet<u64> = resolved.iter().flatten().copied().collect();
        assert_eq!(flat, ids.iter().copied().collect());
        assert_eq!(resolved.iter().flatten().count(), ids.len());
        assert!(!resolved.iter().any(|column| column.is_empty()));
        assert!(!resolved.iter().flatten().any(|id| *id == 99));
    }

    #[test]
    fn card_heights_fill_the_available_height() {
        let height = ChartLayout::grid_card_height(500.0, 3);
        assert!((height * 3.0 - 500.0).abs() < 0.0001);
        assert_eq!(ChartLayout::grid_card_height(500.0, 1), 500.0);
    }

    #[test]
    fn responsive_column_limit_uses_minimum_usable_width() {
        assert!(ChartLayout::can_add_column(900.0, 2));
        assert!(!ChartLayout::can_add_column(839.0, 2));
    }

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
            sync: crate::model::ChartSyncSettings {
                timeframe: true,
                relinked: false,
                horizontal_position: true,
                horizontal_zoom: true,
            },
            sync_symbol: false,
            column_weights: Vec::new(),
            row_weights: Default::default(),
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
            sync: Default::default(),
            sync_symbol: false,
            column_weights: Vec::new(),
            row_weights: Default::default(),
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
    fn arrange_columns_handles_all_presets_with_exact_counts() {
        let mut next_id = 100;
        let mut arranged = |preset: GridLayoutPreset, ids: &[u64]| -> Vec<Vec<u64>> {
            preset
                .arrange_columns(ids, &mut next_id)
                .into_iter()
                .map(|column| column.chart_ids)
                .collect()
        };

        assert_eq!(arranged(GridLayoutPreset::Single, &[1]), vec![vec![1]]);
        assert_eq!(
            arranged(GridLayoutPreset::TwoColumns, &[1, 2]),
            vec![vec![1], vec![2]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::TwoRows, &[1, 2]),
            vec![vec![1, 2]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::ThreeLeftFocus, &[1, 2, 3]),
            vec![vec![1], vec![2, 3]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::ThreeRightFocus, &[1, 2, 3]),
            vec![vec![1, 2], vec![3]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::ThreeColumns, &[1, 2, 3]),
            vec![vec![1], vec![2], vec![3]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::FourGrid, &[1, 2, 3, 4]),
            vec![vec![1, 2], vec![3, 4]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::FiveSplit, &[1, 2, 3, 4, 5]),
            vec![vec![1, 2], vec![3, 4, 5]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::SixGrid, &[1, 2, 3, 4, 5, 6]),
            vec![vec![1, 2], vec![3, 4], vec![5, 6]]
        );
    }

    #[test]
    fn arrange_columns_handles_fewer_and_more_charts_than_preset_needs() {
        let mut next_id = 100;
        let mut arranged = |preset: GridLayoutPreset, ids: &[u64]| -> Vec<Vec<u64>> {
            preset
                .arrange_columns(ids, &mut next_id)
                .into_iter()
                .map(|column| column.chart_ids)
                .collect()
        };

        assert!(arranged(GridLayoutPreset::Single, &[]).is_empty());
        assert!(arranged(GridLayoutPreset::FourGrid, &[]).is_empty());
        assert_eq!(arranged(GridLayoutPreset::TwoColumns, &[1]), vec![vec![1]]);
        assert_eq!(
            arranged(GridLayoutPreset::ThreeLeftFocus, &[1, 2]),
            vec![vec![1], vec![2]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::ThreeRightFocus, &[1, 2]),
            vec![vec![1], vec![2]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::ThreeColumns, &[1, 2]),
            vec![vec![1], vec![2]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::FourGrid, &[1, 2, 3]),
            vec![vec![1, 2], vec![3]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::Single, &[1, 2, 3]),
            vec![vec![1, 2, 3]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::TwoColumns, &[1, 2, 3, 4]),
            vec![vec![1], vec![2, 3, 4]]
        );
        assert_eq!(
            arranged(GridLayoutPreset::FiveSplit, &[1, 2, 3, 4, 5, 6]),
            vec![vec![1, 2], vec![3, 4, 5, 6]]
        );
    }
}
