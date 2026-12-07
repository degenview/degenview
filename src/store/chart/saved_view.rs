//! Persistence for named saved layouts, under the `saved_view` document table.

use crate::model::SavedView;
use crate::store::{Document, Store};
use std::collections::HashSet;
use std::sync::Arc;

impl Document for SavedView {
    fn document_id(&self) -> String {
        self.id.to_string()
    }
}

/// What the workspace toolbar shows of the saved layouts: the menu entries and which ones
/// write back by themselves. Reading it must not parse every layout's charts and drawings.
#[derive(Debug, Default, PartialEq)]
pub struct LayoutIndex {
    /// `(id, name)` in saved order.
    pub layouts: Vec<(u64, String)>,
    pub autosave: Vec<u64>,
}

impl Store {
    pub fn saved_views(&self) -> Vec<SavedView> {
        self.documents("saved_view")
    }

    /// Whether the layout `id` is stored. A row this build cannot read still counts.
    pub fn has_saved_view(&self, id: u64) -> rusqlite::Result<bool> {
        self.connection
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM saved_view WHERE id = ?1)")?
            .query_row([id.to_string()], |row| row.get(0))
    }

    /// The saved layouts' index, rebuilt only after a write to the database: the toolbar asks
    /// every frame, and parsing every layout each time kept the UI thread busy.
    pub fn layout_index(&self) -> Arc<LayoutIndex> {
        // Any write counts, not only to `saved_view` (see `frame_cache`).
        self.frame_caches.layout_index.get(self.change_stamp(), || {
            let views = self.saved_views();
            LayoutIndex {
                layouts: views
                    .iter()
                    .map(|view| (view.id, view.name.clone()))
                    .collect(),
                autosave: views
                    .iter()
                    .filter(|view| view.autosave == Some(true))
                    .map(|view| view.id)
                    .collect(),
            }
        })
    }

    /// Replaces the saved layouts. What is shared within a layout that is not among them any more
    /// goes with it.
    pub fn replace_saved_views(&self, views: &[SavedView]) -> rusqlite::Result<()> {
        self.in_transaction(|| {
            let mut statement = self.connection.prepare("SELECT id FROM saved_view")?;
            let mut gone = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .filter_map(|id| id.map(|id| id.parse::<u64>().ok()).transpose())
                .collect::<rusqlite::Result<HashSet<u64>>>()?;
            for view in views {
                gone.remove(&view.id);
            }
            self.replace_documents("saved_view", views)?;
            self.remove_synced_of_layouts(&gone)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Timeframe;

    fn view(id: u64) -> SavedView {
        SavedView {
            id,
            name: "BTC watch".into(),
            timeframe: Timeframe::HOUR_1,
            created_at_ms: 1_000,
            charts: Vec::new(),
            columns: None,
            candle_count: 0,
            last_opened_at_ms: None,
            autosave: None,
            sync: Default::default(),
            sync_symbol: false,
            column_weights: None,
            row_weights: None,
        }
    }

    const MARKET: &str = "BINANCE:BTCUSDT";

    /// `drawings` as a chart stores them: each names its market and the format that wrote it.
    fn filed(drawings: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
        drawings
            .into_iter()
            .map(|mut drawing| {
                if let Some(body) = drawing
                    .as_object_mut()
                    .and_then(|variant| variant.values_mut().next())
                    .and_then(serde_json::Value::as_object_mut)
                    .filter(|body| body.get("since").is_none())
                {
                    body.insert("market".into(), MARKET.into());
                    body.insert("since".into(), crate::model::drawings::MARKET_FORMAT.into());
                }
                drawing
            })
            .collect()
    }

    /// A layout whose one chart holds `drawings` (as stored JSON).
    fn view_with(drawings: Vec<serde_json::Value>) -> SavedView {
        let mut value = serde_json::to_value(view(3)).unwrap();
        value["charts"] = serde_json::json!([{
            "id": 1,
            "symbol": "BTC",
            "source": degenview_market_core::DataSource::Binance,
            "log_scale": false,
            "y_zoom": 1.0,
            "indicators": crate::model::IndicatorConfig::default(),
            "drawings": drawings,
        }]);
        serde_json::from_value(value).expect("a layout")
    }

    #[test]
    fn every_line_tool_and_a_future_one_survive_the_database_exactly() {
        use crate::model::{Anchor, Drawing, Placement, Tool};
        let anchors: Vec<Anchor> = (0..4)
            .map(|index| Anchor {
                time_ms: 1_700_000_000_000 + index * 3_600_000,
                price: 100.0 + index as f64 * 7.5,
            })
            .collect();
        let mut stored: Vec<serde_json::Value> = Tool::line_tools()
            .enumerate()
            .map(|(index, tool)| {
                let count = match tool.spec().placement {
                    Placement::Points(count) => usize::from(count),
                    _ => 1,
                };
                let mut style = tool.default_style();
                style.pitchfork_levels[4].line.enabled = true;
                style.regression.lower_dev = -3.5;
                let mut drawing =
                    Drawing::build(tool, index as u64 + 1, &anchors[..count], style).unwrap();
                drawing.set_text("kept");
                serde_json::to_value(&drawing).unwrap()
            })
            .collect();
        // A tool from a build newer than this one rides along untouched.
        stored.push(serde_json::json!({"Shape": {"id": 99, "geometry": {"hologram": {"x": 1}}}}));
        let stored = filed(stored);
        let store = Store::open_in_memory().expect("open");
        store
            .replace_saved_views(&[view_with(stored.clone())])
            .expect("write");
        let loaded = store.saved_views();
        let drawings = loaded[0].charts[0].drawings.get(MARKET);
        assert_eq!(drawings.len(), 18);
        assert!(matches!(drawings[17], Drawing::Unreadable(_)));
        // Written back, the row is what it was: the readable ones re-encode identically and the
        // unreadable one verbatim.
        store.replace_saved_views(&loaded).expect("rewrite");
        let again = store.saved_views();
        let back = serde_json::to_value(&again[0].charts[0].drawings).unwrap();
        assert_eq!(back, serde_json::Value::Array(stored));
    }

    #[test]
    fn every_forecast_volume_and_measurement_tool_survives_the_database_exactly() {
        use crate::model::{Anchor, Drawing, Placement, Tool};
        let anchors: Vec<Anchor> = (0..7)
            .map(|index| Anchor {
                time_ms: 1_700_000_000_000 + index * 3_600_000,
                price: 100.0 + (index % 3) as f64 * 7.5 + index as f64,
            })
            .collect();
        let stored: Vec<serde_json::Value> = Tool::forecast_tools()
            .enumerate()
            .map(|(index, tool)| {
                let count = match tool.spec().placement {
                    Placement::Points(count) => usize::from(count),
                    _ => 1,
                };
                let mut style = tool.default_style();
                style.position.account = 5_000.0;
                style.profile.rows = 12;
                let drawing =
                    Drawing::sample(tool, index as u64 + 1, &anchors[..count], style).unwrap();
                serde_json::to_value(&drawing).unwrap()
            })
            .collect();
        let stored = filed(stored);
        let store = Store::open_in_memory().expect("open");
        store
            .replace_saved_views(&[view_with(stored.clone())])
            .expect("write");
        let loaded = store.saved_views();
        let drawings = loaded[0].charts[0].drawings.get(MARKET);
        assert_eq!(drawings.len(), 12);
        assert!(drawings.iter().all(|drawing| drawing.tool().is_some()));
        store.replace_saved_views(&loaded).expect("rewrite");
        let again = store.saved_views();
        let back = serde_json::to_value(&again[0].charts[0].drawings).unwrap();
        assert_eq!(back, serde_json::Value::Array(stored));
    }

    #[test]
    fn every_pattern_wave_and_cycle_survives_the_database_exactly() {
        use crate::model::pattern::elliott::Degree;
        use crate::model::{Anchor, Drawing, Placement, Tool};
        let anchors: Vec<Anchor> = (0..7)
            .map(|index| Anchor {
                time_ms: 1_700_000_000_000 + index * 3_600_000,
                price: 100.0 + (index % 3) as f64 * 7.5 + index as f64,
            })
            .collect();
        let stored: Vec<serde_json::Value> = Tool::pattern_tools()
            .enumerate()
            .map(|(index, tool)| {
                let count = match tool.spec().placement {
                    Placement::Points(count) => usize::from(count),
                    _ => 1,
                };
                let mut style = tool.default_style();
                style.pattern.degree = Degree::Supercycle;
                style.pattern.precision = 4;
                let drawing =
                    Drawing::build(tool, index as u64 + 1, &anchors[..count], style).unwrap();
                serde_json::to_value(&drawing).unwrap()
            })
            .collect();
        let stored = filed(stored);
        let store = Store::open_in_memory().expect("open");
        store
            .replace_saved_views(&[view_with(stored.clone())])
            .expect("write");
        let loaded = store.saved_views();
        let drawings = loaded[0].charts[0].drawings.get(MARKET);
        assert_eq!(drawings.len(), 14);
        assert!(drawings.iter().all(|drawing| drawing.tool().is_some()));
        store.replace_saved_views(&loaded).expect("rewrite");
        let again = store.saved_views();
        let back = serde_json::to_value(&again[0].charts[0].drawings).unwrap();
        assert_eq!(back, serde_json::Value::Array(stored));
    }

    #[test]
    fn every_fibonacci_and_gann_tool_survives_the_database_exactly() {
        use crate::model::fib::style::FibLevel;
        use crate::model::{Anchor, Drawing, Placement, Tool};
        let anchors: Vec<Anchor> = (0..4)
            .map(|index| Anchor {
                time_ms: 1_700_000_000_000 + index * 3_600_000,
                price: 100.0 + (index % 3) as f64 * 7.5 + index as f64,
            })
            .collect();
        let stored: Vec<serde_json::Value> = Tool::fib_tools()
            .enumerate()
            .map(|(index, tool)| {
                let Placement::Points(count) = tool.spec().placement else {
                    panic!("{tool:?} is placed by points");
                };
                let mut style = tool.default_style();
                let mut fib = style.fib.expect("a Fibonacci tool carries its levels");
                fib.levels.push(FibLevel {
                    ratio: 0.9,
                    color: [9, 8, 7, 255],
                    ..FibLevel::default()
                });
                fib.reverse = true;
                style.fib = Some(fib);
                let drawing = Drawing::build(
                    tool,
                    index as u64 + 1,
                    &anchors[..usize::from(count)],
                    style,
                )
                .unwrap();
                serde_json::to_value(&drawing).unwrap()
            })
            .collect();
        let stored = filed(stored);
        let store = Store::open_in_memory().expect("open");
        store
            .replace_saved_views(&[view_with(stored.clone())])
            .expect("write");
        let loaded = store.saved_views();
        let drawings = loaded[0].charts[0].drawings.get(MARKET);
        assert_eq!(drawings.len(), Tool::fib_tools().count());
        assert!(drawings.iter().all(|drawing| drawing.tool().is_some()));
        store.replace_saved_views(&loaded).expect("rewrite");
        let again = store.saved_views();
        let back = serde_json::to_value(&again[0].charts[0].drawings).unwrap();
        assert_eq!(back, serde_json::Value::Array(stored));
    }

    #[test]
    fn saved_views_round_trip_in_order() {
        let store = Store::open_in_memory().expect("open");
        store
            .replace_saved_views(&[view(7), view(9)])
            .expect("write");
        let loaded = store.saved_views();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].id, 7);
        assert_eq!(loaded[1].id, 9);
    }

    #[test]
    fn layout_index_is_reused_until_the_database_changes() {
        let store = Store::open_in_memory().expect("open");
        let mut second = view(9);
        second.autosave = Some(true);
        store
            .replace_saved_views(&[view(7), second])
            .expect("write");
        let first = store.layout_index();
        assert_eq!(
            first.layouts,
            [(7, "BTC watch".to_string()), (9, "BTC watch".to_string())]
        );
        assert_eq!(first.autosave, [9]);
        assert!(Arc::ptr_eq(&first, &store.layout_index()));

        store.replace_saved_views(&[view(7)]).expect("write");
        let after = store.layout_index();
        assert!(!Arc::ptr_eq(&first, &after));
        assert_eq!(after.layouts.len(), 1);
        assert!(after.autosave.is_empty());
    }

    #[test]
    fn layout_index_sees_a_write_from_another_connection() {
        let path = std::env::temp_dir().join(format!(
            "degenview-layout-index-{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let reader = Store::open(&path).expect("open reader");
        let writer = Store::open(&path).expect("open writer");
        assert!(reader.layout_index().layouts.is_empty());

        writer.replace_saved_views(&[view(3)]).expect("write");
        assert_eq!(reader.layout_index().layouts[0].0, 3);

        drop((reader, writer));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }
}
