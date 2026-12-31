//! Fixtures the workspace modules' tests share.

use super::ChartWorkspace;
use crate::model::{Drawing, Tool};
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::store::SharedStore;
use crate::store::watchlist::WatchlistStore;
use degenview_market_core::{DataSource, InstrumentId, Kline, Timeframe};
use eframe::egui;
use std::sync::{Arc, Mutex};

pub(super) fn candle(open_time: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + 59_999,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

pub(super) fn empty_workspace(id: u64) -> ChartWorkspace {
    let store: SharedStore = Arc::new(Mutex::new(
        crate::store::Store::open_in_memory().expect("in-memory store"),
    ));
    let book = WatchlistQuoteBook::default();
    ChartWorkspace::empty(
        id,
        Timeframe::DAY_1,
        Arc::new(Mutex::new(WatchlistStore::new(store.clone()))),
        book.clone(),
        WatchlistQuoteCoordinator::new(book, Arc::new(|| {})),
        store,
    )
}

pub(super) fn rectangle(id: u64, left: i64) -> Drawing {
    Drawing::build(
        Tool::Rectangle,
        id,
        &[
            crate::model::Anchor {
                time_ms: left,
                price: 1.0,
            },
            crate::model::Anchor {
                time_ms: left + 10,
                price: 2.0,
            },
        ],
        Tool::Rectangle.default_style(),
    )
    .expect("rectangle")
}

pub(super) fn chart_with_drawings(
    workspace: &mut ChartWorkspace,
    symbol: &str,
    ids: &[u64],
) -> u64 {
    let ctx = egui::Context::default();
    let chart_id = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Binance, symbol), &ctx)
        .chart_id;
    let chart = workspace
        .charts
        .iter_mut()
        .find(|chart| chart.id == chart_id)
        .expect("chart");
    *chart.drawings.shown_mut() = ids
        .iter()
        .map(|id| rectangle(*id, *id as i64 * 100))
        .collect();
    chart_id
}

pub(super) fn drawing_ids(workspace: &ChartWorkspace, chart_id: u64) -> Vec<u64> {
    workspace
        .charts
        .iter()
        .find(|chart| chart.id == chart_id)
        .expect("chart")
        .drawings
        .iter()
        .map(Drawing::id)
        .collect()
}

/// A drawing this version cannot read, as an older build holds a newer build's tool.
pub(super) fn unreadable(id: u64) -> Drawing {
    Drawing::Unreadable(serde_json::json!({
        "Shape": {"id": id, "geometry": {"hologram": {"at": id}}}
    }))
}

/// A tab with one market chart of 300 hourly bars, drawn frame by frame as the app draws it, so the
/// scripts put on it run.
pub(super) struct ScriptRig {
    pub(super) ctx: egui::Context,
    pub(super) workspace: ChartWorkspace,
    pub(super) paper: crate::host::paper::PaperHost,
    pub(super) chart: u64,
    time: f64,
}

impl ScriptRig {
    pub(super) fn new() -> Self {
        let mut workspace = empty_workspace(1);
        let ctx = egui::Context::default();
        let chart = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let index = workspace.chart_index(chart).expect("the chart");
        workspace.charts[index].candles = (0..300)
            .map(|index| {
                let close = 100.0 + (index as f64 * 0.31).sin() * 20.0;
                Kline {
                    open_time: index * 3_600_000,
                    close_time: (index + 1) * 3_600_000 - 1,
                    open: close - 1.0,
                    high: close + 2.0,
                    low: close - 3.0,
                    close,
                    volume: 10.0,
                }
            })
            .collect();
        workspace.charts[index].loading = false;
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        Self {
            ctx,
            workspace,
            paper: crate::host::paper::PaperHost::load(store),
            chart,
            time: 0.0,
        }
    }

    /// One frame: the grid in the central panel, and the panels kept in step with the charts.
    pub(super) fn frame(&mut self) {
        self.time += 0.016;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            time: Some(self.time),
            ..Default::default()
        };
        let ctx = self.ctx.clone();
        let (workspace, paper) = (&mut self.workspace, &mut self.paper);
        let mut output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::new())
                .show(ui, |ui| {
                    let window = ui.max_rect();
                    workspace.render_grid(ui, paper, window)
                });
        });
        // A delta left unread is a leak egui reports when the frame is dropped.
        output.textures_delta.clear();
        self.workspace.sync_context_panels();
    }

    /// Puts a script on the chart and draws until every script on it has run.
    pub(super) fn add_script(&mut self, name: &str, source: &str) -> u64 {
        let index = self.workspace.chart_index(self.chart).expect("the chart");
        let id = self.workspace.charts[index]
            .chart
            .add_pine_instance(None, name, source);
        self.settle_scripts();
        id
    }

    /// Draws until every visible script on the chart has a result of its own: of its inputs and
    /// source as they are now.
    pub(super) fn settle_scripts(&mut self) {
        crate::service::work_queue::wait_until("the scripts never ran", || {
            self.frame();
            let index = self.workspace.chart_index(self.chart).expect("the chart");
            let chart = &self.workspace.charts[index];
            let shared = self.workspace.shared_timeframe;
            let candles = super::chart::displayed_candles(
                &chart.candles,
                self.workspace.replay.cut_for(chart, shared),
            );
            let card = &chart.chart;
            card.pine_instances()
                .iter()
                .filter(|instance| instance.visible)
                .all(|instance| {
                    card.current_pine_status(
                        instance,
                        &chart.symbol,
                        chart.source,
                        chart.timeframe_in(shared),
                        candles,
                    )
                    .is_some()
                })
        });
    }
}
